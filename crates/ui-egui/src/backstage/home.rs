//! File › Home: a greeting, a card to carry on with the last workbook, the new-workbook templates
//! as larger page pictures, and the recent workbooks in a bordered card.

use egui::{Align2, CornerRadius, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::json;

use super::{Backstage, CONTENT_W, Modified, Outcome, Page, age, recent_list, section, split_path};
use crate::SheetApp;
use crate::i18n::Language;
use crate::icons::{self, Icon};
use crate::theme::{self, Tokens};

/// Corner radius of Home's cards.
pub(super) const CARD_RADIUS: u8 = 8;

/// The greeting for an hour of the local clock (0 to 23).
pub(super) fn greeting_for(hour: u8) -> &'static str {
    match hour {
        0..=11 => "Good morning",
        12..=17 => "Good afternoon",
        _ => "Good evening",
    }
}

/// Home's heading: the greeting for the local time of day.
pub(super) fn greeting() -> &'static str {
    let now = (crate::now_ms() / 1000.0).floor();
    let hour = craft_i18n::DateTime::from_unix(now as i64, craft_i18n::TimeZone::Local).hour;
    greeting_for(hour)
}

/// The folder a file is in, as Home shows it: its last two folders, the nearer last
/// ("Documents › Budgets"). A folder in the home folder is named from there ("Desktop"), so the
/// user's own folder name never stands in for it.
pub(super) fn short_folder(path: &str) -> String {
    short_folder_under(path, home_folder().as_deref())
}

/// The user's home folder; `None` on the web, or where the system names none.
fn home_folder() -> Option<std::path::PathBuf> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).filter(|home| !home.is_empty()).map(std::path::PathBuf::from)
    }
    #[cfg(target_arch = "wasm32")]
    None
}

/// [`short_folder`] with `home` as the home folder.
fn short_folder_under(path: &str, home: Option<&std::path::Path>) -> String {
    let Some(parent) = std::path::Path::new(path).parent() else { return String::new() };
    let named = |p: &std::path::Path| -> Vec<String> {
        p.components().filter(|c| matches!(c, std::path::Component::Normal(_))).filter_map(|c| c.as_os_str().to_str().map(str::to_owned)).collect()
    };
    let names = match home.and_then(|home| parent.strip_prefix(home).ok()) {
        Some(inside) if inside.as_os_str().is_empty() => return "Home folder".to_owned(),
        Some(inside) => named(inside),
        None => named(parent),
    };
    let from = names.len().saturating_sub(2);
    names.get(from..).unwrap_or_default().join(" › ")
}

/// A card's surface: the panel colour with the theme's border round it.
pub(super) fn card_frame(t: &Tokens) -> egui::Frame {
    egui::Frame::NONE
        .fill(t.ribbon)
        .stroke(Stroke::new(1.0, t.ribbon_border))
        .corner_radius(CornerRadius::same(CARD_RADIUS))
        .inner_margin(egui::Margin::same(16))
}

/// A filled accent button painted at `rect`, named `name` for assistive technology.
fn primary_button(ui: &mut Ui, rect: Rect, id: egui::Id, text: &str, name: &str) -> egui::Response {
    let t = Tokens::get(ui.ctx());
    let resp = ui.interact(rect, id, Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(6), if resp.hovered() { t.accent_dark } else { t.accent });
    if resp.has_focus() {
        p.rect_stroke(rect.expand(2.0), CornerRadius::same(8), Stroke::new(2.0, t.accent), StrokeKind::Outside);
    }
    p.text(rect.center(), Align2::CENTER_CENTER, text, theme::ui_bold(13.5), t.on_accent);
    resp
}

