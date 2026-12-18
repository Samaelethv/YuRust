//! Historique d'écoute.
//!
//! * **Local** : `history.json` (500 derniers titres, écriture atomique, doublons consécutifs
//!   fusionnés), alimenté sur `TrackStarted` une fois ≥ 10 s réellement écoutées.
//! * **YouTube** (connecté + réglage `report_to_youtube`) : comme le client web, un ping de
//!   démarrage (`videostatsPlaybackUrl`) puis des pings de temps d'écoute
//!   (`videostatsWatchtimeUrl`) ; le titre apparaît alors dans `FEmusic_history`. Tout le réseau
//!   se fait sur un thread dédié, les échecs sont ignorés (seul un message générique est
//!   journalisé : jamais de cookie ni d'URL).

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, OnceLock};

use eframe::egui::{RichText, Ui};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use super::{Integration, PlaybackEvent, SharedSettings, SEEK_THRESHOLD_SECS};
use crate::api;
use crate::model::{Track, VideoId};
use crate::settings::HistorySettings;

/// Nombre maximal d'entrées de l'historique local.
pub const MAX_ENTRIES: usize = 500;
/// Secondes d'écoute avant qu'un titre entre dans l'historique.
pub const MIN_LISTEN_SECS: f64 = 10.0;
/// Intervalle (secondes écoutées) entre deux pings de temps d'écoute, après le premier.
const WATCHTIME_EVERY_SECS: u32 = 30;

// ------------------------------------------------------------ historique local

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub track: Track,
    /// Horloge murale (secondes Unix) du dernier démarrage.
    pub played_at: u64,
}

/// Les plus récents d'abord.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalHistory {
    pub entries: Vec<HistoryEntry>,
}

impl LocalHistory {
    /// Ajoute une écoute en tête ; un même titre consécutif est fusionné (horodatage mis à jour).
    pub fn push(&mut self, track: Track, played_at: u64) {
        match self.entries.first_mut() {
            Some(first) if first.track.video_id == track.video_id => {
                first.track = track;
                first.played_at = played_at;
            }
            _ => self.entries.insert(0, HistoryEntry { track, played_at }),
        }
        self.entries.truncate(MAX_ENTRIES);
    }

    pub fn tracks(&self) -> Vec<Track> {
        self.entries.iter().map(|e| e.track.clone()).collect()
    }

    /// Chargement tolérant : fichier absent ou invalide = historique vide.
    pub fn load(path: &Path) -> LocalHistory {
        let mut h: LocalHistory = std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        h.entries.truncate(MAX_ENTRIES);
        h
    }

    /// Écriture atomique (fichier temporaire puis renommage).
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec(self).map_err(std::io::Error::other)?)?;
        std::fs::rename(&tmp, path)
    }
}

pub fn default_path() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("YuRust")
        .join("history.json")
}

/// Historique local du processus (partagé entre le thread des intégrations et l'UI).
fn store() -> &'static Mutex<LocalHistory> {
    static STORE: OnceLock<Mutex<LocalHistory>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(LocalHistory::load(&default_path())))
}

/// Titres de l'historique local, du plus récent au plus ancien (peut lire le disque la 1re fois).
pub fn local_tracks() -> Vec<Track> {
    store().lock().tracks()
}

/// Efface l'historique local (mémoire et fichier).
pub fn clear_local() {
    let mut s = store().lock();
    *s = LocalHistory::default();
    if let Err(e) = s.save(&default_path()) {
        log::warn!("historique local : effacement impossible : {e}");
    }
}

/// Journal des statistiques d'écoute (`stats.jsonl`), partagé avec la page Statistiques.
pub fn stats_store() -> &'static std::sync::Mutex<crate::stats::StatsStore> {
    static STORE: OnceLock<std::sync::Mutex<crate::stats::StatsStore>> = OnceLock::new();
    STORE.get_or_init(|| {
        let path = crate::default_data_dir().unwrap_or_else(|| PathBuf::from(".")).join("stats.jsonl");
        std::sync::Mutex::new(crate::stats::StatsStore::open(path))
    })
}

