//! The bar after opening a CSV file: how its dates and money were read, with an example from the
//! file, and one press to read the dates the other way. It stays until it is answered or the
//! workbook is saved (`gridcraft_engine::cmd::region`). Dates that don't fit are marked in the grid.

use egui::Ui;
use gridcraft_engine::core::region::DateOrder;
use gridcraft_engine::core::{CellRef, RangeRef, Region, Value, col_to_letters, date};
use gridcraft_engine::model::{CsvReading, Workbook};
use serde_json::json;

use crate::SheetApp;
use crate::i18n::Language;
use crate::icons::Icon;

/// Past this many cells the ones since corrected are not looked for each frame.
const COUNTED: usize = 1_000;
/// Areas selected by Show them: enough to see, few enough to select.
const SHOWN: usize = 200;

impl SheetApp {
    /// Puts the region chosen in Options (else the computer's own) into use.
    pub fn apply_region(&mut self) {
        use gridcraft_engine::core::region;
        let chosen = self.ui.region.as_deref().and_then(region::find).filter(|r| region::offered().contains(r));
        if let Some(r) = chosen.or(self.system_region).or(region::find("en-US")) {
            region::set_default_region(r);
        }
    }
}

/// The dates of sheet `si` that don't fit and are still text, for the grid to mark.
pub(crate) fn marked(app: &SheetApp, si: usize) -> &[CellRef] {
    match app.session.active().and_then(|d| d.csv.as_ref()) {
        Some(csv) if si == 0 => &csv.reading.misfits,
        _ => &[],
    }
}

/// The misfits still there: those not typed over since.
fn left(reading: &CsvReading, wb: &Workbook) -> usize {
    if reading.misfit_count > COUNTED {
        return reading.misfit_count;
    }
    let Some(sh) = wb.sheet(0) else { return 0 };
    reading.misfits.iter().filter(|c| matches!(sh.value(**c), Value::Text(_))).count()
}

fn order_words(lang: Language, order: DateOrder) -> String {
    lang.tr(if order == DateOrder::Mdy { "month, day, year" } else { "day, month, year" }).to_string()
}

/// The money the file's amounts are in, for the signs the regions offered use.
fn money(sign: &str) -> Option<&'static str> {
    match sign {
        "£" => Some("Amounts are in pounds."),
        "€" => Some("Amounts are in euros."),
        "$" => Some("Amounts are in dollars."),
        "₦" => Some("Amounts are in naira."),
        _ => None,
    }
}

/// The columns the misfits are in: `column A`, `columns A and C`, or no letters for more.
fn columns(lang: Language, cells: &[CellRef]) -> String {
    let mut cols: Vec<u32> = cells.iter().map(|c| c.col).collect();
    cols.sort_unstable();
    cols.dedup();
    let letters: Vec<String> = cols.iter().take(3).map(|c| col_to_letters(*c)).collect();
    match letters.as_slice() {
        [a] => lang.tr("They are marked in column {column} and are kept as text.").replace("{column}", a),
        [a, b] => lang.tr("They are marked in columns {first} and {second} and are kept as text.").replace("{first}", a).replace("{second}", b),
        _ => lang.tr("They are marked in the sheet and are kept as text.").to_string(),
    }
}

/// The bar's title and text, and whether some dates don't fit.
fn words(lang: Language, reading: &CsvReading, wb: &Workbook, region: &Region) -> (String, String, bool) {
    let order = order_words(lang, reading.order);
    let misfits = left(reading, wb);
    if misfits > 0 {
        let title = if misfits == 1 { lang.tr("1 date doesn't fit {order}.") } else { lang.tr("{count} dates don't fit {order}.") };
        let text = if misfits == 1
            && let Some(c) = reading.misfits.iter().find(|c| wb.sheet(0).is_some_and(|sh| matches!(sh.value(**c), Value::Text(_))))
        {
            lang.tr("It is marked in cell {cell} and is kept as text.").replace("{cell}", &c.a1())
        } else {
            columns(lang, &reading.misfits)
        };
        return (title.replace("{count}", &misfits.to_string()).replace("{order}", &order), text, true);
    }
    let mut text = String::new();
    if let Some((shown, serial)) = &reading.example
        && let Some(d) = date::datetime_from_serial(wb.date_system, *serial)
    {
        let day = format!("{} {}", d.day, region.month_name(d.month, true));
        text = lang.tr("{date} is {day}.").replace("{date}", shown).replace("{day}", &day);
    }
    if let Some(m) = reading.currency.as_deref().and_then(money) {
        text = format!("{text} {}", lang.tr(m)).trim_start().to_string();
    }
    (lang.tr("Dates read as {order}.").replace("{order}", &order), text, false)
}

/// Draws the bar for the shown workbook, and does what its buttons ask.
pub(crate) fn bar(app: &mut SheetApp, ui: &mut Ui) {
    let lang = app.ui.language;
    let Some(d) = app.session.active() else { return };
    let Some(csv) = &d.csv else { return };
    let (title, text, misfit) = words(lang, &csv.reading, &d.wb, d.wb.region());
    let (swap, order) = if csv.reading.order == DateOrder::Mdy { ("Use day first", "dayFirst") } else { ("Use month first", "monthFirst") };
    let actions: &[&str] = if misfit { &[swap, "Leave as text", "Show them"] } else { &[swap, "Looks right"] };
    let labels: Vec<String> = actions.iter().map(|a| lang.tr(a).to_string()).collect();
    let icon = if misfit { Icon::Warning } else { Icon::Info };
    let Some(pressed) = crate::file_watch::strip(ui, "csv_dates", !misfit, icon, &title, &text, &labels) else { return };
    match actions.get(pressed).copied() {
        Some("Show them") => show_them(app),
        Some("Looks right" | "Leave as text") => {
            if let Ok(d) = app.session.doc_mut() {
                d.csv = None;
            }
        }
        // The cell being edited is part of the workbook, as for Save.
        Some(_) if app.commit_edit(0, 0, false, false) => app.run_or_alert("file.csvDates", json!({"order": order})),
        _ => {}
    }
}

/// Selects the marked cells, runs down a column as one area, and brings the first into view.
fn show_them(app: &mut SheetApp) {
    let Some(d) = app.session.active() else { return };
    let (Some(csv), Some(sh)) = (&d.csv, d.wb.sheet(0)) else { return };
    let mut cells: Vec<CellRef> = csv.reading.misfits.iter().copied().filter(|c| matches!(sh.value(*c), Value::Text(_))).collect();
    cells.sort_unstable_by_key(|c| (c.col, c.row));
    let mut areas: Vec<RangeRef> = Vec::new();
    for c in cells {
        match areas.last_mut() {
            Some(a) if a.end.col == c.col && a.end.row + 1 == c.row => a.end.row = c.row,
            _ => areas.push(RangeRef::cell(c)),
        }
    }
    let Some(first) = areas.first().map(|a| a.start.a1()) else { return };
    let range = areas.iter().take(SHOWN).map(RangeRef::a1).collect::<Vec<_>>().join(",");
    let sheet = sh.name.clone();
    if d.wb.active_sheet() != 0 {
        app.run_or_alert("sheet.activate", json!({"sheet": sheet}));
    }
    app.run_or_alert("selection.set", json!({"range": range, "active": first}));
    app.grid.ensure_visible = true;
}
