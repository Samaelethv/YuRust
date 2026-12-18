//! Intégrations « lecture en cours » (Discord, Last.fm, historique…).
//!
//! L'UI appelle `IntegrationHub::update` à chaque frame avec l'état du lecteur ; le hub en
//! dérive des `PlaybackEvent` (logique pure : `EventDeriver`) et les envoie par canal à un thread
//! de fond qui appelle chaque `Integration`. Aucun appel réseau sur le thread UI.
//!
//! Pour ajouter la logique d'une intégration, il suffit de remplir son fichier (`discord.rs`,
//! `lastfm.rs`, `history.rs`) : l'enregistrement dans le hub est déjà fait. Les réglages sont
//! partagés (`SharedSettings`) ; `Integration::settings_changed` est appelé après chaque
//! modification depuis la page Paramètres.

use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use crossbeam_channel::{Receiver, Sender};
use parking_lot::Mutex;

use crate::model::Track;
use crate::player::PlayerState;
use crate::settings::Settings;

pub mod discord;
pub mod history;
pub mod lastfm;

/// Réglages partagés entre l'UI et les intégrations.
pub type SharedSettings = Arc<Mutex<Settings>>;

/// Écart de position (en secondes) au-delà duquel on parle de saut (seek).
pub const SEEK_THRESHOLD_SECS: f64 = 3.0;
/// Intervalle minimal entre deux `Progress`.
pub const PROGRESS_INTERVAL_SECS: f64 = 1.0;

#[derive(Clone, Debug, PartialEq)]
pub enum PlaybackEvent {
    TrackStarted { track: Track, duration_secs: Option<f64>, started_at_unix: u64 },
    Paused { position: f64 },
    Resumed { position: f64 },
    Seeked { position: f64 },
    /// Au plus une fois par seconde, pendant la lecture.
    Progress { position: f64 },
    /// `played_secs` : temps réellement écouté (sauts exclus).
    TrackEnded { track: Track, played_secs: f64 },
    Stopped,
}

pub trait Integration: Send {
    fn on_event(&mut self, ev: &PlaybackEvent);
    fn name(&self) -> &str;
    /// Les réglages partagés viennent de changer (rien à faire par défaut).
    fn settings_changed(&mut self) {}
}

// ------------------------------------------------------------ dérivation (pure)

/// Dérive des événements à partir d'états successifs du lecteur. Le temps est passé en
/// paramètre (`now` : secondes monotones, `unix` : horloge murale) pour rester testable.
#[derive(Default)]
pub struct EventDeriver {
    track: Option<Track>,
    playing: bool,
    last_pos: f64,
    last_now: f64,
    last_progress: f64,
    played: f64,
}

impl EventDeriver {
    pub fn new() -> EventDeriver {
        EventDeriver::default()
    }

    pub fn feed(&mut self, st: &PlayerState, now: f64, unix: u64) -> Vec<PlaybackEvent> {
        let mut out = Vec::new();
        let same = match (&self.track, &st.current) {
            (Some(a), Some(b)) => a.video_id == b.video_id,
            (None, None) => true,
            _ => false,
        };

        if !same {
            if let Some(old) = self.track.take() {
                out.push(PlaybackEvent::TrackEnded { track: old, played_secs: self.played });
            }
            match &st.current {
                None => {
                    out.push(PlaybackEvent::Stopped);
                    *self = EventDeriver::default();
                }
                Some(t) => self.start(t, st, now, unix, &mut out),
            }
            return out;
        }
        let Some(track) = st.current.as_ref() else { return out };

        let pos = st.position_secs;
        let dt = (now - self.last_now).max(0.0);
        let expected = if self.playing { self.last_pos + dt } else { self.last_pos };
        let duration = st.duration_secs.or(track.duration_secs.map(f64::from));

        // Le même titre qui recommence (répétition) : fin puis début.
        let restarted = pos < SEEK_THRESHOLD_SECS
            && self.last_pos > pos + SEEK_THRESHOLD_SECS
            && duration.is_some_and(|d| self.last_pos >= d - 5.0);
        if restarted {
            out.push(PlaybackEvent::TrackEnded { track: track.clone(), played_secs: self.played });
            self.start(track, st, now, unix, &mut out);
            return out;
        }

        if (pos - expected).abs() > SEEK_THRESHOLD_SECS {
            out.push(PlaybackEvent::Seeked { position: pos });
        } else if self.playing && st.playing {
            self.played += (pos - self.last_pos).max(0.0);
        }
        if st.playing && !self.playing {
            out.push(PlaybackEvent::Resumed { position: pos });
        } else if !st.playing && self.playing {
            out.push(PlaybackEvent::Paused { position: pos });
        }
        if st.playing && now - self.last_progress >= PROGRESS_INTERVAL_SECS {
            out.push(PlaybackEvent::Progress { position: pos });
            self.last_progress = now;
        }

        self.playing = st.playing;
        self.last_pos = pos;
        self.last_now = now;
        out
    }

