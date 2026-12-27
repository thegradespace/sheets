//! Formatting inside a cell's text and inside notes is read, saved, and dropped only when the
//! words it belongs to change.

use std::sync::Arc;

use gridcraft_core::{CellRef, Value};
use gridcraft_model::{Cell, Color, Workbook};

use super::minimal;
use crate::{read_xlsx, write_xlsx};

fn at(a: &str) -> CellRef {
    CellRef::parse(a).unwrap()
}

const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

fn part(bytes: &[u8], name: &str) -> String {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    std::io::read_to_string(z.by_name(name).unwrap_or_else(|_| panic!("{name}"))).unwrap()
}

/// A1 and A2 show the same words, formatted in A1 only; A3 is an inline string.
fn book() -> Workbook {
    let body = r#"<sheetData><row r="1"><c r="A1" t="s"><v>0</v></c></row><row r="2"><c r="A2" t="s"><v>1</v></c></row><row r="3"><c r="A3" t="inlineStr"><is><r><t xml:space="preserve">in </t></r><r><rPr><i/><sz val="9"/><rFont val="Arial"/></rPr><t>line</t></r></is></c></row></sheetData><pageMargins left="0.7" right="0.7" top="0.75" bottom="0.75" header="0.3" footer="0.3"/><pageSetup blackAndWhite="1" draft="1" cellComments="atEnd" errors="dash"/>"#;
    let sst = r#"<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="2" uniqueCount="2"><si><r><t xml:space="preserve">Our </t></r><r><rPr><b/><vertAlign val="superscript"/><sz val="14"/><color rgb="FF00B050"/><rFont val="Arial"/><family val="2"/></rPr><t>Capabilities</t></r></si><si><t>Our Capabilities</t></si></sst>"#;
    let notes = r#"<comments xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><authors><author>Ann</author></authors><commentList><comment ref="B2" authorId="0"><text><r><rPr><b/><sz val="9"/><color indexed="81"/><rFont val="Tahoma"/><family val="2"/></rPr><t>Ann:</t></r><r><rPr><sz val="9"/><rFont val="Tahoma"/></rPr><t xml:space="preserve">
Check this</t></r></text></comment></commentList></comments>"#;
    let sheet_rels = format!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{REL}/comments" Target="../comments1.xml"/></Relationships>"#
    );
    let wb_rel = format!(r#"<Relationship Id="rId2" Type="{REL}/sharedStrings" Target="sharedStrings.xml"/>"#);
    let parts = [("xl/sharedStrings.xml", sst), ("xl/comments1.xml", notes), ("xl/worksheets/_rels/sheet1.xml.rels", sheet_rels.as_str())];
    read_xlsx(&minimal(body, &parts, &wb_rel, "")).unwrap().0
}

fn strings(wb: &Workbook) -> String {
    part(&write_xlsx(wb).unwrap(), "xl/sharedStrings.xml")
}

const GREEN: &str = r#"<r><rPr><b/><vertAlign val="superscript"/><sz val="14"/><color rgb="FF00B050"/><rFont val="Arial"/><family val="2"/></rPr><t>Capabilities</t></r>"#;

#[test]
fn formatting_inside_a_cell_is_saved_and_stays_on_its_cell() {
    let wb = book();
    let sheet = wb.sheet(0).unwrap();
    assert_eq!(sheet.value(at("A1")), Value::text("Our Capabilities"));
    assert_eq!(sheet.value(at("A3")), Value::text("in line"));
    assert!(sheet.cell(at("A1")).unwrap().rich.is_some() && sheet.cell(at("A2")).unwrap().rich.is_none());
    let sst = strings(&wb);
    assert!(sst.contains(GREEN), "{sst}");
    assert!(sst.contains("<si><t>Our Capabilities</t></si>"), "the plain cell stays plain: {sst}");
    assert!(sst.contains("<i/><sz val=\"9\"/>") && sst.contains("<t>line</t>"), "{sst}");
    // Saving what was saved changes nothing.
    let again = read_xlsx(&write_xlsx(&wb).unwrap()).unwrap().0;
    assert_eq!(strings(&again), sst);
}

#[test]
fn new_words_drop_the_formatting_and_a_new_font_reaches_all_of_it() {
    let mut wb = book();
    let id = wb.sheet(0).unwrap().style_id(at("A1"));
    let red = wb.styles.derive(id, |s| s.font.color = Color::rgb(255, 0, 0));
    wb.sheet_mut(0).unwrap().set_style(at("A1"), red);
    let sst = strings(&wb);
    assert!(sst.contains("<b/>") && sst.contains("FFFF0000") && !sst.contains("00B050"), "{sst}");

    let mut wb = book();
    let sheet = wb.sheet_mut(0).unwrap();
    let old = sheet.cell(at("A1")).unwrap().clone();
    sheet.set_cell(at("A1"), Cell { value: Value::text("Our Skills"), ..old });
    let sst = strings(&wb);
    assert!(sst.contains("<si><t>Our Skills</t></si>") && !sst.contains("00B050"), "{sst}");
}

#[test]
fn a_note_keeps_its_bold_name_until_it_is_rewritten() {
    let mut wb = book();
    assert_eq!(wb.sheet(0).unwrap().comments[&at("B2")].text, "Check this");
    let notes = |wb: &Workbook| part(&write_xlsx(wb).unwrap(), "xl/comments1.xml");
    let xml = notes(&wb);
    assert!(xml.contains("<rPr><b/><sz val=\"9\"/>") && xml.contains("<t>Ann:</t>") && xml.contains("Check this</t>"), "{xml}");
    wb.sheet_mut(0).unwrap().comments.get_mut(&at("B2")).unwrap().text = "Done".into();
    let xml = notes(&wb);
    assert!(xml.contains("<text><r><t>Done</t></r></text>") && !xml.contains("Check this"), "{xml}");
}

#[test]
fn page_setup_keeps_how_notes_and_errors_print() {
    let xml = part(&write_xlsx(&book()).unwrap(), "xl/worksheets/sheet1.xml");
    for kept in ["cellComments=\"atEnd\"", "errors=\"dash\"", "blackAndWhite=\"1\"", "draft=\"1\""] {
        assert!(xml.contains(kept), "{kept}: {xml}");
    }
}

#[test]
fn cells_of_one_string_share_its_formatting() {
    let mut wb = book();
    let sheet = wb.sheet_mut(0).unwrap();
    let cell = sheet.cell(at("A1")).unwrap().clone();
    sheet.set_cell(at("C9"), cell);
    let sst = strings(&wb);
    assert_eq!(sst.matches("Capabilities</t></r>").count(), 1, "{sst}");
    assert!(Arc::ptr_eq(
        wb.sheet(0).unwrap().cell(at("A1")).unwrap().rich.as_ref().unwrap(),
        wb.sheet(0).unwrap().cell(at("C9")).unwrap().rich.as_ref().unwrap()
    ));
}
