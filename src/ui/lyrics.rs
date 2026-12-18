//! Panneau des paroles (à droite) : ligne courante en grand et en blanc, défilement
//! fluide qui la garde centrée, clic sur une ligne = déplacement à son temps.

use std::time::{Duration, Instant};

use eframe::egui::{self, pos2, vec2, Color32, FontId, Sense, Ui};

use super::widgets::{artist_links, clean, paint_cover_w, Env, TEXT_DIM};
use super::{Action, Load};
use crate::model::{Lyrics, VideoId};
use crate::player::PlayerState;

/// Après un défilement à la main, le centrage automatique est suspendu ce temps-là.
const MANUAL_SCROLL_PAUSE: Duration = Duration::from_secs(4);
const FONT_CURRENT: f32 = 24.0;
const FONT_OTHER: f32 = 17.0;
const LINE_GAP: f32 = 14.0;
const FOOTER_H: f32 = 26.0;
/// Largeur du panneau (mode normal) : défaut, minimum, et place minimale laissée au reste.
pub const PANEL_DEFAULT_W: f32 = 380.0;
pub const PANEL_MIN_W: f32 = 280.0;
const PANEL_ROOM_LEFT: f32 = 200.0;
/// Agrandissement du texte en plein écran.
const FULL_SCALE: f32 = 1.7;
const FULL_MAX_WRAP: f32 = 900.0;

/// Bornes (min, max) de la largeur du panneau pour `avail` pixels disponibles.
pub fn panel_width_bounds(avail: f32) -> (f32, f32) {
    (PANEL_MIN_W, (avail - PANEL_ROOM_LEFT).max(PANEL_MIN_W))
}

/// Saisie d'un lien Genius manuel.
#[derive(Default)]
pub struct LinkState {
    pub open: bool,
    pub input: String,
    pub error: Option<String>,
    /// Téléchargement en cours.
    pub busy: bool,
}

/// État du panneau : paroles du titre courant et position de défilement.
pub struct LyricsView {
    /// Titre pour lequel `data` a été demandé.
    pub video: Option<VideoId>,
    pub data: Load<Option<Lyrics>>,
    /// Décalage de défilement lissé (pixels).
    offset: f32,
    manual_until: Option<Instant>,
    /// Dernière ligne journalisée (vérification du suivi en cours de lecture).
    logged_idx: Option<usize>,
    pub link: LinkState,
    /// Mode plein écran des paroles (zone centrale entière).
    pub full: bool,
    /// La fenêtre elle-même a été mise en plein écran (F11) avec ce mode.
    pub os_full: bool,
}

impl LyricsView {
    pub fn new() -> Self {
        LyricsView { video: None, data: Load::Idle, offset: 0.0, manual_until: None, logged_idx: None, link: LinkState::default(), full: false, os_full: false }
    }

    /// Bascule le plein écran des paroles ; `os` = avec la fenêtre en plein écran (F11).
    /// Rend `Some(état)` si l'état plein écran de la fenêtre doit changer.
    pub fn toggle_full(&mut self, os: bool) -> Option<bool> {
        if self.full {
            self.leave_full().then_some(false)
        } else {
            self.full = true;
            self.os_full = os;
            os.then_some(true)
        }
    }

    /// Quitte le plein écran ; `true` si la fenêtre était en plein écran à cause de lui.
    pub fn leave_full(&mut self) -> bool {
        let was_os = self.full && self.os_full;
        self.full = false;
        self.os_full = false;
        was_os
    }

    /// Prépare le chargement pour `id` ; `true` si l'appelant doit lancer la requête.
    pub fn begin_load(&mut self, id: &VideoId) -> bool {
        if self.video.as_ref() == Some(id) {
            return false;
        }
        self.video = Some(id.clone());
        self.data = Load::Loading;
        self.offset = 0.0;
        self.manual_until = None;
        self.logged_idx = None;
        self.link = LinkState::default();
        true
    }

    /// Oublie le résultat courant (nouvelle tentative au prochain dessin).
    pub fn reset(&mut self) {
        self.video = None;
        self.data = Load::Idle;
    }
}

fn centered_message(ui: &mut Ui, text: &str) {
    ui.add_space(24.0);
    ui.vertical_centered(|ui| {
        ui.label(egui::RichText::new(text).color(TEXT_DIM).size(15.0));
    });
}

