//! Fenêtre « Modifier la playlist » : nom et photo d'une playlist de la personne connectée.
//!
//! Aucun appel réseau ici : le dessin produit des [`Action`], `App` lance les threads
//! (choix du fichier, envoi à YouTube).

use eframe::egui::{self, vec2, Color32, ColorImage, RichText, Sense, TextureHandle, TextureOptions};

use super::widgets::*;
use super::Action;
use crate::model::*;

/// État de la fenêtre ouverte pour une playlist.
pub(crate) struct PlaylistEditor {
    pub id: PlaylistId,
    /// Nom actuel sur YouTube.
    pub original: String,
    pub name: String,
    /// Photo actuelle (affichée tant qu'aucune nouvelle n'est choisie).
    pub thumbs: Vec<Thumbnail>,
    /// Nouvelle photo choisie (octets du fichier) et son aperçu.
    pub image: Option<Vec<u8>>,
    pub preview: Option<TextureHandle>,
    /// Revenir à la mosaïque automatique de YouTube.
    pub reset: bool,
    /// Sélecteur de fichier ouvert.
    pub picking: bool,
    /// Enregistrement en cours.
    pub busy: bool,
    pub error: Option<String>,
}

impl PlaylistEditor {
    pub fn new(id: PlaylistId, title: &str, thumbs: &[Thumbnail]) -> PlaylistEditor {
        PlaylistEditor {
            id,
            original: title.to_string(),
            name: title.to_string(),
            thumbs: thumbs.to_vec(),
            image: None,
            preview: None,
            reset: false,
            picking: false,
            busy: false,
            error: None,
        }
    }

    /// Nouveau nom à envoyer (`None` s'il est inchangé).
    pub fn new_name(&self) -> Option<String> {
        let n = self.name.trim();
        (!n.is_empty() && n != self.original.trim()).then(|| n.to_string())
    }

    pub fn has_changes(&self) -> bool {
        self.new_name().is_some() || self.image.is_some() || self.reset
    }

    /// Photo choisie : octets et aperçu décodé.
    pub fn set_image(&mut self, ctx: &egui::Context, bytes: Vec<u8>, preview: ColorImage) {
        self.preview = Some(ctx.load_texture("playlist_cover_preview", preview, TextureOptions::LINEAR));
        self.image = Some(bytes);
        self.reset = false;
        self.error = None;
    }
}

/// Lit le fichier choisi et prépare un aperçu carré (centre de l'image, comme sur YouTube).
pub(crate) fn load_cover_file(path: &std::path::Path) -> Result<(Vec<u8>, ColorImage), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("lecture du fichier impossible : {e}"))?;
    let img = image::load_from_memory(&bytes).map_err(|_| "format d'image non reconnu (PNG ou JPEG)".to_string())?;
    let side = img.width().min(img.height());
    if side < 200 {
        return Err("image trop petite (200 px minimum de côté)".into());
    }
    let square = img
        .crop_imm((img.width() - side) / 2, (img.height() - side) / 2, side, side)
        .thumbnail(320, 320)
        .to_rgba8();
    let size = [square.width() as usize, square.height() as usize];
    Ok((bytes, ColorImage::from_rgba_unmultiplied(size, square.as_raw())))
}

const COVER: f32 = 168.0;

