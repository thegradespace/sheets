//! Formulas that read other workbooks (`=[Prices.xlsx]Sheet1!A1`). The values read are kept in
//! [`Workbook::links`]; this is where they come from. A book open here is read as it is now. A
//! file is read only when the person types a formula that needs it or asks for an update, never
//! because a workbook that names it was opened.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gridcraft_core::{CellRef, RangeRef, Value, sheet_needs_quotes};
use gridcraft_formula::{Expr, SheetSel};
use gridcraft_model::linked::{book_ordinal, decode, map_books, split_book};
use gridcraft_model::{Cell, LinkedBook, LinkedSheet, Sheet, Workbook};

use crate::cmd::Ctx;
use crate::{EngineError, Result, Session};

/// A workbook open here, as another one's formulas read it.
pub(crate) struct OpenBook {
    uid: u64,
    revision: u64,
    path: Option<PathBuf>,
    title: String,
    wb: Arc<Workbook>,
}

/// What formulas read from linked books: the book's position (from 0) and a block of a sheet
/// (as start and end, for ordering) or one of its names.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Need {
    Block(usize, String, CellRef, CellRef),
    Name(usize, String),
}

impl Need {
    fn book(&self) -> usize {
        match self {
            Need::Block(b, ..) | Need::Name(b, _) => *b,
        }
    }
}

fn needs_of(e: &Expr, out: &mut BTreeSet<Need>) {
    e.walk(&mut |x| match x {
        Expr::Ref(r) => {
            if let SheetSel::Named(n) = &r.sheet
                && let Some((i, sheet)) = book_ordinal(n)
            {
                let range = r.range();
                out.insert(Need::Block(i - 1, sheet.to_string(), range.start, range.end));
            }
        }
        Expr::Name(n) => {
            if let Some((sheet, name)) = n.rsplit_once('!')
                && let Some((i, _)) = book_ordinal(sheet)
            {
                out.insert(Need::Name(i - 1, name.to_string()));
            }
        }
        _ => {}
    });
}

/// Everything `wb` reads from linked books, wherever it is read (cells, names, charts…).
fn all_needs(wb: &Workbook) -> BTreeSet<Need> {
    let found = RefCell::new(BTreeSet::new());
    wb.clone().rewrite_references(&|_, e| {
        needs_of(&e, &mut found.borrow_mut());
        e
    });
    found.into_inner()
}

// ---------------------------------------------------------------- where a book is

/// The address files give a workbook at an absolute `path`.
fn file_url(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let names: Vec<String> =
        text.split('/').enumerate().map(|(i, n)| if i == 0 && n.ends_with(':') { n.to_string() } else { gridcraft_xlsx::encode_name(n) }).collect();
    format!("file://{}{}", if text.starts_with('/') { "" } else { "/" }, names.join("/"))
}

/// Where a linked book's file is. `None`: it has no file, or is on the web.
pub fn book_path(wb: &Workbook, book: &LinkedBook) -> Option<PathBuf> {
    if let Some(rest) = book.target.strip_prefix("file://") {
        let path = decode(rest);
        // `/C:/Books/a.xlsx` names a drive; without a first slash it is a share.
        let drive = path.get(1..).filter(|p| p.as_bytes().get(1) == Some(&b':')).map(str::to_string);
        return Some(PathBuf::from(drive.unwrap_or(if path.starts_with('/') { path } else { format!("//{path}") })));
    }
    if book.target.is_empty() || book.target.contains("://") {
        return None;
    }
    let path = decode(&book.target);
    if Path::new(&path).is_absolute() {
        return Some(PathBuf::from(path));
    }
    let path = if cfg!(windows) { path } else { path.replace('\\', "/") };
    std::path::absolute(wb.source_dir.as_deref()?.join(path)).ok()
}

fn same_file(a: &Path, b: &Path) -> bool {
    a == b || matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(x), Ok(y)) if x == y)
}

/// Whether a file on another computer: reading it because a formula names it would send this
/// computer's sign-in there, so only an open workbook or an update the person asks for reads it.
fn remote(path: &Path) -> bool {
    path.to_string_lossy().starts_with("//") || path.to_string_lossy().starts_with(r"\\")
}

