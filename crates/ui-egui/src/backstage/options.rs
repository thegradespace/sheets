//! File › Options as settings in cards, after Gradespace Write's page: an inner column with the
//! title, a search field and the page list (an icon per page, the shown page on the soft accent),
//! and beside it the shown page: its title, a line saying what it holds, Reset this page, and each
//! group as a heading over a rounded card of rows. A row has its label (and a muted help line) at
//! the start and its control at the end: a switch for an on/off setting, segments for a short choice
//! of up to three, a drop-down for longer lists, and a text field for a number.
//!
//! Every setting is the one the old page had, changed through the same command:
//! General (display theme, interface language, Show formula bar, Highlight the active cell's row),
//! Formulas (calculation mode, iterative calculation and its limits; saved with the workbook),
//! Editing (AutoComplete), Save (autosave) and Advanced (this workbook's scroll bars and sheet
//! tabs). Formulas and Advanced belong to a workbook, so they are dimmed when none is open.
//!
//! Search follows the framework's rule (`craft_i18n::matcher`, case and accents ignored in the
//! interface's language): a page is listed when its title or one of its rows matches; a page whose
//! title matches shows all its rows, any other only the matching ones. The page picked is kept
//! while the search hides it. Edits are collected while drawing and run afterwards.

use craft_i18n::Folder;
use craft_i18n::matcher::Matcher;
use egui::{Align, Align2, Color32, CornerRadius, Key, Layout, Modifiers, Rect, RichText, Sense, Stroke, StrokeKind, Ui, UiBuilder, pos2, vec2};
use gridcraft_engine::core::{Region, region};
use gridcraft_engine::model::{CalcMode, CalcSettings, WorkbookView};
use serde_json::json;

use crate::SheetApp;
use crate::i18n::{self, Language};
use crate::icons::{self, Icon};
use crate::theme::{self, Tokens};

/// The inner column's width: the title, the search field and the page list.
const COLUMN: f32 = 230.0;
/// The widest the shown page's cards grow, so a row's label and its control stay within one glance.
const CONTENT_MOST: f32 = 860.0;
/// A card's corner radius.
const CARD_RADIUS: u8 = 12;
/// The room between a card's edge and its rows' text.
const ROW_SIDE: i8 = 18;
/// The room above and below a row's text.
const ROW_PAD: f32 = 13.0;
/// The least height of a row.
const ROW_MIN: f32 = 52.0;
/// The share of a row's width its label and help take.
const LABEL_SHARE: f32 = 0.62;

/// A page of File › Options.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum OptionsPage {
    #[default]
    General,
    Region,
    Formulas,
    Editing,
    Save,
    Advanced,
}

impl OptionsPage {
    pub const ALL: [OptionsPage; 6] =
        [OptionsPage::General, OptionsPage::Region, OptionsPage::Formulas, OptionsPage::Editing, OptionsPage::Save, OptionsPage::Advanced];

    /// The page's name, as a catalog key.
    pub fn title(self) -> &'static str {
        match self {
            OptionsPage::General => "Options|General",
            OptionsPage::Region => "Region",
            OptionsPage::Formulas => "Formulas",
            OptionsPage::Editing => "Options|Editing",
            OptionsPage::Save => "Options|Save",
            OptionsPage::Advanced => "Advanced",
        }
    }

    /// The line under the page's title saying what it holds.
    fn description(self) -> &'static str {
        match self {
            OptionsPage::General => "Theme, language and what the window shows.",
            OptionsPage::Region => "New workbooks follow your computer. Change it here for this app.",
            OptionsPage::Formulas => "How and when this workbook calculates.",
            OptionsPage::Editing => "What happens as you type in cells.",
            OptionsPage::Save => "When workbooks are saved.",
            OptionsPage::Advanced => "Scroll bars and sheet tabs for this workbook.",
        }
    }

    fn icon(self) -> Icon {
        match self {
            OptionsPage::General => Icon::Validation,
            OptionsPage::Region => Icon::Calendar,
            OptionsPage::Formulas => Icon::Function,
            OptionsPage::Editing => Icon::Pen,
            OptionsPage::Save => Icon::Save,
            OptionsPage::Advanced => Icon::Slider,
        }
    }

    /// Whether the page holds the active workbook's settings.
    fn needs_workbook(self) -> bool {
        matches!(self, OptionsPage::Formulas | OptionsPage::Advanced)
    }
}

/// The page's UI state: the page picked and the search text. Never saved.
#[derive(Clone, Debug, Default)]
pub struct OptionsState {
    pub page: OptionsPage,
    pub search: String,
}

/// A setting a row edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Setting {
    Theme,
    Language,
    Region,
    WorkbookRegion,
    FormulaBar,
    HighlightRow,
    AutoComplete,
    AutoSave,
    CalcMode,
    Iterative,
    MaxIterations,
    MaxChange,
    HorizontalScroll,
    VerticalScroll,
    SheetTabs,
}

