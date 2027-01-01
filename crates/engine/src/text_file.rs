//! What a CSV or tab-separated file can't keep. It holds one sheet's values as they are shown, and
//! is a workbook's file all the same: saving to it saves the workbook, and the person is told once
//! what the file leaves out.

use gridcraft_model::{Sheet, Style, StyleId, Workbook};

use crate::DocState;
use crate::io::FileKind;

/// Something a text file leaves out of a workbook.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeftOut {
    OtherSheets,
    Formulas,
    /// Charts, pictures, shapes, comments and the like.
    Objects,
    /// Fonts, colours and borders. Number formats are in the values as written.
    Formatting,
}

fn is_text(kind: Option<FileKind>) -> bool {
    matches!(kind, Some(FileKind::Csv | FileKind::Tsv))
}

/// Everything a text file would leave out of `wb`, the worst first.
pub fn left_out(wb: &Workbook) -> Vec<LeftOut> {
    let Some(sheet) = wb.sheet(wb.active_sheet()) else { return vec![] };
    let others = wb.sheets.iter().enumerate().any(|(i, sh)| i != wb.active_sheet() && (!sh.cells.is_empty() || has_objects(sh)));
    let formulas = sheet.cells.iter().any(|(_, c)| c.formula.is_some() || c.py.is_some());
    let plain = wb.styles.get(StyleId::DEFAULT);
    let looks = |s: &Style| s.font != plain.font || s.fill != plain.fill || s.borders != plain.borders;
    let formatted = !sheet.cond_formats.is_empty()
        || !sheet.merges.is_empty()
        || sheet.cells.iter().any(|(_, c)| c.rich.is_some() || (c.style != StyleId::DEFAULT && looks(wb.styles.get(c.style))));
    [(others, LeftOut::OtherSheets), (formulas, LeftOut::Formulas), (has_objects(sheet), LeftOut::Objects), (formatted, LeftOut::Formatting)]
        .into_iter()
        .filter_map(|(is, what)| is.then_some(what))
        .collect()
}

fn has_objects(sh: &Sheet) -> bool {
    !(sh.charts.is_empty()
        && sh.images.is_empty()
        && sh.cell_pictures.is_empty()
        && sh.shapes.is_empty()
        && sh.sparklines.is_empty()
        && sh.slicers.is_empty()
        && sh.controls.is_empty()
        && sh.pivots.is_empty()
        && sh.tables.is_empty()
        && sh.validations.is_empty()
        && sh.comments.is_empty())
}

impl DocState {
    /// Whether the workbook's own file is a CSV or tab-separated one.
    pub fn is_text_file(&self) -> bool {
        is_text(self.path.as_deref().and_then(FileKind::from_path))
    }

    /// What the text file last saved leaves out, until the person answers the bar about it.
    pub fn left_out(&self) -> &[LeftOut] {
        &self.left_out
    }

    /// The person has read what the file leaves out.
    pub fn left_out_read(&mut self) {
        self.left_out.clear();
    }

    /// Whether saving as `kind` makes the file the workbook's own: a text file does for a new
    /// workbook or one that is a text file already. One kept in a full format only gets a copy.
    pub(crate) fn takes_text_file(&self, kind: Option<FileKind>) -> bool {
        is_text(kind) && !self.was_encrypted && self.read_only_source.is_none() && (self.path.is_none() || self.is_text_file())
    }

    /// Notes what the text file just saved leaves out. What was told before isn't told again.
    pub(crate) fn note_left_out(&mut self) {
        let out = left_out(&self.wb);
        if out.iter().any(|o| !self.left_out_told.contains(o)) {
            self.left_out.clone_from(&out);
        }
        self.left_out_told = out;
    }
}