pub(crate) fn show(ctx: &egui::Context, env: &mut Env, actions: &mut Vec<Action>, e: &mut PlaylistEditor) {
    let modal = egui::Modal::new(egui::Id::NULL.with("playlist_editor")).show(ctx, |ui| {
        ui.set_width(520.0);
        ui.label(RichText::new("Modifier la playlist").size(19.0).strong().color(Color32::WHITE));
        ui.add_space(14.0);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            // Photo et ses boutons.
            ui.vertical(|ui| {
                ui.set_width(COVER);
                let (rect, resp) = ui.allocate_exact_size(vec2(COVER, COVER), Sense::click());
                let shadow = egui::epaint::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(120) };
                ui.painter().add(shadow.as_shape(rect, egui::CornerRadius::same(10)));
                match (&e.preview, e.reset) {
                    (Some(tex), _) => {
                        egui::Image::new((tex.id(), rect.size())).corner_radius(10).paint_at(ui, rect);
                    }
                    (None, true) => {
                        paint_cover(ui, env, &[], rect, 10);
                        ui.painter().text(
                            rect.center_bottom() - vec2(0.0, 16.0),
                            egui::Align2::CENTER_CENTER,
                            "Mosaïque automatique",
                            egui::FontId::proportional(12.0),
                            TEXT_DIM,
                        );
                    }
                    (None, false) => paint_cover(ui, env, &e.thumbs, rect, 10),
                }
                if resp.hovered() && !e.busy {
                    ui.painter().rect_filled(rect, 10.0, Color32::from_black_alpha(110));
                    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "Choisir une photo", egui::FontId::proportional(14.0), Color32::WHITE);
                }
                let pick_clicked = resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
                ui.add_space(4.0);
                let label = if e.picking { "Ouverture…" } else { "Choisir une photo…" };
                let pick = pill_button(ui, label, false, false, !e.busy && !e.picking);
                if (pick.clicked() || pick_clicked) && !e.busy && !e.picking {
                    actions.push(Action::PickPlaylistCover);
                }
                let can_reset = !e.busy && (e.image.is_some() || !e.reset);
                if pill_button(ui, "Photo automatique", false, false, can_reset)
                    .on_hover_text("Retirer la photo personnalisée : YouTube remet sa mosaïque")
                    .clicked()
                {
                    e.image = None;
                    e.preview = None;
                    e.reset = true;
                }
            });
            ui.add_space(12.0);
            // Nom.
            ui.vertical(|ui| {
                ui.label(RichText::new("Nom").color(TEXT_DIM).size(13.0));
                let edit = egui::TextEdit::singleline(&mut e.name)
                    .desired_width(f32::INFINITY)
                    .char_limit(150)
                    .margin(vec2(12.0, 9.0));
                ui.add_enabled(!e.busy, edit);
                ui.add_space(10.0);
                ui.label(
                    RichText::new(
                        "La photo est recadrée en carré au centre. YouTube peut demander d'avoir validé un \
                         numéro de téléphone sur le compte pour accepter une photo personnalisée.",
                    )
                    .size(12.0)
                    .color(TEXT_DIM),
                );
                if let Some(err) = &e.error {
                    ui.add_space(8.0);
                    ui.label(RichText::new(clean(ui, err).into_owned()).size(12.5).color(Color32::from_rgb(255, 150, 140)));
                }
            });
        });
        ui.add_space(16.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let ready = e.has_changes() && !e.name.trim().is_empty() && !e.busy;
            let label = if e.busy { "Enregistrement…" } else { "Enregistrer" };
            if pill_button(ui, label, true, false, ready).clicked() {
                actions.push(Action::SavePlaylistEdit);
            }
            if pill_button(ui, "Annuler", false, false, !e.busy).clicked() {
                actions.push(Action::ClosePlaylistEditor);
            }
            if e.busy {
                ui.spinner();
            }
        });
    });
    if modal.should_close() && !e.busy {
        actions.push(Action::ClosePlaylistEditor);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_real_changes_are_sent() {
        let mut e = PlaylistEditor::new(PlaylistId("PL1".into()), "Ma liste", &[]);
        assert!(!e.has_changes());
        e.name = "  Ma liste ".into();
        assert_eq!(e.new_name(), None, "espaces autour : même nom");
        e.name = "   ".into();
        assert!(!e.has_changes(), "un nom vide n'est pas envoyé");
        e.name = "Nouveau nom".into();
        assert_eq!(e.new_name().as_deref(), Some("Nouveau nom"));
        let mut e = PlaylistEditor::new(PlaylistId("PL1".into()), "Ma liste", &[]);
        e.reset = true;
        assert!(e.has_changes());
    }
}
