//! CSV import and export (RFC 4180 with the usual real-world leniency). Decoding, delimiter
//! sniffing, the record parser and field quoting are `craft-csv`'s; this module turns records into
//! typed cells (with each column's date order) and writes a sheet.

use std::sync::Arc;

use gridcraft_core::date::{days_in_month_in, serial_from_ymd};
use gridcraft_core::parse::{Parsed, parse_input};
use gridcraft_core::region::DateOrder;
use gridcraft_core::{CellRef, DateSystem, MAX_COLS, MAX_ROWS, Value, col_to_letters};
use gridcraft_model::{Cell, CsvReading, NumFmt, Sheet, StyleId, Workbook};

use crate::{CsvDates, CsvOptions, IoError, ReadReport};

/// The largest CSV or tab-separated file written (bytes).
pub const MAX_CSV_BYTES: usize = 512 << 20;

pub use craft_csv::{decode_text, sniff_delimiter};

/// Excel's `sep=` line: a first line `sep=` plus one character names the delimiter and isn't data.
/// Returns the delimiter it names (`None`: the line names none, so nothing is split) and the bytes
/// to skip, line end included. Observed in Excel 16.0 (build 17932, Windows): spaces anywhere in the
/// line are ignored, `SEP=` is the same, the line may be quoted as a whole field, and `sep=` with
/// nothing after it (or a non-ASCII character) is dropped and splits nothing. Two characters after
/// `=` (a tab counts: `sep=|<tab>`), or the line anywhere but first, is data.
pub(crate) fn sep_line(text: &str, quote: char) -> Option<(Option<char>, usize)> {
    let end = text.find(['\r', '\n']).unwrap_or(text.len());
    let skip = match text.get(end..end + 2) {
        Some("\r\n") => end + 2,
        _ if end < text.len() => end + 1,
        _ => end,
    };
    let line: String = text.get(..end)?.chars().filter(|&c| c != ' ').collect();
    let line = line.strip_prefix(quote).and_then(|l| l.strip_suffix(quote)).unwrap_or(&line);
    let rest = line.get(..4).filter(|p| p.eq_ignore_ascii_case("sep=")).and_then(|_| line.get(4..))?;
    let mut chars = rest.chars();
    match (chars.next(), chars.next()) {
        (None, _) => Some((None, skip)),
        (Some(c), None) => Some((Some(c).filter(char::is_ascii), skip)),
        _ => None,
    }
}

/// [`craft_csv::parse_records`] with a record kept to the grid's [`MAX_COLS`] fields.
fn parse_records(text: &str, delim: char, quote: char, on_record: impl FnMut(Vec<String>) -> bool) {
    craft_csv::parse_records(text, delim, quote, MAX_COLS as usize, on_record);
}

/// The delimiter and quote character to read `text` with. craft-csv always splits and unquotes, so
/// for a `sep=` line that names no delimiter (each line is one field) or names the quote (nothing is
/// quoted), a character `text` doesn't hold stands in: a Unicode noncharacter (U+FDD0 to U+FDEF,
/// which exchanged text doesn't use), else any other. A text that holds every character leaves
/// none, and is refused rather than split at one of its own.
fn stand_ins(text: &str, delim: Option<char>, quote: Option<char>) -> Result<(char, char), IoError> {
    if let (Some(d), Some(q)) = (delim, quote) {
        return Ok((d, q));
    }
    let [d, q] = unused_chars(text)
        .ok_or_else(|| IoError::Format("the file holds every character, so its fields can't be read without a delimiter".into()))?;
    Ok((delim.unwrap_or(d), quote.unwrap_or(q)))
}

