//! The tables of a web page, read so each can open as a sheet.
//!
//! Only the markup is read: nothing a page points at (pictures, style sheets, scripts, links) is
//! fetched, and `<script>`, `<style>` and `<template>` content never leaves the tokenizer. A table
//! inside a cell of another table is a table of its own, in the order the tables start; its text
//! is not also put in the outer cell.
//!
//! Input is hostile: the work and the memory are bounded by [`MAX_CELLS`], whatever the spans say.

use craft_html::{Lexer, Options, Token, unescape};
use gridcraft_core::{CellRef, MAX_COLS, MAX_ROWS, RangeRef};

/// The largest web page opened (bytes).
pub(crate) const MAX_PAGE_BYTES: usize = 32 << 20;
/// The most table cells one page may hold, over all its tables. A cell that spans columns counts
/// once per column, and a cell placed after columns a `rowspan` covers counts those too, so the
/// limit also bounds the work spans cause.
pub(crate) const MAX_CELLS: usize = 1_000_000;
/// The most tables opened from one page; the rest are left out, with a warning.
pub(crate) const MAX_TABLES: usize = 255;

/// Elements that end a word: text on either side of one is not run together.
const BREAKS: &[&str] = &[
    "br",
    "p",
    "div",
    "li",
    "ul",
    "ol",
    "dl",
    "dt",
    "dd",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "hr",
    "pre",
    "blockquote",
    "section",
    "article",
    "header",
    "footer",
];

/// One table cell with something in it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PageCell {
    pub at: CellRef,
    /// The text the cell shows: character references decoded, whitespace runs collapsed to one
    /// space (non-breaking spaces stay), trimmed.
    pub text: String,
    /// The number the page recorded for the cell (`x:num`, `sdval`), if any.
    pub num: Option<f64>,
    /// A header cell (`<th>`).
    pub header: bool,
}

/// One table of a page.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct PageTable {
    /// The table's `<caption>`, whitespace collapsed; `None` when it has none or it is blank.
    pub caption: Option<String>,
    /// The cells that hold text or a number, row by row.
    pub cells: Vec<PageCell>,
    /// The ranges cells with a `colspan` or `rowspan` cover, kept inside the table's rows.
    pub merges: Vec<RangeRef>,
    /// Cells past a sheet's last column or row were left out.
    pub clipped: bool,
}

/// The tables of a page that hold anything, in the order they start.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Page {
    pub tables: Vec<PageTable>,
    /// The page has more than [`MAX_TABLES`] tables: the rest were left out.
    pub more: bool,
}

/// The page has more than [`MAX_CELLS`] table cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TooManyCells;

/// A cell whose end tag hasn't been seen yet.
struct Open {
    at: CellRef,
    cols: u32,
    rows: u32,
    raw: String,
    num: Option<f64>,
    header: bool,
    /// Inside the sheet's grid: a cell outside it still takes its own text, which is dropped.
    kept: bool,
}

/// A table being read.
#[derive(Default)]
struct Builder {
    order: usize,
    table: PageTable,
    caption: Option<String>,
    /// The row cells go in, once a row has started.
    row: Option<u32>,
    next_row: u32,
    /// The column the next cell of the row lands in.
    col: u32,
    /// Per column: the row (exclusive) down to which a `rowspan` from above covers it.
    covered: Vec<u32>,
    open: Option<Open>,
}

impl Builder {
    fn start_row(&mut self) {
        self.finish_cell();
        self.row = Some(self.next_row);
        self.next_row = self.next_row.saturating_add(1);
        self.col = 0;
    }

    fn covered(&self, col: u32, row: u32) -> bool {
        self.covered.get(col as usize).is_some_and(|until| *until > row)
    }

    /// Opens a cell at the next free column of the row. `budget` pays for the columns it skips
    /// and spans.
    fn start_cell(&mut self, cols: u32, rows: u32, num: Option<f64>, header: bool, budget: &mut usize) -> Result<(), TooManyCells> {
        self.finish_cell();
        let row = match self.row {
            Some(row) => row,
            None => {
                self.start_row();
                self.next_row - 1
            }
        };
        let mut pay = |n: usize| -> Result<(), TooManyCells> {
            *budget = budget.checked_sub(n).ok_or(TooManyCells)?;
            Ok(())
        };
        pay(1)?;
        while self.covered(self.col, row) {
            pay(1)?;
            self.col += 1;
        }
        let at = CellRef::new(row, self.col);
        let kept = row < MAX_ROWS && self.col < MAX_COLS;
        // The span stops at the sheet's edge and at a column a rowspan from above still covers.
        let mut width = 1;
        while width < cols && self.col + width < MAX_COLS && !self.covered(self.col + width, row) {
            pay(1)?;
            width += 1;
        }
        let height = rows.min(MAX_ROWS.saturating_sub(row)).max(1);
        if kept && height > 1 {
            let end = (self.col + width) as usize;
            if self.covered.len() < end {
                self.covered.resize(end, 0);
            }
            for until in self.covered.get_mut(self.col as usize..end).into_iter().flatten() {
                *until = row + height;
            }
        }
        if !kept {
            self.table.clipped = true;
        }
        self.col = self.col.saturating_add(width);
        self.open = Some(Open { at, cols: width, rows: height, raw: String::new(), num, header, kept });
        Ok(())
    }

