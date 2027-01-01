//! Saving a CSV file and closing it: no second question, Save in the question saves and closes,
//! and a bar says what such a file can't keep. The names and numbers are made up.
//!
//! `GS_PICTURES=<folder>` writes a picture of each state, light and dark.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use egui_kittest::kittest::Queryable as _;
use gridcraft_engine::Session;
use gridcraft_engine::core::region;
use gridcraft_ui_egui::{Services, SheetApp};
use serde_json::json;

use crate::common::{Harness, prepare};
use crate::support::app_harness;

const WAGES: &str =
    "Name,Sort code,Account number,Amount,Reference\r\nA Person,04-00-04,01234567,1250.50,WAGES\r\nB Person,09-01-28,00012345,980.00,WAGES\r\n";

struct File(PathBuf);

impl File {
    fn new(name: &str) -> File {
        let dir = std::env::temp_dir().join(format!("sheets-csv-saved-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("wages.csv"), WAGES).unwrap();
        File(dir)
    }
    fn path(&self) -> String {
        self.0.join("wages.csv").to_string_lossy().into_owned()
    }
    fn text(&self) -> String {
        std::fs::read_to_string(self.path()).unwrap().trim_start_matches('\u{feff}').to_string()
    }
}

impl Drop for File {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn open(file: &File, dark: bool, services: Services) -> Harness {
    let mut app = prepare(SheetApp::new(Session::new(), services));
    app.system_region = region::find("en-GB");
    app.apply_region();
    app.ui.dark = dark;
    app.ui.system_theme = false;
    let r = app.run("file.open", json!({"path": file.path()})).unwrap();
    app.after_open(None, &r);
    app_harness(app, 4)
}

fn press(h: &mut Harness, label: &str) {
    h.query_all_by_label(label).last().unwrap_or_else(|| panic!("no {label}")).click();
    h.run_steps(4);
}

fn run(h: &mut Harness, id: &str, v: serde_json::Value) {
    h.state_mut().run_or_alert(id, v);
    h.run_steps(4);
}

fn picture(h: &mut Harness, name: &str) {
    if let Ok(dir) = std::env::var("GS_PICTURES") {
        h.render().unwrap().save(std::path::Path::new(&dir).join(format!("{name}.png"))).unwrap();
    }
}

fn asking(h: &Harness) -> bool {
    h.state().dialog.as_ref().is_some_and(|d| d.name() == "saveChanges")
}

#[test]
fn a_saved_csv_file_closes_without_asking() {
    let file = File::new("quiet");
    let mut h = open(&file, false, Services::default());
    run(&mut h, "cell.set", json!({"cell": "D3", "input": "990.00"}));
    run(&mut h, "file.save", json!({}));
    assert_eq!(file.text(), WAGES.replace("980.00", "990.00"));
    assert!(h.query_by_label("Save as a workbook").is_none(), "nothing was left out");
    run(&mut h, "file.close", json!({}));
    assert!(!asking(&h), "saved: nothing to ask");
    assert!(h.state().session.documents().iter().all(|d| d.path.is_none()), "closed");
}

#[test]
fn save_in_the_question_saves_the_csv_file_and_closes_it() {
    let file = File::new("save");
    let mut h = open(&file, false, Services::default());
    run(&mut h, "cell.set", json!({"cell": "D3", "input": "990.00"}));
    run(&mut h, "file.close", json!({}));
    assert!(asking(&h));
    press(&mut h, "Save");
    assert!(!asking(&h));
    assert_eq!(file.text(), WAGES.replace("980.00", "990.00"));
    assert!(h.state().session.documents().iter().all(|d| d.path.is_none()), "closed");
}

#[test]
fn what_a_csv_file_cannot_keep_is_said_before_and_after_saving() {
    for dark in [false, true] {
        let file = File::new(if dark { "dark" } else { "light" });
        let asked = Rc::new(RefCell::new(String::new()));
        let seen = asked.clone();
        let services = Services {
            pick_save: Some(Box::new(move |name| {
                *seen.borrow_mut() = name.to_string();
                None
            })),
            ..Services::default()
        };
        let mut h = open(&file, dark, services);
        run(&mut h, "cell.set", json!({"cell": "D4", "input": "=SUM(D2:D3)"}));
        run(&mut h, "file.close", json!({}));
        h.get_by_label("A CSV file can't keep the formulas in this workbook.");
        picture(&mut h, if dark { "csv-question-dark" } else { "csv-question-light" });
        press(&mut h, "Cancel");
        run(&mut h, "file.save", json!({}));
        h.get_by_label("Saved. A CSV file can't keep the formulas in this workbook.");
        picture(&mut h, if dark { "csv-bar-dark" } else { "csv-bar-light" });
        press(&mut h, "Save as a workbook");
        assert!(asked.borrow().ends_with("wages.xlsx"), "{}", asked.borrow());
        press(&mut h, "Keep as CSV");
        assert!(h.query_by_label("Save as a workbook").is_none(), "answered");
        run(&mut h, "file.close", json!({}));
        assert!(!asking(&h));
    }
}
