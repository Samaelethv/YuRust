//! Interface hors ligne : état du bouton « Tout télécharger », filtre, page « Téléchargements »,
//! indicateur de ligne et détection du réseau.

use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, RichText, Sense, Stroke, Ui};

use super::util::fmt_duration;
use super::widgets::*;
use super::Action;
use crate::model::{Track, VideoId};
use crate::offline::{self, DownloadStatus, DownloadedTrack};

// ---------------------------------------------------------------- logique pure

/// État du bouton « Tout télécharger » d'une liste de titres.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AllState {
    /// Liste vide : rien à télécharger.
    Empty,
    /// Des titres manquent et rien n'est en cours.
    Idle { missing: usize },
    /// Des titres sont en file ou en cours : `done` sur `total` déjà téléchargés.
    InProgress { done: usize, total: usize },
    /// Tous les titres sont téléchargés.
    Done,
}

/// Calcule l'état à partir du statut de chaque titre (`None` : inconnu du téléchargeur).
pub fn all_state(statuses: &[Option<DownloadStatus>]) -> AllState {
    let total = statuses.len();
    if total == 0 {
        return AllState::Empty;
    }
    let done = statuses.iter().filter(|s| matches!(s, Some(DownloadStatus::Terminé))).count();
    let active = statuses
        .iter()
        .filter(|s| matches!(s, Some(DownloadStatus::EnFile | DownloadStatus::EnCours { .. })))
        .count();
    if done == total {
        AllState::Done
    } else if active > 0 {
        AllState::InProgress { done, total }
    } else {
        AllState::Idle { missing: total - done }
    }
}

impl AllState {
    /// Libellé du bouton.
    pub fn label(&self) -> String {
        match self {
            AllState::Empty | AllState::Idle { .. } => "Tout télécharger".to_string(),
            AllState::InProgress { done, total } => format!("Téléchargement {done} / {total}"),
            AllState::Done => "Téléchargé".to_string(),
        }
    }

    /// Le bouton déclenche un téléchargement.
    pub fn clickable(&self) -> bool {
        matches!(self, AllState::Idle { .. })
    }
}

/// Minuscules sans accents (suffisant pour le français) : filtre insensible à la casse et aux accents.
fn fold(s: &str) -> String {
    s.chars()
        .flat_map(|c| c.to_lowercase())
        .map(|c| match c {
            'à' | 'â' | 'ä' | 'á' | 'ã' => 'a',
            'ç' => 'c',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'î' | 'ï' | 'í' => 'i',
            'ô' | 'ö' | 'ó' | 'õ' => 'o',
            'ù' | 'û' | 'ü' | 'ú' => 'u',
            'ÿ' => 'y',
            c => c,
        })
        .collect()
}

/// Indices des titres dont le titre, un artiste ou l'album contient `query` (tous les mots).
pub fn filter_indices(list: &[DownloadedTrack], query: &str) -> Vec<usize> {
    let words: Vec<String> = fold(query).split_whitespace().map(str::to_string).collect();
    list.iter()
        .enumerate()
        .filter(|(_, d)| {
            if words.is_empty() {
                return true;
            }
            let t = &d.track;
            let hay = fold(&format!(
                "{} {} {}",
                t.title,
                t.artists_label(),
                t.album.as_ref().map(|a| a.name.as_str()).unwrap_or("")
            ));
            words.iter().all(|w| hay.contains(w.as_str()))
        })
        .map(|(i, _)| i)
        .collect()
}

/// Taille lisible : « 12,3 Mo ».
pub fn fmt_size(bytes: u64) -> String {
    let b = bytes as f64;
    let (v, unit) = if b >= 1024.0 * 1024.0 * 1024.0 {
        (b / (1024.0 * 1024.0 * 1024.0), "Go")
    } else if b >= 1024.0 * 1024.0 {
        (b / (1024.0 * 1024.0), "Mo")
    } else {
        (b / 1024.0, "Ko")
    };
    format!("{v:.1} {unit}").replace('.', ",")
}

/// Fraction (0..=1) d'un téléchargement en cours ; `None` sans total connu.
pub fn progress_fraction(status: &DownloadStatus) -> Option<f32> {
    match status {
        DownloadStatus::EnCours { octets, total } if *total > 0 => Some((*octets as f32 / *total as f32).clamp(0.0, 1.0)),
        _ => None,
    }
}

// ---------------------------------------------------------------- état de la page

