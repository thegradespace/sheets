//! The File page's side menu, a quiet rail: the canvas tone (one step darker than the page), a
//! divider on its inner edge, and the page shown marked by a panel-coloured row with an accent bar
//! at its start. Rows that act at once (Save, Close) look like the page rows. Every colour is a
//! theme token, and every text holds 4.5:1 on the rail in both themes.

use egui::{Align2, Color32, CornerRadius, Rect, Sense, Stroke, Ui, pos2, vec2};

use super::{NAV_W, Page};
use crate::icons::{self, Icon};
use crate::theme::{self, Tokens};

/// Height of a rail row.
const ROW_H: f32 = 38.0;
/// Width of the accent bar on the shown page's row.
const BAR_W: f32 = 3.0;
/// Inset of the rows from the rail's edges.
const INSET: f32 = 8.0;

/// The rail's colours, all theme tokens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct RailInk {
    /// The rail: the canvas tone, a step from the page's background.
    pub(super) fill: Color32,
    /// The line between the rail and the page.
    pub(super) divider: Color32,
    /// A row's name and icon.
    pub(super) item: Color32,
    /// The group heading ("This workbook").
    pub(super) heading: Color32,
    /// A row under the pointer.
    pub(super) hover: Color32,
    /// The shown page's row.
    pub(super) selected_fill: Color32,
    /// The shown page's name.
    pub(super) selected_text: Color32,
    /// The bar at the shown page's start.
    pub(super) bar: Color32,
}

impl RailInk {
    pub(super) fn of(t: &Tokens) -> RailInk {
        RailInk {
            fill: t.desk,
            divider: t.ribbon_border,
            item: t.text_dim,
            heading: t.text_dim,
            hover: t.pressed,
            selected_fill: t.ribbon,
            selected_text: t.text,
            bar: t.accent,
        }
    }
}

/// The rail's frame: the canvas tone, rows inset from its edges.
pub(super) fn frame(t: &Tokens) -> egui::Frame {
    egui::Frame::NONE.fill(RailInk::of(t).fill).inner_margin(egui::Margin { left: INSET as i8, right: INSET as i8, top: 10, bottom: 10 })
}

/// The divider on the rail's inner edge, painted over the rail's last column of pixels.
pub(super) fn divider(ui: &Ui, rail: Rect) {
    let ink = RailInk::of(&Tokens::get(ui.ctx()));
    ui.painter().vline(rail.right() - 0.5, rail.y_range(), Stroke::new(1.0, ink.divider));
}

/// Width of a row inside the rail.
pub(super) fn row_width() -> f32 {
    NAV_W - 2.0 * INSET
}

/// One rail row: the shown page in the panel colour with its accent bar and the normal text ink,
/// other rows in the muted ink with a hover fill. Returns the row's click response.
pub(super) fn item(ui: &mut Ui, icon: Option<Icon>, label: &str, selected: bool) -> egui::Response {
    let ink = RailInk::of(&Tokens::get(ui.ctx()));
    let (rect, resp) = ui.allocate_exact_size(vec2(row_width(), ROW_H), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, label));
    let p = ui.painter();
    let corners = CornerRadius::same(6);
    if selected {
        p.rect_filled(rect, corners, ink.selected_fill);
        let bar = Rect::from_min_max(rect.left_top(), pos2(rect.left() + BAR_W, rect.bottom()));
        p.rect_filled(bar, CornerRadius::same(1), ink.bar);
    } else if resp.hovered() {
        p.rect_filled(rect, corners, ink.hover);
    }
    let color = if selected { ink.selected_text } else { ink.item };
    if let Some(icon) = icon {
        icons::paint(p, Rect::from_center_size(pos2(rect.left() + 22.0, rect.center().y), vec2(17.0, 17.0)), icon, color);
    }
    // A row without an icon keeps the icon's room, so every name starts in one column.
    let font = if selected { theme::ui_bold(14.0) } else { theme::ui_font(14.0) };
    p.text(pos2(rect.left() + 42.0, rect.center().y), Align2::LEFT_CENTER, label, font, color);
    resp
}

/// The small capitals heading over a group of rows.
pub(super) fn group_heading(ui: &mut Ui, text: &str) {
    let ink = RailInk::of(&Tokens::get(ui.ctx()));
    let (rect, resp) = ui.allocate_exact_size(vec2(row_width(), ROW_H * 0.85), Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
    ui.painter().text(pos2(rect.left() + 12.0, rect.bottom() - 7.0), Align2::LEFT_BOTTOM, text.to_uppercase(), theme::ui_font(11.5), ink.heading);
}

/// The page rows' icons.
pub(super) fn page_icon(page: Page) -> Icon {
    match page {
        Page::Home => Icon::Home,
        Page::New => Icon::NewFile,
        Page::Open => Icon::OpenFolder,
        Page::Info => Icon::Info,
        Page::SaveAs => Icon::Save,
        Page::Print => Icon::Print,
        Page::Export => Icon::Share,
        Page::Options => Icon::Settings,
        Page::Account => Icon::Account,
    }
}
