//! Values read from other workbooks (`gridcraft_engine::book_links`): the bar that says so when a
//! workbook with links opens, and Data › Workbook Links, which lists them. Nothing here reads
//! another file until the person presses a button.

use egui::Ui;
use gridcraft_engine::model::Workbook;
use serde_json::{Value as Json, json};

use crate::dialogs::{Dialog, look};
use crate::i18n::Language;
use crate::icons::Icon;
use crate::theme::{self, Tokens};
use crate::{SheetApp, clean_error, now_ms};

pub(crate) const DIALOG: &str = "workbookLinks";

/// The linked books' file names, each once.
fn names(wb: &Workbook) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for name in wb.links.iter().filter(|b| !b.target.is_empty()).map(|b| b.name()) {
        if !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

fn list(lang: Language, names: &[String]) -> String {
    match names {
        [a] => a.clone(),
        [a, b] => lang.tr("{first} and {second}").replace("{first}", a).replace("{second}", b),
        _ => lang.tr("{count} other workbooks").replace("{count}", &names.len().to_string()),
    }
}

/// Draws the bar over a workbook just opened whose numbers were read from others.
pub(crate) fn bar(app: &mut SheetApp, ui: &mut Ui) {
    let lang = app.ui.language;
    let Some(d) = app.session.active().filter(|d| d.links_waiting) else { return };
    let from = list(lang, &names(&d.wb));
    let title = lang.tr("This workbook reads values from other files.");
    let text = lang.tr("The values from {files} are the ones last saved here.").replace("{files}", &from);
    let actions = ["Not now", "Update"].map(|a| lang.tr(a).to_string());
    let pressed = crate::file_watch::strip(ui, "book_links", true, Icon::Link, title, &text, &actions);
    // The cell being edited is part of the workbook, as for Save.
    if pressed.is_none() || !app.commit_edit(0, 0, false, false) {
        return;
    }
    if pressed == Some(0) {
        return app.run_or_alert("data.updateLinks", json!({"keep": true}));
    }
    match app.run("data.updateLinks", json!({})) {
        Ok(done) => {
            let failed = pairs(&done);
            if failed.is_empty() {
                app.toast = Some((lang.tr("Values updated from {files}.").replace("{files}", &from), now_ms()));
            } else {
                app.open_dialog(DIALOG, json!({"failed": failed}));
            }
        }
        Err(e) => app.message = Some((crate::brand::PRODUCT.into(), clean_error(&e))),
    }
    app.after_engine();
}

/// The books an update couldn't read, with why.
fn pairs(done: &Json) -> Vec<(String, String)> {
    done.get("failed").and_then(|f| serde_json::from_value(f.clone()).ok()).unwrap_or_default()
}

/// Data › Workbook Links, with what an update just said about the books that failed.
pub(crate) fn dialog(app: &mut SheetApp, params: &Json) -> Dialog {
    let failed = pairs(params);
    let mut d = Dialog::custom(DIALOG, "Workbook Links", json!({}));
    look_again(app, &mut d);
    for link in d.result.iter().filter_map(Json::as_array).flatten() {
        let (name, index) = (word(link, "name"), number(link));
        if let Some((_, why)) = failed.iter().find(|(n, _)| *n == name) {
            d.values.insert(index.to_string(), json!(why));
        }
    }
    d
}

/// Lists the links as they are now. Finding what formulas use goes over the whole workbook, so
/// this is done when the window opens and after each change, not as it is drawn.
fn look_again(app: &mut SheetApp, d: &mut Dialog) {
    d.result = app.session.run("data.links", json!({})).ok();
}

fn word(link: &Json, key: &str) -> String {
    link.get(key).and_then(Json::as_str).unwrap_or_default().to_string()
}

fn number(link: &Json) -> u64 {
    link.get("index").and_then(Json::as_u64).unwrap_or(0)
}

/// How a link stands, and whether that needs attention.
fn standing(lang: Language, link: &Json, said: Option<&str>) -> (String, bool) {
    let is = |key: &str| link.get(key).and_then(Json::as_bool).unwrap_or(false);
    if let Some(said) = said {
        return (said.to_string(), true);
    }
    let (text, bad) = if is("open") {
        ("Open now, so its values are up to date.", false)
    } else if is("found") {
        ("Values are the ones last read from this file.", false)
    } else {
        ("We can't find this file. The values last read are still here.", true)
    };
    (lang.tr(text).to_string(), bad)
}

enum Ask {
    Update(u64),
    UpdateAll,
    Change(u64),
    Break(u64),
}

/// The body of the window.
pub(crate) fn body(app: &mut SheetApp, ui: &mut Ui, d: &mut Dialog, open: &mut bool) {
    let lang = app.ui.language;
    let t = Tokens::get(ui.ctx());
    let links = d.result.as_ref().and_then(Json::as_array).cloned().unwrap_or_default();
    let mut ask = None;
    if links.is_empty() {
        look::card(ui, |ui| {
            ui.label(lang.tr("No formula in this workbook reads another workbook."));
        });
    }
    egui::ScrollArea::vertical().max_height(380.0).auto_shrink([false, true]).show(ui, |ui| {
        for link in &links {
            let at = number(link);
            let name = word(link, "name");
            let said = d.values.get(&at.to_string()).and_then(Json::as_str);
            let (status, bad) = standing(lang, link, said);
            look::card(ui, |ui| {
                ui.add(egui::Label::new(egui::RichText::new(&name).font(theme::ui_bold(13.5)).color(t.text)).wrap());
                let path = word(link, "path");
                if !path.is_empty() {
                    ui.add(egui::Label::new(egui::RichText::new(path).font(theme::ui_font(12.0)).color(t.text_dim)).wrap());
                }
                ui.add(egui::Label::new(egui::RichText::new(status).color(if bad { t.danger } else { t.text })).wrap());
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let mut button = |text: &str, does: Ask| {
                        let shown = look::secondary(ui, true, lang.tr(text));
                        // Several books have the same buttons: say which this one is for.
                        shown.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{} {name}", lang.tr(text))));
                        if shown.clicked() {
                            ask = Some(does);
                        }
                    };
                    button("Update", Ask::Update(at));
                    if app.services.pick_open.is_some() {
                        button("Change file…", Ask::Change(at));
                    }
                    button("Break link", Ask::Break(at));
                });
            });
        }
    });
    look::footer(
        ui,
        |ui| {
            if links.len() > 1 && look::secondary(ui, true, lang.tr("Update all")).clicked() {
                ask = Some(Ask::UpdateAll);
            }
        },
        |ui| {
            if look::primary(ui, true, lang.tr("Close")).clicked() {
                *open = false;
            }
        },
    );
    if let Some(ask) = ask {
        answer(app, d, &links, &ask);
    }
}

