//! The open workbook's file: watching it each frame (`gridcraft_engine::file_guard` holds it so it
//! can't be deleted or moved while open, `gridcraft_engine::recovery` keeps copies of unsaved
//! work), the bar under the ribbon that says what has happened to it, and the questions Save asks
//! when the file isn't the workbook's own to replace.

use egui::{Align, Color32, CornerRadius, Layout, RichText, Stroke, Ui, UiBuilder, WidgetInfo, pos2, vec2};
use serde_json::{Value as Json, json};

use crate::icons::{self, Icon};
use crate::theme::{self, Tokens};
use crate::{SheetApp, dialogs::look};

/// What is wrong with the shown workbook's file, the most pressing first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FileState {
    /// It was deleted or moved while it was open.
    Missing,
    /// The workbook was brought back after a crash, and isn't saved yet.
    Recovered,
    /// Another program wrote it since it was opened or saved here.
    Changed,
    /// It can't be written to, or was opened read-only.
    ReadOnly,
}

pub(crate) fn state(app: &SheetApp) -> Option<FileState> {
    let s = &app.session;
    if s.file_missing() {
        Some(FileState::Missing)
    } else if s.active().is_some_and(|d| d.recovered().is_some()) {
        Some(FileState::Recovered)
    } else if s.file_changed() {
        Some(FileState::Changed)
    } else if s.file_read_only() || s.file_protected() {
        Some(FileState::ReadOnly)
    } else {
        None
    }
}

/// What a window's title says after its workbook's name, for the workbook `uid`.
pub(crate) fn title_note(app: &SheetApp, uid: u64) -> Option<&str> {
    let lang = app.ui.language;
    let d = app.session.documents().iter().find(|d| d.uid == uid)?;
    let (changed, protected) = app.session.file_notes(uid);
    if d.recovered().is_some() {
        Some(lang.tr("Recovered"))
    } else if changed && app.ui.autosave {
        Some(lang.tr("AutoSave paused"))
    } else if protected || d.read_only_source.is_some() {
        Some(lang.tr("Read-only"))
    } else if d.is_dirty() {
        Some("Edited")
    } else {
        None
    }
}

/// Per frame: follows workbooks opened, closed and saved, looks at their files once a second, and
/// writes the copies that are due.
pub(crate) fn tick(app: &mut SheetApp, ctx: &egui::Context) {
    app.session.file_guard_tick();
    app.session.recovery_tick();
    for wait in [app.session.file_guard_wait(), app.session.recovery_wait()].into_iter().flatten() {
        ctx.request_repaint_after(wait);
    }
}

/// `at` as a person reads it: `14:32`, with its date when that isn't today.
pub(crate) fn clock(at: std::time::SystemTime) -> String {
    let at = chrono::DateTime::<chrono::Local>::from(at);
    let today = at.date_naive() == chrono::Local::now().date_naive();
    at.format(if today { "%H:%M" } else { "%d/%m/%Y, %H:%M" }).to_string()
}

/// The bar's title and what it adds.
fn words(app: &SheetApp, state: FileState) -> (String, String) {
    let tr = |text: &str| app.ui.language.tr(text).to_string();
    let doc = app.session.active();
    match state {
        FileState::Missing => (tr("This workbook's file was deleted or moved."), tr("Your work is still here. Save it again?")),
        FileState::Changed => {
            let title = match app.session.file_modified() {
                Some(at) => tr("This file changed at {time}.").replace("{time}", &clock(at)),
                None => tr("This file changed."),
            };
            let kept = if doc.is_some_and(gridcraft_engine::DocState::is_dirty) {
                tr("Another person or app saved it. Your changes are still here.")
            } else {
                tr("Another person or app saved it.")
            };
            (title, kept)
        }
        FileState::Recovered => {
            let time = doc.and_then(|d| d.recovered()).map(|r| clock(r.saved_at)).unwrap_or_default();
            let text = if doc.is_none_or(|d| d.path.is_none()) {
                tr("Sheets closed before you saved this. It is open again as it was at {time}.")
            } else if app.session.file_changed() {
                tr("Sheets closed before you saved. Your changes from {time} are open now. Someone has since changed the saved file.")
            } else {
                tr("Sheets closed before you saved. Your changes from {time} are open now, and your saved file hasn't changed.")
            };
            (tr("We kept your work."), text.replace("{time}", &time))
        }
        FileState::ReadOnly => (tr("This file is read-only."), tr("You can edit here, then save your changes as a copy.")),
    }
}

