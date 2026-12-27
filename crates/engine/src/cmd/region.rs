//! Dates, money and paper by region (Options › Region): the region a workbook names for itself,
//! kept in the file, and changing the order the dates of a CSV file were read in.
//!
//! The region itself is `gridcraft_core::region`. A workbook without one of its own follows the
//! app's, so the same file shows `03/04/2026` in London and `4/3/2026` in New York, as in Excel.

use std::sync::Arc;

use gridcraft_core::region::{self, DateOrder};
use gridcraft_core::{Region, Value};
use gridcraft_model::{Cell, CsvReading, NumFmt, Workbook};
use gridcraft_xlsx::CsvDates;
use serde_json::{Value as Json, json};

use super::{CommandSpec, Result, Session, bad, cmd, edit, has_doc, stash, str_param};
use crate::EngineError;

/// The key of the workbook's region among the data kept in hidden names ([`stash`]).
const KEY: &str = "region";
/// The largest file whose bytes are kept to read its dates again the other way.
const MAX_KEPT_BYTES: usize = 256 << 20;

/// The CSV file a workbook was opened from, until the bar about it is answered or it is saved.
#[derive(Clone, Debug)]
pub struct CsvOpened {
    pub reading: CsvReading,
    name: String,
    bytes: Arc<Vec<u8>>,
    /// Opened as it was first read, or the way chosen since.
    dates: CsvDates,
    delimiter: u8,
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "workbook.region",
            "Workbook Region",
            [],
            None,
            "{region: \"en-GB\"|\"en-IE\"|\"en-US\"|\"en-AU\"|\"en-NZ\"|\"en-NG\"|null}: how this workbook's dates and money are typed and shown; saved with the file. null follows the app",
            has_doc,
            set_region
        ),
        cmd!(
            "file.csvDates",
            "Read Dates the Other Way",
            [],
            None,
            "{order: \"dayFirst\"|\"monthFirst\"}: reads the dates of the CSV file just opened in this order; cells changed since stay as they are",
            has_csv,
            csv_dates
        ),
    ]
}

fn has_csv(s: &Session) -> std::result::Result<(), String> {
    match s.active() {
        Some(d) if d.csv.is_some() => Ok(()),
        _ => Err("no CSV file with dates was just opened".into()),
    }
}

/// The region a file names for itself, one the app offers.
pub(crate) fn of_file(wb: &Workbook) -> Option<&'static Region> {
    let r = region::find(&stash::get(wb, KEY)?)?;
    region::offered().iter().any(|o| std::ptr::eq(*o, r)).then_some(r)
}

fn set_region(s: &mut Session, p: &Json) -> Result<Json> {
    let wanted = match p.get("region") {
        Some(Json::Null) => None,
        Some(Json::String(tag)) => Some(
            region::find(tag)
                .filter(|r| region::offered().iter().any(|o| std::ptr::eq(*o, *r)))
                .ok_or_else(|| bad("workbook.region", format!("unknown region `{tag}`")))?,
        ),
        _ => return Err(bad("workbook.region", "missing `region`")),
    };
    edit(s, |cx| {
        match wanted {
            Some(r) => stash::set(&mut cx.wb, KEY, r.tag)?,
            None => stash::remove(&mut cx.wb, KEY),
        }
        cx.wb.own_region = wanted;
        // Formulas that read dates and money from text give other answers.
        cx.recalc_all = true;
        Ok(())
    })?;
    Ok(json!({"region": wanted.map(|r| r.tag)}))
}

/// What to keep about a CSV file just read into `wb`.
pub(crate) fn opened(wb: &mut Workbook, name: &str, bytes: Vec<u8>) -> Option<CsvOpened> {
    let reading = wb.csv_reading.take()?;
    // A web page's table comes through the same reader, but its bytes are no CSV.
    let delimiter = match crate::io::FileKind::from_path(name) {
        Some(crate::io::FileKind::Tsv) => b'\t',
        Some(crate::io::FileKind::Csv) => 0,
        _ => return None,
    };
    let dates = CsvDates::Prefer(region::active().date_order);
    (bytes.len() <= MAX_KEPT_BYTES).then(|| CsvOpened { reading, name: name.to_string(), bytes: Arc::new(bytes), dates, delimiter })
}

