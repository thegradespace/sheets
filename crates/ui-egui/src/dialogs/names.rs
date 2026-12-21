use super::show::ok_cancel_with;
use super::{Dialog, Json, Key, SheetApp, json, look};

pub(super) fn name_manager(app: &mut SheetApp, ui: &mut egui::Ui, d: &mut Dialog, open: &mut bool) {
    let list = app.session.run("formulas.nameManager", json!({})).unwrap_or(Json::Null);
    let names = list.as_array().cloned().unwrap_or_default();
    let selected = names.get(d.list_index).cloned();
    let field = |n: &Json, k: &str| n.get(k).and_then(Json::as_str).unwrap_or("").to_string();
    let t = crate::theme::Tokens::get(ui.ctx());
    look::card(ui, |ui| {
        egui::ScrollArea::vertical().max_height(260.0).auto_shrink([false, true]).show(ui, |ui| {
            egui::Grid::new("names").striped(true).num_columns(4).spacing(egui::vec2(16.0, 6.0)).show(ui, |ui| {
                // The header row, in the muted ink.
                for title in ["Name", "Value", "Refers To", "Scope"] {
                    ui.label(egui::RichText::new(title).font(crate::theme::ui_bold(12.5)).color(t.text_dim));
                }
                ui.end_row();
                if names.is_empty() {
                    ui.label(egui::RichText::new("No names defined").italics());
                    ui.end_row();
                }
                for (i, n) in names.iter().enumerate() {
                    if ui.selectable_label(i == d.list_index, field(n, "name")).clicked() {
                        d.list_index = i;
                    }
                    ui.label(n.get("value").map(|v| v.to_string()).unwrap_or_default().chars().take(30).collect::<String>());
                    ui.label(field(n, "refersTo"));
                    ui.label(field(n, "scope"));
                    ui.end_row();
                }
            });
        });
    });
    let (mut new, mut edit, mut delete) = (false, false, false);
    look::footer(
        ui,
        |ui| {
            new = look::secondary(ui, true, "New…").clicked();
            edit = look::secondary(ui, selected.is_some(), "Edit…").clicked();
            delete = look::secondary(ui, selected.is_some(), "Delete").clicked();
        },
        |ui| {
            if look::secondary(ui, true, " Close ").clicked() {
                *open = false;
            }
        },
    );
    if new {
        app.open_dialog("defineName", json!({}));
    }
    if edit && let Some(n) = &selected {
        app.open_dialog(
            "defineName",
            json!({
                "name": field(n, "name"), "scope": field(n, "scope"), "comment": field(n, "comment"),
                "refersTo": field(n, "refersTo"), "oldName": field(n, "name"), "oldScope": field(n, "scope"),
            }),
        );
    }
    if delete && let Some(n) = &selected {
        app.run_or_alert("formulas.deleteName", json!({"name": field(n, "name"), "scope": field(n, "scope")}));
    }
}

/// The names Paste Names offers in the active workbook.
pub(super) fn pasteable_names(app: &SheetApp) -> Vec<String> {
    app.session
        .active()
        .map(|doc| gridcraft_engine::cmd::formulas::pasteable_names(&doc.wb).into_iter().map(|(n, _)| n).collect())
        .unwrap_or_default()
}

/// Puts a defined name into the formula being edited, at the caret. Without an edit under way it
/// starts one in the active cell with `=` and the name.
pub(crate) fn insert_name(app: &mut SheetApp, name: &str) {
    match app.editor.as_mut() {
        Some(ed) => ed.insert_at_caret(name),
        None => app.begin_edit(Some(format!("={name}")), false),
    }
}

/// Paste Name (F3, Formulas › Use in Formula › Paste Names…): OK, or a double-click, inserts the
/// selected name (`formulas.pasteName` with `name`); Paste List writes every name and what it
/// refers to from the active cell.
pub(super) fn paste_name(app: &mut SheetApp, ui: &mut egui::Ui, d: &mut Dialog, confirm: &mut bool, open: &mut bool) {
    let names: Vec<String> =
        d.result.as_ref().and_then(Json::as_array).map(|a| a.iter().filter_map(Json::as_str).map(str::to_owned).collect()).unwrap_or_default();
    // The `name` value is the selection, so `ui.dialog.set` can choose one too.
    if let Some(i) = d.values.get("name").and_then(Json::as_str).and_then(|n| names.iter().position(|x| x == n)) {
        d.list_index = i;
    }
    let (down, up) = ui.input_mut(|i| (i.consume_key(egui::Modifiers::NONE, Key::ArrowDown), i.consume_key(egui::Modifiers::NONE, Key::ArrowUp)));
    let last = names.len().saturating_sub(1);
    if down {
        d.list_index = (d.list_index + 1).min(last);
    }
    if up {
        d.list_index = d.list_index.saturating_sub(1);
    }
    d.list_index = d.list_index.min(last);
    look::section(ui, app.ui.language.tr("Paste name"));
    look::card(ui, |ui| {
        if names.is_empty() {
            ui.label(egui::RichText::new(app.ui.language.tr("No names defined")).italics());
        }
        // A workbook can hold thousands of names: only the rows in view are laid out.
        let row_height = ui.text_style_height(&egui::TextStyle::Button) + 2.0 * ui.spacing().button_padding.y;
        let step = row_height + ui.spacing().item_spacing.y;
        egui::ScrollArea::vertical().max_height(220.0).auto_shrink([false, true]).show_rows(ui, row_height, names.len(), |ui, rows| {
            let top = ui.cursor().top() - rows.start as f32 * step;
            for (i, n) in names.iter().enumerate().skip(rows.start).take(rows.len()) {
                let r = ui.selectable_label(i == d.list_index, n);
                if r.clicked() {
                    d.list_index = i;
                }
                if r.double_clicked() {
                    *confirm = true;
                }
            }
            // The arrow keys can move the selection onto a row that isn't laid out.
            if down || up {
                let rect = egui::Rect::from_min_size(egui::pos2(ui.min_rect().left(), top + d.list_index as f32 * step), egui::vec2(1.0, row_height));
                if !ui.clip_rect().contains_rect(rect) {
                    ui.scroll_to_rect(rect, Some(if down { egui::Align::Max } else { egui::Align::Min }));
                }
            }
        });
    });
    if let Some(n) = names.get(d.list_index) {
        d.values.insert("name".into(), json!(n));
    }
    // Paste List is disabled while a cell is being edited.
    let can_list = !names.is_empty() && app.editor.is_none();
    let mut list = false;
    ok_cancel_with(ui, confirm, open, true, |ui| list = look::secondary(ui, can_list, app.ui.language.tr("Paste List")).clicked());
    if list {
        app.run_or_alert("formulas.pasteName", json!({"list": true}));
        *confirm = false;
        *open = false;
    }
}