/// Whether `name`, as typed, is the book called `full`: with or without its extension.
fn called(full: &str, name: &str) -> bool {
    full.eq_ignore_ascii_case(name) || Path::new(full).file_stem().is_some_and(|s| s.to_string_lossy().eq_ignore_ascii_case(name))
}

fn open_book<'a>(wb: &Workbook, book: &LinkedBook, open: &'a [OpenBook]) -> Option<&'a OpenBook> {
    let path = book_path(wb, book);
    open.iter().find(|o| match (&o.path, &path) {
        (Some(a), Some(b)) => same_file(a, b),
        (None, _) => o.title.eq_ignore_ascii_case(&decode(&book.target)),
        _ => false,
    })
}

/// Reads and calculates the workbook at `path`, as opening it does.
fn read_book(path: &Path) -> Result<Workbook> {
    let text = path.to_string_lossy();
    let (mut wb, _) = crate::io::open_bytes(&text, &crate::io::read_file(&text)?)?;
    wb.source_dir = crate::io::source_dir(&text);
    gridcraft_calc::Calc::new().recalc_all(&mut wb);
    Ok(wb)
}

// ---------------------------------------------------------------- typing a formula

/// A formula as typed, with each workbook it names (`[Prices.xlsx]Sheet1!A1`,
/// `'/Books/[Prices.xlsx]Sheet1'!A1`) turned into its position in [`Workbook::links`]. A book
/// not linked yet is added; [`fill`] finds it and reads it once the edit is made.
pub(crate) fn bind(wb: &mut Workbook, e: Expr) -> Result<Expr> {
    let own = wb.source_path.as_deref().and_then(Path::file_name).map(|n| n.to_string_lossy().to_string());
    let mut failed = None;
    e.walk(&mut |x| {
        if let Expr::Ref(r) = x
            && let SheetSel::Span(first, _) = &r.sheet
            && first.contains('[')
        {
            failed = Some("A formula can't read across several sheets of another workbook. Add one reference for each sheet.");
        }
    });
    let e = map_books(e, &mut |sheet| {
        let (folder, name, rest) = split_book(sheet)?;
        if book_ordinal(sheet).is_some_and(|(n, _)| wb.links.get(n - 1).is_some_and(|b| !b.target.is_empty())) {
            return None;
        }
        if folder.is_empty() && !rest.is_empty() && own.as_deref().is_some_and(|own| own.eq_ignore_ascii_case(name)) {
            return Some(rest.to_string());
        }
        if folder.contains("://") {
            failed =
                Some("Gradespace Sheets can't read a workbook from the web in a formula. Download it first, then point the formula at the file.");
            return None;
        }
        let typed = PathBuf::from(format!("{folder}{name}"));
        let known = wb
            .links
            .iter()
            .position(|b| if folder.is_empty() { called(&b.name(), name) } else { book_path(wb, b).is_some_and(|p| same_file(&p, &typed)) });
        let i = known.unwrap_or_else(|| {
            let target = if folder.is_empty() { gridcraft_xlsx::encode_name(name) } else { file_url(&typed) };
            let links = Arc::make_mut(&mut wb.links);
            links.push(LinkedBook { target, ..LinkedBook::default() });
            links.len() - 1
        });
        Some(format!("[{}]{rest}", i + 1))
    });
    match failed {
        Some(why) => Err(EngineError::Other(why.into())),
        None => Ok(e),
    }
}

/// Settles where a book just added by [`bind`] is: open here, or a file beside this one.
fn locate(wb: &Workbook, book: &LinkedBook, open: &[OpenBook]) -> Option<String> {
    let path = book_path(wb, book);
    if book.target.starts_with("file://") {
        return Some(book.target.clone());
    }
    let name = book.name();
    if let Some(o) = open.iter().find(|o| o.path.as_deref().and_then(Path::file_name).is_some_and(|n| called(&n.to_string_lossy(), &name))) {
        return o.path.as_deref().map(file_url);
    }
    if let Some(o) = open.iter().find(|o| o.path.is_none() && called(&o.title, &name)) {
        return Some(gridcraft_xlsx::encode_name(&o.title));
    }
    let beside = path.or_else(|| Some(wb.source_path.as_deref()?.parent().filter(|p| p.is_absolute())?.join(&name)))?;
    let with_kind = PathBuf::from(format!("{}.xlsx", beside.display()));
    [beside, with_kind].into_iter().find(|p| !remote(p) && p.is_file()).map(|p| file_url(&p))
}

