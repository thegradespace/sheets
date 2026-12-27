//! Opening a CSV file outside the United States: the bar that says how its dates and money were
//! read, its buttons, the marks on dates that don't fit, and Options › Region.
//!
//! `GS_PICTURES=<folder>` writes a picture of each state, light and dark.

use egui_kittest::kittest::Queryable as _;
use gridcraft_engine::Session;
use gridcraft_engine::core::region;
use gridcraft_ui_egui::{Services, SheetApp};
use serde_json::json;

use crate::common::{Harness, prepare};
use crate::support::app_harness;

/// The app on a UK computer. The region belongs to the test's own thread.
fn uk(dark: bool) -> SheetApp {
    let mut app = prepare(SheetApp::new(Session::new(), Services::default()));
    app.system_region = region::find("en-GB");
    app.apply_region();
    app.ui.dark = dark;
    app.ui.system_theme = false;
    app
}

fn open(name: &str, text: &str, dark: bool) -> Harness {
    let mut app = uk(dark);
    let b64 = gridcraft_engine::io::base64_encode(text.as_bytes());
    let r = app.run("file.open", json!({"name": name, "base64": b64})).unwrap();
    app.after_open(None, &r);
    app_harness(app, 4)
}

fn press(h: &mut Harness, label: &str) {
    h.query_all_by_label(label).last().unwrap_or_else(|| panic!("no {label}")).click();
    h.run_steps(4);
}

fn shown(h: &Harness, a1: &str) -> String {
    let wb = &h.state().session.active().unwrap().wb;
    gridcraft_engine::display::cell_text(wb, wb.sheet(0).unwrap(), gridcraft_engine::core::CellRef::parse(a1).unwrap())
}

fn picture(h: &mut Harness, name: &str) {
    if let Ok(dir) = std::env::var("GS_PICTURES") {
        h.render().unwrap().save(std::path::Path::new(&dir).join(format!("{name}.png"))).unwrap();
    }
}

const BANK: &str = "Date,Details,Amount\n03/04/2026,Coach hire deposit,\"£1,234.50\"\n05/04/2026,Museum tickets,£312.00\n17/04/2026,Packed lunches,£186.40\n02/05/2026,Refund from coach,-£90.00\n";
const MIXED: &str = "Date,Details,Amount\n03/04/2026,Coach hire deposit,\"£1,234.50\"\n04/25/2026,Museum tickets,£312.00\n17/04/2026,Packed lunches,£186.40\n05/31/2026,Refund from coach,-£90.00\n";

#[test]
fn the_bar_says_how_a_bank_file_was_read_and_goes_when_answered() {
    for dark in [false, true] {
        let mut h = open("bank-april.csv", BANK, dark);
        h.get_by_label("Dates read as day, month, year. 03/04/2026 is 3 April. Amounts are in pounds.");
        assert!(h.state().message.is_none(), "nothing in the way");
        assert!(!h.state().session.active().unwrap().is_dirty(), "opening changes nothing");
        assert_eq!((shown(&h, "A2"), shown(&h, "C2"), shown(&h, "C5")), ("03/04/2026".into(), "£1,234.50".into(), "-£90.00".into()));
        picture(&mut h, if dark { "bar-dark" } else { "bar-light" });
        press(&mut h, "Looks right");
        assert!(h.query_by_label_contains("Dates read as").is_none());
    }
}

#[test]
fn use_month_first_changes_the_dates_and_undo_brings_them_back() {
    let mut h = open("a.csv", "When\n03/04/2026\n05/06/2026\n", false);
    press(&mut h, "Use month first");
    assert_eq!((shown(&h, "A2"), shown(&h, "A3")), ("04/03/2026".into(), "06/05/2026".into()));
    assert!(h.query_by_label_contains("Dates read as").is_none(), "answered");
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(shown(&h, "A2"), "03/04/2026");
}

#[test]
fn dates_that_do_not_fit_are_counted_marked_and_shown() {
    for dark in [false, true] {
        let mut h = open("bank-april.csv", MIXED, dark);
        h.get_by_label("2 dates don't fit day, month, year. They are marked in column A and are kept as text.");
        picture(&mut h, if dark { "misfit-dark" } else { "misfit-light" });
        press(&mut h, "Show them");
        let sel = &h.state().session.active().unwrap().selection;
        assert_eq!(sel.ranges.iter().map(gridcraft_engine::core::RangeRef::a1).collect::<Vec<_>>(), ["A3", "A5"]);
        // One typed over is no longer counted.
        h.state_mut().run("cell.set", json!({"cell": "A3", "input": "25/04/2026"})).unwrap();
        h.run_steps(3);
        h.get_by_label("1 date doesn't fit day, month, year. It is marked in cell A5 and is kept as text.");
        press(&mut h, "Leave as text");
        assert!(h.query_by_label_contains("fit day").is_none());
        assert_eq!(shown(&h, "A5"), "05/31/2026");
    }
}

#[test]
fn a_file_without_dates_opens_with_no_bar() {
    let h = open("plain.csv", "Name,Count\nPens,12\n", false);
    assert!(h.query_by_label_contains("Looks right").is_none());
}

#[test]
fn the_region_page_sets_the_app_and_the_workbook() {
    for dark in [false, true] {
        let mut app = uk(dark);
        app.session.new_workbook();
        app.run("cell.set", json!({"cell": "A1", "input": "03/04/2026"})).unwrap();
        app.open_backstage(gridcraft_ui_egui::backstage::Page::Options);
        let mut h = app_harness(app, 4);
        press(&mut h, "Region");
        picture(&mut h, if dark { "region-dark" } else { "region-light" });
        h.state_mut().run("app.region.set", json!({"region": "en-US"})).unwrap();
        h.run_steps(3);
        assert_eq!(shown(&h, "A1"), "4/3/2026");
        picture(&mut h, "region-us");
        h.state_mut().run("workbook.region", json!({"region": "en-GB"})).unwrap();
        assert_eq!(shown(&h, "A1"), "03/04/2026");
        press(&mut h, "Reset this page");
        assert_eq!(h.state().ui.region, None);
        assert!(h.state().session.active().unwrap().wb.own_region.is_none());
        assert!(h.state_mut().run("app.region.set", json!({"region": "fr-FR"})).is_err());
    }
}