/// The bar, with what can be done about it.
pub(crate) fn bar(app: &mut SheetApp, ui: &mut Ui) {
    let Some(state) = state(app) else { return };
    let (title, text) = words(app, state);
    let doc = app.session.active();
    let (has_file, dirty) = (doc.is_some_and(|d| d.path.is_some()), doc.is_some_and(gridcraft_engine::DocState::is_dirty));
    let actions: &[&str] = match state {
        FileState::Missing => &["Save As…", "Save"],
        FileState::Recovered if has_file => &["Go back to the saved file", "Save these changes"],
        FileState::Recovered => &["Save As…"],
        FileState::Changed if dirty => &["Open their version", "Keep both"],
        FileState::Changed => &["Open their version"],
        FileState::ReadOnly => &["Save a copy"],
    };
    let labels: Vec<String> = actions.iter().map(|a| app.ui.language.tr(a).to_string()).collect();
    let (good, icon) = if state == FileState::Recovered { (true, Icon::History) } else { (false, Icon::Warning) };
    let pressed = strip(ui, "file_state", good, icon, &title, &text, &labels).and_then(|at| actions.get(at).copied());
    // The cell being edited is part of the workbook, as for File › Save.
    if pressed.is_some() && !app.commit_edit(0, 0, false, false) {
        return;
    }
    match pressed {
        Some("Save As…" | "Save a copy") => app.run_or_alert("file.saveAs", json!({})),
        Some("Save" | "Save these changes") => app.run_or_alert("file.save", json!({})),
        Some("Go back to the saved file") => app.open_dialog("goBack", json!({})),
        Some("Open their version") => settle(app, "theirs"),
        Some("Keep both") => settle(app, "both"),
        _ => {}
    }
}

