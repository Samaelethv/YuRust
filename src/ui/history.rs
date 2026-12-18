//! Page « Historique » : écoutes du compte YouTube Music (connecté) et historique local.

use eframe::egui::{self, Color32, RichText, Ui};

use super::screens::load_view;
use super::widgets::{track_row, Env, TEXT_DIM};
use super::{Action, Load};
use crate::api::HistorySection;
use crate::model::Track;

/// Données de la page (chargées hors du thread de rendu).
pub struct HistoryState {
    pub account: Load<Vec<HistorySection>>,
    pub local: Vec<Track>,
}

impl HistoryState {
    pub fn new() -> HistoryState {
        HistoryState { account: Load::Idle, local: Vec::new() }
    }
}

pub fn history_page(ui: &mut Ui, env: &mut Env, actions: &mut Vec<Action>, st: &HistoryState) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("Historique").size(22.0).strong());
        ui.add_space(12.0);
        if ui.button("Actualiser").clicked() {
            actions.push(Action::RefreshHistory);
        }
        if ui.add_enabled(!st.local.is_empty(), egui::Button::new("Effacer l'historique local")).clicked() {
            actions.push(Action::ClearLocalHistory);
        }
    });
    ui.add_space(6.0);

    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        if env.logged_in {
            match &st.account {
                Load::Failed(e) => {
                    ui.label(
                        RichText::new(format!("Historique du compte indisponible ({e}). Historique local :"))
                            .color(Color32::from_rgb(240, 120, 110)),
                    );
                    ui.add_space(8.0);
                    local_section(ui, env, actions, &st.local);
                }
                _ => load_view(ui, &st.account, Action::RefreshHistory, actions, |ui, sections, actions| {
                    if sections.is_empty() {
                        ui.label(RichText::new("Aucune écoute dans l'historique du compte.").color(TEXT_DIM));
                    }
                    for s in sections {
                        ui.add_space(10.0);
                        ui.label(RichText::new(&s.title).size(17.0).strong());
                        ui.add_space(4.0);
                        for i in 0..s.tracks.len() {
                            track_row(ui, env, actions, &s.tracks, i, false, None);
                        }
                    }
                }),
            }
        } else {
            ui.label(
                RichText::new("Hors connexion : seul l'historique local de cette application est affiché.")
                    .color(TEXT_DIM),
            );
            ui.add_space(8.0);
            local_section(ui, env, actions, &st.local);
        }
    });
}

fn local_section(ui: &mut Ui, env: &mut Env, actions: &mut Vec<Action>, tracks: &[Track]) {
    if tracks.is_empty() {
        ui.label(RichText::new("Aucun titre dans l'historique local.").color(TEXT_DIM));
        return;
    }
    ui.label(RichText::new("Historique local").size(17.0).strong());
    ui.add_space(4.0);
    for i in 0..tracks.len() {
        track_row(ui, env, actions, tracks, i, false, None);
    }
}