/// Reads what the formulas an edit just entered need from other workbooks. `before` is the
/// workbook as it was: a block its formulas already read isn't read from the file again.
pub(crate) fn fill(cx: &mut Ctx, before: &Workbook, open: &[OpenBook], files: bool) -> Result<()> {
    if cx.wb.links.is_empty() {
        return Ok(());
    }
    let mut needs = BTreeSet::new();
    for (si, at) in &cx.changed {
        let formula = cx.wb.sheet(*si).and_then(|s| s.cell(*at)).and_then(|c| c.formula.as_ref());
        if let Some(f) = formula.filter(|f| f.text.contains('[')) {
            f.with_expr(|e| needs_of(e, &mut needs));
        }
    }
    for n in cx.wb.names.iter().filter(|n| n.formula.contains('[') && !before.names.contains(n)) {
        if let Ok(e) = gridcraft_formula::parse_name(&n.formula) {
            needs_of(&e, &mut needs);
        }
    }
    if needs.is_empty() {
        return Ok(());
    }
    let known = all_needs(before);
    let covered = |n: &Need| {
        known.contains(n)
            || matches!(n, Need::Block(b, s, from, to) if known.iter().any(|k| {
                matches!(k, Need::Block(kb, ks, kf, kt) if kb == b && ks.eq_ignore_ascii_case(s) && RangeRef::new(*kf, *kt).contains_range(&RangeRef::new(*from, *to)))
            }))
    };
    let books: BTreeSet<usize> = needs.iter().map(Need::book).collect();
    for i in books {
        let Some(mut book) = cx.wb.links.get(i).cloned() else { continue };
        let name = book.name();
        if book.part.is_none() && book.sheets.is_empty() {
            book.target = locate(&cx.wb, &book, open).ok_or_else(|| not_found(&name))?;
        }
        let mine: Vec<Need> = needs.iter().filter(|n| n.book() == i).cloned().collect();
        let source = match open_book(&cx.wb, &book, open) {
            Some(o) => Arc::clone(&o.wb),
            None if mine.iter().all(covered) => continue,
            None if !files => return Err(EngineError::Other(format!("A macro can read “{name}” only while it is open. Open it first."))),
            None => {
                let path = book_path(&cx.wb, &book).filter(|p| !remote(p)).ok_or_else(|| not_found(&name))?;
                Arc::new(read_book(&path).map_err(|e| unread(&name, &e))?)
            }
        };
        if let Some(sheet) = copy(&source, &mut book, &mine).into_iter().next() {
            return Err(EngineError::Other(format!("“{name}” has no sheet or name called “{sheet}”.")));
        }
        if let Some(slot) = Arc::make_mut(&mut cx.wb.links).get_mut(i) {
            *slot = book;
        }
    }
    Ok(())
}

fn not_found(name: &str) -> EngineError {
    EngineError::Other(format!(
        "We can't find “{name}”. Open it in Gradespace Sheets and try again, or type where it is before its name, for example '/Users/me/Documents/[{name}]Sheet1'!A1."
    ))
}

fn unread(name: &str, e: &EngineError) -> EngineError {
    EngineError::Other(format!("The formula reads “{name}”, which didn't open. {e}"))
}

