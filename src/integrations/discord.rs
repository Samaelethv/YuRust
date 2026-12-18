//! Discord Rich Presence : « Écoute … » avec titre, artistes, pochette et progression.
//!
//! La logique pure (état de lecture → `ActivityData`) est séparée des E/S IPC pour être testée.
//! Les E/S sont paresseuses : on ne se connecte qu'à partir d'un événement de lecture, avec une
//! nouvelle tentative silencieuse au plus toutes les 15 s si Discord est fermé.

use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use discord_rich_presence::activity::{Activity, ActivityType, Assets, Button, Timestamps};
use discord_rich_presence::{DiscordIpc, DiscordIpcClient};
use eframe::egui::{self, Ui};

use super::{Integration, PlaybackEvent, SharedSettings};
use crate::model::{Thumbnail, Track};
use crate::settings::DiscordSettings;

/// Longueur maximale (en caractères) d'un champ texte de l'activité.
const MAX_FIELD_CHARS: usize = 128;
/// Délai minimal entre deux mises à jour de l'activité.
const MIN_UPDATE_INTERVAL: Duration = Duration::from_secs(2);
/// Délai entre deux tentatives de connexion quand Discord est introuvable.
const RECONNECT_INTERVAL: Duration = Duration::from_secs(15);

// ------------------------------------------------------------ logique pure

/// Contenu (pur, comparable) d'une activité Discord.
#[derive(Clone, Debug, PartialEq)]
pub struct ActivityData {
    pub details: String,
    pub state: String,
    pub large_image: Option<String>,
    pub large_text: Option<String>,
    /// Millisecondes Unix.
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
    pub button_url: String,
}

/// Tronque à `MAX_FIELD_CHARS` caractères (avec « … ») et complète les champs de moins de 2
/// caractères (Discord les refuse).
pub fn clean_field(s: &str) -> String {
    let s = s.trim();
    let n = s.chars().count();
    let mut out: String = if n > MAX_FIELD_CHARS {
        let mut t: String = s.chars().take(MAX_FIELD_CHARS - 1).collect();
        t.push('…');
        t
    } else {
        s.to_string()
    };
    while out.chars().count() < 2 {
        out.push('\u{200B}');
    }
    out
}

/// La plus grande miniature carrée disponible, sinon la plus grande tout court.
pub fn pick_cover(thumbs: &[Thumbnail]) -> Option<&Thumbnail> {
    let usable = || thumbs.iter().filter(|t| t.url.starts_with("http"));
    usable()
        .filter(|t| t.width > 0 && t.width == t.height)
        .max_by_key(|t| t.width)
        .or_else(|| usable().max_by_key(|t| t.width.max(t.height)))
}

/// Construit l'activité. `start_ms` : début (virtuel) de la lecture en cours, `None` en pause.
pub fn build_activity(track: &Track, duration_secs: Option<f64>, start_ms: Option<i64>) -> ActivityData {
    let artists = track.artists_label();
    let playing = start_ms.is_some();
    let state = if !playing {
        "En pause".to_string()
    } else if artists.is_empty() {
        "Artiste inconnu".to_string()
    } else {
        artists
    };
    let end_ms = match (start_ms, duration_secs) {
        (Some(s), Some(d)) if d > 0.0 => Some(s + (d * 1000.0) as i64),
        _ => None,
    };
    let album = track.album.as_ref().map(|a| a.name.trim()).filter(|n| !n.is_empty());
    ActivityData {
        details: clean_field(&track.title),
        state: clean_field(&state),
        large_image: pick_cover(&track.thumbnails).map(|t| t.url.clone()),
        large_text: album.map(clean_field),
        start_ms,
        end_ms,
        button_url: format!("https://music.youtube.com/watch?v={}", track.video_id.0),
    }
}

/// État de lecture suivi à partir des événements.
#[derive(Default, Debug)]
pub struct PlayState {
    track: Option<Track>,
    duration: Option<f64>,
    playing: bool,
    start_ms: i64,
}

