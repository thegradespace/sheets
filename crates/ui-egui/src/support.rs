//! The card that asks for a star on GitHub or a tip.
//!
//! It shows once for the whole Gradespace suite: after a save or an export, when a Gradespace app
//! has been used on [`DAYS`] different days. The apps share one small record on this computer
//! ([`shared_record`]); nothing is sent anywhere. File ▸ Help and privacy has the same two links.

use std::path::{Path, PathBuf};

use egui::{Align2, vec2};

use crate::theme::{self, Tokens};
use crate::{Json, SheetApp, brand, dialogs::look};

/// How many different days of use come before the card.
const DAYS: usize = 5;
/// Where a tip is left (a tip, never a donation: Stripe keeps donations for charities).
/// Gradespace's own page, which leads to the payment service, so that service can change without
/// a new version of each app.
pub const TIP_URL: &str = "https://thegradespace.com/suite/support";
/// What the card and the Help page say.
pub(crate) const WORDS: &str = "It is free, and made by a small team. A star on GitHub or a tip helps us keep improving it.";

/// What the card keeps between passes. Without a record (tests, the web) it never shows by itself.
#[derive(Default)]
pub(crate) struct State {
    record: Option<PathBuf>,
    open: bool,
}

/// The record every Gradespace app shares: in `Gradespace` beside the app's own settings folder.
/// A settings folder chosen for an isolated run keeps a record of its own.
pub fn shared_record(settings: &Path, own_names: &[&str]) -> PathBuf {
    let own = settings.file_name().and_then(|n| n.to_str()).is_some_and(|n| own_names.contains(&n));
    let folder = if own { settings.with_file_name("Gradespace") } else { settings.to_path_buf() };
    folder.join("support.txt")
}

/// Notes a day of use, and says whether to ask now. It answers yes once: the answer is written
/// first, and a record that cannot be written means no card, so nobody is asked again and again.
fn ask_on(record: &Path, day: u64) -> bool {
    let text = match std::fs::read_to_string(record) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(_) => return false,
    };
    let mut lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if lines.contains(&"asked") {
        return false;
    }
    let today = day.to_string();
    if !lines.contains(&today.as_str()) {
        lines.push(&today);
    }
    let ask = lines.len() >= DAYS;
    if ask {
        lines.push("asked");
    }
    let text = lines.join("\n") + "\n";
    if let Some(folder) = record.parent()
        && std::fs::create_dir_all(folder).is_err()
    {
        return false;
    }
    std::fs::write(record, text).is_ok() && ask
}

/// Whether a command's answer means a file was written: every save and export names its file.
fn wrote_file(id: &str, result: &Result<Json, String>) -> bool {
    let Ok(v) = result else { return false };
    let writes = matches!(id, "file.save" | "file.saveAs") || id.starts_with("file.export");
    writes && v.get("path").is_some_and(Json::is_string) && v.get("saved").and_then(Json::as_bool) != Some(false)
}

/// After every command: a finished save or export may bring the card up.
pub(crate) fn after(app: &mut SheetApp, id: &str, result: &Result<Json, String>) {
    if !wrote_file(id, result) {
        return;
    }
    let Some(record) = &app.support.record else { return };
    let day = u64::try_from(chrono::Utc::now().timestamp() / 86_400).unwrap_or(0);
    if ask_on(record, day) {
        app.support.open = true;
    }
}

impl SheetApp {
    /// Where the suite's record is; the desktop app sets it, so only it ever asks.
    pub fn set_support_record(&mut self, record: PathBuf) {
        self.support.record = Some(record);
    }
    /// Shows the card now.
    pub fn show_support(&mut self) {
        self.support.open = true;
    }
}

/// The card, at the bottom end of the sheet. It waits while a dialog, a message or File is open.
pub(crate) fn show(app: &mut SheetApp, ctx: &egui::Context) {
    if !app.support.open || app.message.is_some() || app.dialog.is_some() || app.backstage.is_some() {
        return;
    }
    let Some(grid) = app.grid.rect else { return };
    let t = Tokens::get(ctx);
    let mut link = None;
    let mut done = false;
    let at = grid.right_bottom() - vec2(24.0, 24.0);
    egui::Area::new(egui::Id::unique("support_card")).pivot(Align2::RIGHT_BOTTOM).fixed_pos(at).order(egui::Order::Foreground).show(ctx, |ui| {
        egui::Frame::popup(ui.style()).inner_margin(16.0).show(ui, |ui| {
            ui.set_width(372.0);
            ui.label(egui::RichText::new("Enjoying Gradespace Sheets?").font(theme::ui_bold(15.0)).color(t.text));
            ui.add_space(4.0);
            ui.label(egui::RichText::new(WORDS).font(theme::ui_font(13.0)).color(t.text));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if look::primary(ui, true, "Star on GitHub").clicked() {
                    link = Some(brand::SOURCE_URL);
                }
                if look::secondary(ui, true, "Leave a tip").clicked() {
                    link = Some(TIP_URL);
                }
                done = look::secondary(ui, true, "No thanks").clicked();
            });
        });
    });
    if let Some(url) = link
        && let Some(open) = &app.services.open_url
    {
        open(url);
    }
    if done || link.is_some() {
        app.support.open = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("gs-support-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn asks_on_the_fifth_day_and_never_again() {
        let dir = folder("days");
        let record = dir.join("Gradespace/support.txt");
        // The same day many times is one day.
        let asked: Vec<bool> = [1, 1, 1, 1, 1, 2, 3, 4, 4, 9, 9, 10, 11].iter().map(|d| ask_on(&record, *d)).collect();
        assert_eq!(asked.iter().position(|a| *a), Some(9), "{asked:?}");
        assert_eq!(asked.iter().filter(|a| **a).count(), 1, "{asked:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_record_that_cannot_be_written_never_asks() {
        let dir = folder("blocked");
        std::fs::create_dir_all(&dir).expect("folder");
        std::fs::write(dir.join("file"), "x").expect("file");
        let record = dir.join("file/support.txt");
        assert!((0..20).all(|d| !ask_on(&record, d)));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_apps_share_one_record_and_an_isolated_run_keeps_its_own() {
        let names = ["Gradespace Sheets"];
        assert_eq!(shared_record(Path::new("/s/Gradespace Sheets"), &names), Path::new("/s/Gradespace/support.txt"));
        assert_eq!(shared_record(Path::new("/tmp/run"), &names), Path::new("/tmp/run/support.txt"));
    }

    /// The whole way in the app: a real save on the fifth day brings the card, a later one does not.
    #[test]
    fn a_save_on_the_fifth_day_opens_the_card() {
        let dir = folder("app");
        std::fs::create_dir_all(&dir).expect("folder");
        let record = dir.join("support.txt");
        std::fs::write(&record, "1\n2\n3\n4\n").expect("record");
        let mut session = gridcraft_engine::Session::new();
        session.new_workbook();
        let mut app = SheetApp::new(session, crate::Services::default());
        app.set_support_record(record);
        let path = dir.join("a.xlsx").to_string_lossy().into_owned();
        assert!(app.run("file.saveAs", json!({"path": dir.join("no/such/a.xlsx")})).is_err());
        assert!(!app.support.open, "a failed save never asks");
        app.run("file.saveAs", json!({"path": path})).expect("saves");
        assert!(app.support.open);
        app.support.open = false;
        app.run("file.exportPdf", json!({"path": dir.join("a.pdf")})).expect("exports");
        assert!(!app.support.open, "asked once");
        let _ = std::fs::remove_dir_all(dir);
    }
}