/// Copies what `needs` names from `source` into `book`, over what was there. Returns the sheets
/// and names `source` doesn't have; what was read from them before stays.
fn copy(source: &Workbook, book: &mut LinkedBook, needs: &[Need]) -> Vec<String> {
    let mut missing = Vec::new();
    let mut blocks: Vec<(String, RangeRef)> = Vec::new();
    for need in needs {
        match need {
            Need::Block(_, sheet, from, to) => blocks.push((sheet.clone(), RangeRef::new(*from, *to))),
            Need::Name(_, name) => {
                let Some(def) = source.names.iter().find(|n| gridcraft_formula::same_name(&n.name, name)) else {
                    missing.push(name.clone());
                    continue;
                };
                book.names.retain(|(n, _)| !gridcraft_formula::same_name(n, name));
                book.names.push((def.name.clone(), format!("={}", def.formula)));
                if let Ok(e) = gridcraft_formula::parse_name(&def.formula) {
                    e.walk(&mut |x| {
                        if let Expr::Ref(r) = x
                            && let SheetSel::Named(s) = &r.sheet
                        {
                            blocks.push((s.clone(), r.range()));
                        }
                    });
                }
            }
        }
    }
    let old = std::mem::take(&mut book.sheets);
    let cells_of = |name: &str| old.iter().find(|s| s.name.eq_ignore_ascii_case(name)).and_then(|s| s.cells.clone());
    book.sheets = source.sheets.iter().map(|s| LinkedSheet { name: s.name.clone(), cells: cells_of(&s.name) }).collect();
    for (name, range) in blocks {
        let from = source.sheet_index(&name).and_then(|i| source.sheet(i));
        let to = book.sheets.iter_mut().find(|s| s.name.eq_ignore_ascii_case(&name));
        match (from, to) {
            (Some(from), Some(to)) => {
                let cells = Arc::make_mut(to.cells.get_or_insert_with(|| Arc::new(Sheet::new(from.name.clone()))));
                copy_block(from, cells, range);
            }
            _ => {
                if !missing.contains(&name) {
                    missing.push(name);
                }
            }
        }
    }
    // A sheet gone from the book keeps what was read from it, for the formulas that still name it.
    book.sheets.extend(old.into_iter().filter(|s| s.cells.is_some() && source.sheet_index(&s.name).is_none()));
    book.part = None;
    missing
}

fn copy_block(from: &Sheet, to: &mut Sheet, range: RangeRef) {
    to.take_cells(range);
    let filled = from.cells.iter_range(range).map(|(c, _)| c);
    let spilled = from.spill.range(range.start..=range.end).map(|(c, _)| *c).filter(|c| range.contains(*c));
    for at in filled.chain(spilled).collect::<Vec<_>>() {
        let v = from.value(at).scalar();
        if !v.is_empty() {
            to.set_cell(at, Cell::value(v));
        }
    }
}

// ---------------------------------------------------------------- pasting

/// A formula of `from` as it reads in `to`: the books it names are added to `to`'s links.
pub(crate) fn carry(from: &Workbook, to: &mut Workbook, e: Expr) -> Expr {
    map_books(e, &mut |sheet| {
        let (n, rest) = book_ordinal(sheet)?;
        let book = from.links.get(n - 1)?;
        let path = book_path(from, book);
        let same = |b: &LinkedBook| match (&path, book_path(to, b)) {
            (Some(a), Some(b)) => same_file(a, &b),
            _ => b.target == book.target,
        };
        let i = to.links.iter().position(same).unwrap_or_else(|| {
            let target = path.as_deref().map_or_else(|| book.target.clone(), file_url);
            let links = Arc::make_mut(&mut to.links);
            links.push(LinkedBook { target, part: None, ..book.clone() });
            links.len() - 1
        });
        Some(format!("[{}]{rest}", i + 1))
    })
}

/// How a formula in another workbook names `sheet` of the one with this `uid` (Paste Link).
pub(crate) fn sheet_name_in(s: &Session, uid: u64, sheet: &str) -> Option<String> {
    let d = s.documents().iter().find(|d| d.uid == uid)?;
    let path = d.path.as_deref().or(d.read_only_source.as_deref()).and_then(|p| std::path::absolute(p).ok());
    let name = match &path {
        Some(p) => {
            let folder = p.parent()?.to_string_lossy();
            let slash = if folder.ends_with(['/', '\\']) { "" } else { "/" };
            format!("{folder}{slash}[{}]{sheet}", p.file_name()?.to_string_lossy())
        }
        None => format!("[{}]{sheet}", d.title),
    };
    Some(if sheet_needs_quotes(&name) { gridcraft_core::quote_sheet(&name) } else { name })
}

// ---------------------------------------------------------------- updating

