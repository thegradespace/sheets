use std::path::{Path, PathBuf};

use gridcraft_core::{CellRef, Value};
use serde_json::{Value as Json, json};

use crate::Session;

/// A folder of its own for one test.
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sheets-links-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::canonicalize(dir).unwrap()
}

fn run(s: &mut Session, id: &str, p: Json) -> Json {
    s.execute(id, p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn set(s: &mut Session, cell: &str, input: &str) {
    run(s, "cell.set", json!({"cell": cell, "input": input}));
}

fn value(s: &Session, cell: &str) -> Value {
    s.doc().unwrap().wb.active().unwrap().value(CellRef::parse(cell).unwrap())
}

fn shown(s: &mut Session, cell: &str) -> String {
    run(s, "cell.get", json!({"cell": cell}))["formula"].as_str().unwrap().to_string()
}

/// A saved workbook with prices in A1:B3 and a name for one of them.
fn prices(dir: &Path, name: &str) -> PathBuf {
    let mut s = Session::new();
    s.new_workbook();
    for (c, v) in [("A1", "Tea"), ("B1", "2.5"), ("A2", "Milk"), ("B2", "=B1*2"), ("A3", "Jam"), ("C9", "private")] {
        set(&mut s, c, v);
    }
    run(&mut s, "formulas.defineName", json!({"name": "Rate", "refersTo": "=Sheet1!$B$2"}));
    let path = dir.join(name);
    run(&mut s, "file.saveAs", json!({"path": path}));
    path
}

/// A saved workbook in `dir` whose A1 reads B1 of `Prices.xlsx` beside it.
fn linked(dir: &Path) -> (Session, PathBuf) {
    let mut s = Session::new();
    s.new_workbook();
    let path = dir.join("Order.xlsx");
    run(&mut s, "file.saveAs", json!({"path": path}));
    set(&mut s, "A1", "=[Prices.xlsx]Sheet1!B1*10");
    set(&mut s, "A2", "=SUM([Prices.xlsx]Sheet1!B:B)");
    set(&mut s, "A3", "=VLOOKUP(\"Milk\",[Prices.xlsx]Sheet1!A1:B3,2,FALSE)");
    run(&mut s, "file.save", json!({}));
    (s, path)
}

fn part(path: &Path, name: &str) -> String {
    use std::io::Read;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(std::fs::read(path).unwrap())).unwrap();
    let mut text = String::new();
    zip.by_name(name).unwrap().read_to_string(&mut text).unwrap();
    text
}

#[test]
fn a_formula_reads_a_closed_workbook_and_keeps_the_values_in_the_file() {
    let dir = folder("closed");
    prices(&dir, "Prices.xlsx");
    let (mut s, path) = linked(&dir);
    assert_eq!((value(&s, "A1"), value(&s, "A2"), value(&s, "A3")), (Value::Number(25.0), Value::Number(7.5), Value::Number(5.0)));
    assert_eq!(shown(&mut s, "A1"), "=[Prices.xlsx]Sheet1!B1*10");
    // The link is written as Excel writes it, beside the file, with only the cells read.
    assert!(part(&path, "xl/worksheets/sheet1.xml").contains("[1]Sheet1!B1*10"));
    assert!(part(&path, "xl/externalLinks/_rels/externalLink1.xml.rels").contains("Target=\"Prices.xlsx\""));
    let cached = part(&path, "xl/externalLinks/externalLink1.xml");
    assert!(cached.contains("Milk") && !cached.contains("private"), "{cached}");

    // Opened again without the other workbook, everything still calculates, and nothing is read.
    std::fs::remove_file(dir.join("Prices.xlsx")).unwrap();
    let mut s = Session::new();
    let opened = run(&mut s, "file.open", json!({"path": path}));
    assert_eq!(opened["warnings"], json!([]));
    assert!(s.active().unwrap().links_waiting && !s.doc().unwrap().is_dirty());
    set(&mut s, "B1", "=A1+[Prices.xlsx]Sheet1!B1");
    assert_eq!((value(&s, "A3"), value(&s, "B1")), (Value::Number(5.0), Value::Number(27.5)));
    // A cell that was never read can't be made up.
    let e = s.execute("cell.set", json!({"cell": "B2", "input": "=[Prices.xlsx]Sheet1!Z9"})).unwrap_err().to_string();
    assert!(e.contains("Prices.xlsx"), "{e}");
    // Saved twice more, the link is still there.
    run(&mut s, "file.save", json!({}));
    let again = dir.join("Again.xlsx");
    run(&mut s, "file.saveAs", json!({"path": again}));
    assert!(part(&again, "xl/externalLinks/externalLink1.xml").contains("Milk"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_update_reads_the_file_again_only_when_asked() {
    let dir = folder("update");
    let source = prices(&dir, "Prices.xlsx");
    let (_, path) = linked(&dir);
    let mut other = Session::new();
    run(&mut other, "file.open", json!({"path": source}));
    set(&mut other, "B1", "4");
    run(&mut other, "file.save", json!({}));

    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    assert_eq!(value(&s, "A1"), Value::Number(25.0));
    let done = run(&mut s, "data.updateLinks", json!({}));
    assert_eq!(done, json!({"updated": ["Prices.xlsx"], "failed": []}));
    assert_eq!((value(&s, "A1"), value(&s, "A2"), value(&s, "A3")), (Value::Number(40.0), Value::Number(12.0), Value::Number(8.0)));
    assert!(!s.active().unwrap().links_waiting);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(value(&s, "A1"), Value::Number(25.0));

    // Without the file the old values stay, and the reason is given.
    std::fs::remove_file(&source).unwrap();
    let done = run(&mut s, "data.updateLinks", json!({}));
    assert_eq!(done["failed"][0][0], "Prices.xlsx");
    assert_eq!(value(&s, "A1"), Value::Number(25.0));
    // Pointed at another file, it reads that one.
    let moved = prices(&dir, "New prices.xlsx");
    run(&mut s, "data.changeLink", json!({"index": 1, "path": moved}));
    assert_eq!(shown(&mut s, "A1"), "='[New prices.xlsx]Sheet1'!B1*10");
    run(&mut s, "file.save", json!({}));
    assert!(part(&path, "xl/externalLinks/_rels/externalLink1.xml.rels").contains("Target=\"New%20prices.xlsx\""));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_link_follows_a_workbook_that_is_open() {
    let mut s = Session::new();
    s.new_workbook();
    set(&mut s, "A1", "3");
    let title = s.doc().unwrap().title.clone();
    let second = s.new_workbook();
    set(&mut s, "A1", &format!("=[{title}]Sheet1!A1+1"));
    assert_eq!(value(&s, "A1"), Value::Number(4.0));
    s.set_active(0);
    set(&mut s, "A1", "10");
    s.set_active(second);
    assert_eq!(value(&s, "A1"), Value::Number(11.0));
    let revision = s.doc().unwrap().revision;
    s.set_active(0);
    s.set_active(second);
    assert_eq!(s.doc().unwrap().revision, revision, "nothing changed");
}

#[test]
fn paste_link_and_a_pasted_formula_name_the_right_workbook() {
    let dir = folder("paste");
    prices(&dir, "Prices.xlsx");
    let (mut s, _) = linked(&dir);
    run(&mut s, "edit.copy", json!({"range": "A1"}));
    s.new_workbook();
    run(&mut s, "edit.paste", json!({"at": "B1"}));
    assert_eq!(shown(&mut s, "B1"), "=[Prices.xlsx]Sheet1!C1*10");
    run(&mut s, "edit.pasteSpecial", json!({"at": "D1", "link": true}));
    assert_eq!((shown(&mut s, "D1").as_str(), value(&s, "D1")), ("=[Order.xlsx]Sheet1!A1", Value::Number(25.0)));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn breaking_a_link_keeps_the_values_and_the_other_links() {
    let dir = folder("break");
    prices(&dir, "Prices.xlsx");
    prices(&dir, "Rates.xlsx");
    let (mut s, _) = linked(&dir);
    set(&mut s, "B1", "=[Rates.xlsx]Sheet1!B2");
    set(&mut s, "B2", "=[Rates.xlsx]!Rate+1");
    assert_eq!(value(&s, "B2"), Value::Number(6.0));
    run(&mut s, "data.breakLink", json!({"index": 1}));
    assert_eq!(value(&s, "A1"), Value::Number(25.0));
    assert_eq!(run(&mut s, "cell.get", json!({"cell": "A1"}))["formula"], Json::Null);
    assert_eq!((shown(&mut s, "B1").as_str(), value(&s, "B1")), ("=[Rates.xlsx]Sheet1!B2", Value::Number(5.0)));
    let links = run(&mut s, "data.links", json!({}));
    assert_eq!((links[0]["name"].as_str(), links.as_array().unwrap().len()), (Some("Rates.xlsx"), 1));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_workbook_that_cant_be_found_or_read_is_refused_with_the_reason() {
    let dir = folder("refused");
    prices(&dir, "Prices.xlsx");
    let (mut s, _) = linked(&dir);
    for (formula, says) in [
        ("=[Nowhere.xlsx]Sheet1!A1", "can't find “Nowhere.xlsx”"),
        ("=[Prices.xlsx]Sheet9!A1", "no sheet or name called “Sheet9”"),
        ("='https://example.com/[Prices.xlsx]Sheet1'!A1", "from the web"),
        ("='//server/share/[Prices.xlsx]Sheet1'!A1", "can't find"),
        ("=SUM('[Prices.xlsx]Sheet1:Sheet3'!A1)", "several sheets of another workbook"),
    ] {
        let e = s.execute("cell.set", json!({"cell": "C1", "input": formula})).expect_err(formula).to_string();
        assert!(e.contains(says), "{formula}: {e}");
    }
    assert_eq!(value(&s, "C1"), Value::Empty);
    assert_eq!(s.doc().unwrap().wb.links.len(), 1, "a refused formula leaves no link behind");
    // A full path, and this workbook's own name.
    set(&mut s, "C1", &format!("='{}/[Prices.xlsx]Sheet1'!B2", dir.display()));
    set(&mut s, "C2", "=[Order.xlsx]Sheet1!A1");
    assert_eq!((value(&s, "C1"), shown(&mut s, "C2").as_str()), (Value::Number(5.0), "=Sheet1!A1"));
    assert_eq!(s.doc().unwrap().wb.links.len(), 1);
    std::fs::remove_dir_all(dir).unwrap();
}

/// Values a file holds for formulas on a book it kept nothing from stay as they are.
#[test]
fn a_formula_on_a_book_nothing_was_read_from_keeps_its_value() {
    let mut s = Session::new();
    let bytes = crate::tests::linked_workbook("Source.xlsx");
    run(&mut s, "file.open", json!({"name": "Dest.xlsx", "base64": crate::io::base64_encode(&bytes)}));
    assert_eq!(value(&s, "B1"), Value::Number(10.0));
    set(&mut s, "C1", "=B1*2");
    assert_eq!(value(&s, "C1"), Value::Number(20.0));
    let links = std::sync::Arc::make_mut(&mut std::sync::Arc::make_mut(&mut s.doc_mut().unwrap().wb).links);
    links[0].sheets[0].cells = None;
    run(&mut s, "formulas.calculateNow", json!({}));
    assert_eq!((value(&s, "B1"), value(&s, "C1")), (Value::Number(10.0), Value::Number(20.0)));
}

#[test]
fn a_script_reads_no_file_only_workbooks_already_open() {
    let dir = folder("script");
    let prices = prices(&dir, "Prices.xlsx");
    let (mut s, _) = linked(&dir);
    let formula = format!("='{}/[Prices.xlsx]Sheet1'!C9", dir.display());
    let step = json!({"command": "cell.set", "params": {"cell": "D1", "input": formula}});
    run(&mut s, "automate.newScript", json!({"name": "Read", "commands": [step]}));
    let e = s.execute("automate.runScript", json!({"name": "Read", "trusted": true})).unwrap_err().to_string();
    assert!(e.contains("only while it is open"), "{e}");
    for step in [json!({"command": "data.updateLinks", "params": {}}), json!({"command": "data.changeLink", "params": {"index": 1, "path": prices}})]
    {
        run(&mut s, "automate.newScript", json!({"name": "Update", "commands": [step]}));
        assert!(s.execute("automate.runScript", json!({"name": "Update", "trusted": true})).is_err());
    }
    std::fs::remove_dir_all(dir).unwrap();
}