fn csv_dates(s: &mut Session, p: &Json) -> Result<Json> {
    let order = match str_param(p, "order") {
        Some("dayFirst") => DateOrder::Dmy,
        Some("monthFirst") => DateOrder::Mdy,
        _ => return Err(bad("file.csvDates", "`order` is \"dayFirst\" or \"monthFirst\"")),
    };
    let opened = s.doc()?.csv.clone().ok_or_else(|| bad("file.csvDates", "no CSV file was just opened"))?;
    let read = |dates: CsvDates| {
        let opts = gridcraft_xlsx::CsvOptions { dates, ..crate::io::csv_options(opened.delimiter, false) };
        gridcraft_xlsx::read_csv(&opened.bytes, &opts).map_err(|e| EngineError::Other(format!("We can't read '{}' again: {e}", opened.name)))
    };
    let chosen = CsvDates::Force(order);
    let (was, mut now) = (read(opened.dates)?, read(chosen)?);
    let reading = now.csv_reading.take();
    let changed = edit(s, |cx| {
        let (Some(old), Some(new)) = (was.sheet(0), now.sheet(0)) else { return Ok(0) };
        let mut writes: Vec<(gridcraft_core::CellRef, Value, NumFmt)> = Vec::new();
        {
            let Some(sh) = cx.wb.sheet(0) else { return Ok(0) };
            for (at, cell) in new.cells.iter() {
                let before = old.value(at);
                // Only what the order changes, and only where nobody has typed since.
                if cell.value == before || sh.cell(at).is_none_or(|c| c.formula.is_some() || c.value != before) {
                    continue;
                }
                writes.push((at, cell.value.clone(), now.styles.get(cell.style).num_fmt.clone()));
            }
        }
        let count = writes.len();
        for (at, value, format) in writes {
            let style = cx.wb.sheet(0).map(|sh| sh.style_id(at)).unwrap_or_default();
            // A date that was text gets the date's format; one that has a format keeps it.
            let plain = cx.wb.styles.get(style).num_fmt.as_str() == "General";
            let style = if plain { cx.wb.styles.derive(style, |st| st.num_fmt = format) } else { style };
            if let Some(sh) = cx.wb.sheet_mut(0) {
                sh.cells.set(at, Cell { value, formula: None, style, py: None, rich: None });
            }
            cx.changed.push((0, at));
        }
        Ok(count)
    })?;
    // Answered. The bar stays only to say which dates don't fit the order chosen.
    s.doc_mut()?.csv = reading.filter(|r| r.misfit_count > 0).map(|reading| CsvOpened { reading, dates: chosen, ..opened });
    Ok(json!({"changed": changed}))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// This thread's app region, put back at the end.
    struct Uk;
    impl Uk {
        fn new() -> Self {
            region::set_default_region(region::find("en-GB").unwrap());
            Uk
        }
    }
    impl Drop for Uk {
        fn drop(&mut self) {
            region::set_default_region(region::find("en-US").unwrap());
        }
    }

    fn open(name: &str, text: &[u8]) -> Session {
        let mut s = Session::new();
        s.execute("file.open", json!({"name": name, "base64": crate::io::base64_encode(text)})).unwrap();
        s
    }

    fn shown(s: &Session, a1: &str) -> String {
        let wb = &s.active().unwrap().wb;
        crate::display::cell_text(wb, wb.sheet(0).unwrap(), gridcraft_core::CellRef::parse(a1).unwrap())
    }

    fn number(s: &Session, a1: &str) -> f64 {
        let v = s.active().unwrap().wb.sheet(0).unwrap().value(gridcraft_core::CellRef::parse(a1).unwrap());
        let Value::Number(n) = v else { panic!("{a1} is {v:?}") };
        n
    }

    const BANK: &str = "Date,Description,Sort code,Account,Paid out,Paid in\r\n\
        03/04/2026,Rent,20-10-05,00123456,\"£1,250.00\",\r\n\
        07/04/2026,Client,20-45-67,12345678,,\"£2,300.10\"\r\n\
        28/04/2026,Phone 07700900123,20-10-05,00123456,£19.99,\r\n";

    #[test]
    fn a_uk_bank_file_adds_up_to_the_penny_and_keeps_its_codes() {
        let _uk = Uk::new();
        let mut s = open("bank.csv", BANK.as_bytes());
        assert!(s.ui_requests.is_empty(), "nothing in the way of the workbook: {:?}", s.ui_requests);
        // 3 April 2026.
        assert_eq!(number(&s, "A2"), 46115.0);
        assert_eq!(shown(&s, "A2"), "03/04/2026");
        assert_eq!(shown(&s, "E2"), "£1,250.00");
        assert_eq!((shown(&s, "C2"), shown(&s, "C3")), ("20-10-05".into(), "20-45-67".into()));
        assert_eq!((shown(&s, "D2"), shown(&s, "D3")), ("00123456".into(), "12345678".into()));
        s.execute("cell.set", json!({"cell": "G1", "input": "=SUM(F2:F4)-SUM(E2:E4)"})).unwrap();
        assert!((number(&s, "G1") - 1030.11).abs() < 1e-9);
        let csv = s.active().unwrap().csv.as_ref().unwrap();
        assert_eq!(csv.reading.order, DateOrder::Dmy);
        assert_eq!(csv.reading.example, Some(("03/04/2026".into(), 46115.0)));
        assert_eq!(csv.reading.currency.as_deref(), Some("£"));
        assert_eq!(csv.reading.misfit_count, 0);
    }

    #[test]
    fn month_first_reads_the_file_again_and_leaves_what_was_typed() {
        let _uk = Uk::new();
        let mut s = open("a.csv", b"When,What\n03/04/2026,a\n05/06/2026,b\n25/12/2026,c\n");
        s.execute("cell.set", json!({"cell": "A3", "input": "kept"})).unwrap();
        s.execute("file.csvDates", json!({"order": "monthFirst"})).unwrap();
        assert_eq!(number(&s, "A2"), 46085.0, "4 March 2026");
        assert_eq!(shown(&s, "A2"), "04/03/2026");
        assert_eq!(shown(&s, "A3"), "kept");
        assert_eq!(shown(&s, "A4"), "25/12/2026");
        let csv = s.active().unwrap().csv.clone().unwrap();
        assert_eq!((csv.reading.order, csv.reading.misfit_count), (DateOrder::Mdy, 1));
        assert_eq!(csv.reading.misfits, vec![gridcraft_core::CellRef::parse("A4").unwrap()]);
        // And back, as one step each.
        s.execute("file.csvDates", json!({"order": "dayFirst"})).unwrap();
        assert_eq!((number(&s, "A2"), number(&s, "A4")), (46115.0, 46381.0));
        assert!(s.active().unwrap().csv.is_none(), "answered");
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(number(&s, "A2"), 46085.0);
    }

    #[test]
    fn dates_that_do_not_fit_stay_text_and_are_listed() {
        let _uk = Uk::new();
        let s = open("a.csv", b"When\n03/04/2026\n12/31/2026\n31/12/2026\n");
        assert_eq!(number(&s, "A4"), 46387.0);
        assert_eq!(shown(&s, "A3"), "12/31/2026");
        let r = &s.active().unwrap().csv.as_ref().unwrap().reading;
        assert_eq!((r.misfit_count, r.misfits.len()), (1, 1));
        // Every date an American one: the file says so itself.
        let s = open("b.csv", b"When\n03/04/2026\n12/31/2026\n");
        assert_eq!(number(&s, "A2"), 46085.0);
        assert_eq!(s.active().unwrap().csv.as_ref().unwrap().reading.order, DateOrder::Mdy);
    }

    #[test]
    fn a_windows_file_keeps_its_pound_signs() {
        let _uk = Uk::new();
        let s = open("w.csv", b"When,Paid\n03/04/2026,\xA31.50\n");
        assert_eq!((number(&s, "B2"), shown(&s, "B2")), (1.5, "£1.50".into()));
    }

    #[test]
    fn typed_dates_money_and_paper_follow_the_region() {
        let _uk = Uk::new();
        let mut s = Session::new();
        s.new_workbook();
        for (cell, input) in [("A1", "03/04/2026"), ("A2", "£1,234.50"), ("A3", "07700 900123"), ("A4", "=DATEVALUE(\"03/04/2026\")")] {
            s.execute("cell.set", json!({"cell": cell, "input": input})).unwrap();
        }
        assert_eq!((number(&s, "A1"), shown(&s, "A1")), (46115.0, "03/04/2026".into()));
        assert_eq!((number(&s, "A2"), shown(&s, "A2")), (1234.5, "£1,234.50".into()));
        assert_eq!(shown(&s, "A3"), "07700 900123");
        assert_eq!(number(&s, "A4"), 46115.0);
        let wb = s.active().unwrap().wb.clone();
        assert_eq!(wb.sheet(0).unwrap().print.paper, "A4");
        assert_eq!(crate::display::edit_text(&wb, wb.sheet(0).unwrap(), gridcraft_core::CellRef::parse("A1").unwrap()), "03/04/2026");
        s.execute("home.accounting", json!({"range": "A2"})).unwrap();
        assert!(shown(&s, "A2").contains('£'), "{}", shown(&s, "A2"));
    }

    #[test]
    fn a_workbooks_own_region_travels_with_the_file() {
        let _uk = Uk::new();
        let mut s = Session::new();
        s.new_workbook();
        s.execute("cell.set", json!({"cell": "A1", "input": "03/04/2026"})).unwrap();
        s.execute("workbook.region", json!({"region": "en-US"})).unwrap();
        assert_eq!(shown(&s, "A1"), "4/3/2026");
        s.execute("cell.set", json!({"cell": "A2", "input": "03/04/2026"})).unwrap();
        assert_eq!(number(&s, "A2"), 46085.0);
        let bytes = crate::io::save_bytes(&s.active().unwrap().wb, "x.xlsx").unwrap();
        let (wb, _) = crate::io::open_bytes("x.xlsx", &bytes).unwrap();
        assert_eq!(wb.region().tag, "en-US");
        s.execute("workbook.region", json!({"region": null})).unwrap();
        assert_eq!(shown(&s, "A2"), "04/03/2026");
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(s.active().unwrap().wb.region().tag, "en-US");
        assert!(s.execute("workbook.region", json!({"region": "fr-FR"})).is_err());
    }
}
