//! Holding open workbooks' files: locks and owner files around open, save and close, a crashed
//! run's leftovers, and what Save asks when the file isn't its own to replace.

use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value as Json, json};

use super::*;
use crate::UiRequest;

/// A scratch folder: `docs` for workbooks, `record` for the records. Dropping it clears any flag
/// a failed test left, so the folder can be removed.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!("sheets-file-guard-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("docs")).unwrap();
        Scratch(dir)
    }
    fn doc(&self, name: &str) -> PathBuf {
        self.0.join("docs").join(name)
    }
    /// A session holding files.
    fn session(&self) -> Session {
        let mut s = Session::new();
        s.prefs.user_name = "Ada".into();
        s.enable_file_protection(&self.0.join("record")).unwrap();
        s
    }
    /// A workbook with `text` in A1, saved as `name` by some other program.
    fn made(&self, name: &str, text: &str) -> PathBuf {
        let path = self.doc(name);
        put(&path, text);
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Ok(list) = fs::read_dir(self.0.join("docs")) {
            for item in list.flatten() {
                let _ = os::set_locked(&item.path(), false);
            }
        }
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Another program writes the workbook at `path`, whatever holds it, with a new time.
fn put(path: &Path, text: &str) {
    let _ = os::set_locked(path, false);
    let mut s = Session::new();
    s.new_workbook();
    set(&mut s, text);
    let r = run(&mut s, "file.saveBytes", json!({"format": "xlsx"}));
    fs::write(path, crate::io::base64_decode(r["base64"].as_str().unwrap()).unwrap()).unwrap();
}

fn run(s: &mut Session, id: &str, v: Json) -> Json {
    s.run(id, v).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn open(s: &mut Session, path: &Path) -> Json {
    run(s, "file.open", json!({"path": path.to_string_lossy()}))
}

fn set(s: &mut Session, text: &str) {
    run(s, "cell.set", json!({"cell": "A1", "input": text}));
}

/// What A1 of the file at `path` says.
fn on_disk(path: &Path) -> String {
    let (wb, _) = crate::io::open_bytes("x.xlsx", &fs::read(path).unwrap()).unwrap();
    first(&wb)
}

fn first(wb: &gridcraft_model::Workbook) -> String {
    String::from_utf8(crate::io::save_bytes(wb, "x.csv").unwrap()).unwrap().trim_start_matches('\u{feff}').trim().to_string()
}

fn asked(s: &mut Session) -> Vec<String> {
    s.take_ui_requests().into_iter().filter_map(|r| if let UiRequest::Dialog(name, _) = r { Some(name) } else { None }).collect()
}

/// Looks at the files now, whenever the last look was.
fn look(s: &mut Session) {
    s.file_guards.as_mut().unwrap().last_poll = None;
    s.file_guard_tick();
}

#[test]
fn the_owner_file_is_excels() {
    assert_eq!(owner_file_name("Budget.xlsx"), "~$Budget.xlsx");
    let bytes = owner_file_bytes("Zoë 日本");
    assert_eq!(bytes.len(), 165);
    assert_eq!(owner_of_bytes(&bytes).as_deref(), Some("Zoë 日本"));
}

#[test]
fn an_open_workbook_is_held_until_it_closes_and_saves_go_through() {
    let d = Scratch::new();
    let path = d.made("Budget.xlsx", "one");
    let mut s = d.session();
    open(&mut s, &path);
    s.file_guard_tick();
    let owner = owner_file_path(&path).unwrap();
    assert!(owner.exists());
    assert_eq!(os::is_locked(&path), os::LOCKS);
    set(&mut s, "two");
    run(&mut s, "file.save", json!({}));
    assert_eq!(on_disk(&path), "two");
    assert_eq!(os::is_locked(&path), os::LOCKS, "held again after the save");
    look(&mut s);
    assert!(!s.file_changed(), "its own save is not a change");
    set(&mut s, "three");
    run(&mut s, "file.save", json!({}));
    assert!(asked(&mut s).is_empty());
    run(&mut s, "file.close", json!({}));
    s.file_guard_tick();
    assert!(!owner.exists() && !os::is_locked(&path));
}

#[test]
fn a_crashed_runs_lock_is_undone_at_the_next_start() {
    let d = Scratch::new();
    let path = d.made("Budget.xlsx", "one");
    let mut s = d.session();
    open(&mut s, &path);
    s.file_guard_tick();
    // The run ends without letting go: its record stays, unlocked.
    let mut g = s.file_guards.take().unwrap();
    drop(g.record.take());
    std::mem::forget(g);
    let _next = d.session();
    assert!(!os::is_locked(&path) && !owner_file_path(&path).unwrap().exists());
}

#[test]
fn save_asks_when_someone_else_saved_the_file() {
    let d = Scratch::new();
    let path = d.made("Budget.xlsx", "one");
    let mut s = d.session();
    open(&mut s, &path);
    s.file_guard_tick();
    set(&mut s, "mine");
    put(&path, "theirs and longer");
    // Before any look at the file: Save looks for itself.
    let r = run(&mut s, "file.save", json!({}));
    assert_eq!(r["saved"], false);
    assert_eq!(asked(&mut s), ["fileChanged"]);
    assert_eq!(on_disk(&path), "theirs and longer");
    look(&mut s);
    assert!(s.file_changed() && s.active().unwrap().is_dirty());

    let r = run(&mut s, "file.settleChange", json!({"keep": "both"}));
    let mine = d.doc("Budget (my version).xlsx");
    assert_eq!(r["path"], json!(mine.to_string_lossy()));
    assert_eq!((on_disk(&path).as_str(), on_disk(&mine).as_str()), ("theirs and longer", "mine"));
    look(&mut s);
    assert!(!s.file_changed());
}

#[test]
fn their_version_opens_and_mine_stays_unsaved_beside_it() {
    let d = Scratch::new();
    let path = d.made("Budget.xlsx", "one");
    let mut s = d.session();
    open(&mut s, &path);
    set(&mut s, "mine");
    put(&path, "theirs and longer");
    let r = run(&mut s, "file.settleChange", json!({"keep": "theirs"}));
    assert_eq!(r["mine"], "Budget (my version).xlsx");
    assert_eq!(first(&s.active().unwrap().wb), "theirs and longer");
    assert_eq!(s.documents().len(), 2);
    assert!(s.documents()[0].is_dirty() && s.documents()[0].path.is_none());
    assert_eq!(first(&s.documents()[0].wb), "mine");
}

#[test]
fn replacing_their_version_is_a_choice() {
    let d = Scratch::new();
    let path = d.made("Budget.xlsx", "one");
    let mut s = d.session();
    open(&mut s, &path);
    set(&mut s, "mine");
    put(&path, "theirs and longer");
    run(&mut s, "file.settleChange", json!({"keep": "mine"}));
    assert_eq!(on_disk(&path), "mine");
    assert!(!s.active().unwrap().is_dirty());
}

#[cfg(unix)]
#[test]
fn a_read_only_file_is_not_replaced() {
    use std::os::unix::fs::PermissionsExt;
    let d = Scratch::new();
    let path = d.made("Policy.xlsx", "one");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).unwrap();
    let mut s = d.session();
    open(&mut s, &path);
    s.file_guard_tick();
    assert!(s.file_protected());
    set(&mut s, "mine");
    run(&mut s, "file.save", json!({}));
    assert_eq!(asked(&mut s), ["fileProtected"]);
    assert_eq!(on_disk(&path), "one");
}

#[test]
fn a_file_that_goes_is_noticed_and_save_puts_it_back() {
    let d = Scratch::new();
    let path = d.made("Budget.xlsx", "one");
    let mut s = d.session();
    open(&mut s, &path);
    look(&mut s);
    let _ = os::set_locked(&path, false);
    fs::remove_file(&path).unwrap();
    look(&mut s);
    assert!(s.file_missing() && s.active().unwrap().is_dirty(), "closing it asks");
    run(&mut s, "file.save", json!({}));
    assert_eq!(on_disk(&path), "one");
    assert!(!s.file_missing());
}

#[test]
fn a_workbook_open_elsewhere_asks_first() {
    let d = Scratch::new();
    let path = d.made("Budget.xlsx", "one");
    fs::write(owner_file_path(&path).unwrap(), owner_file_bytes("Grace")).unwrap();
    let mut s = d.session();
    let r = open(&mut s, &path);
    assert_eq!(r["inUse"]["by"], "Grace");
    assert_eq!(asked(&mut s), ["fileInUse"]);
    assert!(s.documents().is_empty());
    run(&mut s, "file.open", json!({"path": path.to_string_lossy(), "readOnly": true}));
    assert!(s.file_read_only() && s.active().unwrap().path.is_none());
    run(&mut s, "file.close", json!({}));
    run(&mut s, "file.open", json!({"path": path.to_string_lossy(), "inUse": "anyway"}));
    s.file_guard_tick();
    assert!(!os::is_locked(&path), "the other program can still save it");
}

#[test]
fn a_session_without_protection_saves_as_before() {
    let d = Scratch::new();
    let path = d.made("Budget.xlsx", "one");
    let mut s = Session::new();
    open(&mut s, &path);
    set(&mut s, "mine");
    put(&path, "theirs and longer");
    run(&mut s, "file.save", json!({}));
    assert_eq!(on_disk(&path), "mine");
}
