//! What happens to an open workbook's file: another program writing it, deleting it or having it
//! open, a file that can't be written to, and work brought back after a crash. Every test keeps to
//! a folder of its own under the temp folder.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use egui_kittest::kittest::Queryable as _;
use gridcraft_engine::Session;
use gridcraft_ui_egui::{Services, SheetApp};
use serde_json::json;

use crate::common::{Harness, prepare};
use crate::support::app_harness;

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("sheets-ui-file-watch-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("docs")).unwrap();
        Scratch(dir)
    }
    /// A saved workbook with `text` in A1.
    fn saved(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.join("docs").join(name);
        let mut s = Session::new();
        s.new_workbook();
        s.run("cell.set", json!({"cell": "A1", "input": text})).unwrap();
        s.run("file.save", json!({"path": path})).unwrap();
        path
    }
    fn session(&self) -> Session {
        let mut s = Session::new();
        s.enable_file_protection(&self.0.join("record")).unwrap();
        s
    }
    /// The app with `path` open, its file held.
    fn open(&self, path: &Path) -> Harness {
        let mut s = self.session();
        s.run("file.open", json!({"path": path})).unwrap();
        show(s)
    }
    /// The app started after a crash that left `path` (none: a workbook never saved) edited.
    fn after_crash(&self, path: Option<&Path>) -> Harness {
        let root = self.0.join("recovery");
        let mut s = Session::new();
        s.enable_recovery(&root).unwrap();
        match path {
            Some(path) => {
                s.run("file.open", json!({"path": path})).unwrap();
            }
            None => {
                s.new_workbook();
            }
        }
        set(&mut s, "kept");
        s.flush_recovery();
        s.end_recovery();
        let mut s = self.session();
        s.enable_recovery(&root).unwrap();
        s.new_workbook();
        assert_eq!(s.reopen_after_crash(false), 1);
        show(s)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // A failed test may leave a file locked; macOS' `chflags` clears it so the folder goes.
        #[cfg(target_os = "macos")]
        let _ = std::process::Command::new("/usr/bin/chflags").args(["-R", "nouchg"]).arg(&self.0).status();
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn show(session: Session) -> Harness {
    let mut app = prepare(SheetApp::new(session, Services::default()));
    app.ui.autosave = false;
    app_harness(app, 4)
}

fn set(s: &mut Session, text: &str) {
    s.run("cell.set", json!({"cell": "A1", "input": text})).unwrap();
}

fn text_of(s: &Session) -> String {
    let bytes = gridcraft_engine::io::save_bytes(&s.active().unwrap().wb, "x.csv").unwrap();
    String::from_utf8(bytes).unwrap().trim_start_matches('\u{feff}').trim().to_string()
}

fn in_file(path: &Path) -> String {
    let mut s = Session::new();
    s.run("file.open", json!({"path": path})).unwrap();
    text_of(&s)
}

/// Another program does something to the file: the lock is cleared first, as on a drive that keeps
/// none.
fn unlock(path: &Path) {
    #[cfg(target_os = "macos")]
    std::process::Command::new("/usr/bin/chflags").arg("nouchg").arg(path).status().unwrap();
    #[cfg(not(target_os = "macos"))]
    let _ = path;
}

fn write_outside(path: &Path, bytes: &[u8]) {
    unlock(path);
    std::fs::write(path, bytes).unwrap();
}

/// Steps until `done`, or fails after five seconds.
#[allow(clippy::disallowed_methods)] // a native-only test: the clock is there
fn until(h: &mut Harness, what: &str, done: impl Fn(&SheetApp) -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !done(h.state()) {
        assert!(Instant::now() < end, "never happened: {what}");
        std::thread::sleep(Duration::from_millis(50));
        h.run_steps(1);
    }
    h.run_steps(3);
}

fn press(h: &mut Harness, label: &str) {
    h.query_all_by_label(label).last().unwrap_or_else(|| panic!("no {label}")).click();
    h.run_steps(4);
}

fn save(h: &mut Harness) {
    h.state_mut().run_or_alert("file.save", json!({}));
    h.run_steps(4);
}

fn says(h: &Harness, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}

fn offers(h: &Harness, label: &str) -> bool {
    h.query_all_by_label(label).next().is_some()
}

#[test]
fn a_file_changed_elsewhere_shows_the_bar_and_save_asks() {
    let d = Scratch::new("changed");
    let (path, other) = (d.saved("Budget.xlsx", "first"), d.saved("Other.xlsx", "theirs and longer"));
    let theirs = std::fs::read(&other).unwrap();
    let mut h = d.open(&path);
    assert!(!says(&h, "This file changed"));
    set(&mut h.state_mut().session, "mine");
    write_outside(&path, &theirs);
    until(&mut h, "the change is noticed", |a| a.session.file_changed());
    assert!(says(&h, "This file changed at") && says(&h, "Your changes are still here."), "the bar says so before any save");
    assert!(offers(&h, "Open their version") && offers(&h, "Keep both"));

    save(&mut h);
    assert!(offers(&h, "Replace it"), "save asks first");
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(!offers(&h, "Replace it"));
    assert_eq!(in_file(&path), "theirs and longer");

    save(&mut h);
    press(&mut h, "Keep both");
    assert_eq!(in_file(&path.with_file_name("Budget (my version).xlsx")), "mine");
    assert_eq!(in_file(&path), "theirs and longer");
    assert!(!says(&h, "This file changed"), "nothing left to settle");
}

#[test]
fn replacing_a_changed_file_is_a_choice_and_clears_the_bar() {
    let d = Scratch::new("replace");
    let (path, other) = (d.saved("Budget.xlsx", "first"), d.saved("Other.xlsx", "theirs and longer"));
    let theirs = std::fs::read(&other).unwrap();
    let mut h = d.open(&path);
    set(&mut h.state_mut().session, "mine");
    write_outside(&path, &theirs);
    save(&mut h);
    press(&mut h, "Replace it");
    assert_eq!(in_file(&path), "mine");
    assert!(!h.state().session.file_changed() && !offers(&h, "Keep both"));
}

#[test]
#[allow(clippy::disallowed_methods)] // a native-only test: the clock is there
fn autosave_pauses_while_the_file_differs() {
    let d = Scratch::new("autosave");
    let path = d.saved("Budget.xlsx", "first");
    let mut h = d.open(&path);
    h.state_mut().ui.autosave = true;
    write_outside(&path, b"someone else's bytes");
    until(&mut h, "the change is noticed", |a| a.session.file_changed());
    set(&mut h.state_mut().session, "mine");
    let end = Instant::now() + Duration::from_millis(2600);
    while Instant::now() < end {
        std::thread::sleep(Duration::from_millis(100));
        h.run_steps(1);
    }
    assert_eq!(std::fs::read(&path).unwrap(), b"someone else's bytes");
    assert!(h.state().dialog.is_none(), "no question nobody called for");
}

#[test]
fn a_deleted_file_shows_the_bar_and_save_puts_it_back() {
    let d = Scratch::new("deleted");
    let path = d.saved("Budget.xlsx", "first");
    let mut h = d.open(&path);
    unlock(&path);
    std::fs::remove_file(&path).unwrap();
    until(&mut h, "the deletion is noticed", |a| a.session.file_missing());
    assert!(says(&h, "This workbook's file was deleted or moved."));
    assert!(offers(&h, "Save As…"));
    press(&mut h, "Save");
    assert_eq!(in_file(&path), "first");
    assert!(!says(&h, "This workbook's file was deleted or moved."));
}

#[cfg(unix)]
#[test]
fn a_read_only_file_says_so_when_it_opens_and_save_offers_a_copy() {
    use std::os::unix::fs::PermissionsExt;
    let d = Scratch::new("read-only");
    let path = d.saved("Budget.xlsx", "first");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444)).unwrap();
    let mut h = d.open(&path);
    assert!(says(&h, "This file is read-only."), "known before any typing");
    set(&mut h.state_mut().session, "mine");
    save(&mut h);
    assert!(says(&h, "the original stays as it is"));
    press(&mut h, "Cancel");
    assert_eq!(in_file(&path), "first");
}