/// Draws the bar: a rounded strip with what happened at its start and the buttons at its end, the
/// safe one last and filled. `good` news (work brought back) takes the accent rather than the
/// warning colours. `name` tells one bar from another. Returns the button pressed.
pub(crate) fn strip(ui: &mut Ui, name: &'static str, good: bool, icon: Icon, title: &str, text: &str, actions: &[String]) -> Option<usize> {
    let t = Tokens::get(ui.ctx());
    let (fill, line) = if good { (t.menu_bg, t.accent) } else { (t.notice_warn_bg, t.notice_warn_border) };
    let mut pressed = None;
    let outer = egui::Frame::NONE.fill(t.window).inner_margin(egui::Margin { left: 8, right: 8, top: 6, bottom: 6 });
    egui::Panel::top(egui::Id::unique((name, "bar"))).show_separator_line(false).frame(outer).show(ui, |ui| {
        let frame = egui::Frame::NONE
            .fill(fill)
            .stroke(Stroke::new(1.0, line))
            .corner_radius(CornerRadius::same(9))
            .inner_margin(egui::Margin::symmetric(12, 7));
        frame.show(ui, |ui| {
            let room = ui.available_width();
            // The buttons take what they took in the last pass; the words wrap in the rest. The
            // first pass gives them ample room, so no label is measured cut short.
            let id = ui.scope_id().with((name, actions));
            let kept = ui.ctx().data(|d| d.get_temp::<egui::Vec2>(id));
            let buttons = kept.unwrap_or(vec2((room * 0.7).max(120.0), 28.0));
            let mut job = egui::text::LayoutJob::default();
            job.append(title, 0.0, egui::TextFormat::simple(theme::ui_bold(13.0), t.text));
            job.append(" ", 0.0, egui::TextFormat::simple(theme::ui_font(13.0), t.text));
            job.append(text, 0.0, egui::TextFormat::simple(theme::ui_font(13.0), t.text));
            job.wrap.max_width = (room - buttons.x - 16.0 - 24.0).max(120.0);
            let said = job.text.clone();
            let words = ui.fonts_mut(|f| f.layout_job(job));
            let (_, rect) = ui.allocate_space(vec2(room, words.size().y.max(buttons.y)));
            let mark = egui::Rect::from_center_size(pos2(rect.left() + 9.0, rect.center().y), vec2(18.0, 18.0));
            icons::paint(ui.painter(), mark, icon, t.text);
            let at = pos2(rect.left() + 28.0, rect.center().y - words.size().y / 2.0);
            let label = ui.interact(egui::Rect::from_min_size(at, words.size()), id.with("text"), egui::Sense::hover());
            label.widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, said.clone()));
            ui.painter().galley(at, words, Color32::PLACEHOLDER);
            let place = egui::Rect::from_min_max(pos2(rect.right() - buttons.x, rect.center().y - buttons.y / 2.0), rect.max);
            let mut end = ui.new_child(UiBuilder::new().max_rect(place).layout(Layout::left_to_right(Align::Center)).id_salt((name, "actions")));
            end.spacing_mut().item_spacing.x = 8.0;
            end.spacing_mut().button_padding.x = 10.0;
            for (i, action) in actions.iter().enumerate() {
                let shown = if i + 1 == actions.len() {
                    look::primary(&mut end, true, action.as_str())
                } else {
                    look::secondary(&mut end, true, action.as_str())
                };
                if shown.clicked() {
                    pressed = Some(i);
                }
            }
            let took = end.min_rect().size();
            if kept.is_none_or(|k| (k - took).length() > 0.5) {
                ui.ctx().data_mut(|d| d.insert_temp(id, took));
                ui.ctx().request_discard("the file bar's buttons were measured");
            }
        });
    });
    pressed
}

