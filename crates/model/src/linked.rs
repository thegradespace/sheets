//! Other workbooks this one's formulas read (`=[Prices.xlsx]Sheet1!A1`). A formula names the book
//! by its position in [`Workbook::links`], as files do (`[1]Sheet1!A1`); people see and type its
//! file name. The values last read from the book are kept here, so formulas calculate without it.

use std::borrow::Cow;
use std::sync::Arc;

use gridcraft_formula::{Expr, SheetSel};
use serde::{Deserialize, Serialize};

use crate::sheet::Sheet;
use crate::workbook::Workbook;

/// A workbook read by formulas here.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LinkedBook {
    /// Where it is, as files write it: a path relative to this workbook's folder or a `file:///`
    /// address, percent-encoded. The bare title of an open workbook that has no file yet. Empty
    /// for a link that isn't to a workbook (DDE, OLE), which only keeps its place in the order.
    pub target: String,
    pub sheets: Vec<LinkedSheet>,
    /// Its defined names: name and what it refers to there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<(String, String)>,
    /// The kept file part this was read from, written back as it was until the link changes.
    #[serde(skip)]
    pub part: Option<String>,
}

/// A sheet of a [`LinkedBook`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LinkedSheet {
    pub name: String,
    /// The values last read from it, in the cells formulas here use. `None`: nothing was read.
    pub cells: Option<Arc<Sheet>>,
}

/// Sheet indices from here on are sheets of linked books (see [`Workbook::lookup_sheet`]).
const LINKED: usize = 1 << 30;
const SHEETS: usize = 1 << 16;
const BOOKS: usize = 1 << 13;

/// `[1]Sheet1` → (`1`, `Sheet1`): the book's name and the sheet's, after any folder.
pub fn split_book(sheet: &str) -> Option<(&str, &str, &str)> {
    let open = sheet.find('[')?;
    let close = sheet.rfind(']').filter(|c| *c > open)?;
    Some((sheet.get(..open)?, sheet.get(open + 1..close)?, sheet.get(close + 1..)?))
}

/// The position (from 1) and sheet a stored reference names: `[1]Sheet1` → (1, `Sheet1`).
pub fn book_ordinal(sheet: &str) -> Option<(usize, &str)> {
    match split_book(sheet)? {
        ("", n, rest) if n.bytes().all(|b| b.is_ascii_digit()) => Some((n.parse().ok().filter(|n| *n > 0)?, rest)),
        _ => None,
    }
}

/// `e` with the sheet name of every reference to another workbook, and of every name in one,
/// passed through `f` (`None` leaves it).
pub fn map_books(e: Expr, f: &mut dyn FnMut(&str) -> Option<String>) -> Expr {
    e.map(&mut |x| match x {
        Expr::Ref(mut r) => {
            if let SheetSel::Named(n) | SheetSel::Span(n, _) = &mut r.sheet
                && n.contains('[')
                && let Some(new) = f(n)
            {
                *n = new;
            }
            Expr::Ref(r)
        }
        Expr::Name(n) if n.contains('[') => {
            let new = n.rsplit_once('!').and_then(|(sheet, name)| Some(format!("{}!{name}", f(sheet)?)));
            Expr::Name(new.unwrap_or(n))
        }
        x => x,
    })
}

/// The file name at the end of a link's target, percent-escapes read.
pub fn target_name(target: &str) -> String {
    decode(target.rsplit(['/', '\\']).next().unwrap_or(target))
}