/// Two characters `text` doesn't hold: noncharacters when it leaves two of them free, else the
/// first two free scalar values (a 136 KiB bitset, only for a text holding all 32 noncharacters).
fn unused_chars(text: &str) -> Option<[char; 2]> {
    const FIRST: u32 = 0xFDD0;
    let mut used = 0u32;
    for c in text.chars() {
        if let Some(i) = (c as u32).checked_sub(FIRST).filter(|&i| i < 32) {
            used |= 1 << i;
        }
    }
    let mut free = (0..32).filter(|i| used & (1 << i) == 0).filter_map(|i| char::from_u32(FIRST + i));
    if let (Some(d), Some(q)) = (free.next(), free.next()) {
        return Some([d, q]);
    }
    let mut all = vec![0u64; 0x11_0000 / 64];
    for c in text.chars() {
        if let Some(w) = all.get_mut(c as usize / 64) {
            *w |= 1 << (c as u32 % 64);
        }
    }
    let mut free = (0..0x11_0000u32).filter(|&u| all.get(u as usize / 64).is_some_and(|w| w & (1 << (u % 64)) == 0)).filter_map(char::from_u32);
    Some([free.next()?, free.next()?])
}

/// How many rows and bytes of a text file are read to decide each column's date order.
const DATE_SAMPLE_ROWS: usize = 200;
const DATE_SAMPLE_BYTES: usize = 1 << 20;

/// What a column's numeric dates say about the order of day and month.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DateRule {
    /// No `d/m/y` or `d-m-y` value in the sample: read as typed input does.
    NoDates,
    /// A value reads only month first (`12/31/2026`), none reads only day first.
    MonthFirst,
    /// A value reads only day first (`31/05/2026`), none reads only month first.
    DayFirst,
    /// Every date is ambiguous (`03/04/2026`): keep the input parser's month-first reading.
    Ambiguous,
    /// Values read only day first and values read only month first: the dates stay text.
    Conflict,
}

impl DateRule {
    /// The rule for a column's evidence under `dates`.
    fn choose(e: &DateEvidence, dates: CsvDates) -> Self {
        let seen = Self::of(e.day_first, e.month_first, e.ambiguous);
        let order = match dates {
            CsvDates::Infer => return seen,
            CsvDates::Prefer(_) if matches!(seen, Self::DayFirst | Self::MonthFirst | Self::NoDates) => return seen,
            CsvDates::Force(_) if seen == Self::NoDates => return seen,
            CsvDates::Prefer(o) | CsvDates::Force(o) => o,
        };
        if order == DateOrder::Dmy { Self::DayFirst } else { Self::MonthFirst }
    }

    fn of(day_first: usize, month_first: usize, ambiguous: usize) -> Self {
        match (day_first > 0, month_first > 0, ambiguous > 0) {
            (true, true, _) => Self::Conflict,
            (true, false, _) => Self::DayFirst,
            (false, true, _) => Self::MonthFirst,
            (false, false, true) => Self::Ambiguous,
            (false, false, false) => Self::NoDates,
        }
    }
}

/// The evidence a column's sample gives for its date order.
#[derive(Clone, Default)]
struct DateEvidence {
    day_first: usize,
    month_first: usize,
    ambiguous: usize,
    day_first_example: Option<String>,
    month_first_example: Option<String>,
    ambiguous_example: Option<String>,
    /// Digits with a leading zero (`07700900123`): the column holds codes, not amounts.
    leading_zeros: bool,
    /// `20-45-67`, written like a date but none: the column holds sort codes.
    sort_codes: bool,
}

/// A column as the file's text describes it.
struct Column {
    rule: DateRule,
    seen: DateEvidence,
}

/// A numeric `d/m/y` or `d-m-y` field, with the serial it has read each way and its time of day.
struct NumericDate {
    day_first: Option<f64>,
    month_first: Option<f64>,
    time: Option<f64>,
}

impl NumericDate {
    /// The field under the column's rule: a date when that reading is valid, else text.
    fn read(&self, field: &str, rule: DateRule) -> Parsed {
        let serial = match rule {
            DateRule::DayFirst => self.day_first,
            DateRule::MonthFirst | DateRule::Ambiguous => self.month_first,
            DateRule::Conflict | DateRule::NoDates => None,
        };
        match serial {
            Some(serial) => Parsed {
                value: Value::number(serial + self.time.unwrap_or(0.0)),
                format: Some(if self.time.is_some() { "m/d/yyyy h:mm" } else { "m/d/yyyy" }),
            },
            None => Parsed { value: Value::text(field), format: None },
        }
    }
}