    fn finish_cell(&mut self) {
        let Some(open) = self.open.take() else { return };
        if !open.kept {
            return;
        }
        if open.cols > 1 || open.rows > 1 {
            let end = CellRef::new(open.at.row + open.rows - 1, open.at.col + open.cols - 1);
            self.table.merges.push(RangeRef::new(open.at, end));
        }
        let text = collapse(&unescape(&open.raw));
        if !text.is_empty() || open.num.is_some() {
            self.table.cells.push(PageCell { at: open.at, text, num: open.num, header: open.header });
        }
    }

    /// The finished table: its merges end at its last row.
    fn finish(mut self) -> PageTable {
        self.finish_cell();
        let last = self.next_row.saturating_sub(1);
        let mut table = self.table;
        for merge in &mut table.merges {
            merge.end.row = merge.end.row.min(last).max(merge.start.row);
        }
        table.merges.retain(|m| m.start != m.end);
        table.caption = self.caption.map(|c| crate::clip_html::normalized(&unescape(&c))).filter(|c| !c.is_empty());
        table
    }
}

/// Text as a cell shows it: whitespace runs collapsed to one space, trimmed. Non-breaking spaces
/// are kept, as Excel keeps them.
fn collapse(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = false;
    for c in text.chars() {
        if c.is_whitespace() && c != '\u{a0}' {
            space = true;
            continue;
        }
        if space && !out.is_empty() {
            out.push(' ');
        }
        space = false;
        out.push(c);
    }
    out
}

/// A `colspan` or `rowspan`: at least 1, at most the sheet's extent.
fn span(value: Option<String>, most: u32) -> u32 {
    value.and_then(|v| v.trim().parse::<u32>().ok()).unwrap_or(1).clamp(1, most)
}

/// The tables of `html` that hold anything. Fails when the page has more than [`MAX_CELLS`]
/// table cells.
pub(crate) fn tables(html: &str) -> Result<Page, TooManyCells> {
    let opts = Options { drop: &["script", "style", "template"], raw_text: &["textarea", "xmp", "plaintext"], ..Options::default() };
    let mut budget = MAX_CELLS;
    let mut stack: Vec<Builder> = Vec::new();
    let mut done: Vec<(usize, PageTable)> = Vec::new();
    let mut started = 0usize;
    // The caption being read, for the table at the top of the stack.
    let mut in_caption = false;
    for token in Lexer::with(html, opts) {
        match token {
            Token::Text(text) => {
                let Some(top) = stack.last_mut() else { continue };
                if in_caption {
                    top.caption.get_or_insert_with(String::new).push_str(text);
                } else if let Some(open) = top.open.as_mut().filter(|open| open.kept) {
                    open.raw.push_str(text);
                }
            }
            Token::Start(tag) => match tag.name.as_str() {
                "table" => {
                    in_caption = false;
                    stack.push(Builder { order: started, ..Builder::default() });
                    started += 1;
                }
                "caption" => in_caption = stack.last().is_some_and(|top| top.caption.is_none()),
                "tr" => {
                    in_caption = false;
                    if let Some(top) = stack.last_mut() {
                        top.start_row();
                    }
                }
                "td" | "th" => {
                    in_caption = false;
                    let Some(top) = stack.last_mut() else { continue };
                    let num = tag.attr("x:num").or_else(|| tag.attr("sdval")).and_then(|v| v.trim().parse::<f64>().ok()).filter(|n| n.is_finite());
                    top.start_cell(span(tag.attr("colspan"), MAX_COLS), span(tag.attr("rowspan"), MAX_ROWS), num, tag.name == "th", &mut budget)?;
                }
                name if BREAKS.contains(&name) => push_break(&mut stack, in_caption),
                _ => {}
            },
            Token::End(name) => match name.as_str() {
                "table" => {
                    in_caption = false;
                    if let Some(top) = stack.pop() {
                        done.push((top.order, top.finish()));
                    }
                }
                "caption" => in_caption = false,
                "tr" => {
                    if let Some(top) = stack.last_mut() {
                        top.finish_cell();
                        top.row = None;
                    }
                }
                "td" | "th" => {
                    if let Some(top) = stack.last_mut() {
                        top.finish_cell();
                    }
                }
                name if BREAKS.contains(&name) => push_break(&mut stack, in_caption),
                _ => {}
            },
        }
    }
    // A table the page never closes still counts.
    while let Some(top) = stack.pop() {
        done.push((top.order, top.finish()));
    }
    done.sort_by_key(|(order, _)| *order);
    let mut tables: Vec<PageTable> = done.into_iter().map(|(_, table)| table).filter(|table| !table.cells.is_empty()).collect();
    let more = tables.len() > MAX_TABLES;
    tables.truncate(MAX_TABLES);
    Ok(Page { tables, more })
}