/// A row's control and its current value.
#[derive(Clone, Debug, PartialEq)]
enum Control {
    Switch(bool),
    /// A short choice of up to three: (value, shown label), and the value chosen.
    Segments {
        value: &'static str,
        options: Vec<(&'static str, String)>,
    },
    /// A longer choice: (value, shown label), and the value chosen.
    Dropdown {
        value: String,
        options: Vec<(String, String)>,
    },
    /// A number typed in a field and committed with Enter or by leaving it.
    Number(String),
}

/// One row of a card.
#[derive(Clone, Debug)]
struct Row {
    setting: Setting,
    /// The label in the interface's language; also the control's accessible name.
    label: String,
    /// The label's catalog key, matched by the search as well.
    key: &'static str,
    help: Option<String>,
    enabled: bool,
    control: Control,
}

/// A group of rows under a heading.
#[derive(Clone, Debug)]
struct Group {
    title: String,
    rows: Vec<Row>,
}

/// A page and its groups as they stand.
#[derive(Clone, Debug)]
struct PageSpec {
    page: OptionsPage,
    title: String,
    groups: Vec<Group>,
    footnote: Option<String>,
}

/// What a pass asked for, run once the page is drawn.
#[derive(Clone, Debug, PartialEq)]
enum Edit {
    Bool(Setting, bool),
    Choice(Setting, String),
    Text(Setting, String),
    Reset(OptionsPage),
}

fn row(lang: Language, setting: Setting, key: &'static str, help: Option<&'static str>, control: Control) -> Row {
    Row { setting, label: lang.tr(key).to_owned(), key, help: help.map(|h| lang.tr(h).to_owned()), enabled: true, control }
}

/// The calculation mode as `formulas.calculationOptions` names it, with its label.
const CALC_MODES: [(CalcMode, &str, &str); 3] = [
    (CalcMode::Automatic, "automatic", "Automatic"),
    (CalcMode::AutomaticExceptTables, "automaticExceptTables", "Automatic Except for Data Tables"),
    (CalcMode::Manual, "manual", "Manual"),
];

fn calc_mode_id(mode: CalcMode) -> &'static str {
    CALC_MODES.iter().find(|(m, _, _)| *m == mode).map_or("automatic", |(_, id, _)| id)
}

/// Every page with its rows as the app stands. Pages of a workbook have no rows without one.
fn pages(app: &SheetApp) -> Vec<PageSpec> {
    let lang = app.ui.language;
    let workbook = app.session.active().map(|d| (d.wb.calc.clone(), d.wb.view));
    OptionsPage::ALL
        .into_iter()
        .map(|page| {
            let mut footnote = None;
            let groups = match page {
                OptionsPage::General => {
                    let theme = Control::Segments {
                        value: app.ui.theme_mode(),
                        options: [("system", "System"), ("light", "Light"), ("dark", "Dark")].map(|(v, l)| (v, lang.tr(l).to_owned())).to_vec(),
                    };
                    let language = Control::Dropdown {
                        value: lang.code().to_owned(),
                        options: i18n::Language::for_picker().into_iter().map(|l| (l.code().to_owned(), l.name().to_owned())).collect(),
                    };
                    vec![
                        Group {
                            title: lang.tr("Appearance").to_owned(),
                            rows: vec![
                                row(lang, Setting::Theme, "Display theme", Some("System follows your computer's light or dark setting."), theme),
                                row(lang, Setting::Language, "Interface language", None, language),
                            ],
                        },
                        Group {
                            title: lang.tr("Window").to_owned(),
                            rows: vec![
                                row(lang, Setting::FormulaBar, "Show formula bar", None, Control::Switch(app.session.prefs.formula_bar)),
                                row(
                                    lang,
                                    Setting::HighlightRow,
                                    "Highlight the active cell's row",
                                    Some("Tints the whole row of the selected cell, so it is easy to follow across the sheet."),
                                    Control::Switch(app.ui.highlight_active_row),
                                ),
                            ],
                        },
                    ]
                }
                OptionsPage::Region => region_rows(app),
                OptionsPage::Formulas => match &workbook {
                    Some((calc, _)) => {
                        footnote = Some(lang.tr("Calculation settings are saved with the workbook.").to_owned());
                        let mode = Control::Dropdown {
                            value: calc_mode_id(calc.mode).to_owned(),
                            options: CALC_MODES.iter().map(|(_, id, label)| ((*id).to_owned(), lang.tr(label).to_owned())).collect(),
                        };
                        let mut iterations =
                            row(lang, Setting::MaxIterations, "Maximum Iterations:", None, Control::Number(calc.max_iterations.to_string()));
                        let mut change = row(lang, Setting::MaxChange, "Maximum Change:", None, Control::Number(calc.max_change.to_string()));
                        // As in Excel, the limits apply only while iteration is on.
                        iterations.enabled = calc.iterative;
                        change.enabled = calc.iterative;
                        vec![
                            Group {
                                title: lang.tr("Calculation options").to_owned(),
                                rows: vec![row(lang, Setting::CalcMode, "Workbook calculation", None, mode)],
                            },
                            Group {
                                title: lang.tr("Iterative calculation").to_owned(),
                                rows: vec![
                                    row(
                                        lang,
                                        Setting::Iterative,
                                        "Enable iterative calculation",
                                        Some("Lets formulas that refer to themselves settle by repeating the calculation."),
                                        Control::Switch(calc.iterative),
                                    ),
                                    iterations,
                                    change,
                                ],
                            },
                        ]
                    }
                    None => vec![],
                },
                OptionsPage::Editing => vec![Group {
                    title: lang.tr("Editing options").to_owned(),
                    rows: vec![row(
                        lang,
                        Setting::AutoComplete,
                        "Enable AutoComplete for cell values",
                        Some("Completes what you type from entries already in the column."),
                        Control::Switch(app.ui.autocomplete),
                    )],
                }],
                OptionsPage::Save => vec![Group {
                    title: lang.tr("Save workbooks").to_owned(),
                    rows: vec![row(
                        lang,
                        Setting::AutoSave,
                        "Save .xlsx workbooks automatically after every change",
                        None,
                        Control::Switch(app.ui.autosave),
                    )],
                }],
                OptionsPage::Advanced => match &workbook {
                    Some((_, view)) => vec![Group {
                        // Excel's Advanced › Display options for this workbook: saved with the workbook (#3101).
                        title: lang.tr("Display options for this workbook").to_owned(),
                        rows: vec![
                            row(lang, Setting::HorizontalScroll, "Show horizontal scroll bar", None, Control::Switch(view.show_horizontal_scroll)),
                            row(lang, Setting::VerticalScroll, "Show vertical scroll bar", None, Control::Switch(view.show_vertical_scroll)),
                            row(lang, Setting::SheetTabs, "Show sheet tabs", None, Control::Switch(view.show_sheet_tabs)),
                        ],
                    }],
                    None => vec![],
                },
            };
            PageSpec { page, title: lang.tr(page.title()).to_owned(), groups, footnote }
        })
        .collect()
}