impl PlayState {
    /// Applique un événement. Retourne `true` si l'activité affichée doit être mise à jour.
    /// `Progress` ne change jamais l'activité (Discord anime la barre tout seul).
    pub fn apply(&mut self, ev: &PlaybackEvent, now_ms: i64) -> bool {
        match ev {
            PlaybackEvent::TrackStarted { track, duration_secs, started_at_unix } => {
                self.track = Some(track.clone());
                self.duration = *duration_secs;
                self.playing = true;
                self.start_ms = (*started_at_unix as i64) * 1000;
                true
            }
            PlaybackEvent::Paused { .. } => {
                let changed = self.track.is_some() && self.playing;
                self.playing = false;
                changed
            }
            PlaybackEvent::Resumed { position } => {
                self.playing = true;
                self.start_ms = now_ms - (position.max(0.0) * 1000.0) as i64;
                self.track.is_some()
            }
            PlaybackEvent::Seeked { position } => {
                self.start_ms = now_ms - (position.max(0.0) * 1000.0) as i64;
                self.track.is_some() && self.playing
            }
            PlaybackEvent::Progress { .. } => false,
            // Le `TrackStarted` suivant remplace l'activité ; on ne vide qu'à l'arrêt.
            PlaybackEvent::TrackEnded { .. } => false,
            PlaybackEvent::Stopped => {
                let changed = self.track.is_some();
                *self = PlayState::default();
                changed
            }
        }
    }

    /// Activité à afficher (`None` = effacer).
    pub fn activity(&self) -> Option<ActivityData> {
        let track = self.track.as_ref()?;
        Some(build_activity(track, self.duration, self.playing.then_some(self.start_ms)))
    }
}

/// Un Application ID Discord est un entier de 17 à 20 chiffres.
pub fn valid_client_id(id: &str) -> bool {
    let id = id.trim();
    (15..=22).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit())
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

// ------------------------------------------------------------ statut (lu par l'UI)

const ST_OFF: u8 = 0;
const ST_WAITING: u8 = 1;
const ST_CONNECTED: u8 = 2;
const ST_NOT_FOUND: u8 = 3;
const ST_INVALID_ID: u8 = 4;

static STATUS: AtomicU8 = AtomicU8::new(ST_OFF);

fn set_status(s: u8) {
    STATUS.store(s, Ordering::Relaxed);
}

// ------------------------------------------------------------ intégration

pub struct Discord {
    /// Réglages partagés (à lire dans `on_event` / `settings_changed`).
    pub settings: SharedSettings,
    play: PlayState,
    client: Option<DiscordIpcClient>,
    client_id: String,
    last_attempt: Option<Instant>,
    last_update: Option<Instant>,
    /// Activité à (ré)envoyer dès que possible.
    dirty: bool,
    /// Dernière activité envoyée (évite les envois identiques).
    sent: Option<ActivityData>,
}

impl Discord {
    pub fn new(settings: SharedSettings) -> Discord {
        Discord {
            settings,
            play: PlayState::default(),
            client: None,
            client_id: String::new(),
            last_attempt: None,
            last_update: None,
            dirty: false,
            sent: None,
        }
    }

    fn config(&self) -> (bool, String) {
        let s = self.settings.lock();
        (s.discord.enabled, s.discord.client_id.trim().to_string())
    }

    fn disconnect(&mut self) {
        if let Some(mut c) = self.client.take() {
            let _ = c.clear_activity();
            let _ = c.close();
        }
        self.sent = None;
        self.last_update = None;
    }

    /// Se connecte si besoin (au plus toutes les 15 s). Silencieux en cas d'échec.
    fn ensure_connected(&mut self, client_id: &str) -> bool {
        if self.client.is_some() {
            return true;
        }
        if self.last_attempt.is_some_and(|t| t.elapsed() < RECONNECT_INTERVAL) {
            return false;
        }
        self.last_attempt = Some(Instant::now());
        let mut c = DiscordIpcClient::new(client_id);
        if c.connect().is_ok() {
            self.client = Some(c);
            self.client_id = client_id.to_string();
            self.dirty = true;
            set_status(ST_CONNECTED);
            true
        } else {
            set_status(ST_NOT_FOUND);
            false
        }
    }

