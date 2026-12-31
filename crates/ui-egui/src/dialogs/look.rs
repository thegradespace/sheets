//! The dialogs' shared look, the one File › Options has: the title with no rule under it, a muted
//! line saying what the dialog is for, tabs as a row of segments, settings in rounded cards with
//! hairlines between their rows and a label column beside a control column, lists with a header
//! row, and a shaded footer band with the secondary actions at its start and Cancel and the
//! primary action at its end. Every colour is a theme token, so light and dark both follow.

use egui::{Align, Align2, CornerRadius, Layout, Rect, Sense, Shape, Stroke, StrokeKind, Ui, pos2, vec2};

use crate::i18n::Language;
use crate::icons::Icon;
use crate::theme::{self, Tokens};

/// A card's corner radius.
const CARD_RADIUS: u8 = 10;
/// The room between a card's edge and its rows, across.
const CARD_SIDE: i8 = 12;
/// The room between a card's edge and its first and last row, down.
const CARD_PAD: i8 = 9;
/// The room above and below the hairline between two rows.
const ROW_GAP: f32 = 7.0;
/// The room between the body and the footer band, and inside the band above its buttons.
const FOOTER_GAP: f32 = 8.0;
const FOOTER_PAD: f32 = 10.0;
/// The least size of a footer button.
pub(crate) const BUTTON: egui::Vec2 = egui::Vec2::new(76.0, 28.0);
/// The room a footer takes under the body, for a body that fills the height it is given.
pub(crate) const FOOTER_ROOM: f32 = FOOTER_GAP + FOOTER_PAD + BUTTON.y + 6.0;

/// What a dialog is for, in one line under its title. English source text, translated as drawn.
pub(crate) fn purpose(name: &str) -> Option<&'static str> {
    Some(match name {
        "insertCells" => "Choose how to make room for the new cells.",
        "arrangeAll" => "Choose how to lay out the open windows.",
        "insertPaste" => "Choose which way to move cells to make room for what you copied.",
        "deleteCells" => "Choose how to close the gap the deleted cells leave.",
        "rowHeight" => "Set the height of the selected rows.",
        "columnWidth" => "Set the width of the selected columns.",
        "defaultWidth" => "Set the width of every column you have not changed.",
        "renameSheet" => "Give this sheet a new name.",
        "moveSheet" => "Move this sheet, or make a copy of it.",
        "protectSheet" => "Stop changes to this sheet, and choose what people may still do.",
        "allowEditRanges" => "Let people edit chosen ranges while the sheet is protected.",
        "protectWorkbook" => "Stop sheets being added, moved, renamed or deleted.",
        "unprotectWorkbook" => "Enter the password to allow changes to the workbook's sheets.",
        "openPassword" => "Enter the password to open this workbook.",
        "unprotectSheet" => "Enter the password to allow changes to this sheet.",
        "unhideSheet" => "Choose a hidden sheet to show again.",
        "pasteSpecial" => "Choose which parts of the copied cells to paste, and how.",
        "series" => "Fill the selected cells with a series of numbers or dates.",
        "comment" => "Write a note for this cell.",
        "openLink" => "Check the address before you open this link.",
        "insertLink" => "Link this cell to a web page, a file or a place in the workbook.",
        "sparkline" => "Draw a small chart inside a cell.",
        "headerFooter" => "Set the text printed at the top and bottom of each page.",
        "pageSetup" => "Set how this sheet prints.",
        "textToColumns" => "Split the text in one column into several columns.",
        "removeDuplicates" => "Delete rows that repeat the same values.",
        "advancedFilter" => "Show only the rows that match a range of criteria.",
        "equation" => "Write an equation to place on the sheet.",
        "goalSeek" => "Find the input that makes a formula give the result you want.",
        "forecastSheet" => "Predict future values from the dates and values you have.",
        "analysisToolPak" => "Run a statistical analysis on your data.",
        "solver" => "Find the best value for a cell by changing other cells, within limits you set.",
        "solverResults" => "See what Solver found and choose what to keep.",
        "subtotal" => "Add subtotals to grouped rows.",
        "outlineSettings" => "Choose where summary rows and columns sit in an outline.",
        "zoom" => "Choose how large the sheet looks.",
        "defineName" => "Give a cell, range or formula a name you can use in formulas.",
        "tableResize" => "Change the range this table covers.",
        "dataValidation" => "Limit what can be typed into the selected cells.",
        "cfQuick" => "Format the cells that meet this rule.",
        "formatCells" => "Change how the selected cells look.",
        "insertFunction" => "Find a function and start a formula with it.",
        "find" => "Find text or numbers, and replace them if you wish.",
        "goTo" => "Jump to a cell, range or name.",
        "pivotCalculatedField" => "Add a field worked out from other fields.",
        "goToSpecial" => "Select cells of one kind, such as formulas or blanks.",
        "sort" => "Put the selected rows in order by one or more columns.",
        "workbookLinks" => "The other workbooks this one reads values from.",
        "nameManager" => "See, add, edit and delete the names in this workbook.",
        "pasteName" => "Put a name into your formula.",
        "manageRules" => "See, edit and delete the conditional formatting rules.",
        "newFormattingRule" => "Set a rule and the format for the cells that meet it.",
        "commandSearch" => "Search for a command and run it.",
        "agents" => "How other tools can drive Gradespace Sheets.",
        "about" => "About this app and the people who made it.",
        "recommendedCharts" => "Choose a chart for the selected data.",
        "selectData" => "Change the data this chart shows.",
        "journal" => "The commands run in this session, newest first.",
        "macros" => "Run, edit or delete a macro.",
        "recordMacro" => "Name the macro before you start recording.",
        "statistics" => "Counts for this workbook.",
        "accessibility" => "Things that may make this workbook hard for some people to read.",
        "errorChecking" => "Cells whose formulas may be wrong.",
        "evaluateFormula" => "See how this formula is worked out, step by step.",
        "spelling" => "Check the spelling on this sheet.",
        "chartTitle" => "Set the chart's title and axis titles.",
        "insertPicture" => "Choose a picture to place on the sheet.",
        "pickList" => "Choose a value already in this column.",
        "assignAction" => "Choose what this control does when it is pressed.",
        "formatControl" => "Set the cell and the values this control works with.",
        "saveCopy" => "Save a copy of this workbook in another format.",
        "saveChanges" => "Your changes will be lost if you don't save them.",
        "start" => "Start a new workbook or open a recent one.",
        _ => return None,
    })
}