/// The country of a region as the lists show it (`United Kingdom`).
fn country(r: &Region) -> &'static str {
    r.name.split_once('(').map_or(r.name, |(_, c)| c.trim_end_matches(')'))
}

/// The Region page: the app's own region, and the open workbook's.
fn region_rows(app: &SheetApp) -> Vec<Group> {
    let lang = app.ui.language;
    // Each list starts with what it follows when nothing is chosen, and says what that is now.
    let list = |value: Option<&str>, first: &str, follows: &Region| Control::Dropdown {
        value: value.unwrap_or("system").to_owned(),
        options: std::iter::once(("system".to_owned(), lang.tr(first).replace("{country}", country(follows))))
            .chain(region::offered().iter().map(|r| (r.tag.to_owned(), country(r).to_owned())))
            .collect(),
    };
    let system = app.system_region.unwrap_or(region::find("en-US").unwrap_or(region::default_region()));
    let here = region::default_region();
    let mut money =
        row(lang, Setting::Region, "Dates, money and paper", None, list(app.ui.region.as_deref(), "Same as this computer ({country})", system));
    // An example in the region's own hand.
    let sample = |v: f64, code: &str| {
        let format = gridcraft_engine::display::number_format(here.shown_format(code));
        gridcraft_engine::numfmt::format_value(&gridcraft_engine::core::Value::Number(v), &format, gridcraft_engine::core::DateSystem::D1900).text
    };
    // 3 April 2026.
    money.help = Some(format!("{}, {}, {}", sample(46115.0, "m/d/yyyy"), sample(1234.5, here.currency_format), here.paper()));
    let mut groups = vec![Group { title: lang.tr("This app").to_owned(), rows: vec![money] }];
    if let Some(d) = app.session.active() {
        let own = list(d.wb.own_region.map(|r| r.tag), "Same as this app ({country})", here);
        let help = Some("Travels with the file, so it reads the same on another computer.");
        groups.push(Group {
            title: lang.tr("This workbook").to_owned(),
            rows: vec![row(lang, Setting::WorkbookRegion, "Region of this workbook", help, own)],
        });
    }
    groups
}

/// Whether `text` holds the matcher's query; an empty query matches everything.
fn hit(matcher: &Matcher, text: &str) -> bool {
    matcher.is_empty() || matcher.score(text).is_some()
}

fn row_matches(matcher: &Matcher, row: &Row) -> bool {
    hit(matcher, &row.label) || hit(matcher, row.key) || row.help.as_deref().is_some_and(|h| hit(matcher, h))
}

/// A page the list shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Listed {
    /// Its place in the pages.
    index: usize,
    /// Drawn dimmed: it has no rows (a workbook's page with none open).
    dimmed: bool,
    /// The title matched (or there is no query): every row shows.
    all_rows: bool,
}

/// The pages listed for the matcher's query (the framework's rule).
fn list_pages(pages: &[PageSpec], matcher: &Matcher) -> Vec<Listed> {
    pages
        .iter()
        .enumerate()
        .filter_map(|(index, page)| {
            let title = hit(matcher, &page.title) || hit(matcher, page.page.title());
            let any_row = page.groups.iter().flat_map(|g| &g.rows).any(|r| row_matches(matcher, r));
            let has_rows = page.groups.iter().any(|g| !g.rows.is_empty());
            (matcher.is_empty() || title || any_row).then_some(Listed { index, dimmed: !has_rows, all_rows: title })
        })
        .collect()
}

/// The page to show, cut to the rows the search keeps: the page picked if listed, else the first.
fn shown_page(pages: &[PageSpec], listed: &[Listed], matcher: &Matcher, picked: OptionsPage) -> Option<PageSpec> {
    let at = listed.iter().find(|l| pages[l.index].page == picked).or(listed.first())?;
    let mut page = pages[at.index].clone();
    if !at.all_rows {
        for group in &mut page.groups {
            group.rows.retain(|r| row_matches(matcher, r));
        }
        page.groups.retain(|g| !g.rows.is_empty());
    }
    Some(page)
}