    /// Envoie l'activité courante si nécessaire (limitée à une mise à jour / 2 s).
    fn flush(&mut self) {
        let (enabled, client_id) = self.config();
        if !enabled {
            return;
        }
        if !valid_client_id(&client_id) {
            set_status(ST_INVALID_ID);
            return;
        }
        let want = self.play.activity();
        if want.is_none() && self.sent.is_none() {
            self.dirty = false;
            // Rien à afficher : pas la peine de se connecter, le statut reste informatif.
            if self.client.is_none() {
                set_status(ST_WAITING);
            }
            return;
        }
        if !self.dirty && want == self.sent {
            return;
        }
        if let Some(t) = self.last_update {
            let since = t.elapsed();
            if since < MIN_UPDATE_INTERVAL {
                // Toujours à envoyer : un prochain événement (Progress chaque seconde) relancera.
                // En pause il n'y en a pas : on attend le reliquat (< 2 s) plutôt que d'oublier.
                if self.play.playing {
                    return;
                }
                std::thread::sleep(MIN_UPDATE_INTERVAL - since);
            }
        }
        if !self.ensure_connected(&client_id) {
            return;
        }
        let Some(client) = self.client.as_mut() else { return };
        let res = match &want {
            Some(a) => client.set_activity(to_activity(a)),
            None => client.clear_activity(),
        };
        match res {
            Ok(()) => {
                self.sent = want;
                self.dirty = false;
                self.last_update = Some(Instant::now());
                set_status(ST_CONNECTED);
            }
            Err(_) => {
                // Discord fermé/relancé : on repart de zéro, nouvelle tentative dans 15 s.
                self.client = None;
                self.sent = None;
                self.dirty = true;
                self.last_attempt = Some(Instant::now());
                set_status(ST_NOT_FOUND);
            }
        }
    }
}

fn to_activity(a: &ActivityData) -> Activity<'_> {
    let mut act = Activity::new()
        .activity_type(ActivityType::Listening)
        .details(a.details.as_str())
        .state(a.state.as_str())
        .buttons(vec![Button::new("Écouter sur YouTube Music", a.button_url.as_str())]);
    let mut assets = Assets::new();
    let mut has_assets = false;
    if let Some(img) = &a.large_image {
        assets = assets.large_image(img.as_str());
        has_assets = true;
    }
    if let Some(txt) = &a.large_text {
        assets = assets.large_text(txt.as_str());
        has_assets = true;
    }
    if has_assets {
        act = act.assets(assets);
    }
    if let Some(start) = a.start_ms {
        let mut ts = Timestamps::new().start(start);
        if let Some(end) = a.end_ms {
            ts = ts.end(end);
        }
        act = act.timestamps(ts);
    }
    act
}

impl Integration for Discord {
    fn on_event(&mut self, ev: &PlaybackEvent) {
        let (enabled, _) = self.config();
        let changed = self.play.apply(ev, now_ms());
        if !enabled {
            return;
        }
        if changed {
            self.dirty = true;
        }
        // `Progress` sert aussi de « tick » : reconnexion et envois différés.
        if self.dirty || self.client.is_none() || self.sent != self.play.activity() {
            self.flush();
        }
    }

    fn name(&self) -> &str {
        "discord"
    }

    fn settings_changed(&mut self) {
        let (enabled, client_id) = self.config();
        if !enabled {
            self.disconnect();
            self.dirty = false;
            set_status(ST_OFF);
            return;
        }
        if self.client.is_some() && self.client_id != client_id {
            self.disconnect();
        }
        self.last_attempt = None;
        self.dirty = true;
        set_status(if valid_client_id(&client_id) { ST_WAITING } else { ST_INVALID_ID });
        self.flush();
    }
}

impl Drop for Discord {
    fn drop(&mut self) {
        self.disconnect();
    }
}