#[test]
fn a_workbook_open_in_another_program_asks_before_opening() {
    let d = Scratch::new("in-use");
    let path = d.saved("Budget.xlsx", "first");
    let owner = gridcraft_engine::file_guard::owner_file_path(&path).unwrap();
    std::fs::write(&owner, gridcraft_engine::file_guard::owner_file_bytes("Sam Other")).unwrap();
    let mut s = d.session();
    s.new_workbook();
    let mut h = show(s);
    h.state_mut().open_path(&path.to_string_lossy());
    h.run_steps(4);
    assert!(says(&h, "Sam Other has “Budget.xlsx” open."), "the question names who has it open");
    assert!(h.state().session.active().unwrap().path.is_none(), "nothing has opened yet");
    press(&mut h, "Open read-only");
    assert_eq!(text_of(&h.state().session), "first");
    assert!(says(&h, "This file is read-only."));
    assert!(owner.exists(), "the other program's owner file stays");
}

#[test]
fn work_kept_after_a_crash_opens_with_its_bar_and_saves_to_its_file() {
    let d = Scratch::new("kept");
    let path = d.saved("Budget.xlsx", "saved");
    let mut h = d.after_crash(Some(&path));
    assert_eq!(text_of(&h.state().session), "kept");
    assert!(says(&h, "We kept your work."));
    assert_eq!(in_file(&path), "saved", "nothing is written until asked");
    press(&mut h, "Save these changes");
    assert_eq!(in_file(&path), "kept");
    assert!(!says(&h, "We kept your work."), "the bar goes");
}

#[test]
fn going_back_to_the_saved_file_asks_first() {
    let d = Scratch::new("go-back");
    let path = d.saved("Budget.xlsx", "saved");
    let mut h = d.after_crash(Some(&path));
    press(&mut h, "Go back to the saved file");
    assert_eq!(text_of(&h.state().session), "kept", "nothing goes before the answer");
    press(&mut h, "Keep my changes");
    assert_eq!(text_of(&h.state().session), "kept");
    press(&mut h, "Go back to the saved file");
    press(&mut h, "Go back");
    assert_eq!(text_of(&h.state().session), "saved");
    assert!(!h.state().session.active().unwrap().is_dirty() && !offers(&h, "Go back to the saved file"));
}

#[test]
fn work_never_saved_comes_back_with_only_save_as() {
    let d = Scratch::new("never-saved");
    let h = d.after_crash(None);
    assert_eq!(text_of(&h.state().session), "kept");
    assert!(says(&h, "We kept your work.") && offers(&h, "Save As…"));
    assert!(!offers(&h, "Go back to the saved file"), "there is no saved file");
}