/// Where the dialog being drawn has its body, for [`footer`]'s band.
#[derive(Clone, Copy)]
struct Body {
    left: f32,
    right: f32,
    margin: egui::Margin,
}

/// `font`, or the body face at its size where the context has no such family. egui panics on a
/// family it was never given, and a dialog drawn in a context without the app's fonts (a bare
/// test harness) must still lay its text out.
fn face(ui: &Ui, font: egui::FontId) -> egui::FontId {
    if ui.ctx().fonts(|f| f.definitions().families.contains_key(&font.family)) { font } else { egui::FontId::proportional(font.size) }
}

fn body_id() -> egui::Id {
    egui::Id::unique("gs_dialog_body")
}

/// The dialog's head, first in its body: the title with the close button at the row's end, then
/// the purpose line. `margin` is the room the window keeps around the body. Returns whether the
/// close button was pressed.
pub(crate) fn header(ui: &mut Ui, lang: Language, title: &str, purpose: Option<&str>, margin: egui::Margin) -> bool {
    let t = Tokens::get(ui.ctx());
    let body = Body { left: ui.max_rect().left(), right: ui.max_rect().right(), margin };
    ui.ctx().data_mut(|d| d.insert_temp(body_id(), body));
    let mut closed = false;
    ui.horizontal(|ui| {
        // Painted, not a label: the window itself already carries the title for assistive
        // technology, as it did with a title bar.
        let galley = ui.painter().layout_no_wrap(title.to_owned(), face(ui, theme::heading(17.0)), t.text);
        let (rect, _) = ui.allocate_exact_size(galley.size(), Sense::hover());
        ui.painter().galley(rect.min, galley, t.text);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let response = crate::widgets::icon_button(ui, Icon::Close, t.text_dim, "Close", vec2(24.0, 24.0));
            let name = lang.tr("Close");
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
            closed = response.clicked();
        });
    });
    if let Some(purpose) = purpose {
        ui.add(
            egui::Label::new(egui::RichText::new(lang.tr(purpose)).font(face(ui, theme::ui_font(13.0))).color(t.text_dim)).selectable(false).wrap(),
        );
    }
    ui.add_space(8.0);
    closed
}