/// A linked book, for the Workbook Links window.
#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BookLink {
    /// Its position in formulas, from 1.
    pub index: usize,
    pub name: String,
    pub path: Option<String>,
    /// It is open here, so its values follow it.
    pub open: bool,
    pub found: bool,
}

/// What an update did, by the names of the books.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct Updated {
    pub updated: Vec<String>,
    /// The books that couldn't be read, or lack a sheet that is read here, and why.
    pub failed: Vec<(String, String)>,
}

impl Session {
    pub(crate) fn open_books(&self) -> Vec<OpenBook> {
        let own = self.active().map(|d| d.uid);
        let others = self.documents().iter().filter(|d| Some(d.uid) != own);
        others
            .map(|d| OpenBook {
                uid: d.uid,
                revision: d.revision,
                path: d.path.as_deref().or(d.read_only_source.as_deref()).and_then(|p| std::path::absolute(p).ok()),
                title: d.title.clone(),
                wb: Arc::clone(&d.wb),
            })
            .collect()
    }

    /// The workbooks the active one's formulas read.
    pub fn book_links(&self) -> Vec<BookLink> {
        let Some(d) = self.active().filter(|d| !d.wb.links.is_empty()) else { return Vec::new() };
        let open = self.open_books();
        let used: BTreeSet<usize> = all_needs(&d.wb).iter().map(Need::book).collect();
        let books = d.wb.links.iter().enumerate().filter(|(i, b)| used.contains(i) && !b.target.is_empty());
        books
            .map(|(i, b)| {
                let path = book_path(&d.wb, b);
                let open = open_book(&d.wb, b, &open).is_some();
                // Looking for a file on another computer would sign in to it.
                let found = open || path.as_deref().is_some_and(|p| remote(p) || p.is_file());
                BookLink { index: i + 1, name: b.name(), path: path.map(|p| p.to_string_lossy().to_string()), open, found }
            })
            .collect()
    }

    /// Reads again what formulas here use from the linked book `index` (from 1), or from all.
    /// `path` points the link at another file first.
    pub(crate) fn update_links(&mut self, index: Option<usize>, path: Option<&str>) -> Result<Updated> {
        let wb = Arc::clone(&self.doc()?.wb);
        let open = self.open_books();
        let needs = all_needs(&wb);
        let mut links = Vec::clone(&wb.links);
        let mut done = Updated::default();
        let used: BTreeSet<usize> = needs.iter().map(Need::book).collect();
        for (i, book) in links.iter_mut().enumerate() {
            if index.is_some_and(|n| n != i + 1) || book.target.is_empty() || !(used.contains(&i) || index.is_some()) {
                continue;
            }
            let mut new = book.clone();
            if let Some(path) = path {
                let path = std::path::absolute(path).map_err(|e| EngineError::Other(e.to_string()))?;
                new.target = file_url(&path);
            }
            let name = new.name();
            let source = match (open_book(&wb, &new, &open), book_path(&wb, &new)) {
                (Some(o), _) => Ok(Arc::clone(&o.wb)),
                (None, Some(p)) => read_book(&p).map(Arc::new),
                (None, None) => Err(EngineError::Other("It isn't a file on this computer.".into())),
            };
            let mine: Vec<Need> = needs.iter().filter(|n| n.book() == i).cloned().collect();
            match source {
                Ok(source) => {
                    let missing = copy(&source, &mut new, &mine);
                    if missing.is_empty() {
                        done.updated.push(name);
                    } else {
                        done.failed.push((name, format!("It has no sheet or name called “{}”.", missing.join("”, “"))));
                    }
                    *book = new;
                }
                Err(e) => done.failed.push((name, e.to_string())),
            }
        }
        if links != *wb.links {
            crate::cmd::edit(self, |cx| {
                cx.wb.links = Arc::new(links);
                cx.recalc_all = true;
                Ok(())
            })?;
        }
        Ok(done)
    }