fn answer(app: &mut SheetApp, d: &mut Dialog, links: &[Json], ask: &Ask) {
    let lang = app.ui.language;
    let name_of = |at: u64| links.iter().find(|l| number(l) == at).map(|l| word(l, "name")).unwrap_or_default();
    let done = match ask {
        Ask::Update(at) => app.run("data.updateLinks", json!({"index": at})),
        Ask::UpdateAll => app.run("data.updateLinks", json!({})),
        Ask::Change(at) => {
            let Some(path) = app.services.pick_open.as_ref().and_then(|pick| pick()) else { return };
            app.run("data.changeLink", json!({"index": at, "path": path}))
        }
        Ask::Break(at) => app.run("data.breakLink", json!({"index": at})),
    };
    let done = match done {
        Ok(done) => done,
        Err(e) => {
            if let Ask::Update(at) | Ask::Change(at) | Ask::Break(at) = ask {
                d.values.insert(at.to_string(), json!(clean_error(&e)));
            }
            return;
        }
    };
    let failed = pairs(&done);
    d.values.clear();
    look_again(app, d);
    for link in d.result.iter().filter_map(Json::as_array).flatten() {
        if let Some((_, why)) = failed.iter().find(|(n, _)| *n == word(link, "name")) {
            d.values.insert(number(link).to_string(), json!(why));
        }
    }
    let said = match ask {
        Ask::Break(at) => lang.tr("Formulas that read {file} now hold their values. Undo brings the link back.").replace("{file}", &name_of(*at)),
        _ if !failed.is_empty() => return app.after_engine(),
        _ => lang.tr("Values updated.").to_string(),
    };
    app.toast = Some((said, now_ms()));
    app.after_engine();
}