    fn start(&mut self, t: &Track, st: &PlayerState, now: f64, unix: u64, out: &mut Vec<PlaybackEvent>) {
        let duration_secs = st.duration_secs.or(t.duration_secs.map(f64::from));
        out.push(PlaybackEvent::TrackStarted {
            track: t.clone(),
            duration_secs,
            started_at_unix: unix.saturating_sub(st.position_secs.max(0.0) as u64),
        });
        if !st.playing {
            out.push(PlaybackEvent::Paused { position: st.position_secs });
        }
        self.track = Some(t.clone());
        self.playing = st.playing;
        self.last_pos = st.position_secs;
        self.last_now = now;
        self.last_progress = now;
        self.played = 0.0;
    }
}

// ------------------------------------------------------------ hub + thread de fond

enum Cmd {
    Event(PlaybackEvent),
    Reload,
    Quit,
}

pub struct IntegrationHub {
    deriver: EventDeriver,
    tx: Sender<Cmd>,
    epoch: Instant,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl IntegrationHub {
    /// Démarre le thread de fond avec les intégrations enregistrées.
    pub fn new(settings: SharedSettings) -> IntegrationHub {
        let integrations: Vec<Box<dyn Integration>> = vec![
            Box::new(discord::Discord::new(settings.clone())),
            Box::new(lastfm::Lastfm::new(settings.clone())),
            Box::new(history::HistoryRecorder::new(settings)),
        ];
        let (tx, rx) = crossbeam_channel::unbounded::<Cmd>();
        let thread = std::thread::Builder::new()
            .name("integrations".into())
            .spawn(move || run(integrations, rx))
            .map_err(|e| log::error!("thread des intégrations impossible : {e}"))
            .ok();
        IntegrationHub { deriver: EventDeriver::new(), tx, epoch: Instant::now(), thread }
    }

    /// À appeler à chaque frame avec l'état courant du lecteur (pas d'E/S : seulement un envoi).
    pub fn update(&mut self, st: &PlayerState) {
        let now = self.epoch.elapsed().as_secs_f64();
        let unix = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        for ev in self.deriver.feed(st, now, unix) {
            let _ = self.tx.send(Cmd::Event(ev));
        }
    }

    /// Prévient les intégrations que les réglages partagés ont changé.
    pub fn reload_settings(&self) {
        let _ = self.tx.send(Cmd::Reload);
    }
}

impl Drop for IntegrationHub {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Quit);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn run(mut integrations: Vec<Box<dyn Integration>>, rx: Receiver<Cmd>) {
    while let Ok(cmd) = rx.recv() {
        match cmd {
            Cmd::Event(ev) => {
                for i in integrations.iter_mut() {
                    // Une intégration qui plante ne doit pas arrêter les autres.
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| i.on_event(&ev)));
                    if r.is_err() {
                        log::error!("intégration « {} » : panique ignorée", i.name());
                    }
                }
            }
            Cmd::Reload => integrations.iter_mut().for_each(|i| i.settings_changed()),
            Cmd::Quit => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::VideoId;

    fn track(id: &str) -> Track {
        Track { video_id: VideoId(id.into()), title: id.into(), ..Default::default() }
    }

    fn st(id: Option<&str>, playing: bool, pos: f64) -> PlayerState {
        PlayerState {
            current: id.map(track),
            playing,
            position_secs: pos,
            duration_secs: Some(200.0),
            ..Default::default()
        }
    }