/// A numeric date written with `/` or `-`, with the serial it has read day first and month first.
/// `None` when the field isn't such a date (including ISO `yyyy-mm-dd`, month names and dots,
/// which read one way and keep the input parser).
fn numeric_date(field: &str, sys: DateSystem) -> Option<NumericDate> {
    let text = field.trim();
    let (date, time) = split_time(text, sys);
    // Typed input reads a trailing comma after a date (`3/4/2026,`); do the same here.
    let date = date.trim_end_matches(',');
    let mut parts = date.split(['/', '-']);
    let (a, b, c) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let (a, b, c) = (a.trim(), b.trim(), c.trim());
    // ISO dates are unambiguous; the input parser reads them. A three-digit year is not a
    // date to typed input either.
    if a.len() == 4 || c.len() == 3 {
        return None;
    }
    let a = parse_digits(a)?;
    let b = parse_digits(b)?;
    let year = expand_year(c, parse_digits(c)?);
    let day_first = valid_date(sys, year, b, a);
    let month_first = valid_date(sys, year, a, b);
    if day_first.is_none() && month_first.is_none() {
        return None;
    }
    Some(NumericDate { day_first, month_first, time })
}

/// Splits a field into its date and a time of day, when the tail reads as a time. Both the first
/// and last space are tried, so `03/04/2026 10:30 AM` and `03 / 04 / 2026 10:30` both split.
fn split_time(text: &str, sys: DateSystem) -> (&str, Option<f64>) {
    for at in [text.find(' '), text.rfind(' ')].into_iter().flatten() {
        let (date, time) = text.split_at(at);
        let time = time.trim();
        // Times are short; a long tail is not one, and parsing it would be wasted work.
        if time.len() > 40 {
            continue;
        }
        if let Some(fraction) = time_of_day(time, sys) {
            return (date.trim(), Some(fraction));
        }
    }
    (text, None)
}

fn time_of_day(text: &str, sys: DateSystem) -> Option<f64> {
    match parse_input(text, sys) {
        Parsed { value: Value::Number(fraction), format: Some(code) } if code.contains('h') => Some(fraction),
        _ => None,
    }
}

fn parse_digits(s: &str) -> Option<i64> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// Expands a one- or two-digit year the way typed input does (`26` is 2026, `30` is 1930).
fn expand_year(text: &str, year: i64) -> i64 {
    if text.len() <= 2 { if year < 30 { 2000 + year } else { 1900 + year } } else { year }
}

/// The serial for a date the input parser accepts, or `None`.
fn valid_date(sys: DateSystem, year: i64, month: i64, day: i64) -> Option<f64> {
    if !(1..=12).contains(&month) || day < 1 || year < 1900 {
        return None;
    }
    let year = i32::try_from(year).ok()?;
    let month = u32::try_from(month).ok()?;
    if day > i64::from(days_in_month_in(sys, year, month)) {
        return None;
    }
    serial_from_ymd(sys, i64::from(year), i64::from(month), day)
}

/// Hands `on_record` the first records of the file, bounded by rows and bytes.
fn sample_records(text: &str, delim: char, quote: char, max_rows: usize, max_bytes: usize, mut on_record: impl FnMut(&[String])) {
    let mut cut = text.len().min(max_bytes);
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    let truncated = cut < text.len();
    let sample = text.get(..cut).unwrap_or_default();
    let mut rows = 0;
    // One record behind, so that the last can be left out.
    let mut last: Option<Vec<String>> = None;
    parse_records(sample, delim, quote, |record| {
        if let Some(before) = last.replace(record) {
            on_record(&before);
        }
        rows += 1;
        rows < max_rows
    });
    // A cut through the last record leaves a partial field; it says nothing reliable.
    if !truncated && let Some(record) = last {
        on_record(&record);
    }
}