pub struct DownloadsView {
    pub filter: String,
    pub list: Vec<DownloadedTrack>,
    pub active: Vec<(Track, DownloadStatus)>,
    pub total: u64,
    generation: u64,
}

impl DownloadsView {
    pub fn new() -> DownloadsView {
        DownloadsView { filter: String::new(), list: Vec::new(), active: Vec::new(), total: 0, generation: 0 }
    }

    /// Relit le moteur s'il a changé depuis la dernière fois.
    pub fn refresh(&mut self) {
        let (Some(store), Some(dl)) = (offline::store(), offline::downloader()) else { return };
        let g = store.generation();
        if g != self.generation {
            self.generation = g;
            self.list = store.list();
            self.total = store.total_size();
            self.active = dl.active();
        }
    }
}

// ---------------------------------------------------------------- réseau

/// Hôte joint pour savoir si le réseau est disponible (aucune donnée envoyée : simple connexion TCP).
const PROBE_HOST: (&str, u16) = ("music.youtube.com", 443);

/// `true` si l'hôte YouTube Music est joignable (bloquant, ~3 s au plus par adresse).
pub fn network_available() -> bool {
    let Ok(addrs) = PROBE_HOST.to_socket_addrs() else { return false };
    addrs.into_iter().take(4).any(|a| TcpStream::connect_timeout(&a, Duration::from_secs(3)).is_ok())
}

// ---------------------------------------------------------------- statut d'un titre

pub fn status_of(id: &VideoId) -> Option<DownloadStatus> {
    offline::downloader().and_then(|d| d.status(id))
}

/// Clé d'image pour la pochette locale d'un titre téléchargé (voir `images.rs`).
pub fn local_cover_key(id: &VideoId) -> Option<String> {
    let p = offline::store()?.cover_path(id)?;
    Some(format!("{}{}", super::images::LOCAL_PREFIX, p.display()))
}

/// Petit indicateur à droite d'une ligne : téléchargé (coche verte), en file (cercle),
/// en cours (anneau de progression), échec (point rouge).
pub fn paint_status(ui: &Ui, center: egui::Pos2, status: &DownloadStatus) {
    let p = ui.painter();
    let r = 7.0;
    match status {
        DownloadStatus::Terminé => {
            let green = Color32::from_rgb(70, 190, 110);
            p.circle_filled(center, r, green);
            paint_check(p, center, 8.0, Color32::BLACK);
        }
        DownloadStatus::EnFile => {
            p.circle_stroke(center, r - 1.0, Stroke::new(1.5, Color32::from_gray(130)));
        }
        DownloadStatus::EnCours { .. } => {
            p.circle_stroke(center, r - 1.0, Stroke::new(1.5, Color32::from_gray(70)));
            let f = progress_fraction(status).unwrap_or(0.05).max(0.05);
            let n = 24;
            let pts: Vec<egui::Pos2> = (0..=n)
                .map(|i| {
                    let a = -std::f32::consts::FRAC_PI_2 + f * std::f32::consts::TAU * i as f32 / n as f32;
                    pos2(center.x + (r - 1.0) * a.cos(), center.y + (r - 1.0) * a.sin())
                })
                .collect();
            p.add(egui::Shape::line(pts, Stroke::new(2.0, ACCENT)));
        }
        DownloadStatus::Échec(_) => {
            p.circle_filled(center, 4.0, Color32::from_rgb(235, 80, 70));
        }
    }
}

// ---------------------------------------------------------------- page « Téléchargements »

const ACTIVE_SHOWN: usize = 5;
const DL_ROW_H: f32 = 52.0;