/// A word break in the text being read: the open cell's, or the caption's.
fn push_break(stack: &mut [Builder], in_caption: bool) {
    let Some(top) = stack.last_mut() else { return };
    if in_caption {
        if let Some(caption) = top.caption.as_mut() {
            caption.push(' ');
        }
    } else if let Some(open) = top.open.as_mut() {
        open.raw.push(' ');
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(a1: &str) -> CellRef {
        CellRef::parse(a1).unwrap()
    }

    fn text(table: &PageTable, a1: &str) -> Option<String> {
        table.cells.iter().find(|c| c.at == at(a1)).map(|c| c.text.clone())
    }

    #[test]
    fn spans_place_later_cells_and_become_merges() {
        let html = "<table><tr><th colspan=2>Name</th><th rowspan=2>Total</th></tr>\
            <tr><td>First</td><td>Last</td></tr><tr><td rowspan=9>Ann</td><td>Lee</td><td>3</td></tr></table>";
        let page = tables(html).unwrap();
        let table = &page.tables[0];
        assert_eq!(text(table, "A1").as_deref(), Some("Name"));
        assert_eq!(text(table, "C1").as_deref(), Some("Total"), "the cell after a colspan keeps its column");
        assert_eq!(text(table, "B2").as_deref(), Some("Last"));
        assert_eq!(text(table, "C3").as_deref(), Some("3"), "the rowspan above has ended");
        let merges: Vec<String> = table.merges.iter().map(RangeRef::a1).collect();
        assert_eq!(merges, ["A1:B1", "C1:C2"], "a rowspan past the last row ends there, and one row is no merge");
    }

    #[test]
    fn a_nested_table_is_its_own_table_and_stays_out_of_the_outer_cell() {
        let html = "<table><caption>Outer <b>one</b></caption><tr><td>a<table><tr><td>inner</td></tr></table>b</td></tr></table>";
        let page = tables(html).unwrap();
        assert_eq!(page.tables.len(), 2);
        assert_eq!(page.tables[0].caption.as_deref(), Some("Outer one"));
        assert_eq!(text(&page.tables[0], "A1").as_deref(), Some("ab"));
        assert_eq!(text(&page.tables[1], "A1").as_deref(), Some("inner"));
    }

    #[test]
    fn scripts_and_styles_are_not_text_and_blocks_break_words() {
        let html = "<table><tr><td><script>var a = '<td>no</td>';</script><style>td{}</style><p>one</p><p>two</p>th<b>re</b>e</td></tr></table>";
        assert_eq!(text(&tables(html).unwrap().tables[0], "A1").as_deref(), Some("one two three"));
    }

    #[test]
    fn hostile_spans_stay_within_the_cell_budget() {
        // 100,000 rows that each span the whole sheet both ways: the budget stops the page long
        // before the spans are followed out.
        let row = "<tr><td colspan=999999999 rowspan=999999999>x</td><td>y</td></tr>";
        assert_eq!(tables(&format!("<table>{}</table>", row.repeat(100_000))), Err(TooManyCells));
        // One such cell is a merge across the sheet's width, and the cell after it is past the
        // last column, so it is left out.
        let page = tables("<table><tr><td colspan=999999999>x</td><td>y</td></tr><tr><td>z</td></tr></table>").unwrap();
        assert_eq!(page.tables[0].cells.len(), 2);
        assert!(page.tables[0].clipped);
        for html in ["", "<", "<table", "<table><td", "<table><tr><td colspan=>", "</table></td>", "<caption>x", "<table><caption>"] {
            assert!(tables(html).is_ok_and(|page| page.tables.is_empty()), "{html}");
        }
    }
}