/// What each column's dates and codes look like.
fn describe_columns(text: &str, delim: char, quote: char, opts: &CsvOptions) -> Vec<Column> {
    let mut columns: Vec<DateEvidence> = Vec::new();
    // The order someone is told about is read from the whole file; a guess from its first rows.
    let (rows, bytes) = if opts.dates == CsvDates::Infer { (DATE_SAMPLE_ROWS, DATE_SAMPLE_BYTES) } else { (usize::MAX, usize::MAX) };
    let mut first = true;
    sample_records(text, delim, quote, rows, bytes, |row| {
        for (col, field) in row.iter().enumerate().take(MAX_COLS as usize) {
            if columns.len() <= col {
                columns.resize_with(col + 1, DateEvidence::default);
            }
            let Some(column) = columns.get_mut(col) else { continue };
            if first && field.to_ascii_lowercase().replace(['-', '_', ' '], "").contains("sortcode") {
                column.sort_codes = true;
            }
            // Neither a date nor a code starts any other way.
            if !field.trim_start().as_bytes().first().is_some_and(u8::is_ascii_digit) {
                continue;
            }
            column.leading_zeros |= has_leading_zero(field.trim());
            let Some(date) = numeric_date(field, opts.date_system) else {
                column.sort_codes |= is_sort_code(field.trim());
                continue;
            };
            let example = || field.trim().chars().take(40).collect::<String>();
            match (date.day_first.is_some(), date.month_first.is_some()) {
                (true, true) => {
                    column.ambiguous += 1;
                    column.ambiguous_example.get_or_insert_with(example);
                }
                (true, false) => {
                    column.day_first += 1;
                    column.day_first_example.get_or_insert_with(example);
                }
                (false, true) => {
                    column.month_first += 1;
                    column.month_first_example.get_or_insert_with(example);
                }
                (false, false) => {}
            }
        }
        first = false;
    });
    columns
        .into_iter()
        .map(|seen| {
            // A column of sort codes has no dates, though some of them read as one.
            let rule = if opts.keep_codes && seen.sort_codes { DateRule::NoDates } else { DateRule::choose(&seen, opts.dates) };
            Column { rule, seen }
        })
        .collect()
}

fn all_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// Three digits or more starting with a zero that a number would lose (`07700900123`, `00123`).
/// `00` and `08` are how hours and months are padded, and stay numbers.
fn has_leading_zero(s: &str) -> bool {
    s.len() >= 3 && s.starts_with('0') && all_digits(s)
}

/// `20-45-67`: a UK bank's sort code.
fn is_sort_code(s: &str) -> bool {
    s.len() == 8 && s.split('-').count() == 3 && s.split('-').all(|p| p.len() == 2 && all_digits(p))
}

/// Whether a field is a code to keep as it is written, in a column like this.
fn is_code(field: &str, column: Option<&Column>) -> bool {
    let t = field.trim();
    if !t.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        return false;
    }
    let seen = column.map(|c| &c.seen);
    (all_digits(t) && (t.len() > 15 || has_leading_zero(t) || seen.is_some_and(|s| s.leading_zeros && t.len() >= 3)))
        || (is_sort_code(t) && seen.is_some_and(|s| s.sort_codes))
}

/// Warns when the sample could not choose a date order: an all-ambiguous column keeps the
/// month-first reading, and a column with both kinds keeps its dates as text.
fn date_warnings(columns: &[Column], report: &mut ReadReport) {
    for (col, Column { rule, seen: evidence }) in columns.iter().enumerate() {
        match rule {
            DateRule::Ambiguous => report.warn(format!(
                "column {}: every date is ambiguous, so it was read month first ({})",
                col_to_letters(col as u32),
                evidence.ambiguous_example.as_deref().unwrap_or("a date")
            )),
            DateRule::Conflict => report.warn(format!(
                "column {}: it holds both day-first and month-first dates ({} and {}), so its dates stay text",
                col_to_letters(col as u32),
                evidence.day_first_example.as_deref().unwrap_or("a day-first date"),
                evidence.month_first_example.as_deref().unwrap_or("a month-first date")
            )),
            DateRule::NoDates | DateRule::MonthFirst | DateRule::DayFirst => {}
        }
    }
}

/// Reads one field with the column's date rule; other values go through typed input.
fn read_field(field: &str, sys: DateSystem, rule: DateRule) -> Parsed {
    match numeric_date(field, sys) {
        Some(date) if rule != DateRule::NoDates => date.read(field, rule),
        _ => parse_input(field, sys),
    }
}