/// A rounded card across the body: `add` draws its rows, with [`divider`] between them.
pub(crate) fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let t = Tokens::get(ui.ctx());
    egui::Frame::NONE
        .fill(t.ribbon)
        .stroke(Stroke::new(1.0, t.ribbon_border))
        .corner_radius(CornerRadius::same(CARD_RADIUS))
        .inner_margin(egui::Margin::symmetric(CARD_SIDE, CARD_PAD))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// The hairline between two rows of a [`card`], from edge to edge. Call it from the card's own
/// `ui`, not from a layout nested in it.
pub(crate) fn divider(ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    ui.add_space(ROW_GAP);
    let side = f32::from(CARD_SIDE);
    let y = ui.cursor().top();
    ui.painter().hline(ui.max_rect().left() - side..=ui.max_rect().right() + side, y, Stroke::new(1.0, t.separator));
    ui.add_space(ROW_GAP);
}

/// The room between two cards, or a card and the part after it.
pub(crate) fn gap(ui: &mut Ui) {
    ui.add_space(8.0);
}

/// The heading over a card.
pub(crate) fn section(ui: &mut Ui, title: &str) -> egui::Response {
    let t = Tokens::get(ui.ctx());
    let response = ui.label(egui::RichText::new(title).font(face(ui, theme::ui_bold(13.5))).color(t.text));
    ui.add_space(2.0);
    response
}

/// A line of help in the muted ink.
pub(crate) fn note(ui: &mut Ui, text: &str) -> egui::Response {
    let t = Tokens::get(ui.ctx());
    ui.label(egui::RichText::new(text).font(face(ui, theme::ui_font(12.5))).color(t.text_dim))
}

/// The width of a form's label column in a card `width` wide inside.
pub(crate) fn label_width(width: f32) -> f32 {
    (width * 0.36).clamp(96.0, 190.0)
}

/// A form row: `label` in the label column, the control `add` draws in the control column. `add`
/// gets the label's response to name its control by (`labelled_by`), and the control column's
/// width.
pub(crate) fn field<R>(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui, &egui::Response, f32) -> R) -> R {
    let width = ui.available_width();
    let label_width = label_width(width);
    let gap = 10.0;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let named = ui
            .allocate_ui_with_layout(vec2(label_width, ui.spacing().interact_size.y), Layout::left_to_right(Align::Center), |ui| {
                ui.set_min_width(label_width);
                ui.set_max_width(label_width);
                ui.add(egui::Label::new(label).wrap())
            })
            .inner;
        ui.add_space(gap);
        let control_width = (width - label_width - gap).max(80.0);
        ui.vertical(|ui| {
            ui.set_max_width(control_width);
            add(ui, &named, control_width)
        })
        .inner
    })
    .inner
}

/// A row of segments, one per label, the `shown` one on the soft accent with an accent edge: a
/// dialog's tabs. Each segment is named by its label, as a selectable label is. Returns the
/// segment picked this pass.
pub(crate) fn segments(ui: &mut Ui, salt: &str, labels: &[&str], shown: usize) -> Option<usize> {
    let t = Tokens::get(ui.ctx());
    let font = face(ui, theme::ui_font(13.5));
    let bold = face(ui, theme::ui_bold(13.5));
    let pad = 3.0;
    let widths: Vec<f32> = labels.iter().map(|l| ui.painter().layout_no_wrap((*l).to_owned(), bold.clone(), t.text).size().x + 24.0).collect();
    let natural: f32 = widths.iter().sum::<f32>() + 2.0 * pad;
    let width = ui.available_width().max(natural);
    let extra = (width - natural) / labels.len().max(1) as f32;
    let (rect, _) = ui.allocate_exact_size(vec2(width, 32.0), Sense::hover());
    let p = ui.painter().clone();
    p.rect_filled(rect, CornerRadius::same(9), t.desk);
    p.rect_stroke(rect, CornerRadius::same(9), Stroke::new(1.0, t.ribbon_border), StrokeKind::Inside);
    let mut x = rect.left() + pad;
    let mut picked = None;
    for (at, (label, w)) in labels.iter().zip(widths).enumerate() {
        let seg = Rect::from_min_size(pos2(x, rect.top() + pad), vec2(w + extra, rect.height() - 2.0 * pad));
        x += w + extra;
        let response = ui.interact(seg, ui.scope_id().with((salt, at)), Sense::click());
        let selected = at == shown;
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, *label));
        if selected {
            p.rect_filled(seg, CornerRadius::same(7), t.accent_soft);
            p.rect_stroke(seg, CornerRadius::same(7), Stroke::new(1.0, t.accent), StrokeKind::Inside);
        } else if response.hovered() {
            p.rect_filled(seg, CornerRadius::same(7), t.hover);
        }
        if response.has_focus() {
            p.rect_stroke(seg, CornerRadius::same(7), Stroke::new(2.0, t.accent), StrokeKind::Inside);
        }
        let (font, ink) = if selected { (bold.clone(), t.text) } else { (font.clone(), t.text_dim) };
        p.text(seg.center(), Align2::CENTER_CENTER, *label, font, ink);
        if response.clicked() && !selected {
            picked = Some(at);
        }
    }
    ui.add_space(8.0);
    picked
}

