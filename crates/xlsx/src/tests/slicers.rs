//! Table slicers saved and opened again, in the parts Excel uses.

use gridcraft_core::{CellRef, RangeRef, Value};
use gridcraft_model::*;

use crate::{read_xlsx, write_xlsx};

pub(super) fn part_text(bytes: &[u8], name: &str) -> String {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut s = String::new();
    std::io::Read::read_to_string(&mut z.by_name(name).unwrap(), &mut s).unwrap();
    s
}

fn at(a: &str) -> CellRef {
    CellRef::parse(a).unwrap()
}

fn slicer(id: u32, column: &str, cell: &str, selected: Option<&[&str]>) -> Slicer {
    Slicer {
        id,
        table: "Sales".into(),
        column: column.into(),
        caption: format!("Pick {column}"),
        anchor: Anchor { cell: at(cell), dx: 4.0, dy: 4.0, width: 168.0, height: 200.0, mode: AnchorMode::MoveOnly },
        selected: selected.map(|s| s.iter().map(|v| v.to_string()).collect()),
        columns: 2,
    }
}

/// Table A1:B5 (Region & "area", Units) on the first sheet, filtered to East by a slicer.
fn book() -> Workbook {
    let mut wb = Workbook::new();
    let sh = wb.sheet_mut(0).unwrap();
    let region = "Region & \"area\"";
    for (r, (a, b)) in [(region, "Units"), ("East", "1"), ("West", "2"), ("East", "3"), ("North", "4")].iter().enumerate() {
        sh.set_value(CellRef::new(r as u32, 0), Value::text(*a));
        sh.set_value(CellRef::new(r as u32, 1), Value::text(*b));
    }
    let col = |n: &str| TableColumn { name: n.into(), totals: TotalsFn::None, totals_label: None, formula: None, unique_name: None, xml: None };
    sh.tables.push(Table {
        id: 1,
        name: "Sales".into(),
        range: RangeRef::parse("A1:B5").unwrap(),
        header_row: true,
        totals_row: false,
        columns: vec![col(region), col("Units")],
        style: String::new(),
        banded_rows: true,
        banded_cols: false,
        first_col: false,
        last_col: false,
        filter_button: true,
        filter: vec![],
        table_type: None,
        connection_id: None,
    });
    sh.autofilter = Some(AutoFilter {
        range: RangeRef::parse("A1:B5").unwrap(),
        criteria: vec![(0, FilterCriterion::Values { values: vec!["East".into()], blanks: false, identities: vec![] })],
    });
    for r in [2, 4] {
        sh.rows.entry(r).or_default().hidden = true;
    }
    sh.slicers = vec![slicer(11, region, "D2", Some(&["East"])), slicer(12, "Units", "G2", None), slicer(13, region, "J2", Some(&["East"]))];
    wb
}

#[test]
fn slicers_come_back() {
    let wb = book();
    let bytes = write_xlsx(&wb).unwrap();
    let (back, report) = read_xlsx(&bytes).unwrap();
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    let (was, is) = (&wb.sheet(0).unwrap().slicers, &back.sheet(0).unwrap().slicers);
    assert_eq!(is.len(), 3);
    for (a, b) in was.iter().zip(is) {
        assert_eq!((&a.table, &a.column, &a.caption, &a.selected, a.columns), (&b.table, &b.column, &b.caption, &b.selected, b.columns));
        assert_eq!(a.anchor.cell, b.anchor.cell);
        assert!((a.anchor.width - b.anchor.width).abs() < 1.0 && (a.anchor.height - b.anchor.height).abs() < 1.0);
    }
    assert!(back.names.is_empty(), "the caches' names are not the person's: {:?}", back.names);
    // And once more, so nothing is doubled.
    let again = write_xlsx(&back).unwrap();
    let (third, _) = read_xlsx(&again).unwrap();
    assert_eq!(third.sheet(0).unwrap().slicers.len(), 3);
}

#[test]
fn slicers_are_in_excels_parts() {
    let bytes = write_xlsx(&book()).unwrap();
    let part = |n: &str| part_text(&bytes, n);
    let slicers = part("xl/slicers/slicer1.xml");
    assert!(slicers.contains(r#"<slicer name="Region &amp; &quot;area&quot;" cache="Slicer_Region____area_" caption="Pick Region &amp; &quot;area&quot;" columnCount="2" rowHeight="241300"/>"#), "{slicers}");
    // The second slicer of a column has a name of its own and shares the cache.
    assert!(slicers.contains(r#"name="Region &amp; &quot;area&quot; 1" cache="Slicer_Region____area_""#), "{slicers}");
    assert!(part("xl/slicerCaches/slicerCache1.xml").contains(r#"<x15:tableSlicerCache tableId="1" column="1"/>"#));
    assert!(part("xl/slicerCaches/slicerCache2.xml").contains(r#"<x15:tableSlicerCache tableId="1" column="2"/>"#));
    let wb = part("xl/workbook.xml");
    assert!(wb.contains(r##"<definedName name="Slicer_Units">#N/A</definedName>"##), "{wb}");
    assert!(wb.contains("{46BE6895-7355-4a93-B00E-2C351335B9C9}"), "{wb}");
    assert!(part("xl/worksheets/sheet1.xml").contains("{3A4CF648-6AED-40f4-86FF-DC5316D8AED3}"));
    let types = part("[Content_Types].xml");
    assert!(types.contains("application/vnd.ms-excel.slicer+xml") && types.contains("application/vnd.ms-excel.slicerCache+xml"));
}

/// A slicer whose table or column is gone isn't written, and neither is an empty part for it.
#[test]
fn a_slicer_without_its_column_is_left_out() {
    let mut wb = book();
    let sh = wb.sheet_mut(0).unwrap();
    sh.slicers = vec![slicer(11, "Gone", "D2", None)];
    let bytes = write_xlsx(&wb).unwrap();
    let (back, report) = read_xlsx(&bytes).unwrap();
    assert!(back.sheet(0).unwrap().slicers.is_empty() && report.warnings.is_empty());
    assert!(!part_text(&bytes, "[Content_Types].xml").contains("slicer"));
}
