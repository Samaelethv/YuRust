//! Page « Paramètres » : une section par intégration. Chaque section est dessinée par la
//! fonction `settings_ui` de son intégration ; la page enregistre dès qu'un réglage change.

use eframe::egui::{self, RichText, Ui};

use crate::integrations::{discord, history, lastfm};
use crate::settings::Settings;

/// Dessine la page. Retourne `true` si un réglage a été modifié (à enregistrer).
pub fn settings_page(ui: &mut Ui, settings: &mut Settings) -> bool {
    let mut changed = false;
    ui.label(RichText::new("Paramètres").size(22.0).strong());
    ui.add_space(8.0);
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.heading("Discord");
        changed |= discord::settings_ui(ui, &mut settings.discord);
        ui.add_space(14.0);
        ui.separator();

        ui.heading("Last.fm");
        changed |= lastfm::settings_ui(ui, &mut settings.lastfm);
        ui.add_space(14.0);
        ui.separator();

        ui.heading("Historique");
        changed |= history::settings_ui(ui, &mut settings.history);
    });
    changed
}