/// Draws File › Options and runs what it asked for.
pub(super) fn options(app: &mut SheetApp, ui: &mut Ui, state: &mut OptionsState) {
    let t = Tokens::get(ui.ctx());
    let lang = app.ui.language;
    let all = pages(app);
    let query = state.search.trim().to_owned();
    let matcher = Matcher::new(&Folder::new(lang.code()), &query);
    let listed = list_pages(&all, &matcher);
    let shown = shown_page(&all, &listed, &matcher, state.page);
    let mut edits = Vec::new();

    let room = ui.available_rect_before_wrap();
    let column = Rect::from_min_size(room.min, vec2(COLUMN, room.height()));
    ui.painter().vline(column.right() - 0.5, column.y_range(), Stroke::new(1.0, t.ribbon_border));
    let inner = Rect::from_min_max(pos2(column.left() + 16.0, column.top() + 26.0), pos2(column.right() - 16.0, column.bottom() - 16.0));
    let mut col = ui.new_child(UiBuilder::new().id_salt("options_column").max_rect(inner).layout(Layout::top_down(Align::Min)));
    col.label(RichText::new(lang.tr("Options")).font(theme::ui_font(28.0)).color(t.text));
    col.add_space(16.0);
    search_field(&mut col, &t, lang, &mut state.search);
    col.add_space(14.0);
    col.spacing_mut().item_spacing.y = 2.0;
    for l in &listed {
        let page = &all[l.index];
        let selected = shown.as_ref().is_some_and(|s| s.page == page.page);
        if page_item(&mut col, &t, page.page.icon(), &page.title, selected, l.dimmed).clicked() {
            state.page = page.page;
        }
    }

    let content = Rect::from_min_max(pos2(column.right(), room.top()), room.max);
    let mut right = ui.new_child(UiBuilder::new().id_salt("options_content").max_rect(content).layout(Layout::top_down(Align::Min)));
    egui::ScrollArea::vertical().id_salt("options_scroll").auto_shrink([false, false]).show(&mut right, |ui| {
        egui::Frame::NONE.inner_margin(egui::Margin { left: 44, right: 32, top: 30, bottom: 32 }).show(ui, |ui| {
            let width = ui.available_width().min(CONTENT_MOST);
            ui.set_width(width);
            match &shown {
                Some(page) => show_page(ui, &t, lang, page, !query.is_empty(), &mut edits),
                None => {
                    ui.label(RichText::new(lang.tr("No settings match your search.")).font(theme::ui_font(14.0)).color(t.text_dim));
                }
            }
        });
    });
    ui.advance_cursor_after_rect(room);

    for edit in edits {
        apply(app, ui, edit);
    }
}

/// The search field with its magnifier, named for assistive technology.
fn search_field(ui: &mut Ui, t: &Tokens, lang: Language, search: &mut String) {
    let id = egui::Id::unique("options_search");
    let response = ui.add(
        egui::TextEdit::singleline(search)
            .id(id)
            .hint_text(lang.tr("Search"))
            .font(theme::ui_font(14.0))
            .desired_width(f32::INFINITY)
            .margin(egui::Margin { left: 30, right: 8, top: 6, bottom: 6 }),
    );
    let glass = Rect::from_center_size(pos2(response.rect.left() + 16.0, response.rect.center().y), vec2(15.0, 15.0));
    icons::paint(ui.painter(), glass, Icon::Search, t.text_dim);
    ui.ctx().accesskit_node_builder(id, |node| node.set_label(lang.tr("Search options")));
}

/// A page in the list: its icon and name, the shown page on the soft accent with its icon in the
/// accent; a page with nothing to show (a workbook's page with none open) in the faint ink.
fn page_item(ui: &mut Ui, t: &Tokens, icon: Icon, title: &str, selected: bool, dimmed: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListItem, true, selected, title));
    let p = ui.painter();
    let corners = CornerRadius::same(8);
    if selected {
        p.rect_filled(rect, corners, t.accent_soft);
    } else if response.hovered() {
        p.rect_filled(rect, corners, t.hover);
    }
    if response.has_focus() {
        p.rect_stroke(rect, corners, Stroke::new(2.0, t.accent), StrokeKind::Inside);
    }
    let ink = match (selected, dimmed) {
        (true, _) => t.text,
        (false, true) => t.text_disabled,
        (false, false) => t.text_dim,
    };
    let icon_rect = Rect::from_center_size(pos2(rect.left() + 20.0, rect.center().y), vec2(16.0, 16.0));
    icons::paint(p, icon_rect, icon, if selected { t.accent } else { ink });
    let font = if selected { theme::ui_bold(14.0) } else { theme::ui_font(14.0) };
    p.text(pos2(rect.left() + 40.0, rect.center().y), Align2::LEFT_CENTER, title, font, ink);
    response
}

/// The page's title, its description and Reset this page, then its groups as cards.
fn show_page(ui: &mut Ui, t: &Tokens, lang: Language, page: &PageSpec, searching: bool, edits: &mut Vec<Edit>) {
    let width = ui.available_width();
    let top = ui.cursor().top();
    let left = ui.max_rect().left();
    ui.spacing_mut().item_spacing.y = 4.0;
    ui.label(RichText::new(&page.title).font(theme::heading(20.0)).color(t.text));
    ui.label(RichText::new(lang.tr(page.page.description())).font(theme::ui_font(13.5)).color(t.text_dim));
    let has_rows = page.groups.iter().any(|g| !g.rows.is_empty());
    if has_rows && !searching {
        let text = lang.tr("Reset this page");
        let galley = ui.painter().layout_no_wrap(text.to_owned(), theme::ui_font(13.5), t.accent);
        let rect = Rect::from_min_size(pos2(left + width - galley.size().x - 4.0, top + 4.0), galley.size() + vec2(4.0, 4.0));
        let response = ui.interact(rect, ui.scope_id().with("options_reset"), Sense::click());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
        let ink = if response.hovered() { t.accent_dark } else { t.accent };
        let p = ui.painter();
        p.galley(rect.min + vec2(2.0, 2.0), galley, ink);
        if response.hovered() || response.has_focus() {
            p.hline(rect.left() + 2.0..=rect.right() - 2.0, rect.bottom() - 1.0, Stroke::new(1.0, ink));
        }
        if response.clicked() {
            edits.push(Edit::Reset(page.page));
        }
    }
    if !has_rows && !searching && page.page.needs_workbook() {
        ui.add_space(22.0);
        ui.label(RichText::new(lang.tr("Open a workbook to change these settings.")).font(theme::ui_font(14.0)).color(t.text_dim));
    }
    for group in &page.groups {
        ui.add_space(22.0);
        ui.label(RichText::new(&group.title).font(theme::ui_bold(14.0)).color(t.text));
        ui.add_space(6.0);
        card(ui, t, &group.rows, edits);
    }
    if let Some(note) = &page.footnote {
        ui.add_space(14.0);
        ui.label(RichText::new(note).font(theme::ui_font(12.5)).color(t.text_dim));
    }
}