/// "Carry on where you left off": the last workbook's icon, name, when it was changed and its
/// folder, with Open at the card's end. The button is named with the file, so it is told apart
/// from the rail's Open.
fn carry_on(app: &mut SheetApp, ui: &mut Ui, path: &str, modified: Option<Modified>, out: &mut Outcome) {
    let t = Tokens::get(ui.ctx());
    let lang = app.ui.language;
    let width = ui.available_width().min(CONTENT_W);
    let (rect, _) = ui.allocate_exact_size(vec2(width, 84.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(CARD_RADIUS), t.ribbon);
    p.rect_stroke(rect, CornerRadius::same(CARD_RADIUS), Stroke::new(1.0, t.ribbon_border), StrokeKind::Inside);
    icons::paint(p, Rect::from_center_size(pos2(rect.left() + 36.0, rect.center().y), vec2(30.0, 30.0)), Icon::Book, t.text);
    let (name, _) = split_path(path);
    let button = Rect::from_center_size(pos2(rect.right() - 16.0 - 44.0, rect.center().y), vec2(88.0, 34.0));
    let text_x = rect.left() + 68.0;
    let clip = Rect::from_min_max(rect.min, pos2(button.left() - 12.0, rect.bottom())).intersect(p.clip_rect());
    let text = p.with_clip_rect(clip);
    text.text(pos2(text_x, rect.top() + 20.0), Align2::LEFT_CENTER, lang.tr("Carry on where you left off"), theme::ui_font(12.0), t.text_dim);
    text.text(pos2(text_x, rect.center().y), Align2::LEFT_CENTER, &name, theme::ui_bold(16.0), t.text);
    let folder = short_folder(path);
    let line = match modified {
        Some(Modified::At(seconds)) => {
            let ago = age(lang, crate::now_ms() / 1000.0 - seconds);
            lang.tr("Edited {age} · {folder}").replace("{age}", &lowercase_first(lang, &ago)).replace("{folder}", &folder)
        }
        _ => folder,
    };
    text.text(pos2(text_x, rect.bottom() - 20.0), Align2::LEFT_CENTER, line, theme::ui_font(12.5), t.text_dim);
    let named = lang.tr("Open {name}").replace("{name}", &name);
    let resp = primary_button(ui, button, ui.make_persistent_id("backstage_carry_on"), lang.tr("Open"), &named).on_hover_text(path);
    if resp.clicked() {
        app.open_path(path);
        if app.session.active().and_then(|d| d.path.as_deref()) == Some(path) {
            out.close = true;
        }
    }
}

/// "Just now" reads "Edited just now" in English; other languages keep their own capitals.
fn lowercase_first(lang: Language, words: &str) -> String {
    if lang != Language::En {
        return words.to_owned();
    }
    let mut chars = words.chars();
    chars.next().map_or_else(String::new, |first| first.to_lowercase().chain(chars).collect())
}

/// Width and height of a new-workbook card.
const TILE: egui::Vec2 = vec2(172.0, 206.0);

/// A new-workbook card: a page picture of a small sheet over its name, in a bordered card.
pub(super) fn tile(ui: &mut Ui, label: &str, sample: Option<usize>) -> egui::Response {
    let t = Tokens::get(ui.ctx());
    let (rect, resp) = ui.allocate_exact_size(TILE, Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(CARD_RADIUS), t.ribbon);
    let edge = if resp.hovered() || resp.has_focus() { Stroke::new(2.0, t.accent) } else { Stroke::new(1.0, t.ribbon_border) };
    // The page: white in both themes, as the sheet is.
    let thumb = Rect::from_min_size(rect.min + vec2(10.0, 10.0), vec2(rect.width() - 20.0, 150.0));
    p.rect_filled(thumb, 3.0, t.grid_bg);
    p.rect_stroke(thumb, 3.0, Stroke::new(1.0, t.gridline), StrokeKind::Inside);
    let inner = thumb.shrink(10.0);
    let (rows, cols) = (10, 4);
    let (rh, cw) = (inner.height() / rows as f32, inner.width() / cols as f32);
    let light = Tokens::light();
    if let Some(i) = sample {
        // A header band and a few "values" so each sample reads differently from a blank book.
        p.rect_filled(Rect::from_min_size(inner.min, vec2(inner.width(), rh)), 0.0, light.accent_soft);
        for r in 1..rows {
            let len = ((r * (i + 2) * 7 + i * 3) % 10) as f32 / 10.0;
            let bar = Rect::from_min_size(
                pos2(inner.left() + cw + 3.0, inner.top() + r as f32 * rh + 3.0),
                vec2((cw * 3.0 - 6.0) * (0.25 + 0.75 * len), rh - 6.0),
            );
            p.rect_filled(bar, 1.0, light.accent.gamma_multiply(0.7));
        }
    }
    for r in 0..=rows {
        let y = inner.top() + r as f32 * rh;
        p.line_segment([pos2(inner.left(), y), pos2(inner.right(), y)], Stroke::new(1.0, t.gridline));
    }
    for c in 0..=cols {
        let x = inner.left() + c as f32 * cw;
        p.line_segment([pos2(x, inner.top()), pos2(x, inner.bottom())], Stroke::new(1.0, t.gridline));
    }
    p.rect_stroke(rect, CornerRadius::same(CARD_RADIUS), edge, StrokeKind::Inside);
    let galley = p.layout(label.to_string(), theme::ui_bold(13.0), t.text, rect.width() - 20.0);
    let label_y = thumb.bottom() + (rect.bottom() - thumb.bottom() - galley.size().y) / 2.0;
    p.galley(pos2(rect.left() + 10.0, label_y), galley, t.text);
    resp
}

/// Blank workbook and the built-in samples, as cards.
pub(super) fn new_tiles(app: &mut SheetApp, ui: &mut Ui, out: &mut Outcome) {
    let lang = app.ui.language;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(16.0, 16.0);
        if tile(ui, lang.tr("Blank workbook"), None).clicked() {
            app.run_or_alert("file.new", json!({}));
            out.close = true;
        }
        for (i, (name, title)) in gridcraft_engine::sample::SAMPLES.iter().enumerate() {
            if tile(ui, title, Some(i)).clicked() {
                app.run_or_alert("file.new", json!({"sample": name}));
                out.close = true;
            }
        }
    });
}