/// The header row of a list in a card: each column's title in the muted ink at its `x` offset
/// from the row's start, then the hairline under it.
pub(crate) fn list_header(ui: &mut Ui, columns: &[(&str, f32)]) {
    let t = Tokens::get(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
    for (title, x) in columns {
        ui.painter().text(pos2(rect.left() + x, rect.center().y), Align2::LEFT_CENTER, *title, face(ui, theme::ui_font(12.0)), t.text_dim);
    }
    ui.add_space(4.0);
    let side = f32::from(CARD_SIDE);
    let y = ui.cursor().top();
    ui.painter().hline(ui.max_rect().left() - side..=ui.max_rect().right() + side, y, Stroke::new(1.0, t.separator));
    ui.add_space(4.0);
}

/// The primary action's button: filled with the accent, at least [`BUTTON`] in size.
pub(crate) fn primary(ui: &mut Ui, enabled: bool, label: impl Into<String>) -> egui::Response {
    let t = Tokens::get(ui.ctx());
    ui.add_enabled(enabled, egui::Button::new(egui::RichText::new(label).color(t.on_accent)).fill(t.accent).min_size(BUTTON))
}

/// A footer button for an answer that loses something: filled red.
pub(crate) fn danger(ui: &mut Ui, label: impl Into<String>) -> egui::Response {
    let t = Tokens::get(ui.ctx());
    ui.add(egui::Button::new(egui::RichText::new(label).color(t.window)).fill(t.danger).min_size(BUTTON))
}

/// Any other footer button, at least [`BUTTON`] in size.
pub(crate) fn secondary(ui: &mut Ui, enabled: bool, label: impl Into<String>) -> egui::Response {
    ui.add_enabled(enabled, egui::Button::new(label.into()).min_size(BUTTON))
}

/// The footer, last in the dialog's body: a shaded band from edge to edge of the dialog, with
/// what `start` draws at its start (secondary actions) and what `end` draws at its end, laid out
/// from the end inwards (the primary action first, then Cancel).
pub(crate) fn footer(ui: &mut Ui, start: impl FnOnce(&mut Ui), end: impl FnOnce(&mut Ui)) {
    let t = Tokens::get(ui.ctx());
    ui.add_space(FOOTER_GAP);
    let top = ui.cursor().top();
    // Under the buttons, over the window's own fill: the band's shape is set once its height is known.
    let painter = ui.ctx().layer_painter(ui.layer_id());
    let band_shape = painter.add(Shape::Noop);
    let line_shape = painter.add(Shape::Noop);
    ui.add_space(FOOTER_PAD);
    let row = ui
        .horizontal(|ui| {
            ui.set_min_height(BUTTON.y);
            start(ui);
            ui.with_layout(Layout::right_to_left(Align::Center), end);
        })
        .response
        .rect;
    let Some(body) = ui.ctx().data(|d| d.get_temp::<Body>(body_id())) else { return };
    let band = Rect::from_min_max(
        pos2(body.left - body.margin.leftf() + 1.0, top),
        pos2(body.right + body.margin.rightf() - 1.0, row.bottom() + body.margin.bottomf() - 1.0),
    );
    let radius = ui.visuals().window_corner_radius.sw.saturating_sub(1);
    painter.set(band_shape, Shape::rect_filled(band, CornerRadius { nw: 0, ne: 0, sw: radius, se: radius }, t.desk));
    painter.set(line_shape, Shape::hline(band.x_range(), band.top(), Stroke::new(1.0, t.separator)));
}