/// Text with its percent-escapes read; as written when they don't give UTF-8.
pub fn decode(text: &str) -> String {
    let b = text.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while let Some(&c) = b.get(i) {
        let hex = b.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(byte) if c == b'%' => {
                out.push(byte);
                i += 3;
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_string())
}

impl LinkedBook {
    pub fn name(&self) -> String {
        target_name(&self.target)
    }
    pub fn sheet(&self, name: &str) -> Option<&LinkedSheet> {
        self.sheets.iter().find(|s| s.name.eq_ignore_ascii_case(name))
    }
}

impl Workbook {
    /// The sheet a reference names, here (`Sheet1`) or in a linked book (`[1]Sheet1`), as an index
    /// [`Workbook::sheet`] takes. `None` when there is none, or nothing was read from it.
    pub fn lookup_sheet(&self, name: &str) -> Option<usize> {
        if !name.starts_with('[') {
            return self.sheet_index(name);
        }
        let (n, sheet) = book_ordinal(name)?;
        let book = self.links.get(n - 1).filter(|_| n <= BOOKS)?;
        let si = book.sheets.iter().position(|s| s.name.eq_ignore_ascii_case(sheet)).filter(|i| *i < SHEETS)?;
        book.sheets.get(si)?.cells.as_ref()?;
        Some(LINKED + (n - 1) * SHEETS + si)
    }

    /// Whether an index from [`Workbook::lookup_sheet`] is a sheet of a linked book.
    pub fn is_linked(&self, i: usize) -> bool {
        i >= LINKED
    }

    /// The linked sheet at an index from [`Workbook::lookup_sheet`].
    pub(crate) fn linked_sheet(&self, i: usize) -> Option<&Sheet> {
        let i = i.checked_sub(LINKED)?;
        self.links.get(i / SHEETS)?.sheets.get(i % SHEETS)?.cells.as_deref()
    }

    /// The reference a name in a linked book stands for (`[1]!Rate` or `[1]Sheet1!Rate`), with its
    /// sheet named as formulas here name it.
    pub fn linked_name(&self, sheet: &str, name: &str) -> Option<Expr> {
        let (n, _) = book_ordinal(sheet)?;
        let (_, refers) = self.links.get(n - 1)?.names.iter().find(|(k, _)| gridcraft_formula::same_name(k, name))?;
        let e = gridcraft_formula::parse_name(refers.trim_start_matches('=')).ok()?;
        Some(e.map(&mut |x| match x {
            Expr::Ref(mut r) => {
                if let SheetSel::Named(s) = &mut r.sheet
                    && !s.starts_with('[')
                {
                    *s = format!("[{n}]{s}");
                }
                Expr::Ref(r)
            }
            x => x,
        }))
    }

    /// The book in brackets for position `n` (from 1), as people read it: `[Prices.xlsx]`, with
    /// its folder in front when another linked book has the same file name.
    pub fn book_label(&self, n: usize) -> Option<String> {
        let book = self.links.get(n.checked_sub(1)?).filter(|b| !b.target.is_empty())?;
        let name = book.name();
        let twin = self.links.iter().enumerate().any(|(i, b)| i + 1 != n && b.name().eq_ignore_ascii_case(&name));
        let folder = match book.target.rfind(['/', '\\']) {
            Some(i) if twin => decode(book.target.get(..=i).unwrap_or_default().trim_start_matches("file://")),
            _ => String::new(),
        };
        Some(format!("{folder}[{name}]"))
    }

    /// Formula text (with or without `=`) as people read it: linked books by their file names.
    pub fn shown_formula<'a>(&self, text: &'a str) -> Cow<'a, str> {
        if self.links.is_empty() || !text.contains('[') {
            return Cow::Borrowed(text);
        }
        let body = text.strip_prefix('=').unwrap_or(text);
        let Ok(e) = gridcraft_formula::parse(body) else { return Cow::Borrowed(text) };
        let mut changed = false;
        let e = map_books(e, &mut |sheet| {
            let (n, rest) = book_ordinal(sheet)?;
            let label = self.book_label(n)?;
            changed = true;
            Some(format!("{label}{rest}"))
        });
        if !changed {
            return Cow::Borrowed(text);
        }
        let eq = if body.len() < text.len() { "=" } else { "" };
        Cow::Owned(format!("{eq}{}", gridcraft_formula::print(&e)))
    }
}