pub fn lock_stats() -> std::sync::MutexGuard<'static, crate::stats::StatsStore> {
    stats_store().lock().unwrap_or_else(|e| e.into_inner())
}

fn record_stats(track: &Track, played_secs: f64, at: u64) {
    if let Err(e) = lock_stats().record(track, played_secs, at) {
        log::warn!("statistiques : écriture impossible : {e}");
    }
}

fn record_local(track: Track, played_at: u64) {
    let mut s = store().lock();
    s.push(track, played_at);
    if let Err(e) = s.save(&default_path()) {
        log::warn!("historique local : écriture impossible : {e}");
    }
}

// ------------------------------------------------------------ suivi d'écoute (pur)

/// Ce que le suivi demande après un événement.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// Le titre a été écouté assez longtemps : l'ajouter à l'historique local.
    Record(Track),
    /// Ping de temps d'écoute à cette position (secondes de média).
    Watchtime(f64),
}

/// Compte le temps réellement écouté du titre courant (sauts exclus).
#[derive(Default)]
pub struct ListenTracker {
    track: Option<Track>,
    started_at: u64,
    played: f64,
    last_pos: f64,
    recorded: bool,
    ticks_sent: u32,
}

impl ListenTracker {
    pub fn start(&mut self, track: Track, started_at: u64) {
        *self = ListenTracker { track: Some(track), started_at, ..Default::default() };
    }

    pub fn started_at(&self) -> u64 {
        self.started_at
    }

    pub fn last_pos(&self) -> f64 {
        self.last_pos
    }

    pub fn seeked(&mut self, pos: f64) {
        self.last_pos = pos;
    }

    pub fn progress(&mut self, pos: f64) -> Vec<Step> {
        let mut out = Vec::new();
        let Some(track) = self.track.clone() else { return out };
        let delta = pos - self.last_pos;
        if (0.0..=SEEK_THRESHOLD_SECS).contains(&delta) {
            self.played += delta;
        }
        self.last_pos = pos;
        if !self.recorded && self.played >= MIN_LISTEN_SECS {
            self.recorded = true;
            out.push(Step::Record(track));
        }
        // 1er ping à 10 s d'écoute, puis toutes les 30 s.
        let due = if self.ticks_sent == 0 {
            self.played >= MIN_LISTEN_SECS
        } else {
            self.played >= MIN_LISTEN_SECS + f64::from(self.ticks_sent * WATCHTIME_EVERY_SECS)
        };
        if due {
            self.ticks_sent += 1;
            out.push(Step::Watchtime(pos));
        }
        out
    }

    /// Fin du titre : renvoie l'écoute à enregistrer si elle ne l'a pas déjà été, puis oublie le titre.
    pub fn end(&mut self, track: &Track, played_secs: f64) -> Option<Track> {
        let pending = (!self.recorded && played_secs >= MIN_LISTEN_SECS).then(|| track.clone());
        self.track = None;
        self.recorded = true;
        pending
    }
}

// ------------------------------------------------------------ remontée à YouTube

enum Report {
    Start { video_id: VideoId, len: Option<f64> },
    Watchtime { pos: f64 },
    End { pos: f64 },
}

struct Live {
    urls: api::TrackingUrls,
    cpn: String,
    len: Option<f64>,
    last_et: f64,
}

/// Cause d'un échec de ping, sans l'URL (elle porte des identifiants de session de lecture).
fn ping_error(e: &anyhow::Error) -> String {
    match e.downcast_ref::<reqwest::Error>() {
        Some(r) => r.status().map_or_else(|| "erreur réseau".to_string(), |s| format!("HTTP {s}")),
        None => "erreur".to_string(),
    }
}