/// Contenu de la section « Discord » des Paramètres. Retourne `true` si un réglage a changé.
pub fn settings_ui(ui: &mut Ui, settings: &mut DiscordSettings) -> bool {
    let mut changed = false;
    changed |= ui.checkbox(&mut settings.enabled, "Afficher sur Discord").changed();
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label("Application ID");
        changed |= ui
            .add(egui::TextEdit::singleline(&mut settings.client_id).desired_width(220.0).hint_text("123456789012345678"))
            .changed();
    });
    ui.small(
        "Créez une application sur https://discord.com/developers/applications, nommez-la « YouTube Music », \
         puis copiez son Application ID.",
    );
    if settings.enabled {
        let (text, color) = match STATUS.load(Ordering::Relaxed) {
            ST_CONNECTED => ("Connecté à Discord", egui::Color32::from_rgb(80, 180, 100)),
            ST_NOT_FOUND => ("Discord introuvable", egui::Color32::from_rgb(220, 160, 60)),
            ST_INVALID_ID => ("Application ID invalide", egui::Color32::from_rgb(220, 90, 90)),
            _ => ("En attente d'une lecture", ui.visuals().weak_text_color()),
        };
        ui.colored_label(color, text);
        ui.ctx().request_repaint_after(Duration::from_secs(2));
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AlbumRef, ArtistRef, VideoId};

    fn thumb(w: u32, h: u32) -> Thumbnail {
        Thumbnail { url: format!("https://img/{w}x{h}"), width: w, height: h }
    }

    fn track() -> Track {
        Track {
            video_id: VideoId("abc123".into()),
            title: "Titre".into(),
            artists: vec![ArtistRef { name: "A".into(), browse_id: None }, ArtistRef { name: "B".into(), browse_id: None }],
            album: Some(AlbumRef { name: "Album".into(), browse_id: None }),
            thumbnails: vec![thumb(60, 60), thumb(544, 544), thumb(1280, 720)],
            ..Default::default()
        }
    }

    #[test]
    fn cover_is_largest_square() {
        let t = track();
        assert_eq!(pick_cover(&t.thumbnails).unwrap().width, 544);
        let only_wide = vec![thumb(320, 180), thumb(1280, 720)];
        assert_eq!(pick_cover(&only_wide).unwrap().width, 1280);
        assert!(pick_cover(&[]).is_none());
    }

    #[test]
    fn fields_truncated_and_padded() {
        let long = "é".repeat(300);
        let c = clean_field(&long);
        assert_eq!(c.chars().count(), 128);
        assert!(c.ends_with('…'));
        assert_eq!(clean_field(&"x".repeat(128)).chars().count(), 128);
        assert!(clean_field("a").chars().count() >= 2);
        assert!(clean_field("").chars().count() >= 2);
        assert_eq!(clean_field("ab"), "ab");
    }

    #[test]
    fn playing_activity_has_timestamps_and_button() {
        let a = build_activity(&track(), Some(200.0), Some(1_000_000));
        assert_eq!(a.details, "Titre");
        assert_eq!(a.state, "A, B");
        assert_eq!(a.large_text.as_deref(), Some("Album"));
        assert_eq!(a.large_image.as_deref(), Some("https://img/544x544"));
        assert_eq!(a.start_ms, Some(1_000_000));
        assert_eq!(a.end_ms, Some(1_200_000));
        assert_eq!(a.button_url, "https://music.youtube.com/watch?v=abc123");
    }

    #[test]
    fn paused_has_no_timestamps_and_unknown_duration_no_end() {
        let a = build_activity(&track(), Some(200.0), None);
        assert_eq!(a.state, "En pause");
        assert_eq!((a.start_ms, a.end_ms), (None, None));
        let b = build_activity(&track(), None, Some(5));
        assert_eq!((b.start_ms, b.end_ms), (Some(5), None));
    }

    #[test]
    fn state_machine_timestamps_and_throttled_events() {
        let mut p = PlayState::default();
        let ev = PlaybackEvent::TrackStarted { track: track(), duration_secs: Some(100.0), started_at_unix: 1000 };
        assert!(p.apply(&ev, 1_000_000));
        let a = p.activity().unwrap();
        assert_eq!((a.start_ms, a.end_ms), (Some(1_000_000), Some(1_100_000)));
        // Progress : aucune mise à jour.
        assert!(!p.apply(&PlaybackEvent::Progress { position: 3.0 }, 1_003_000));
        // Seek à 50 s à t=1_010_000 ms : début recalculé.
        assert!(p.apply(&PlaybackEvent::Seeked { position: 50.0 }, 1_010_000));
        assert_eq!(p.activity().unwrap().start_ms, Some(960_000));
        // Pause puis reprise à 60 s.
        assert!(p.apply(&PlaybackEvent::Paused { position: 55.0 }, 1_015_000));
        assert_eq!(p.activity().unwrap().start_ms, None);
        assert!(p.apply(&PlaybackEvent::Resumed { position: 60.0 }, 1_020_000));
        assert_eq!(p.activity().unwrap().start_ms, Some(960_000));
        // Arrêt : effacée.
        assert!(p.apply(&PlaybackEvent::Stopped, 1_030_000));
        assert!(p.activity().is_none());
        assert!(!p.apply(&PlaybackEvent::Stopped, 1_031_000));
    }

    #[test]
    fn client_id_validation() {
        assert!(valid_client_id("123456789012345678"));
        assert!(!valid_client_id(""));
        assert!(!valid_client_id("abc"));
        assert!(!valid_client_id("12345678901234567x"));
    }
}