    #[test]
    fn start_progress_pause_resume() {
        let mut d = EventDeriver::new();
        let ev = d.feed(&st(Some("a"), true, 0.0), 0.0, 1000);
        assert!(matches!(&ev[..], [PlaybackEvent::TrackStarted { started_at_unix: 1000, .. }]));
        // < 1 s : rien.
        assert!(d.feed(&st(Some("a"), true, 0.5), 0.5, 1000).is_empty());
        // ≥ 1 s : Progress.
        let ev = d.feed(&st(Some("a"), true, 1.0), 1.0, 1001);
        assert_eq!(ev, vec![PlaybackEvent::Progress { position: 1.0 }]);
        let ev = d.feed(&st(Some("a"), false, 1.2), 1.2, 1001);
        assert_eq!(ev, vec![PlaybackEvent::Paused { position: 1.2 }]);
        // En pause : silence.
        assert!(d.feed(&st(Some("a"), false, 1.2), 5.0, 1005).is_empty());
        let ev = d.feed(&st(Some("a"), true, 1.2), 6.0, 1006);
        assert!(ev.contains(&PlaybackEvent::Resumed { position: 1.2 }));
    }

    #[test]
    fn seek_detected_by_jump() {
        let mut d = EventDeriver::new();
        d.feed(&st(Some("a"), true, 10.0), 0.0, 1000);
        // 0,25 s plus tard, +60 s : saut.
        let ev = d.feed(&st(Some("a"), true, 70.0), 0.25, 1000);
        assert_eq!(ev, vec![PlaybackEvent::Seeked { position: 70.0 }]);
        // Avance normale ensuite : pas de saut.
        assert!(d.feed(&st(Some("a"), true, 70.25), 0.5, 1000).is_empty());
        // Saut en arrière en pause.
        d.feed(&st(Some("a"), false, 70.3), 0.6, 1000);
        let ev = d.feed(&st(Some("a"), false, 5.0), 0.8, 1000);
        assert_eq!(ev, vec![PlaybackEvent::Seeked { position: 5.0 }]);
    }

    #[test]
    fn title_change_and_stop() {
        let mut d = EventDeriver::new();
        d.feed(&st(Some("a"), true, 0.0), 0.0, 1000);
        d.feed(&st(Some("a"), true, 2.0), 2.0, 1002);
        d.feed(&st(Some("a"), true, 4.0), 4.0, 1004);
        let ev = d.feed(&st(Some("b"), true, 0.0), 4.2, 1004);
        assert!(matches!(&ev[0], PlaybackEvent::TrackEnded { track, played_secs } if track.video_id.0 == "a" && (*played_secs - 4.0).abs() < 1e-9));
        assert!(matches!(&ev[1], PlaybackEvent::TrackStarted { track, .. } if track.video_id.0 == "b"));
        let ev = d.feed(&st(None, false, 0.0), 5.0, 1005);
        assert!(matches!(&ev[0], PlaybackEvent::TrackEnded { track, .. } if track.video_id.0 == "b"));
        assert_eq!(ev[1], PlaybackEvent::Stopped);
        // Plus rien ensuite.
        assert!(d.feed(&st(None, false, 0.0), 6.0, 1006).is_empty());
    }

    #[test]
    fn seek_not_counted_as_played_and_repeat_restarts() {
        let mut d = EventDeriver::new();
        d.feed(&st(Some("a"), true, 0.0), 0.0, 1000);
        d.feed(&st(Some("a"), true, 2.0), 2.0, 1002);
        d.feed(&st(Some("a"), true, 150.0), 2.25, 1002); // saut
        d.feed(&st(Some("a"), true, 198.0), 50.25, 1050);
        let ev = d.feed(&st(Some("a"), true, 0.5), 50.5, 1050);
        assert!(matches!(&ev[0], PlaybackEvent::TrackEnded { played_secs, .. } if *played_secs < 60.0));
        assert!(matches!(&ev[1], PlaybackEvent::TrackStarted { .. }));
    }

    #[test]
    fn starts_paused_emits_paused() {
        let mut d = EventDeriver::new();
        let ev = d.feed(&st(Some("a"), false, 30.0), 0.0, 1000);
        assert!(matches!(&ev[0], PlaybackEvent::TrackStarted { started_at_unix: 970, .. }));
        assert_eq!(ev[1], PlaybackEvent::Paused { position: 30.0 });
    }
}