fn report_thread(rx: std::sync::mpsc::Receiver<Report>) {
    let mut client: Option<Arc<api::Client>> = None;
    let mut live: Option<Live> = None;
    while let Ok(cmd) = rx.recv() {
        let c = client
            .get_or_insert_with(|| {
                let session = crate::auth::load().ok().flatten();
                Arc::new(api::Client::new(session).expect("client HTTP"))
            })
            .clone();
        match cmd {
            Report::Start { video_id, len } => {
                live = None;
                if !c.logged_in() {
                    continue;
                }
                let urls = match c.tracking_urls(&video_id) {
                    Ok(u) => u,
                    Err(e) => {
                        log::info!("historique YouTube : {} non remonté : {e:#}", video_id.0);
                        continue;
                    }
                };
                let cpn = api::new_cpn();
                if let Ok(u) = api::playback_ping_url(&urls.playback, &cpn, len) {
                    match c.send_ping(&u) {
                        Ok(()) => log::info!("historique YouTube : écoute de {} signalée", video_id.0),
                        Err(e) => log::info!("historique YouTube : ping de lecture en échec : {}", ping_error(&e)),
                    }
                }
                live = Some(Live { urls, cpn, len, last_et: 0.0 });
            }
            Report::Watchtime { pos } | Report::End { pos } => {
                let is_end = matches!(cmd, Report::End { .. });
                let Some(l) = live.as_mut() else { continue };
                if pos > l.last_et {
                    if let Ok(u) = api::watchtime_ping_url(&l.urls.watchtime, &l.cpn, l.len, l.last_et, pos, is_end) {
                        if let Err(e) = c.send_ping(&u) {
                            log::info!("historique YouTube : ping de temps d'écoute en échec : {}", ping_error(&e));
                        }
                    }
                    l.last_et = pos;
                }
                if is_end {
                    live = None;
                }
            }
        }
    }
}

// ------------------------------------------------------------ intégration

pub struct HistoryRecorder {
    /// Réglages partagés (à lire dans `on_event` / `settings_changed`).
    pub settings: SharedSettings,
    tracker: ListenTracker,
    reporter: Option<Sender<Report>>,
    /// Le titre courant est remonté à YouTube (réglage actif à son démarrage).
    reporting: bool,
}

impl HistoryRecorder {
    pub fn new(settings: SharedSettings) -> HistoryRecorder {
        HistoryRecorder { settings, tracker: ListenTracker::default(), reporter: None, reporting: false }
    }

    fn report(&mut self, r: Report) {
        if self.reporter.is_none() {
            let (tx, rx) = channel();
            match std::thread::Builder::new().name("history-report".into()).spawn(move || report_thread(rx)) {
                Ok(_) => self.reporter = Some(tx),
                Err(e) => {
                    log::warn!("historique : thread de remontée impossible : {e}");
                    return;
                }
            }
        }
        if let Some(tx) = &self.reporter {
            let _ = tx.send(r);
        }
    }
}

impl Integration for HistoryRecorder {
    fn on_event(&mut self, ev: &PlaybackEvent) {
        match ev {
            PlaybackEvent::TrackStarted { track, duration_secs, started_at_unix } => {
                self.tracker.start(track.clone(), *started_at_unix);
                self.reporting = self.settings.lock().history.report_to_youtube;
                if self.reporting {
                    self.report(Report::Start { video_id: track.video_id.clone(), len: *duration_secs });
                }
            }
            PlaybackEvent::Resumed { position } | PlaybackEvent::Seeked { position } => self.tracker.seeked(*position),
            PlaybackEvent::Progress { position } => {
                let at = self.tracker.started_at();
                for step in self.tracker.progress(*position) {
                    match step {
                        Step::Record(t) => record_local(t, at),
                        Step::Watchtime(pos) if self.reporting => self.report(Report::Watchtime { pos }),
                        Step::Watchtime(_) => {}
                    }
                }
            }
            PlaybackEvent::TrackEnded { track, played_secs } => {
                let pos = self.tracker.last_pos();
                let at = self.tracker.started_at();
                record_stats(track, *played_secs, at);
                if let Some(t) = self.tracker.end(track, *played_secs) {
                    record_local(t, at);
                }
                if self.reporting {
                    self.report(Report::End { pos });
                    self.reporting = false;
                }
            }
            PlaybackEvent::Paused { .. } | PlaybackEvent::Stopped => {}
        }
    }