/// The number formats with two to six decimal places.
const PLACES: [&str; 5] = ["0.00", "0.000", "0.0000", "0.00000", "0.000000"];

/// `980.00` keeps the zeros it is written with, so an amount is shown and saved as the file has it.
fn with_end_zeros(mut p: Parsed, field: &str, opts: &CsvOptions) -> Parsed {
    let t = field.trim();
    if opts.keep_codes
        && p.format.is_none()
        && matches!(p.value, Value::Number(_))
        && let Some((whole, places)) = t.strip_prefix('-').unwrap_or(t).split_once('.')
        && all_digits(whole)
        && all_digits(places)
        && places.ends_with('0')
        && whole.len() + places.len() <= 15
    {
        p.format = places.len().checked_sub(2).and_then(|i| PLACES.get(i)).copied();
    }
    p
}

/// What to say about the columns' dates (nothing when the file has none); the misfits and the
/// currency are found as the fields are read.
fn reading(columns: &[Column], opts: &CsvOptions) -> Option<CsvReading> {
    let asked = match opts.dates {
        CsvDates::Infer => return None,
        CsvDates::Prefer(o) | CsvDates::Force(o) => o,
    };
    let dated = |c: &&Column| matches!(c.rule, DateRule::DayFirst | DateRule::MonthFirst);
    let Some(column) = columns.iter().find(dated) else {
        return Some(CsvReading { order: asked, example: None, misfits: vec![], misfit_count: 0, currency: None });
    };
    let (order, own) = if column.rule == DateRule::DayFirst {
        (DateOrder::Dmy, &column.seen.day_first_example)
    } else {
        (DateOrder::Mdy, &column.seen.month_first_example)
    };
    let example = column.seen.ambiguous_example.as_ref().or(own.as_ref()).and_then(|text| {
        let date = numeric_date(text, opts.date_system)?;
        let serial = if order == DateOrder::Dmy { date.day_first } else { date.month_first }?;
        Some((split_time(text.trim(), opts.date_system).0.to_string(), serial))
    });
    Some(CsvReading { order, example, misfits: vec![], misfit_count: 0, currency: None })
}

pub fn read_csv(bytes: &[u8], opts: &CsvOptions) -> Result<Workbook, IoError> {
    read_csv_with_report(bytes, opts).map(|(wb, _)| wb)
}

