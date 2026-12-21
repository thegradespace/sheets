use super::{Dialog, look};

/// Help ▸ About GridCraft: the app, its contributors and the AI models that helped. The credits
/// are compiled in (`crate::credits`, docs/contributors.md).
pub(super) fn about(ui: &mut egui::Ui, d: &mut Dialog) {
    const TABS: [&str; 3] = ["About", "Contributors", "Models"];
    let shown = TABS.iter().position(|tab| d.tab == *tab).unwrap_or(0);
    if let Some(tab) = look::segments(ui, "about", &TABS, shown).and_then(|at| TABS.get(at)) {
        d.tab = (*tab).to_string();
    }
    look::card(ui, |ui| match d.tab.as_str() {
        "Contributors" => crate::credits::contributors_ui(ui),
        "Models" => crate::credits::models_ui(ui),
        _ => {
            ui.heading(crate::channel::name());
            ui.label(format!("Version {}", crate::channel::version()));
            if let Some(commit) = crate::channel::commit() {
                ui.label(egui::RichText::new(format!("Built from {commit}")).small());
            }
            ui.add_space(4.0);
            ui.label(crate::brand::BLURB);
            ui.label(crate::brand::ORIGIN);
            ui.hyperlink_to("Source code: github.com/thegradespace/sheets", crate::brand::SOURCE_URL);
            ui.hyperlink_to("Based on: github.com/storytold/gridcraft", crate::brand::UPSTREAM_URL);
            // Opens only after a click; nothing is collected or sent automatically.
            ui.hyperlink_to("Report a problem", crate::brand::ISSUES_URL);
            ui.add_space(4.0);
            ui.label(egui::RichText::new(crate::brand::COPYRIGHT).small());
        }
    });
}