/// One group's rows in a rounded card, hairlines between them.
fn card(ui: &mut Ui, t: &Tokens, rows: &[Row], edits: &mut Vec<Edit>) {
    egui::Frame::NONE
        .fill(t.ribbon)
        .stroke(Stroke::new(1.0, t.ribbon_border))
        .corner_radius(CornerRadius::same(CARD_RADIUS))
        .inner_margin(egui::Margin::symmetric(ROW_SIDE, 0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            for (n, row) in rows.iter().enumerate() {
                if n > 0 {
                    let y = ui.cursor().top();
                    let side = f32::from(ROW_SIDE) - 1.0;
                    ui.painter().hline(ui.max_rect().left() - side..=ui.max_rect().right() + side, y, Stroke::new(1.0, t.separator));
                }
                show_row(ui, t, row, edits);
            }
        });
}

/// A row's label as the card shows it: without the colon a form's field label ends with.
fn visible_label(label: &str) -> &str {
    let trimmed = label.trim_end();
    trimmed.strip_suffix(':').or_else(|| trimmed.strip_suffix('：')).unwrap_or(trimmed).trim_end()
}

/// One row: the label and help at the start, the control at the end, centred on each other.
fn show_row(ui: &mut Ui, t: &Tokens, row: &Row, edits: &mut Vec<Edit>) {
    let width = ui.available_width();
    let label_width = width * LABEL_SHARE;
    let ink = if row.enabled { t.text } else { t.text_disabled };
    let label = ui.painter().layout(visible_label(&row.label).to_owned(), theme::ui_font(14.0), ink, label_width);
    let help = row.help.as_ref().map(|h| ui.painter().layout(h.clone(), theme::ui_font(12.5), t.text_dim, label_width));
    let text_height = label.size().y + help.as_ref().map_or(0.0, |h| h.size().y + 3.0);
    let (rect, _) = ui.allocate_exact_size(vec2(width, (text_height + 2.0 * ROW_PAD).max(ROW_MIN)), Sense::hover());
    let mut y = rect.center().y - text_height / 2.0;
    let label_height = label.size().y;
    ui.painter().galley(pos2(rect.left(), y), label, ink);
    if let Some(help) = help {
        y += label_height + 3.0;
        ui.painter().galley(pos2(rect.left(), y), help, t.text_dim);
    }
    let control = Rect::from_min_max(pos2(rect.left() + label_width + 16.0, rect.center().y - 15.0), pos2(rect.right(), rect.center().y + 15.0));
    let mut end =
        ui.new_child(UiBuilder::new().id_salt(("options_control", row.setting)).max_rect(control).layout(Layout::right_to_left(Align::Center)));
    end.add_enabled_ui(row.enabled, |ui| {
        if let Some(edit) = show_control(ui, t, row) {
            edits.push(edit);
        }
    });
}

/// The row's control; returns the edit it made this pass.
fn show_control(ui: &mut Ui, t: &Tokens, row: &Row) -> Option<Edit> {
    match &row.control {
        Control::Switch(on) => switch(ui, t, *on, &row.label).clicked().then_some(Edit::Bool(row.setting, !on)),
        Control::Segments { value, options } => segments(ui, t, value, options, &row.label).map(|v| Edit::Choice(row.setting, v.to_owned())),
        Control::Dropdown { value, options } => {
            let shown = options.iter().find(|(v, _)| v == value).map_or(value.as_str(), |(_, l)| l.as_str());
            let mut picked = None;
            let response = egui::ComboBox::from_id_salt(("options_combo", row.setting)).width(230.0).selected_text(shown).show_ui(ui, |ui| {
                for (v, l) in options {
                    if ui.selectable_label(v == value, l).clicked() && v != value {
                        picked = Some(v.clone());
                    }
                }
            });
            let label = row.label.clone();
            ui.ctx().accesskit_node_builder(response.response.id, |node| node.set_label(label));
            picked.map(|v| Edit::Choice(row.setting, v))
        }
        Control::Number(current) => {
            let id = egui::Id::unique(("options_number", row.setting));
            // Text left in the field when it is switched off (it loses focus) is dropped.
            let committed = crate::widgets::committed_text(ui, id, current, Some(96.0));
            let label = row.label.clone();
            ui.ctx().accesskit_node_builder(id, |node| node.set_label(label));
            committed.filter(|_| row.enabled).map(|text| Edit::Text(row.setting, text))
        }
    }
}

/// An on/off switch, a checkbox to assistive technology.
fn switch(ui: &mut Ui, t: &Tokens, on: bool, label: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(40.0, 22.0), Sense::click());
    let enabled = ui.is_enabled();
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, enabled, on, label));
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let how_on = ui.ctx().animate_bool_responsive(response.id, on);
    let fade = |c: Color32| if enabled { c } else { c.gamma_multiply(0.45) };
    let p = ui.painter();
    let radius = CornerRadius::same(11);
    if on {
        p.rect_filled(rect, radius, fade(if response.hovered() { t.accent_dark } else { t.accent }));
    } else {
        p.rect_filled(rect, radius, if response.hovered() { t.hover } else { Color32::TRANSPARENT });
        p.rect_stroke(rect, radius, Stroke::new(1.5, fade(t.text_dim)), StrokeKind::Inside);
    }
    if response.has_focus() {
        p.rect_stroke(rect.expand(3.0), CornerRadius::same(14), Stroke::new(2.0, t.accent), StrokeKind::Outside);
    }
    let x = egui::lerp(rect.left() + 11.0..=rect.right() - 11.0, how_on);
    let knob = if on { t.on_accent } else { t.text_dim };
    p.circle_filled(pos2(x, rect.center().y), if on { 8.0 } else { 7.0 }, fade(knob));
    response
}