/// [`read_csv`], with the warnings an open shows: a column whose date order had to be guessed,
/// or whose dates stayed text because it holds both orders.
pub fn read_csv_with_report(bytes: &[u8], opts: &CsvOptions) -> Result<(Workbook, ReadReport), IoError> {
    let text = decode_text(bytes);
    let quote = if opts.quote == 0 { '"' } else { opts.quote as char };
    let mut wb = Workbook::new();
    wb.date_system = opts.date_system;
    // A detected delimiter: a `sep=` line names it (and isn't data), else the text shows it.
    let sep = if opts.delimiter == 0 { sep_line(&text, quote) } else { None };
    let (body, delim, quote) = match sep {
        Some((d, skip)) => {
            // Saved again with it only when the text would be read with it again without the line
            // (Excel saves with its list separator and drops the line); else with the CSV default,
            // comma. `sep=;` over `a;b,c` keeps commas: detection would pick them.
            let body = text.get(skip..).unwrap_or_default();
            wb.csv_delimiter =
                d.filter(|d| [',', ';', '\t'].contains(d) && sniff_delimiter(body, quote) as char == *d).and_then(|d| u8::try_from(d).ok());
            // `sep="`: Excel splits at the quotes, so nothing is quoted.
            (body, d, Some(quote).filter(|q| d != Some(*q)))
        }
        None => {
            let delim = if opts.delimiter == 0 { sniff_delimiter(&text, quote) } else { opts.delimiter } as char;
            if delim == quote {
                return Err(IoError::Format("the delimiter and quote character must differ".into()));
            }
            wb.csv_delimiter = u8::try_from(delim).ok();
            (text.as_str(), Some(delim), Some(quote))
        }
    };
    let (delim, quote) = stand_ins(body, delim, quote)?;
    let columns = if opts.parse_values { describe_columns(body, delim, quote, opts) } else { vec![] };
    let mut reading = if opts.parse_values { reading(&columns, opts) } else { None };
    let mut report = ReadReport::default();
    if opts.dates == CsvDates::Infer {
        date_warnings(&columns, &mut report);
    }
    let mut sheet = Sheet::new("Sheet1");
    let mut styles = std::mem::take(&mut wb.styles);
    let mut fmt_cache: Vec<(&'static str, StyleId)> = vec![];
    let mut row: u32 = 0;
    // The bounding box of the non-empty cells, which is the sheet's used range.
    let mut used: Option<(u32, u32, u32, u32)> = None;
    let mut too_many = false;
    parse_records(body, delim, quote, |rec| {
        if row >= MAX_ROWS {
            return false;
        }
        // A blank line is an empty row.
        for (col, f) in rec.into_iter().enumerate() {
            if col as u32 >= MAX_COLS {
                break;
            }
            if f.is_empty() {
                continue;
            }
            let pos = CellRef::new(row, col as u32);
            let (r0, c0, c1) = used.map_or((row, col as u32, col as u32), |(r0, c0, _, c1)| (r0, c0.min(col as u32), c1.max(col as u32)));
            used = Some((r0, c0, row, c1));
            let cell = if opts.parse_values {
                let column = columns.get(col);
                let rule = column.map_or(DateRule::NoDates, |c| c.rule);
                let p = if opts.keep_codes && is_code(&f, column) {
                    Parsed { value: Value::text(f.as_str()), format: None }
                } else {
                    with_end_zeros(read_field(&f, opts.date_system, rule), &f, opts)
                };
                if let Some(r) = &mut reading {
                    match (&p.value, p.format) {
                        (Value::Text(_), _) if rule != DateRule::NoDates && numeric_date(&f, opts.date_system).is_some() => {
                            r.misfit_count += 1;
                            if r.misfits.len() < CsvReading::MAX_MISFITS {
                                r.misfits.push(pos);
                            }
                        }
                        (_, Some(code)) if r.currency.is_none() => {
                            r.currency = code.strip_prefix('"').and_then(|c| c.split('"').next()).map(str::to_string);
                        }
                        _ => {}
                    }
                }
                let style = match p.format {
                    Some(code) => match fmt_cache.iter().find(|(c, _)| *c == code) {
                        Some((_, id)) => *id,
                        None => {
                            let id = styles.derive(StyleId::DEFAULT, |s| s.num_fmt = NumFmt::new(code));
                            fmt_cache.push((code, id));
                            id
                        }
                    },
                    None => StyleId::DEFAULT,
                };
                Cell { value: gridcraft_core::cap_value(p.value), formula: None, style, py: None, rich: None }
            } else {
                Cell::value(Value::Text(Arc::from(gridcraft_core::cap_text(f))))
            };
            sheet.cells.set(pos, cell);
        }
        // Stop at the first record that takes the used range past the limit, before more is stored.
        if let (Some(max), Some((r0, c0, r1, c1))) = (opts.max_used_cells, used)
            && u64::from(r1 - r0 + 1) * u64::from(c1 - c0 + 1) > max
        {
            too_many = true;
            return false;
        }
        row += 1;
        true
    });
    if too_many {
        return Err(IoError::TooLarge(format!("the CSV's used range is over the limit of {} cells", opts.max_used_cells.unwrap_or(0))));
    }
    wb.styles = styles;
    wb.sheets = vec![Arc::new(sheet)];
    // Nothing to say about a file with no dates to read either way and no money.
    wb.csv_reading = reading.filter(|r| r.example.is_some() || r.misfit_count > 0);
    Ok((wb, report))
}

/// Writes the sheet as CSV from A1 to the end of its used range, so leading empty columns and rows
/// stay as empty fields and every cell keeps its position (CRLF line ends, UTF-8 without BOM). `cell_text` gives
/// each cell's field text: the caller decides how values look (Save As CSV writes them as
/// displayed, number formats applied); quoting is done here.
///
/// The output is capped at [`MAX_CSV_BYTES`]: a cell far from A1 makes the file as big as the whole
/// rectangle between them (`A1` and `XFD1048576` are 16 GiB of commas).
/// An export that would pass the cap is refused before anything is allocated, or at the first
/// field or line end that takes it past the cap (a field is measured before it is written), with
/// [`IoError::TooLarge`]; accepted exports keep every field in its place.
pub fn write_csv(sheet: &Sheet, delimiter: u8, cell_text: impl FnMut(CellRef) -> String) -> Result<Vec<u8>, IoError> {
    write_csv_limited(sheet, delimiter, MAX_CSV_BYTES, cell_text)
}

/// [`write_csv`] with the output cap `limit` (bytes) given.
pub fn write_csv_limited(sheet: &Sheet, delimiter: u8, limit: usize, cell_text: impl FnMut(CellRef) -> String) -> Result<Vec<u8>, IoError> {
    write_delimited(sheet, delimiter, limit, true, cell_text)
}

/// The sheet as tab-separated text (`.tsv`, `.txt`), like [`write_csv`] with tabs. Such a file is
/// read with tabs given, never by detection, so a first cell like `sep=;` stays data without the
/// `sep=` line a CSV needs: that line would come back as an extra row.
pub fn write_tsv(sheet: &Sheet, cell_text: impl FnMut(CellRef) -> String) -> Result<Vec<u8>, IoError> {
    write_delimited(sheet, b'\t', MAX_CSV_BYTES, false, cell_text)
}

/// [`write_csv_limited`], and with `sep_guard` a first row that reads as a `sep=` line gets one.
fn write_delimited(
    sheet: &Sheet,
    delimiter: u8,
    limit: usize,
    sep_guard: bool,
    mut cell_text: impl FnMut(CellRef) -> String,
) -> Result<Vec<u8>, IoError> {
    let delim = if delimiter == 0 { ',' } else { delimiter as char };
    let mut out = String::new();
    let Some(r) = sheet.used_range() else { return Ok(Vec::new()) };
    let too_large =
        |what: String| IoError::TooLarge(format!("the CSV would be {what}, over the limit of {} MiB; export a smaller range", limit >> 20));
    // Every row has a delimiter between its fields and a CRLF, whatever the cells hold: a lower
    // bound on the output that needs no cell text.
    let (rows, cols) = (u64::from(r.end.row) + 1, u64::from(r.end.col) + 1);
    let per_row = (cols - 1).saturating_mul(delim.len_utf8() as u64).saturating_add(2);
    let least = rows.saturating_mul(per_row);
    if least > limit as u64 {
        return Err(too_large(format!("at least {} MiB ({rows} rows by {cols} columns)", least >> 20)));
    }
    for row in 0..=r.end.row {
        for col in 0..=r.end.col {
            if col > 0 {
                out.push(delim);
            }
            let t = cell_text(CellRef::new(row, col));
            // The exact size of the field as written (the delimiter was pushed above), so a row
            // never grows past the cap unseen.
            if out.len().saturating_add(craft_csv::field_len(&t, delim)) > limit {
                return Err(too_large(format!("more than {} MiB (stopped at row {})", limit >> 20, row + 1)));
            }
            craft_csv::push_field(&mut out, &t, delim);
        }
        out.push_str("\r\n");
        if out.len() > limit {
            return Err(too_large(format!("more than {} MiB (stopped at row {})", limit >> 20, row + 1)));
        }
    }
    // A `sep=` line naming the delimiter, which GridCraft and Excel both drop on opening, goes first
    // when the file wouldn't reopen in the same columns without it: a first row that would read as
    // Excel's `sep=` line (a lone `sep=;` cell) stays data, and output that detection would read
    // with another delimiter (`a,b;x` once `"a,b"` lost its quotes) keeps its own.
    let first_is_sep = out.split(['\r', '\n']).next().is_some_and(|first| sep_line(first, '"').is_some());
    if sep_guard && (first_is_sep || sniff_delimiter(&out, '"') != delim as u8) {
        let line = format!("sep={delim}\r\n");
        // The line counts against the cap like the rows.
        if out.len().saturating_add(line.len()) > limit {
            return Err(too_large(format!("more than {} MiB with its sep= line", limit >> 20)));
        }
        out.insert_str(0, &line);
    }
    Ok(out.into_bytes())
}
