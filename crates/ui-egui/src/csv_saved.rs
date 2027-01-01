//! The bar after saving to a CSV file what such a file can't keep: it says what was left out, and
//! offers a workbook instead (`gridcraft_engine::text_file`).

use egui::Ui;
use gridcraft_engine::text_file::LeftOut;
use serde_json::json;

use crate::SheetApp;
use crate::i18n::Language;
use crate::icons::Icon;

/// What a text file doesn't keep, in words: `A CSV file doesn't keep the formulas and colours.`
pub(crate) fn words(lang: Language, left_out: &[LeftOut]) -> Option<String> {
    let names: Vec<&str> = left_out
        .iter()
        .map(|o| {
            lang.tr(match o {
                LeftOut::OtherSheets => "other sheets",
                LeftOut::Formulas => "formulas",
                LeftOut::Objects => "charts, pictures or comments",
                LeftOut::Formatting => "colours and text styles",
            })
        })
        .collect();
    let (last, before) = names.split_last()?;
    let list = if before.is_empty() { (*last).to_string() } else { format!("{} {} {last}", before.join(", "), lang.tr("or")) };
    Some(lang.tr("A CSV file can't keep the {list} in this workbook.").replace("{list}", &list))
}

/// Draws the bar for the shown workbook, and does what its buttons ask.
pub(crate) fn bar(app: &mut SheetApp, ui: &mut Ui) {
    let lang = app.ui.language;
    let Some(text) = app.session.active().and_then(|d| words(lang, d.left_out())) else { return };
    let labels = ["Keep as CSV", "Save as a workbook"].map(|a| lang.tr(a).to_string());
    let Some(pressed) = crate::file_watch::strip(ui, "csv_saved", false, Icon::Warning, lang.tr("Saved."), &text, &labels) else { return };
    if pressed == 0 {
        if let Ok(d) = app.session.doc_mut() {
            d.left_out_read();
        }
    } else if app.commit_edit(0, 0, false, false) {
        // The cell being edited is part of the workbook, as for Save.
        app.open_dialog("saveAs", json!({"workbook": true}));
    }
}
