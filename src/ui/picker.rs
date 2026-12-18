//! Fenêtre modale « Enregistrer dans une playlist » (clic droit › Ajouter à une playlist).
//!
//! Aucun appel réseau ici : le dessin produit des [`Action`], `App` lance les threads.

use std::collections::HashSet;

use eframe::egui::{self, pos2, vec2, Color32, FontId, Rect, RichText, Sense};

use super::widgets::*;
use super::{Action, Load};
use crate::api::Privacy;
use crate::model::*;

/// État de la fenêtre ouverte pour un titre.
pub(crate) struct Picker {
    pub track: Track,
    pub list: Load<Vec<PlaylistSummary>>,
    /// Playlists dont on sait, depuis l'ouverture, qu'elles contiennent le titre
    /// (YouTube ne l'indique pas dans la liste : on l'apprend à l'ajout).
    pub present: HashSet<PlaylistId>,
    /// Ajout en cours vers cette playlist.
    pub busy: Option<PlaylistId>,
    pub form_open: bool,
    pub new_title: String,
    pub privacy: Privacy,
    pub creating: bool,
}

impl Picker {
    pub fn new(track: Track) -> Picker {
        Picker {
            track,
            list: Load::Loading,
            present: HashSet::new(),
            busy: None,
            form_open: false,
            new_title: String::new(),
            privacy: Privacy::Private,
            creating: false,
        }
    }
}

const THUMB: f32 = 36.0;
const ROW: f32 = 46.0;

pub(crate) fn show(ctx: &egui::Context, env: &mut Env, actions: &mut Vec<Action>, p: &mut Picker) {
    let modal = egui::Modal::new(egui::Id::NULL.with("playlist_picker")).show(ctx, |ui| {
        ui.set_width(360.0);
        ui.label(RichText::new("Enregistrer dans une playlist").size(17.0).strong());
        let title = clean(ui, &p.track.title).into_owned();
        ui.label(RichText::new(title).size(12.5).color(TEXT_DIM));
        ui.add_space(8.0);

        match &p.list {
            Load::Idle | Load::Loading => {
                ui.add_space(24.0);
                ui.vertical_centered(|ui| {
                    ui.spinner();
                    ui.label(RichText::new("Chargement…").color(TEXT_DIM));
                });
                ui.add_space(24.0);
            }
            Load::Failed(e) => {
                ui.label(RichText::new(format!("Playlists indisponibles : {e}")).color(Color32::from_rgb(255, 170, 160)));
                if ui.button("Réessayer").clicked() {
                    actions.push(Action::OpenPlaylistPicker(p.track.clone()));
                }
            }
            Load::Ready(list) if list.is_empty() => {
                ui.label(RichText::new("Aucune playlist pour l'instant.").color(TEXT_DIM));
            }
            Load::Ready(list) => {
                egui::ScrollArea::vertical().max_height(300.0).auto_shrink([false, true]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for pl in list {
                        playlist_row(ui, env, actions, pl, &p.present, p.busy.as_ref());
                    }
                });
            }
        }

        ui.add_space(8.0);
        ui.separator();
        ui.add_space(4.0);
        new_playlist_section(ui, actions, p);
        ui.add_space(6.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Fermer").clicked() {
                actions.push(Action::ClosePicker);
            }
        });
    });
    if modal.should_close() {
        actions.push(Action::ClosePicker);
    }
}

fn playlist_row(
    ui: &mut egui::Ui,
    env: &mut Env,
    actions: &mut Vec<Action>,
    pl: &PlaylistSummary,
    present: &HashSet<PlaylistId>,
    busy: Option<&PlaylistId>,
) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, 6.0, Color32::from_gray(40));
    }
    let cover = Rect::from_min_size(rect.min + vec2(4.0, (ROW - THUMB) / 2.0), vec2(THUMB, THUMB));
    paint_cover_w(ui, env, &pl.thumbnails, cover, 4, SMALL_THUMB_WIDTH);
    let tx = cover.max.x + 10.0;
    let w = rect.max.x - tx - 34.0;
    paint_text(ui, pos2(tx, rect.min.y + 6.0), &pl.title, FontId::proportional(14.0), Color32::WHITE, w);
    if let Some(n) = &pl.track_count {
        paint_text(ui, pos2(tx, rect.min.y + 25.0), n, FontId::proportional(12.0), TEXT_DIM, w);
    }
    let right = pos2(rect.max.x - 16.0, rect.center().y);
    if busy == Some(&pl.id) {
        ui.put(Rect::from_center_size(right, vec2(16.0, 16.0)), egui::Spinner::new());
    } else if present.contains(&pl.id) {
        paint_check(ui.painter(), right, 14.0, ACCENT);
    }
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.clicked() && busy.is_none() {
        actions.push(Action::PickPlaylist(pl.clone()));
    }
}

fn new_playlist_section(ui: &mut egui::Ui, actions: &mut Vec<Action>, p: &mut Picker) {
    if !p.form_open {
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
        if resp.hovered() {
            ui.painter().rect_filled(rect, 6.0, Color32::from_gray(40));
        }
        paint_plus(ui.painter(), pos2(rect.min.x + 20.0, rect.center().y), 14.0, Color32::WHITE);
        ui.painter().text(
            pos2(rect.min.x + 40.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            "Nouvelle playlist",
            FontId::proportional(14.0),
            Color32::WHITE,
        );
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            p.form_open = true;
        }
        return;
    }
    let edit = egui::TextEdit::singleline(&mut p.new_title)
        .hint_text("Nom de la playlist")
        .desired_width(f32::INFINITY)
        .char_limit(150);
    let edit_resp = ui.add_enabled(!p.creating, edit);
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        for (value, label) in [
            (Privacy::Private, "Privée"),
            (Privacy::Unlisted, "Non répertoriée"),
            (Privacy::Public, "Publique"),
        ] {
            ui.selectable_value(&mut p.privacy, value, label);
        }
    });
    ui.add_space(4.0);
    let name = p.new_title.trim().to_string();
    let submit_key = edit_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    ui.horizontal(|ui| {
        let create = ui.add_enabled(!p.creating && !name.is_empty(), egui::Button::new("Créer et ajouter"));
        if p.creating {
            ui.spinner();
        }
        if (create.clicked() || (submit_key && !name.is_empty())) && !p.creating {
            actions.push(Action::CreatePlaylist { title: name.clone(), privacy: p.privacy });
        }
    });
}