/// Formulaire du lien Genius : champ + « Valider » ; erreur ou attente affichées dessous.
fn link_form(ui: &mut Ui, actions: &mut Vec<Action>, link: &mut LinkState) {
    ui.label(egui::RichText::new("Lien de la page Genius de ce titre :").color(TEXT_DIM).size(12.5));
    ui.horizontal(|ui| {
        let w = (ui.available_width() - 80.0).max(60.0);
        let edit = ui.add_enabled(
            !link.busy,
            egui::TextEdit::singleline(&mut link.input).hint_text("https://genius.com/…-lyrics").desired_width(w),
        );
        let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let go = ui.add_enabled(!link.busy, egui::Button::new("Valider")).clicked();
        if (go || enter) && !link.busy {
            actions.push(Action::SetGeniusLink(link.input.clone()));
        }
    });
    if link.busy {
        ui.label(egui::RichText::new("Téléchargement des paroles…").color(TEXT_DIM).size(12.0));
    } else if let Some(e) = &link.error {
        ui.label(egui::RichText::new(e.as_str()).color(Color32::from_rgb(255, 170, 160)).size(12.5));
    }
    ui.add_space(4.0);
}

pub fn lyrics_panel(ui: &mut Ui, env: &mut Env, actions: &mut Vec<Action>, view: &mut LyricsView, st: &PlayerState) {
    let full = view.full;
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        if full {
            if let Some(t) = &st.current {
                let (rect, _) = ui.allocate_exact_size(vec2(64.0, 64.0), Sense::hover());
                paint_cover_w(ui, env, &t.thumbnails, rect, 6, 226);
                ui.vertical(|ui| {
                    ui.label(egui::RichText::new(clean(ui, &t.title).into_owned()).size(20.0).strong());
                    ui.label(egui::RichText::new(clean(ui, &t.artists_label()).into_owned()).color(TEXT_DIM).size(15.0));
                });
            }
        } else {
            ui.label(egui::RichText::new("Paroles").size(17.0).strong());
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let (label, tip) = if full { ("Réduire", "Réduire (Échap)") } else { ("Plein écran", "Paroles en plein écran") };
            if ui.button(label).on_hover_text(tip).clicked() {
                actions.push(Action::ToggleLyricsFull);
            }
        });
    });
    ui.add_space(4.0);
    let Some(current) = &st.current else {
        return centered_message(ui, "Rien en lecture.");
    };
    if !current.artists.is_empty() && !full {
        // Artistes du titre en cours, cliquables.
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width().max(60.0), 20.0), Sense::hover());
        artist_links(ui, ui.make_persistent_id("lyrics_artists"), actions, rect.min, &current.artists, FontId::proportional(14.0), TEXT_DIM, rect.width());
        ui.add_space(4.0);
    }
    let LyricsView { data, offset, manual_until, logged_idx, link, .. } = view;
    let lyrics = match data {
        Load::Idle | Load::Loading => return centered_message(ui, "Chargement des paroles…"),
        Load::Failed(e) => {
            centered_message(ui, "Paroles indisponibles");
            ui.add_space(6.0);
            ui.vertical_centered(|ui| {
                ui.label(egui::RichText::new(clean(ui, e).into_owned()).color(TEXT_DIM).size(12.0));
                if ui.button("Réessayer").clicked() {
                    actions.push(Action::RetryLyrics);
                }
            });
            ui.add_space(10.0);
            link_form(ui, actions, link);
            return;
        }
        Load::Ready(None) => {
            centered_message(ui, "Paroles indisponibles");
            ui.add_space(6.0);
            ui.vertical_centered(|ui| {
                if ui.button("Réessayer").clicked() {
                    actions.push(Action::RetryLyrics);
                }
            });
            ui.add_space(10.0);
            link_form(ui, actions, link);
            return;
        }
        Load::Ready(Some(l)) => l,
    };

    if link.open {
        link_form(ui, actions, link);
    }

    let pos_ms = (st.position_secs.max(0.0) * 1000.0) as u32;
    let cur = lyrics.current_index(pos_ms);
    if cur != *logged_idx {
        *logged_idx = cur;
        if let Some(i) = cur {
            log::info!("paroles : ligne {}/{} à {} ms : {:?}", i + 1, lyrics.lines.len(), pos_ms, lyrics.lines[i].text);
        }
    }

    if !lyrics.synced {
        ui.label(egui::RichText::new("Paroles non synchronisées").color(TEXT_DIM).size(12.5).italics());
        ui.add_space(4.0);
    }

    let area_h = (ui.available_height() - FOOTER_H).max(40.0);
    let k = if full { FULL_SCALE } else { 1.0 };
    let wrap = (ui.available_width() - 28.0).min(if full { FULL_MAX_WRAP } else { f32::MAX }).max(60.0);
    let manual = manual_until.is_some_and(|t| t > Instant::now());
    if !manual {
        *manual_until = None;
    }
    // Défilement à la main : molette ou glisser dans la zone.
    let scrolled_by_user = ui.rect_contains_pointer(ui.max_rect())
        && ui.input(|i| i.smooth_scroll_delta != egui::Vec2::ZERO || i.pointer.is_decidedly_dragging());
    if scrolled_by_user {
        *manual_until = Some(Instant::now() + MANUAL_SCROLL_PAUSE);
    }

    let mut area = egui::ScrollArea::vertical().max_height(area_h).auto_shrink([false, false]).scroll_bar_visibility(
        egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded,
    );
    let auto = !manual && !scrolled_by_user && lyrics.synced;
    if auto {
        area = area.vertical_scroll_offset(*offset);
    }

    let mut current_center: Option<f32> = None;
    let mut clicked: Option<f64> = None;
    let out = area.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.add_space(area_h / 2.0 - 20.0);
        let top = ui.cursor().min.y;
        for (i, line) in lyrics.lines.iter().enumerate() {
            let is_cur = cur == Some(i);
            let color = if !lyrics.synced {
                Color32::from_gray(205)
            } else if is_cur {
                Color32::WHITE
            } else if cur.is_some_and(|c| i < c) {
                Color32::from_gray(95)
            } else {
                Color32::from_gray(135)
            };
            if line.text.is_empty() {
                ui.add_space(LINE_GAP * 1.5);
                continue;
            }
            let font = FontId::proportional(k * if is_cur { FONT_CURRENT } else { FONT_OTHER });
            let text = clean(ui, &line.text).into_owned();
            // En plein écran, chaque ligne repliée est centrée (pas seulement le bloc).
            let mut job = egui::text::LayoutJob::simple(text, font, color, wrap);
            if full {
                job.halign = egui::Align::Center;
            }
            let galley = ui.fonts_mut(|f| f.layout_job(job));
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), galley.size().y + LINE_GAP), Sense::click());
            let x = if full { rect.center().x - galley.rect.center().x } else { rect.min.x + 4.0 - galley.rect.min.x };
            ui.painter().galley(pos2(x, rect.min.y + LINE_GAP / 2.0), galley, color);
            if is_cur {
                current_center = Some(rect.center().y - top);
            }
            if lyrics.synced {
                let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                if resp.clicked() {
                    clicked = line.start_ms.map(|ms| ms as f64 / 1000.0);
                }
            }
        }
        ui.add_space(area_h / 2.0);
    });

    if let Some(secs) = clicked {
        actions.push(Action::Seek(secs));
        *manual_until = None;
    }

    // Cible : ligne courante au centre de la zone visible (l'espace ajouté en tête
    // compense la moitié de la hauteur, donc `centre de la ligne` = offset voulu).
    if auto {
        let ideal = current_center.map(|c| (c + area_h / 2.0 - 20.0 - area_h / 2.0).max(0.0));
        match ideal {
            Some(target) => {
                let diff = target - *offset;
                if diff.abs() < 0.5 {
                    *offset = target;
                } else {
                    let dt = ui.input(|i| i.stable_dt).min(0.1);
                    *offset += diff * (1.0 - (-dt * 9.0).exp());
                    ui.ctx().request_repaint();
                }
            }
            None => *offset = 0.0,
        }
    } else {
        // Suivre la position réelle pour reprendre sans saut.
        *offset = out.state.clamped_offset().y;
    }
    if manual {
        ui.ctx().request_repaint_after(MANUAL_SCROLL_PAUSE);
    }

    ui.add_space(4.0);
    let manual_src = lyrics.source == crate::api::SOURCE_GENIUS_MANUAL;
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(format!("Source : {}", lyrics.source)).color(TEXT_DIM).size(12.0));
        if ui.small_button("Lien Genius…").clicked() {
            link.open = !link.open;
            link.error = None;
        }
        if manual_src && ui.small_button("Oublier le lien").clicked() {
            actions.push(Action::ForgetGeniusLink);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn width_bounds() {
        assert_eq!(panel_width_bounds(1200.0), (280.0, 1000.0));
        assert_eq!(panel_width_bounds(400.0), (280.0, 280.0), "fenêtre étroite : max jamais sous le min");
        assert!(PANEL_DEFAULT_W >= panel_width_bounds(1000.0).0);
    }

    #[test]
    fn full_screen_transitions() {
        let mut v = LyricsView::new();
        assert!(!v.full);
        assert_eq!(v.toggle_full(false), None);
        assert!(v.full);
        assert_eq!(v.toggle_full(false), None, "sortie sans plein écran fenêtre");
        assert!(!v.full);
        assert_eq!(v.toggle_full(true), Some(true));
        assert!(v.full && v.os_full);
        assert_eq!(v.toggle_full(false), Some(false), "retour : fenêtre à restaurer");
        assert!(!v.full && !v.os_full);
        assert!(!v.leave_full(), "déjà hors plein écran");
        v.toggle_full(true);
        assert!(v.leave_full());
    }

    #[test]
    fn new_track_resets_link_form() {
        let mut v = LyricsView::new();
        assert!(v.begin_load(&VideoId("a".into())));
        v.link.open = true;
        v.link.input = "x".into();
        assert!(v.begin_load(&VideoId("b".into())));
        assert!(!v.link.open && v.link.input.is_empty());
    }
}