/// Settles a file changed elsewhere as `keep` says, and says where things went.
fn settle(app: &mut SheetApp, keep: &str) {
    match app.run("file.settleChange", json!({"keep": keep})) {
        Ok(r) => {
            let said = |key: &str| r.get(key).and_then(Json::as_str).map(str::to_string);
            let lang = app.ui.language;
            app.toast = match (keep, said("mine"), said("path")) {
                ("theirs", Some(mine), _) => {
                    Some((lang.tr("Your changes are still open as {name}. They are not saved yet.").replace("{name}", &mine), crate::now_ms()))
                }
                ("both", _, Some(path)) => {
                    let name = std::path::Path::new(&path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or(path);
                    Some((lang.tr("Your version is saved as {name}. Their file hasn't changed.").replace("{name}", &name), crate::now_ms()))
                }
                _ => return app.after_engine(),
            };
        }
        Err(e) => app.message = Some((crate::brand::PRODUCT.into(), crate::clean_error(&e))),
    }
    app.after_engine();
}

/// The questions this file asks, by dialog name.
pub(crate) const QUESTIONS: [&str; 4] = ["fileChanged", "fileProtected", "fileInUse", "goBack"];

fn file_name(app: &SheetApp) -> String {
    app.session.active().map(|d| d.display_title()).unwrap_or_default()
}

/// The title of question `name`.
pub(crate) fn question_title(app: &SheetApp, name: &str) -> String {
    let lang = app.ui.language;
    match name {
        "fileChanged" => lang.tr("This file changed while you had it open").to_string(),
        "fileProtected" => lang.tr("This file is read-only").to_string(),
        "fileInUse" => lang.tr("This workbook is open somewhere else").to_string(),
        _ => lang.tr("Go back to the file as you last saved it?").to_string(),
    }
}

/// The body of question `name`. Returns whether it stays open.
pub(crate) fn question(app: &mut SheetApp, ui: &mut Ui, name: &str, values: &Json) -> bool {
    let lang = app.ui.language;
    let said = |key: &str| values.get(key).and_then(Json::as_str).unwrap_or_default().to_string();
    let file = file_name(app);
    // What it says, the answer that loses something (red), another, and the safe one.
    let (text, risky, other, safe) = match name {
        "fileChanged" => {
            let text = match app.session.file_modified() {
                Some(at) => {
                    lang.tr("Another person or app saved “{name}” at {time}. Saving now would replace what they did.").replace("{time}", &clock(at))
                }
                None => lang.tr("Another person or app saved “{name}”. Saving now would replace what they did.").to_string(),
            };
            (text.replace("{name}", &file), Some("Replace it"), "Open their version", "Keep both")
        }
        "fileProtected" => (
            lang.tr("Your changes can't go into “{name}”. Save them as a copy and the original stays as it is.").replace("{name}", &file),
            None,
            "Cancel",
            "Save a copy",
        ),
        "fileInUse" => {
            let path = said("path");
            let name = std::path::Path::new(&path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let by = said("by");
            let who = if by.is_empty() { lang.tr("another program").to_string() } else { by };
            let text = lang.tr("{user} has “{name}” open. If you both edit it, whoever saves last replaces the other's changes.");
            (text.replace("{name}", &name).replace("{user}", &who), Some("Open anyway"), "Cancel", "Open read-only")
        }
        _ => (lang.tr("The changes we kept will be deleted. This cannot be undone.").to_string(), Some("Go back"), "", "Keep my changes"),
    };
    look::note(ui, &text);
    let pressed = std::cell::Cell::new(None);
    look::footer(
        ui,
        |ui| {
            if let Some(risky) = risky
                && look::danger(ui, lang.tr(risky)).clicked()
            {
                pressed.set(Some(risky));
            }
        },
        |ui| {
            if look::primary(ui, true, lang.tr(safe)).clicked() {
                pressed.set(Some(safe));
            }
            if !other.is_empty() && look::secondary(ui, true, lang.tr(other)).clicked() {
                pressed.set(Some(other));
            }
        },
    );
    match pressed.get() {
        None => return true,
        Some("Replace it") => settle(app, "mine"),
        Some("Open their version") => settle(app, "theirs"),
        Some("Keep both") => settle(app, "both"),
        Some("Save a copy") => app.run_or_alert("file.saveAs", json!({})),
        Some("Go back") => app.run_or_alert("file.recover", json!({"goBack": true})),
        Some("Open anyway") => app.open_path_with(&said("path"), json!({"inUse": "anyway"})),
        Some("Open read-only") => app.open_path_with(&said("path"), json!({"readOnly": true})),
        Some(_) => {}
    }
    false
}

/// File › Open's list of copies earlier runs left that weren't opened by themselves.
pub(crate) fn copies(app: &mut SheetApp, ui: &mut Ui) -> bool {
    let t = Tokens::get(ui.ctx());
    let lang = app.ui.language;
    let list: Vec<(String, String, String)> =
        app.session.recovery_copies().iter().map(|c| (c.id.clone(), c.info.title.clone(), clock(c.info.saved_at))).collect();
    if list.is_empty() {
        return false;
    }
    ui.label(RichText::new(lang.tr("Work we kept")).font(theme::ui_bold(15.0)).color(t.text));
    ui.add_space(4.0);
    ui.label(RichText::new(lang.tr("Sheets closed before these were saved. Opening one leaves your saved file as it is.")).color(t.text_dim));
    ui.add_space(8.0);
    let mut opened = false;
    for (id, title, time) in list {
        ui.horizontal(|ui| {
            ui.label(RichText::new(&title).color(t.text));
            ui.label(RichText::new(&time).color(t.text_dim));
            if look::secondary(ui, true, lang.tr("Open")).clicked() {
                app.run_or_alert("file.recover", json!({"id": id}));
                opened = true;
            }
            if look::secondary(ui, true, lang.tr("Delete")).clicked() {
                app.run_or_alert("file.recover", json!({"id": id, "discard": true}));
            }
        });
    }
    ui.add_space(18.0);
    opened
}