/// How many recent workbooks Home lists before "More workbooks".
const HOME_RECENT: usize = 8;

/// Home: the carry-on card for the last workbook, the templates, then the recent workbooks.
pub(super) fn home(app: &mut SheetApp, ui: &mut Ui, bs: &mut Backstage, out: &mut Outcome) {
    let lang = app.ui.language;
    if let Some(last) = app.ui.recent.first().cloned() {
        let modified = bs.recent.known(ui.ctx(), &app.ui.recent).get(&last).copied();
        carry_on(app, ui, &last, modified, out);
        ui.add_space(28.0);
    }
    section(ui, lang, "Start something new");
    new_tiles(app, ui, out);
    ui.add_space(28.0);
    recent_list(app, ui, bs, out, HOME_RECENT);
    if app.ui.recent.len() > HOME_RECENT {
        ui.add_space(8.0);
        if ui.link(lang.tr("More workbooks")).clicked() {
            out.page = Some(Page::Open);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{greeting_for, lowercase_first, short_folder_under};
    use crate::i18n::Language;
    use std::path::Path;

    /// A recent workbook's folder is its last two folders, named from the home folder when it is
    /// inside it, never the whole path.
    #[test]
    fn a_recent_folder_is_short() {
        let home = Some(Path::new("/Users/sam"));
        assert_eq!(short_folder_under("/Users/sam/Desktop/budget.xlsx", home), "Desktop");
        assert_eq!(short_folder_under("/Users/sam/Documents/Money/2026/budget.xlsx", home), "Money › 2026");
        assert_eq!(short_folder_under("/Users/sam/Documents/budget.xlsx", home), "Documents");
        assert_eq!(short_folder_under("/Volumes/Work/Clients/Acme/sales.xlsx", home), "Clients › Acme");
        assert_eq!(short_folder_under("/tmp/alpha.xlsx", home), "tmp");
        assert_eq!(short_folder_under("/Users/sam/budget.xlsx", home), "Home folder");
        assert_eq!(short_folder_under("budget.xlsx", home), "");
        assert_eq!(short_folder_under("/Users/sam/Desktop/budget.xlsx", None), "sam › Desktop");
    }

    #[test]
    fn the_greeting_follows_the_time_of_day() {
        assert_eq!(greeting_for(0), "Good morning");
        assert_eq!(greeting_for(11), "Good morning");
        assert_eq!(greeting_for(12), "Good afternoon");
        assert_eq!(greeting_for(17), "Good afternoon");
        assert_eq!(greeting_for(18), "Good evening");
        assert_eq!(greeting_for(23), "Good evening");
    }

    #[test]
    fn an_age_reads_inside_a_sentence() {
        assert_eq!(lowercase_first(Language::En, "Just now"), "just now");
        assert_eq!(lowercase_first(Language::En, "2 days ago"), "2 days ago");
        assert_eq!(lowercase_first(Language::De, "Gestern"), "Gestern");
    }
}