pub fn page(ui: &mut Ui, env: &mut Env, actions: &mut Vec<Action>, view: &mut DownloadsView) {
    ui.label(RichText::new("Téléchargements").size(22.0).strong());
    ui.add_space(4.0);
    let n = view.list.len();
    let summary = if n == 0 {
        "Aucun titre téléchargé".to_string()
    } else {
        format!("{n} titre{} · {}", if n > 1 { "s" } else { "" }, fmt_size(view.total))
    };
    ui.label(RichText::new(summary).color(TEXT_DIM));
    ui.add_space(8.0);

    let shown = filter_indices(&view.list, &view.filter);
    ui.horizontal(|ui| {
        let play = egui::Button::new(RichText::new("Tout lire").color(Color32::BLACK).strong())
            .fill(ACCENT)
            .min_size(vec2(100.0, 32.0));
        if ui.add_enabled(!shown.is_empty(), play).clicked() {
            actions.push(Action::PlayQueue(shown.iter().map(|&i| view.list[i].track.clone()).collect(), 0));
        }
        let edit = egui::TextEdit::singleline(&mut view.filter)
            .hint_text("Filtrer les téléchargements…")
            .desired_width(260.0)
            .margin(vec2(10.0, 8.0));
        ui.add(edit);
    });
    ui.add_space(8.0);

    if !view.active.is_empty() {
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("En cours ({})", view.active.len())).size(16.0).strong());
            if view.active.len() > 1 && ui.small_button("Tout annuler").clicked() {
                actions.push(Action::CancelAllDownloads);
            }
        });
        ui.add_space(2.0);
        for (track, status) in view.active.iter().take(ACTIVE_SHOWN) {
            active_row(ui, actions, track, status);
        }
        if view.active.len() > ACTIVE_SHOWN {
            ui.label(RichText::new(format!("… et {} autre(s)", view.active.len() - ACTIVE_SHOWN)).color(TEXT_DIM));
        }
        ui.add_space(8.0);
    }

    if view.list.is_empty() {
        if view.active.is_empty() {
            ui.label(
                RichText::new("Clic droit sur un titre, ou « Tout télécharger » sur une playlist ou un album, pour l'écouter sans connexion.")
                    .color(TEXT_DIM),
            );
        }
        return;
    }
    if shown.is_empty() {
        ui.label(RichText::new("Aucun résultat.").color(TEXT_DIM));
        return;
    }
    egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, DL_ROW_H, shown.len(), |ui, range| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for pos in range {
            let d = &view.list[shown[pos]];
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), DL_ROW_H), Sense::click());
            let playing = env.current == Some(&d.track.video_id);
            if resp.hovered() {
                ui.painter().rect_filled(rect, 6.0, Color32::from_gray(34));
            }
            let cy = rect.center().y;
            let x0 = rect.min.x + 8.0;
            let cover = egui::Rect::from_center_size(pos2(x0 + ROW_THUMB / 2.0, cy), vec2(ROW_THUMB, ROW_THUMB));
            let local = if d.has_cover { local_cover_key(&d.track.video_id) } else { None };
            match local {
                Some(key) => paint_cover_key(ui, env, Some(&key), cover, 4),
                None => paint_cover_w(ui, env, &d.track.thumbnails, cover, 4, SMALL_THUMB_WIDTH),
            }
            let tx = x0 + ROW_THUMB + 10.0;
            let right = 150.0;
            let body = (rect.max.x - tx - right).max(60.0);
            let color = if playing { ACCENT } else { Color32::WHITE };
            paint_text(ui, pos2(tx, cy - 17.0), &d.track.title, FontId::proportional(14.5), color, body);
            paint_text(ui, pos2(tx, cy + 2.0), &d.track.artists_label(), FontId::proportional(13.0), TEXT_DIM, body);
            ui.painter().text(
                pos2(rect.max.x - 12.0, cy),
                Align2::RIGHT_CENTER,
                d.track.duration_secs.map(|s| fmt_duration(s as u64)).unwrap_or_default(),
                FontId::monospace(12.5),
                TEXT_DIM,
            );
            ui.painter().text(
                pos2(rect.max.x - 62.0, cy),
                Align2::RIGHT_CENTER,
                fmt_size(d.size_bytes),
                FontId::proportional(12.0),
                TEXT_DIM,
            );
            if resp.clicked() {
                let tracks: Vec<Track> = shown.iter().map(|&i| view.list[i].track.clone()).collect();
                actions.push(Action::PlayQueue(tracks, pos));
            }
            let logged_in = env.logged_in;
            resp.context_menu(|ui| track_menu(ui, &d.track, actions, logged_in));
        }
    });
}