    /// Puts the values formulas have now in place of those that read linked book `index` (from
    /// 1), and forgets the book.
    pub(crate) fn break_link(&mut self, index: usize) -> Result<usize> {
        if index == 0 || index > self.doc()?.wb.links.len() {
            return Err(EngineError::Other("There is no such link.".into()));
        }
        let reads = |e: &Expr| {
            let mut found = BTreeSet::new();
            needs_of(e, &mut found);
            found.iter().any(|n| n.book() == index - 1)
        };
        crate::cmd::edit(self, |cx| {
            let mut kept = 0usize;
            for si in 0..cx.wb.sheets.len() {
                let Some(sh) = cx.wb.sheet(si) else { continue };
                let hit = |c: &Cell| c.formula.as_ref().is_some_and(|f| f.text.contains('[') && f.with_expr(reads).unwrap_or(false));
                let at: Vec<CellRef> = sh.cells.iter().filter(|(_, c)| hit(c)).map(|(c, _)| c).collect();
                for anchor in at {
                    let sh = cx.sheet_mut(si)?;
                    let block = sh.spill_ranges.get(&anchor).copied().or_else(|| sh.cell(anchor)?.formula.as_ref()?.array);
                    let block = block.unwrap_or(RangeRef::cell(anchor));
                    let cells: Vec<(CellRef, Value)> = block.iter().map(|c| (c, sh.value(c).scalar())).collect();
                    for (c, v) in cells {
                        let mut cell = sh.cell(c).cloned().unwrap_or_default();
                        (cell.value, cell.formula) = (v, None);
                        sh.set_cell(c, cell);
                        kept = kept.saturating_add(1);
                    }
                    sh.spill_ranges.remove(&anchor);
                    cx.touch(si, anchor);
                }
            }
            // What else read it (a name, a chart) has nothing to read; later books move up one.
            cx.wb.rewrite_references(&|_, e| {
                let e = if reads(&e) {
                    let mut only = |x: Expr| {
                        if reads(&x) && matches!(x, Expr::Ref(_) | Expr::Name(_)) { Expr::Error(gridcraft_core::CellError::Ref) } else { x }
                    };
                    e.map(&mut only)
                } else {
                    e
                };
                map_books(e, &mut |sheet| {
                    let (n, rest) = book_ordinal(sheet).filter(|(n, _)| *n > index)?;
                    Some(format!("[{}]{rest}", n - 1))
                })
            });
            Arc::make_mut(&mut cx.wb.links).remove(index - 1);
            cx.recalc_all = true;
            Ok(kept)
        })
    }

    /// Brings the active workbook's formulas up to date with the linked books open here.
    pub(crate) fn follow_open_books(&mut self) {
        let Some(d) = self.active().filter(|d| !d.wb.links.is_empty()) else { return };
        let (uid, wb) = (d.uid, Arc::clone(&d.wb));
        if self.in_group(uid) || self.depth() > 0 && self.macro_debug.is_some() {
            return;
        }
        let open = self.open_books();
        let mut links = Vec::clone(&wb.links);
        let mut needs = None;
        let mut seen = Vec::new();
        for (i, book) in links.iter_mut().enumerate() {
            let Some(o) = open_book(&wb, book, &open) else { continue };
            seen.push((o.uid, o.revision));
            if d.books_seen.contains(&(o.uid, o.revision)) {
                continue;
            }
            let needs = needs.get_or_insert_with(|| all_needs(&wb));
            let mine: Vec<Need> = needs.iter().filter(|n| n.book() == i).cloned().collect();
            let mut new = book.clone();
            copy(&o.wb, &mut new, &mine);
            if !same_values(book, &new) {
                *book = new;
            }
        }
        let Some(d) = self.active_mut() else { return };
        d.books_seen = seen;
        if links != *wb.links {
            let put = crate::cmd::commit(d, |cx| {
                cx.wb.links = Arc::new(links);
                cx.recalc_all = true;
                Ok(())
            });
            if put.is_ok() {
                d.revision += 1;
            }
        }
    }
}

fn same_values(a: &LinkedBook, b: &LinkedBook) -> bool {
    let values = |b: &LinkedBook| -> Vec<(String, Vec<(CellRef, Value)>)> {
        let read = b.sheets.iter().filter_map(|s| Some((s.name.clone(), s.cells.as_ref()?)));
        read.map(|(n, c)| (n, c.cells.iter().map(|(at, c)| (at, c.value.clone())).collect())).collect()
    };
    a.names == b.names && values(a) == values(b)
}

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
#[path = "book_links/tests.rs"]
mod tests;
