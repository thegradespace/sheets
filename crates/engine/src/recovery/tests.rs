//! Copies of unsaved workbooks: written, removed, found after a crash and opened again.

use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value as Json, json};

use super::*;

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!("sheets-recovery-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("docs")).unwrap();
        Scratch(dir)
    }
    fn root(&self) -> PathBuf {
        self.0.join("recovery")
    }
    fn session(&self) -> Session {
        let mut s = Session::new();
        s.enable_recovery(&self.root()).unwrap();
        s
    }
    /// A saved workbook with `text` in A1.
    fn saved(&self, name: &str, text: &str) -> String {
        let path = self.0.join("docs").join(name).to_string_lossy().to_string();
        let mut s = Session::new();
        s.new_workbook();
        set(&mut s, text);
        run(&mut s, "file.save", json!({"path": path}));
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run(s: &mut Session, id: &str, v: Json) -> Json {
    s.run(id, v).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn set(s: &mut Session, text: &str) {
    run(s, "cell.set", json!({"cell": "A1", "input": text}));
}

fn first(s: &Session) -> String {
    let wb = &s.active().unwrap().wb;
    String::from_utf8(crate::io::save_bytes(wb, "x.csv").unwrap()).unwrap().trim_start_matches('\u{feff}').trim().to_string()
}

/// The app is killed once its copies are written: nothing is closed or tidied.
fn crash(mut s: Session) {
    s.flush_recovery();
    let mut r = s.recovery.take().unwrap();
    r.lock = None;
    std::mem::forget(r);
}

fn runs(d: &Scratch) -> usize {
    fs::read_dir(d.root()).unwrap().count()
}

#[test]
fn unsaved_work_opens_again_after_a_crash_and_saves_to_its_file() {
    let d = Scratch::new();
    let path = d.saved("Budget.xlsx", "saved");
    let mut s = d.session();
    run(&mut s, "file.open", json!({"path": path}));
    set(&mut s, "not saved yet");
    s.new_workbook();
    set(&mut s, "never saved");
    crash(s);

    let mut s = d.session();
    s.new_workbook();
    assert_eq!(s.reopen_after_crash(false), 2);
    assert_eq!(s.documents().len(), 2, "the blank workbook gave way");
    let i = s.documents().iter().position(|d| d.path.as_deref() == Some(path.as_str())).unwrap();
    s.set_active(i);
    assert_eq!(first(&s), "not saved yet");
    assert!(s.active().unwrap().is_dirty() && s.active().unwrap().recovered().is_some());
    run(&mut s, "file.save", json!({}));
    s.recovery_tick();
    assert!(s.active().unwrap().recovered().is_none());
    s.set_active(1 - i);
    assert_eq!(first(&s), "never saved");
    assert!(s.active().unwrap().path.is_none());
}

#[test]
fn going_back_to_the_saved_file_drops_the_kept_work() {
    let d = Scratch::new();
    let path = d.saved("Budget.xlsx", "saved");
    let mut s = d.session();
    run(&mut s, "file.open", json!({"path": path}));
    set(&mut s, "not saved yet");
    crash(s);
    let mut s = d.session();
    assert_eq!(s.reopen_after_crash(false), 1);
    run(&mut s, "file.recover", json!({"goBack": true}));
    assert_eq!((first(&s).as_str(), s.documents().len(), s.active().unwrap().is_dirty()), ("saved", 1, false));
    s.end_recovery();
    assert_eq!(d.session().recovery_copies().len(), 0);
}

#[test]
fn saving_or_closing_removes_the_copy() {
    let d = Scratch::new();
    let mut s = d.session();
    s.new_workbook();
    set(&mut s, "a");
    s.flush_recovery();
    let run_dir = s.recovery.as_ref().unwrap().dir.clone();
    assert!(fs::read_dir(&run_dir).unwrap().flatten().any(|f| f.path().extension().is_some_and(|e| e == "info")));
    s.recovery = None;

    let mut s = d.session();
    assert_eq!(s.recovery_copies().len(), 1, "still unsaved when it ended");
    let id = s.recovery_copies()[0].id.clone();
    run(&mut s, "file.recover", json!({"id": id, "discard": true}));
    s.new_workbook();
    set(&mut s, "b");
    s.recovery.as_mut().unwrap().sync(&mut s.docs, true);
    run(&mut s, "file.close", json!({"force": true}));
    s.end_recovery();
    assert_eq!(runs(&d), 0, "nothing is left in the folder");
}

#[test]
fn a_running_copy_of_the_app_keeps_its_own_work() {
    let d = Scratch::new();
    let mut a = d.session();
    a.new_workbook();
    set(&mut a, "a");
    a.recovery.as_mut().unwrap().sync(&mut a.docs, true);
    a.recovery.as_mut().unwrap().finish();
    assert_eq!(d.session().recovery_copies().len(), 0);
}

#[test]
fn work_that_ended_the_last_start_is_only_listed() {
    let d = Scratch::new();
    let mut s = d.session();
    s.new_workbook();
    set(&mut s, "a");
    let dir = s.recovery.as_ref().unwrap().dir.clone();
    crash(s);
    fs::write(dir.join(OPENING), b"").unwrap();
    let mut s = d.session();
    assert_eq!(s.reopen_after_crash(false), 0);
    assert_eq!(run(&mut s, "file.recoveryCopies", json!({})).as_array().unwrap().len(), 1);
    let id = s.recovery_copies()[0].id.clone();
    run(&mut s, "file.recover", json!({"id": id}));
    assert_eq!(first(&s), "a");
}

#[test]
fn a_second_crash_loses_nothing_and_a_file_that_went_is_not_named() {
    let d = Scratch::new();
    let path = d.saved("Budget.xlsx", "saved");
    let mut s = d.session();
    run(&mut s, "file.open", json!({"path": path}));
    set(&mut s, "kept");
    crash(s);
    let mut s = d.session();
    assert_eq!(s.reopen_after_crash(false), 1);
    // Killed again before its own copy is written.
    let mut r = s.recovery.take().unwrap();
    r.finish();
    r.lock = None;
    std::mem::forget(r);
    fs::remove_file(&path).unwrap();
    let mut s = d.session();
    assert_eq!(s.reopen_after_crash(false), 1);
    assert_eq!(first(&s), "kept");
    assert!(s.active().unwrap().path.is_none());
}

#[test]
fn a_file_the_person_opened_stays_in_front() {
    let d = Scratch::new();
    let path = d.saved("Asked.xlsx", "asked for");
    let mut s = d.session();
    s.new_workbook();
    set(&mut s, "kept");
    crash(s);
    let mut s = d.session();
    run(&mut s, "file.open", json!({"path": path}));
    assert_eq!(s.reopen_after_crash(true), 1);
    assert_eq!(first(&s), "asked for");
}

#[test]
fn a_workbook_with_a_password_leaves_no_copy() {
    let d = Scratch::new();
    let mut s = d.session();
    s.new_workbook();
    s.doc_mut().unwrap().was_encrypted = true;
    set(&mut s, "secret");
    crash(s);
    assert_eq!(d.session().recovery_copies().len(), 0);
}

#[test]
fn of_two_copies_of_one_file_the_newest_keeps_the_file_and_the_front() {
    let d = Scratch::new();
    let path = d.saved("Budget.xlsx", "saved");
    // Two runs at once, both killed.
    let (mut one, mut two) = (d.session(), d.session());
    for (s, text) in [(&mut one, "older"), (&mut two, "newest")] {
        run(s, "file.open", json!({"path": path}));
        set(s, text);
    }
    crash(one);
    std::thread::sleep(std::time::Duration::from_millis(20));
    crash(two);
    let mut s = d.session();
    assert_eq!(s.reopen_after_crash(false), 2);
    assert_eq!(first(&s), "newest");
    assert_eq!(s.active().unwrap().path.as_deref(), Some(path.as_str()));
}