    fn name(&self) -> &str {
        "history"
    }
}

// ------------------------------------------------------------ paramètres

/// Contenu de la section « Historique » des Paramètres. Retourne `true` si un réglage a changé.
pub fn settings_ui(ui: &mut Ui, settings: &mut HistorySettings) -> bool {
    let changed = ui
        .checkbox(&mut settings.report_to_youtube, "Ajouter mes écoutes à l'historique YouTube Music")
        .changed();
    ui.label(
        RichText::new("Les titres écoutés ici alimentent aussi vos recommandations (compte connecté requis).")
            .weak()
            .small(),
    );
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: &str) -> Track {
        Track { video_id: VideoId(id.into()), title: id.into(), ..Default::default() }
    }

    #[test]
    fn push_merges_consecutive_duplicates_and_orders_newest_first() {
        let mut h = LocalHistory::default();
        h.push(track("a"), 1);
        h.push(track("a"), 2);
        h.push(track("b"), 3);
        h.push(track("a"), 4);
        let ids: Vec<&str> = h.entries.iter().map(|e| e.track.video_id.0.as_str()).collect();
        assert_eq!(ids, ["a", "b", "a"]);
        assert_eq!(h.entries[2].played_at, 2);
    }

    #[test]
    fn push_keeps_only_the_last_500() {
        let mut h = LocalHistory::default();
        for i in 0..(MAX_ENTRIES + 20) {
            h.push(track(&format!("t{i}")), i as u64);
        }
        assert_eq!(h.entries.len(), MAX_ENTRIES);
        assert_eq!(h.entries[0].track.video_id.0, format!("t{}", MAX_ENTRIES + 19));
        assert_eq!(h.entries[MAX_ENTRIES - 1].track.video_id.0, "t20");
    }

    #[test]
    fn save_load_roundtrip_is_atomic_and_tolerant() {
        let dir = std::env::temp_dir().join(format!("ytm-history-test-{}", std::process::id()));
        let path = dir.join("history.json");
        let mut h = LocalHistory::default();
        h.push(track("a"), 7);
        h.save(&path).unwrap();
        assert!(!path.with_extension("json.tmp").exists());
        assert_eq!(LocalHistory::load(&path), h);
        std::fs::write(&path, b"{pas du json").unwrap();
        assert!(LocalHistory::load(&path).entries.is_empty());
        assert!(LocalHistory::load(&dir.join("absent.json")).entries.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tracker_records_after_ten_seconds_once() {
        let mut t = ListenTracker::default();
        t.start(track("a"), 100);
        let mut recorded = 0;
        let mut ticks = Vec::new();
        for s in 1..=45 {
            for step in t.progress(f64::from(s)) {
                match step {
                    Step::Record(tr) => {
                        assert_eq!(tr.video_id.0, "a");
                        assert!(s >= 10);
                        recorded += 1;
                    }
                    Step::Watchtime(p) => ticks.push(p),
                }
            }
        }
        assert_eq!(recorded, 1);
        // 1er ping à 10 s, le suivant à 40 s.
        assert_eq!(ticks, vec![10.0, 40.0]);
    }

    #[test]
    fn tracker_ignores_seeks_and_short_listens() {
        let mut t = ListenTracker::default();
        t.start(track("a"), 0);
        for s in 1..=5 {
            assert!(t.progress(f64::from(s)).is_empty());
        }
        // Saut en avant : n'ajoute pas d'écoute.
        t.seeked(100.0);
        assert!(t.progress(101.0).is_empty());
        assert_eq!(t.end(&track("a"), 6.0), None);
    }

    #[test]
    fn tracker_end_records_when_no_progress_seen() {
        let mut t = ListenTracker::default();
        t.start(track("a"), 0);
        assert_eq!(t.end(&track("a"), 12.0), Some(track("a")));
        // Déjà enregistré : pas de doublon.
        t.start(track("b"), 0);
        for s in 1..=11 {
            t.progress(f64::from(s));
        }
        assert_eq!(t.end(&track("b"), 11.0), None);
    }
}
