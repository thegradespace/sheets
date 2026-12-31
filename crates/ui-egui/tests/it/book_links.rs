//! The bar and the window for values read from other workbooks. Every test keeps to a folder of
//! its own under the temp folder.

use std::path::{Path, PathBuf};

use egui_kittest::kittest::Queryable as _;
use gridcraft_engine::Session;
use gridcraft_engine::core::{CellRef, Value};
use gridcraft_ui_egui::{Services, SheetApp};
use serde_json::json;

use crate::common::{Harness, prepare};
use crate::support::app_harness;

struct Folder(PathBuf);

impl Folder {
    /// `Prices.xlsx` with 5 in A1, and `Order.xlsx` that reads it.
    fn new(name: &str) -> Folder {
        let dir = std::env::temp_dir().join(format!("sheets-ui-links-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let f = Folder(dir);
        f.price("Prices.xlsx", "5");
        let mut s = Session::new();
        s.new_workbook();
        s.run("file.save", json!({"path": f.path("Order.xlsx")})).unwrap();
        s.run("cell.set", json!({"cell": "A1", "input": "=[Prices.xlsx]Sheet1!A1*2"})).unwrap();
        s.run("file.save", json!({"path": f.path("Order.xlsx")})).unwrap();
        f
    }
    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
    fn price(&self, name: &str, price: &str) {
        let mut s = Session::new();
        s.new_workbook();
        s.run("cell.set", json!({"cell": "A1", "input": price})).unwrap();
        s.run("file.save", json!({"path": self.path(name)})).unwrap();
    }
    fn open(&self, services: Services) -> Harness {
        let mut s = Session::new();
        s.run("file.open", json!({"path": self.path("Order.xlsx")})).unwrap();
        let mut h = app_harness(prepare(SheetApp::new(s, services)), 4);
        h.run_steps(6);
        h
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn a1(h: &Harness) -> Value {
    h.state().session.doc().unwrap().wb.sheet(0).unwrap().value(CellRef::new(0, 0)).clone()
}

fn says(h: &Harness, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}

fn press(h: &mut Harness, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(6);
}

fn choosing(path: &Path) -> Services {
    let path = path.to_string_lossy().to_string();
    Services { pick_open: Some(Box::new(move || Some(path.clone()))), ..Services::default() }
}

const BAR: &str = "This workbook reads values from other files.";

#[test]
fn the_bar_updates_the_values_when_asked() {
    let f = Folder::new("bar");
    f.price("Prices.xlsx", "7");
    let mut h = f.open(Services::default());
    assert!(says(&h, BAR) && says(&h, "The values from Prices.xlsx"));
    assert_eq!(a1(&h), Value::Number(10.0), "opening reads no other file");
    press(&mut h, "Update");
    assert_eq!(a1(&h), Value::Number(14.0));
    assert!(!says(&h, BAR));
}

#[test]
fn not_now_keeps_the_values_and_the_file_unchanged() {
    let f = Folder::new("not-now");
    f.price("Prices.xlsx", "7");
    let mut h = f.open(Services::default());
    press(&mut h, "Not now");
    assert_eq!(a1(&h), Value::Number(10.0));
    assert!(!says(&h, BAR) && !h.state().session.doc().unwrap().is_dirty());
}

#[test]
fn a_missing_workbook_opens_the_window_where_another_can_be_chosen() {
    let f = Folder::new("missing");
    f.price("New prices.xlsx", "9");
    std::fs::remove_file(f.path("Prices.xlsx")).unwrap();
    let mut h = f.open(choosing(&f.path("New prices.xlsx")));
    press(&mut h, "Update");
    assert!(h.state().dialog.as_ref().is_some_and(|d| d.name == "workbookLinks"));
    assert_eq!(a1(&h), Value::Number(10.0), "the values last read stay");
    press(&mut h, "Change file… Prices.xlsx");
    assert_eq!(a1(&h), Value::Number(18.0));
    press(&mut h, "Break link New prices.xlsx");
    assert_eq!(a1(&h), Value::Number(18.0));
    assert!(says(&h, "No formula in this workbook reads another workbook."));
    h.key_press(egui::Key::Escape);
    h.run_steps(6);
    assert!(h.state().dialog.is_none());
}