fn active_row(ui: &mut Ui, actions: &mut Vec<Action>, track: &Track, status: &DownloadStatus) {
    ui.horizontal(|ui| {
        ui.set_height(26.0);
        let w = (ui.available_width() - 330.0).clamp(80.0, 360.0);
        let (rect, _) = ui.allocate_exact_size(vec2(w, 20.0), Sense::hover());
        paint_text(ui, rect.min + vec2(0.0, 2.0), &track.title, FontId::proportional(14.0), Color32::WHITE, w);
        match status {
            DownloadStatus::EnCours { .. } => {
                let f = progress_fraction(status).unwrap_or(0.0);
                ui.add(egui::ProgressBar::new(f).desired_width(140.0).text(format!("{} %", (f * 100.0) as u32)));
            }
            DownloadStatus::EnFile => {
                ui.label(RichText::new("En attente").color(TEXT_DIM));
            }
            DownloadStatus::Échec(e) => {
                ui.label(RichText::new("Échec").color(Color32::from_rgb(240, 120, 110))).on_hover_text(e.as_str());
                if ui.small_button("Réessayer").clicked() {
                    actions.push(Action::Download(track.clone()));
                }
            }
            DownloadStatus::Terminé => {}
        }
        let label = if matches!(status, DownloadStatus::Échec(_)) { "Retirer" } else { "Annuler" };
        if ui.small_button(label).clicked() {
            actions.push(Action::CancelDownload(track.video_id.clone()));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AlbumRef, ArtistRef, LikeStatus};

    fn st(s: DownloadStatus) -> Option<DownloadStatus> {
        Some(s)
    }

    #[test]
    fn all_state_empty_list() {
        assert_eq!(all_state(&[]), AllState::Empty);
    }

    #[test]
    fn all_state_nothing_downloaded_is_idle() {
        let s = all_state(&[None, None, None]);
        assert_eq!(s, AllState::Idle { missing: 3 });
        assert!(s.clickable());
        assert_eq!(s.label(), "Tout télécharger");
    }

    #[test]
    fn all_state_counts_progress() {
        let s = all_state(&[
            st(DownloadStatus::Terminé),
            st(DownloadStatus::EnCours { octets: 1, total: 10 }),
            st(DownloadStatus::EnFile),
            None,
        ]);
        assert_eq!(s, AllState::InProgress { done: 1, total: 4 });
        assert!(!s.clickable());
        assert_eq!(s.label(), "Téléchargement 1 / 4");
    }

    #[test]
    fn all_state_done_when_everything_is_there() {
        let s = all_state(&[st(DownloadStatus::Terminé), st(DownloadStatus::Terminé)]);
        assert_eq!(s, AllState::Done);
        assert!(!s.clickable());
        assert_eq!(s.label(), "Téléchargé");
    }

    #[test]
    fn all_state_failures_can_be_retried() {
        let s = all_state(&[st(DownloadStatus::Terminé), st(DownloadStatus::Échec("x".into()))]);
        assert_eq!(s, AllState::Idle { missing: 1 });
        assert!(s.clickable());
    }

    fn dl(id: &str, title: &str, artist: &str, album: Option<&str>) -> DownloadedTrack {
        DownloadedTrack {
            track: Track {
                video_id: VideoId(id.into()),
                title: title.into(),
                artists: vec![ArtistRef { name: artist.into(), browse_id: None }],
                album: album.map(|a| AlbumRef { name: a.into(), browse_id: None }),
                duration_secs: Some(200),
                thumbnails: vec![],
                like_status: LikeStatus::Indifferent,
                not_interested: None,
            },
            size_bytes: 1,
            downloaded_at: 0,
            has_cover: false,
        }
    }

    #[test]
    fn filter_matches_title_artist_album_without_case_or_accents() {
        let list = vec![
            dl("a", "Get Lucky", "Daft Punk", Some("Random Access Memories")),
            dl("b", "Élévation", "Céline", None),
            dl("c", "Autre", "Quelqu'un", Some("Get Lucky EP")),
        ];
        assert_eq!(filter_indices(&list, ""), vec![0, 1, 2]);
        assert_eq!(filter_indices(&list, "  "), vec![0, 1, 2]);
        assert_eq!(filter_indices(&list, "DAFT"), vec![0]);
        assert_eq!(filter_indices(&list, "elevation celine"), vec![1]);
        assert_eq!(filter_indices(&list, "get lucky"), vec![0, 2]);
        assert_eq!(filter_indices(&list, "zzz"), Vec::<usize>::new());
    }

    #[test]
    fn size_formatting() {
        assert_eq!(fmt_size(512), "0,5 Ko");
        assert_eq!(fmt_size(5 * 1024 * 1024 + 300 * 1024), "5,3 Mo");
        assert_eq!(fmt_size(3 * 1024 * 1024 * 1024), "3,0 Go");
    }

    #[test]
    fn progress_fraction_is_clamped() {
        assert_eq!(progress_fraction(&DownloadStatus::EnCours { octets: 5, total: 10 }), Some(0.5));
        assert_eq!(progress_fraction(&DownloadStatus::EnCours { octets: 50, total: 10 }), Some(1.0));
        assert_eq!(progress_fraction(&DownloadStatus::EnCours { octets: 5, total: 0 }), None);
        assert_eq!(progress_fraction(&DownloadStatus::EnFile), None);
    }
}