/// Segments for a short choice; returns the value picked this pass.
fn segments(ui: &mut Ui, t: &Tokens, value: &str, options: &[(&'static str, String)], label: &str) -> Option<&'static str> {
    let font = theme::ui_font(13.5);
    let widths: Vec<f32> = options.iter().map(|(_, l)| ui.painter().layout_no_wrap(l.clone(), font.clone(), t.text).size().x + 28.0).collect();
    let (rect, group) = ui.allocate_exact_size(vec2(widths.iter().sum::<f32>() + 6.0, 32.0), Sense::hover());
    group.widget_info(|| egui::WidgetInfo::labeled(egui::Role::RadioGroup, ui.is_enabled(), label));
    let p = ui.painter().clone();
    p.rect_filled(rect, CornerRadius::same(9), t.desk);
    p.rect_stroke(rect, CornerRadius::same(9), Stroke::new(1.0, t.ribbon_border), StrokeKind::Inside);
    let mut x = rect.left() + 3.0;
    let mut picked = None;
    for ((v, l), w) in options.iter().zip(widths) {
        let seg = Rect::from_min_size(pos2(x, rect.top() + 3.0), vec2(w, rect.height() - 6.0));
        x += w;
        let response = ui.interact(seg, ui.scope_id().with(("segment", *v)), Sense::click());
        let selected = *v == value;
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, ui.is_enabled(), selected, l));
        if selected {
            p.rect_filled(seg, CornerRadius::same(7), t.accent_soft);
        } else if response.hovered() {
            p.rect_filled(seg, CornerRadius::same(7), t.hover);
        }
        if response.has_focus() {
            p.rect_stroke(seg, CornerRadius::same(7), Stroke::new(2.0, t.accent), StrokeKind::Inside);
        }
        let (font, ink) = if selected { (theme::ui_bold(13.5), t.text) } else { (font.clone(), t.text_dim) };
        p.text(seg.center(), Align2::CENTER_CENTER, l, font, ink);
        if response.clicked() && !selected {
            picked = Some(*v);
        }
    }
    picked
}

/// Runs one edit through the setting's command.
fn apply(app: &mut SheetApp, ui: &mut Ui, edit: Edit) {
    match edit {
        Edit::Bool(setting, on) => set_bool(app, setting, on),
        Edit::Choice(Setting::Theme, mode) => app.run_or_alert("view.theme", json!({"mode": mode})),
        Edit::Choice(Setting::Language, code) => app.run_or_alert("app.language.set", json!({"language": code})),
        Edit::Choice(Setting::Region, tag) => app.run_or_alert("app.region.set", json!({"region": tag})),
        Edit::Choice(Setting::WorkbookRegion, tag) => {
            let own = (tag != "system").then_some(tag);
            app.run_or_alert("workbook.region", json!({"region": own}));
        }
        Edit::Choice(Setting::CalcMode, mode) => app.run_or_alert("formulas.calculationOptions", json!({"mode": mode})),
        Edit::Choice(..) => {}
        Edit::Text(setting, text) => {
            // The limits apply only while iteration is on: text left in a field as the switch
            // turns iteration off (in this same pass) is dropped.
            let Some(calc) = app.session.active().map(|d| d.wb.calc.clone()).filter(|c| c.iterative) else { return };
            match setting {
                Setting::MaxIterations => match parse_max_iterations(&text) {
                    Some(n) if n != calc.max_iterations => app.run_or_alert("formulas.calculationOptions", json!({"maxIterations": n})),
                    Some(_) => {}
                    None => refuse(app, ui, "Maximum Iterations must be a whole number from 1 to 32767."),
                },
                Setting::MaxChange => match parse_max_change(&text, app.ui.language.formula_locale()) {
                    Some(d) if d != calc.max_change => app.run_or_alert("formulas.calculationOptions", json!({"maxChange": d})),
                    Some(_) => {}
                    None => refuse(app, ui, "Maximum Change must be a number of 0 or more."),
                },
                _ => {}
            }
        }
        Edit::Reset(page) => reset_page(app, page),
    }
}

/// Turns an on/off setting, through its command.
fn set_bool(app: &mut SheetApp, setting: Setting, on: bool) {
    let command = match setting {
        Setting::FormulaBar => "view.formulaBar",
        Setting::HighlightRow => "options.highlightActiveRow",
        Setting::AutoComplete => "options.autoComplete",
        Setting::HorizontalScroll => "view.showHorizontalScrollBar",
        Setting::VerticalScroll => "view.showVerticalScrollBar",
        Setting::SheetTabs => "view.showSheetTabs",
        Setting::Iterative => {
            app.run_or_alert("formulas.calculationOptions", json!({"iterative": on}));
            return;
        }
        Setting::AutoSave => {
            if app.ui.autosave != on {
                app.toggle_autosave();
            }
            return;
        }
        _ => return,
    };
    app.run_or_alert(command, json!({"on": on}));
}

/// Puts a page's settings back to their defaults; only those that differ are changed. The
/// interface language is left as it is: it is the user's language, not a preference to undo.
fn reset_page(app: &mut SheetApp, page: OptionsPage) {
    let ui_defaults = crate::UiState::default();
    for p in pages(app).into_iter().filter(|p| p.page == page) {
        for row in p.groups.into_iter().flat_map(|g| g.rows) {
            let default = match row.setting {
                Setting::FormulaBar => gridcraft_engine::Prefs::default().formula_bar,
                Setting::HighlightRow => ui_defaults.highlight_active_row,
                Setting::AutoComplete => ui_defaults.autocomplete,
                Setting::AutoSave => ui_defaults.autosave,
                Setting::HorizontalScroll => WorkbookView::default().show_horizontal_scroll,
                Setting::VerticalScroll => WorkbookView::default().show_vertical_scroll,
                Setting::SheetTabs => WorkbookView::default().show_sheet_tabs,
                Setting::Region => {
                    if app.ui.region.is_some() {
                        app.run_or_alert("app.region.set", json!({"region": "system"}));
                    }
                    continue;
                }
                Setting::WorkbookRegion => {
                    if app.session.active().is_some_and(|d| d.wb.own_region.is_some()) {
                        app.run_or_alert("workbook.region", json!({"region": null}));
                    }
                    continue;
                }
                Setting::Theme => {
                    if app.ui.theme_mode() != ui_defaults.theme_mode() {
                        app.run_or_alert("view.theme", json!({"mode": ui_defaults.theme_mode()}));
                    }
                    continue;
                }
                _ => continue,
            };
            if row.control != Control::Switch(default) {
                set_bool(app, row.setting, default);
            }
        }
    }
    if page == OptionsPage::Formulas
        && let Some(calc) = app.session.active().map(|d| d.wb.calc.clone())
    {
        let d = CalcSettings::default();
        if (calc.mode, calc.iterative, calc.max_iterations, calc.max_change) != (d.mode, d.iterative, d.max_iterations, d.max_change) {
            let settings =
                json!({"mode": calc_mode_id(d.mode), "iterative": d.iterative, "maxIterations": d.max_iterations, "maxChange": d.max_change});
            app.run_or_alert("formulas.calculationOptions", settings);
        }
    }
}

/// Refuses a typed setting with a message, leaving the workbook as it was. The Enter that
/// committed the field is consumed so it doesn't also dismiss the message box in this frame.
fn refuse(app: &mut SheetApp, ui: &mut Ui, text: &str) {
    ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
    app.message = Some(("Gradespace Sheets".into(), app.ui.language.tr(text).into()));
}

/// Maximum Iterations as typed: a whole number from 1 to 32767, or `None` (Excel refuses others).
fn parse_max_iterations(text: &str) -> Option<u32> {
    let n = text.trim().parse::<u32>().ok()?;
    (1..=CalcSettings::MAX_ITERATIONS).contains(&n).then_some(n)
}

/// Maximum Change as typed: a finite number of 0 or more, or `None`. The interface's decimal
/// separator is accepted as well as a dot.
fn parse_max_change(text: &str, locale: gridcraft_engine::formula::FormulaLocale) -> Option<f64> {
    let d = text.trim().replace(locale.decimal_separator(), ".").parse::<f64>().ok()?;
    (d.is_finite() && d >= 0.0).then_some(d)
}

/// The platform the app was built for, e.g. "macOS (aarch64)"; the web build reports "Web".
pub(super) fn platform() -> String {
    let os = match std::env::consts::OS {
        "macos" => "macOS",
        "windows" => "Windows",
        "linux" => "Linux",
        "freebsd" => "FreeBSD",
        "openbsd" => "OpenBSD",
        "netbsd" => "NetBSD",
        _ if cfg!(target_arch = "wasm32") => return "Web".into(),
        other => other,
    };
    format!("{os} ({})", std::env::consts::ARCH)
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::accesskit::Role;
    use egui_kittest::kittest::{NodeT, Queryable};
    use gridcraft_engine::Session;

    type Harness = egui_kittest::Harness<'static, SheetApp>;

    /// File › Options over a new workbook, in the dark or light theme.
    fn harness(dark: bool) -> Harness {
        let mut session = Session::new();
        session.new_workbook();
        let mut app = SheetApp::new(session, Default::default());
        app.run("view.theme", json!({"mode": if dark { "dark" } else { "light" }})).unwrap();
        app.run("ui.backstage", json!({"page": "options"})).unwrap();
        let mut h =
            egui_kittest::Harness::builder().with_size(vec2(1400.0, 1000.0)).with_context_setup(crate::framework::install_headless).build_ui_state(
                |ui, app: &mut SheetApp| {
                    let ctx = ui.ctx().clone();
                    app.logic(&ctx);
                    app.ui(ui);
                },
                app,
            );
        h.run_steps(4);
        h
    }

    fn state(h: &mut Harness) -> &mut OptionsState {
        &mut h.state_mut().backstage.as_mut().expect("File is open").options
    }

    fn show(h: &mut Harness, page: OptionsPage) {
        state(h).page = page;
        h.run_steps(3);
    }

    fn toggled(node: &egui_kittest::Node<'_>) -> bool {
        node.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
    }

    fn switch_on(h: &Harness, label: &str) -> bool {
        toggled(&h.get_by_role_and_label(Role::CheckBox, label))
    }

    #[test]
    fn a_switch_turns_its_setting() {
        let mut h = harness(false);
        show(&mut h, OptionsPage::Editing);
        assert!(h.state().ui.autocomplete);
        assert!(switch_on(&h, "Enable AutoComplete for cell values"));
        h.get_by_role_and_label(Role::CheckBox, "Enable AutoComplete for cell values").click();
        h.run_steps(3);
        assert!(!h.state().ui.autocomplete, "the switch turned AutoComplete off");
        assert!(!switch_on(&h, "Enable AutoComplete for cell values"), "and shows it off");

        show(&mut h, OptionsPage::Advanced);
        h.get_by_role_and_label(Role::CheckBox, "Show sheet tabs").click();
        h.run_steps(3);
        assert!(!h.state().session.active().unwrap().wb.view.show_sheet_tabs);
    }

    #[test]
    fn segments_pick_the_display_theme() {
        let mut h = harness(false);
        h.get_by_role_and_label(Role::RadioButton, "Dark").click();
        h.run_steps(3);
        assert_eq!(h.state().ui.theme_mode(), "dark");
        h.get_by_role_and_label(Role::RadioButton, "System").click();
        h.run_steps(3);
        assert_eq!(h.state().ui.theme_mode(), "system");
    }

    #[test]
    fn search_filters_the_page_list_and_rows() {
        let mut session = Session::new();
        session.new_workbook();
        let app = SheetApp::new(session, Default::default());
        let all = pages(&app);
        let matcher = |q: &str| Matcher::new(&Folder::new("en"), q);
        assert_eq!(list_pages(&all, &matcher("")).len(), OptionsPage::ALL.len(), "no search lists every page");
        // A row's label matches, case ignored: only its page, and only the matching rows.
        let m = matcher("SCROLL BAR");
        let listed = list_pages(&all, &m);
        assert_eq!(listed.iter().map(|l| all[l.index].page).collect::<Vec<_>>(), [OptionsPage::Advanced]);
        let shown = shown_page(&all, &listed, &m, OptionsPage::General).unwrap();
        assert_eq!(shown.page, OptionsPage::Advanced, "the picked page is hidden, so the first listed shows");
        let rows: Vec<_> = shown.groups.iter().flat_map(|g| &g.rows).map(|r| r.setting).collect();
        assert_eq!(rows, [Setting::HorizontalScroll, Setting::VerticalScroll]);
        // A page's title matches: all its rows show.
        let m = matcher("formulas");
        let shown = shown_page(&all, &list_pages(&all, &m), &m, OptionsPage::Formulas).unwrap();
        assert_eq!(shown.groups.iter().map(|g| g.rows.len()).sum::<usize>(), 4);
        // Help text is searched too; nothing matching lists nothing.
        assert!(list_pages(&all, &matcher("themselves")).iter().any(|l| all[l.index].page == OptionsPage::Formulas));
        assert!(list_pages(&all, &matcher("zzqx")).is_empty());

        // On screen: the list keeps the matching page and the page keeps the matching rows.
        let mut h = harness(false);
        state(&mut h).search = "sheet tabs".into();
        h.run_steps(3);
        let items: Vec<String> = h.get_all_by_role(Role::ListItem).filter_map(|n| n.accesskit_node().label()).collect();
        assert_eq!(items, ["Advanced"]);
        assert!(h.query_by_role_and_label(Role::CheckBox, "Show sheet tabs").is_some());
        assert!(h.query_by_role_and_label(Role::CheckBox, "Show vertical scroll bar").is_none());
        assert!(h.query_by_label("Reset this page").is_none(), "Reset is not offered over a filtered page");
        state(&mut h).search = "zzqx".into();
        h.run_steps(3);
        assert_eq!(h.query_all_by_role(Role::ListItem).count(), 0);
        assert!(h.query_by_label("No settings match your search.").is_some());
    }

    #[test]
    fn reset_this_page_resets_the_page() {
        let mut h = harness(false);
        let app = h.state_mut();
        app.run("view.formulaBar", json!({"on": false})).unwrap();
        app.run("options.highlightActiveRow", json!({"on": true})).unwrap();
        app.run("view.theme", json!({"mode": "dark"})).unwrap();
        app.run("options.autoComplete", json!({"on": false})).unwrap();
        app.run("formulas.calculationOptions", json!({"mode": "manual", "iterative": true, "maxIterations": 7})).unwrap();
        h.run_steps(3);
        h.get_by_label("Reset this page").click();
        h.run_steps(3);
        let app = h.state();
        assert!(app.session.prefs.formula_bar && !app.ui.highlight_active_row);
        assert_eq!(app.ui.theme_mode(), crate::UiState::default().theme_mode());
        assert!(!app.ui.autocomplete, "another page's setting is left alone");

        show(&mut h, OptionsPage::Formulas);
        h.get_by_label("Reset this page").click();
        h.run_steps(3);
        let calc = h.state().session.active().unwrap().wb.calc.clone();
        let d = CalcSettings::default();
        assert_eq!((calc.mode, calc.iterative, calc.max_iterations, calc.max_change), (d.mode, d.iterative, d.max_iterations, d.max_change));
    }

    #[test]
    fn every_page_renders_in_light_and_dark() {
        for dark in [false, true] {
            let mut h = harness(dark);
            assert_eq!(Tokens::get(&h.ctx).dark, dark);
            for page in OptionsPage::ALL {
                show(&mut h, page);
                let title = h.get_by_role_and_label(Role::ListItem, page.title().rsplit('|').next().unwrap());
                assert!(toggled(&title), "{page:?} is the shown page");
                assert!(h.query_by_label(page.description()).is_some(), "{page:?} says what it holds");
                assert!(h.query_by_label("Reset this page").is_some(), "{page:?} can be reset");
                let controls = h.query_all_by_role(Role::CheckBox).count()
                    + h.query_all_by_role(Role::RadioButton).count()
                    + h.query_all_by_role(Role::ComboBox).count();
                assert!(controls > 0, "{page:?} shows its settings");
            }
        }
    }

    #[test]
    fn a_workbook_page_is_dimmed_without_a_workbook() {
        let app = SheetApp::new(Session::new(), Default::default());
        let all = pages(&app);
        let listed = list_pages(&all, &Matcher::new(&Folder::new("en"), ""));
        for l in listed {
            assert_eq!(l.dimmed, all[l.index].page.needs_workbook(), "{:?}", all[l.index].page);
        }
    }

    #[test]
    fn a_field_label_shows_without_its_colon() {
        assert_eq!(visible_label("Maximum Iterations:"), "Maximum Iterations");
        assert_eq!(visible_label("最大反復回数："), "最大反復回数");
        assert_eq!(visible_label("Show sheet tabs"), "Show sheet tabs");
    }
}
