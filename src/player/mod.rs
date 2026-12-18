//! Lecteur audio : file d'attente, streaming AAC, décodage et sortie son.
//!
//! **Contrat figé** : les signatures publiques ne changent pas. Le [`Player`] est
//! piloté par commandes envoyées à un thread audio dédié ; l'état partagé est lu
//! via [`Player::state`] (instantané) et les changements notables sont publiés
//! sur le channel de [`Player::events`].
//!
//! `Player` est `Send + Sync` : on le partage en `Arc<Player>` entre l'UI, les
//! contrôles système, etc. Toutes les méthodes sont non bloquantes.
//!
//! # Organisation
//!
//! * [`queue`] : logique pure de la file (next/previous/règle des 3 s), testable seule ;
//! * [`http`] : `MediaSource` symphonia seekable sur requêtes HTTP `Range` par blocs ;
//! * [`session`] : lecture d'un titre (résolution, réseau, décodage AAC vers PCM) dans un
//!   thread dédié, et `rodio::Source` qui consomme ce PCM ;
//! * ce fichier : API publique et thread audio (commandes, sortie rodio, tick de 100 ms).
//!
//! La sortie audio (périphérique par défaut) n'est ouverte qu'à la première lecture :
//! `Player::new` réussit même sans carte son.

use std::sync::Arc;
use std::thread;
use std::time::Duration;

use anyhow::Context;
use crossbeam_channel::{Receiver, Sender};
use parking_lot::Mutex;

use crate::model::{StreamInfo, Track, VideoId};

pub(crate) mod http;
mod queue;
mod session;

pub use queue::RepeatMode;
use queue::{PlayNextOutcome, PreviousAction, QueueLogic, RemoveOutcome};
use session::{ActiveSession, PcmSource, SessionEvent};

/// Fonction qui résout un titre en flux audio lisible (fournie par l'appelant,
/// typiquement `api::Client::stream_info`). Rappelée si l'URL expire (HTTP 403).
pub type StreamResolver = Arc<dyn Fn(&VideoId) -> anyhow::Result<StreamInfo> + Send + Sync>;

/// Instantané de l'état du lecteur.
#[derive(Clone, Debug, PartialEq)]
pub struct PlayerState {
    /// Titre en cours (`queue[index]`), s'il y en a un.
    pub current: Option<Track>,
    /// Position de lecture en secondes.
    pub position_secs: f64,
    /// Durée du titre en secondes, si connue.
    pub duration_secs: Option<f64>,
    /// `true` si le son est en cours de lecture (faux en pause ou à l'arrêt).
    pub playing: bool,
    /// Volume linéaire entre 0.0 et 1.0.
    pub volume: f32,
    /// File d'attente complète (titres passés, en cours et à venir).
    pub queue: Vec<Track>,
    /// Index du titre courant dans `queue`.
    pub index: Option<usize>,
    /// Mode de répétition.
    pub repeat: RepeatMode,
    /// Lecture aléatoire active.
    pub shuffle: bool,
}

impl Default for PlayerState {
    fn default() -> Self {
        PlayerState {
            current: None,
            position_secs: 0.0,
            duration_secs: None,
            playing: false,
            volume: 1.0,
            queue: Vec::new(),
            index: None,
            repeat: RepeatMode::Off,
            shuffle: false,
        }
    }
}

/// Événement publié par le lecteur.
#[derive(Clone, Debug, PartialEq)]
pub enum PlayerEvent {
    /// Le titre courant a changé.
    TrackChanged(Track),
    /// Lecture/pause/arrêt, position réinitialisée, volume, etc. : relire `state()`.
    StateChanged,
    /// Fin de la file d'attente (plus de titre suivant). L'UI décide de la suite
    /// (ex. radio).
    Ended,
    /// Erreur de lecture (réseau, décodage, résolution du flux…), message affichable.
    Error(String),
}

/// Commandes envoyées au thread audio.
#[derive(Debug)]
enum Command {
    PlayQueue(Vec<Track>, usize),
    Enqueue(Track),
    PlayNext(Track),
    RemoveFromQueue(usize),
    MoveInQueue(usize, usize),
    ClearUpcoming,
    PlayPause,
    Next,
    Previous,
    Seek(f64),
    SetVolume(f32),
    SetRepeat(RepeatMode),
    SetShuffle(bool),
    Shutdown,
}

/// Lecteur audio. Voir la documentation du module.
pub struct Player {
    commands: Sender<Command>,
    state: Arc<Mutex<PlayerState>>,
    events: Receiver<PlayerEvent>,
}

impl Player {
    /// Crée le lecteur et démarre son thread audio. `stream_resolver` est appelé
    /// par le thread audio (jamais par l'appelant) pour obtenir l'URL d'un titre.
    pub fn new(stream_resolver: StreamResolver) -> anyhow::Result<Player> {
        let (cmd_tx, cmd_rx) = crossbeam_channel::unbounded::<Command>();
        let (ev_tx, ev_rx) = crossbeam_channel::unbounded::<PlayerEvent>();
        let state = Arc::new(Mutex::new(PlayerState::default()));

        let worker_state = Arc::clone(&state);
        thread::Builder::new()
            .name("audio".into())
            .spawn(move || audio_thread(cmd_rx, ev_tx, worker_state, stream_resolver))
            .context("démarrage du thread audio")?;

        Ok(Player {
            commands: cmd_tx,
            state,
            events: ev_rx,
        })
    }

    fn send(&self, cmd: Command) {
        // Le thread audio ne s'arrête qu'à la destruction du Player.
        let _ = self.commands.send(cmd);
    }

    /// Remplace la file par `tracks` et joue le titre d'index `start`.
    pub fn play_queue(&self, tracks: Vec<Track>, start: usize) {
        self.send(Command::PlayQueue(tracks, start));
    }

    /// Ajoute un titre à la fin de la file (démarre la lecture si la file était vide).
    pub fn enqueue(&self, track: Track) {
        self.send(Command::Enqueue(track));
    }

    /// Insère `track` juste après le titre courant **sans toucher à la session audio**
    /// en cours (pas de coupure). Sur une file vide, joue le titre.
    pub fn play_next(&self, track: Track) {
        self.send(Command::PlayNext(track));
    }

    /// Retire le titre d'index `index` de la file. Un titre non courant est retiré sans
    /// interrompre la lecture ; retirer le titre **courant** passe au suivant (ou arrête
    /// la lecture, `Ended`, s'il n'y en a pas).
    pub fn remove_from_queue(&self, index: usize) {
        self.send(Command::RemoveFromQueue(index));
    }

    /// Déplace le titre `from` à la position `to` ; le titre courant est suivi, sans coupure.
    pub fn move_in_queue(&self, from: usize, to: usize) {
        self.send(Command::MoveInQueue(from, to));
    }

    /// Retire tous les titres après le titre courant, sans coupure.
    pub fn clear_upcoming(&self) {
        self.send(Command::ClearUpcoming);
    }

    /// Bascule lecture/pause.
    pub fn play_pause(&self) {
        self.send(Command::PlayPause);
    }

    /// Titre suivant ; à la fin de la file, émet `PlayerEvent::Ended`.
    pub fn next(&self) {
        self.send(Command::Next);
    }

    /// Titre précédent ; si la position dépasse 3 s, revient au début du titre courant.
    pub fn previous(&self) {
        self.send(Command::Previous);
    }

    /// Se place à `secs` secondes dans le titre courant.
    pub fn seek(&self, secs: f64) {
        self.send(Command::Seek(secs));
    }

    /// Volume linéaire, borné à 0.0..=1.0.
    pub fn set_volume(&self, volume: f32) {
        self.send(Command::SetVolume(volume));
    }

    /// Mode de répétition (désactivé, toute la file, un titre).
    pub fn set_repeat(&self, mode: RepeatMode) {
        self.send(Command::SetRepeat(mode));
    }

    /// Lecture aléatoire des titres à venir.
    pub fn set_shuffle(&self, on: bool) {
        self.send(Command::SetShuffle(on));
    }

    /// Instantané de l'état courant (copie ; peu coûteux, appelable à chaque frame).
    pub fn state(&self) -> PlayerState {
        self.state.lock().clone()
    }

    /// Récepteur des événements. Chaque appel renvoie un clone du même channel
    /// (multi-consommateurs : un événement n'est reçu que par un seul clone), donc
    /// n'appeler qu'une fois et conserver le récepteur.
    pub fn events(&self) -> Receiver<PlayerEvent> {
        self.events.clone()
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Shutdown);
    }
}

fn track_duration(t: &Track) -> Option<f64> {
    t.duration_secs.map(f64::from)
}

/// Boucle du thread audio : commandes, événements de session, et un « tick »
/// de 100 ms qui met à jour la position et détecte la fin de piste.
fn audio_thread(
    commands: Receiver<Command>,
    events: Sender<PlayerEvent>,
    state: Arc<Mutex<PlayerState>>,
    resolver: StreamResolver,
) {
    let (session_tx, session_rx) = crossbeam_channel::unbounded::<SessionEvent>();
    let mut engine = Engine {
        state,
        events,
        resolver,
        session_tx,
        queue: QueueLogic::new(),
        session: None,
        sink: None,
        next_id: 0,
        volume: 1.0,
        paused: false,
    };
    let ticker = crossbeam_channel::tick(Duration::from_millis(100));
    loop {
        crossbeam_channel::select! {
            recv(commands) -> cmd => match cmd {
                Ok(Command::Shutdown) | Err(_) => break,
                Ok(cmd) => engine.handle(cmd),
            },
            recv(session_rx) -> ev => if let Ok(ev) = ev { engine.on_session_event(ev) },
            recv(ticker) -> _ => engine.tick(),
        }
    }
}

struct Engine {
    state: Arc<Mutex<PlayerState>>,
    events: Sender<PlayerEvent>,
    resolver: StreamResolver,
    session_tx: Sender<SessionEvent>,
    queue: QueueLogic,
    // Ordre des champs important : la session (et son `Player`) est détruite
    // avant le périphérique de sortie.
    session: Option<ActiveSession>,
    sink: Option<rodio::MixerDeviceSink>,
    next_id: u64,
    volume: f32,
    paused: bool,
}

impl Engine {
    fn emit(&self, ev: PlayerEvent) {
        let _ = self.events.send(ev);
    }

    fn error(&self, msg: impl Into<String>) {
        let msg = msg.into();
        log::warn!("lecteur : {msg}");
        self.emit(PlayerEvent::Error(msg));
    }

    /// Recopie file, titre courant et état de lecture dans l'état partagé.
    fn publish(&self) {
        let mut st = self.state.lock();
        st.queue = self.queue.tracks().to_vec();
        st.index = self.queue.index();
        st.repeat = self.queue.repeat();
        st.shuffle = self.queue.shuffle();
        st.current = self.queue.current().cloned();
        st.volume = self.volume;
        st.playing = self.session.is_some() && !self.paused;
        let fallback = st.current.as_ref().and_then(track_duration);
        match &self.session {
            Some(s) => {
                st.position_secs = s.position_secs();
                st.duration_secs = s.duration.or(fallback);
            }
            None => {
                st.position_secs = 0.0;
                st.duration_secs = fallback;
            }
        }
    }

    fn handle(&mut self, cmd: Command) {
        match cmd {
            Command::PlayQueue(tracks, start) => {
                if self.queue.play_queue(tracks, start).is_some() {
                    self.paused = false;
                    self.start_current(0.0, true);
                } else {
                    self.session = None;
                    self.publish();
                    self.emit(PlayerEvent::StateChanged);
                }
            }
            Command::Enqueue(track) => {
                // File « terminée » : le dernier titre a fini et plus rien ne joue.
                let finished = self.session.is_none() && self.queue.current().is_some();
                if self.queue.enqueue(track) || (finished && self.queue.next().is_some()) {
                    self.paused = false;
                    self.start_current(0.0, true);
                } else {
                    self.publish();
                    self.emit(PlayerEvent::StateChanged);
                }
            }
            Command::PlayNext(track) => {
                let finished = self.session.is_none() && self.queue.current().is_some();
                let starts = self.queue.play_next(track) == PlayNextOutcome::StartsPlayback;
                if starts || (finished && self.queue.next().is_some()) {
                    self.paused = false;
                    self.start_current(0.0, true);
                } else {
                    self.publish();
                    self.emit(PlayerEvent::StateChanged);
                }
            }
            Command::RemoveFromQueue(index) => match self.queue.remove(index) {
                RemoveOutcome::Invalid => {}
                RemoveOutcome::Removed => {
                    self.publish();
                    self.emit(PlayerEvent::StateChanged);
                }
                RemoveOutcome::CurrentRemoved { next_available: true } => {
                    self.paused = false;
                    self.start_current(0.0, true);
                }
                RemoveOutcome::CurrentRemoved { next_available: false } => {
                    // Plus de suivant : on arrête (le titre précédent reste « courant »).
                    self.session = None;
                    self.paused = false;
                    self.publish();
                    self.emit(PlayerEvent::StateChanged);
                    if !self.queue.is_empty() {
                        self.emit(PlayerEvent::Ended);
                    }
                }
            },
            Command::MoveInQueue(from, to) => {
                if self.queue.move_track(from, to) {
                    self.publish();
                    self.emit(PlayerEvent::StateChanged);
                }
            }
            Command::ClearUpcoming => {
                if self.queue.clear_upcoming() > 0 {
                    self.publish();
                    self.emit(PlayerEvent::StateChanged);
                }
            }
            Command::PlayPause => self.play_pause(),
            Command::Next => self.advance(),
            Command::Previous => {
                let pos = self.session.as_ref().map_or(0.0, ActiveSession::position_secs);
                match self.queue.previous(pos) {
                    PreviousAction::Nothing => {}
                    PreviousAction::Restart => self.start_current(0.0, false),
                    PreviousAction::Track(_) => self.start_current(0.0, true),
                }
            }
            Command::Seek(secs) => {
                if self.session.is_some() {
                    self.start_current(secs.max(0.0), false);
                }
            }
            Command::SetVolume(v) => {
                self.volume = v.clamp(0.0, 1.0);
                if let Some(p) = self.session.as_ref().and_then(|s| s.player.as_ref()) {
                    p.set_volume(self.volume);
                }
                self.state.lock().volume = self.volume;
                self.emit(PlayerEvent::StateChanged);
            }
            Command::SetRepeat(mode) => {
                self.queue.set_repeat(mode);
                self.publish();
                self.emit(PlayerEvent::StateChanged);
            }
            Command::SetShuffle(on) => {
                self.queue.set_shuffle(on);
                self.publish();
                self.emit(PlayerEvent::StateChanged);
            }
            Command::Shutdown => {}
        }
    }

    fn play_pause(&mut self) {
        if self.session.is_none() {
            // Arrêté (fin de file) : relance le titre courant.
            if self.queue.current().is_some() {
                self.paused = false;
                self.start_current(0.0, false);
            }
            return;
        }
        self.paused = !self.paused;
        if let Some(p) = self.session.as_ref().and_then(|s| s.player.as_ref()) {
            if self.paused {
                p.pause();
            } else {
                p.play();
            }
        }
        self.publish();
        self.emit(PlayerEvent::StateChanged);
    }

    /// Titre suivant, ou fin de file (`Ended`).
    fn advance(&mut self) {
        if self.queue.next().is_some() {
            self.paused = false;
            self.start_current(0.0, true);
        } else if self.queue.current().is_some() {
            self.session = None;
            self.paused = false;
            self.publish();
            self.emit(PlayerEvent::StateChanged);
            self.emit(PlayerEvent::Ended);
        }
    }

    /// (Re)démarre le titre courant à `start_secs`. `announce` : émettre `TrackChanged`
    /// (nouveau titre) ; sinon (seek, recommencer) seulement `StateChanged`.
    /// Un seek conserve l'état pause.
    fn start_current(&mut self, start_secs: f64, announce: bool) {
        let Some(track) = self.queue.current().cloned() else { return };
        self.session = None;
        if self.sink.is_none() {
            match rodio::DeviceSinkBuilder::open_default_sink() {
                Ok(mut sink) => {
                    sink.log_on_drop(false);
                    self.sink = Some(sink);
                }
                Err(e) => {
                    self.publish();
                    self.error(format!("périphérique audio indisponible : {e}"));
                    return;
                }
            }
        }
        self.next_id += 1;
        match session::spawn(
            self.next_id,
            track.video_id.clone(),
            start_secs,
            Arc::clone(&self.resolver),
            self.session_tx.clone(),
        ) {
            Ok(s) => self.session = Some(s),
            Err(e) => {
                self.publish();
                self.error(format!("{e:#}"));
                return;
            }
        }
        self.publish();
        if announce {
            self.emit(PlayerEvent::TrackChanged(track));
        }
        self.emit(PlayerEvent::StateChanged);
    }

    fn on_session_event(&mut self, ev: SessionEvent) {
        match ev {
            SessionEvent::Ready { id, rate, channels, duration } => {
                let (Some(sink), Some(s)) = (self.sink.as_ref(), self.session.as_mut()) else { return };
                if s.id != id {
                    return; // session périmée (seek ou changement de titre entre-temps)
                }
                let Some(rx) = s.pcm_rx.take() else { return };
                let Some(source) = PcmSource::new(rx, Arc::clone(&s.shared), rate, channels) else {
                    self.error("format audio invalide");
                    return;
                };
                let player = rodio::Player::connect_new(sink.mixer());
                player.set_volume(self.volume);
                if self.paused {
                    player.pause();
                }
                player.append(source);
                s.player = Some(player);
                s.format = Some((rate, channels));
                s.duration = duration;
                self.publish();
                self.emit(PlayerEvent::StateChanged);
            }
            SessionEvent::Failed { id, message } => {
                if self.session.as_ref().map(|s| s.id) != Some(id) {
                    return;
                }
                self.session = None;
                self.error(message);
                // Un titre illisible ne bloque pas la file : on passe au suivant.
                self.advance();
            }
        }
    }

    fn tick(&mut self) {
        let Some(s) = self.session.as_ref() else { return };
        if s.shared.ended.load(std::sync::atomic::Ordering::Acquire) {
            // Fin de piste : le même titre en « répéter un », sinon le suivant (`Ended` à la
            // fin de la file).
            if self.queue.repeat() == RepeatMode::One && self.queue.current().is_some() {
                self.start_current(0.0, true);
            } else {
                self.advance();
            }
            return;
        }
        let pos = s.position_secs();
        let duration = s.duration;
        let mut st = self.state.lock();
        st.position_secs = pos;
        if duration.is_some() {
            st.duration_secs = duration;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn resolver() -> StreamResolver {
        Arc::new(|_| Err(anyhow::anyhow!("pas de flux dans ce test")))
    }

    #[test]
    fn player_is_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<Player>();
    }

    #[test]
    fn volume_is_clamped_and_reported() {
        let p = Player::new(resolver()).unwrap();
        let ev = p.events();
        p.set_volume(3.0);
        assert_eq!(ev.recv_timeout(Duration::from_secs(2)), Ok(PlayerEvent::StateChanged));
        assert_eq!(p.state().volume, 1.0);
        p.set_volume(0.25);
        assert_eq!(ev.recv_timeout(Duration::from_secs(2)), Ok(PlayerEvent::StateChanged));
        assert_eq!(p.state().volume, 0.25);
    }

    #[test]
    fn controls_on_empty_player_are_harmless() {
        let p = Player::new(resolver()).unwrap();
        let ev = p.events();
        p.play_pause();
        p.next();
        p.previous();
        p.seek(10.0);
        p.set_volume(0.5);
        // Seul le volume produit un événement ; le reste est sans effet.
        assert_eq!(ev.recv_timeout(Duration::from_secs(2)), Ok(PlayerEvent::StateChanged));
        let st = p.state();
        assert!(st.current.is_none() && st.queue.is_empty() && !st.playing);
    }

    #[test]
    fn play_queue_with_empty_list_clears_state() {
        let p = Player::new(resolver()).unwrap();
        let ev = p.events();
        p.play_queue(vec![], 0);
        assert_eq!(ev.recv_timeout(Duration::from_secs(2)), Ok(PlayerEvent::StateChanged));
        assert!(p.state().queue.is_empty());
    }

    /// Test d'intégration manuel, **ignoré par défaut** (il joue du son pendant ~4 s et
    /// exige une carte son et un fichier AAC) :
    ///
    /// ```text
    /// set YTM_TEST_M4A=C:\cheminersichier.m4a
    /// cargo test --release player::tests::plays_local_m4a_over_http -- --ignored --nocapture
    /// ```
    ///
    /// Le fichier est servi par un mini serveur HTTP local qui n'accepte que les requêtes
    /// `Range` : on traverse donc toute la chaîne (résolveur, plages HTTP, symphonia AAC,
    /// rodio), puis on vérifie que la position avance, qu'un seek et une pause fonctionnent,
    /// et qu'aucun `PlayerEvent::Error` n'est émis.
    #[test]
    #[ignore = "joue du son ; nécessite YTM_TEST_M4A=<fichier .m4a/AAC> et un périphérique audio"]
    fn plays_local_m4a_over_http() {
        use std::sync::atomic::AtomicUsize;
        use std::time::Instant;

        let path = std::env::var("YTM_TEST_M4A").expect("définir YTM_TEST_M4A=<fichier .m4a>");
        let data = Arc::new(std::fs::read(&path).expect("lecture du fichier de test"));
        let port = http::tests::serve(Arc::clone(&data), Arc::new(AtomicUsize::new(0)));
        let info = StreamInfo {
            url: format!("http://127.0.0.1:{port}/audio"),
            mime: "audio/mp4; codecs=\"mp4a.40.2\"".into(),
            bitrate: 128_000,
            content_length: data.len() as u64,
            expires_at: 0,
        };
        let player = Player::new(Arc::new(move |_| Ok(info.clone()))).unwrap();
        let events = player.events();
        let track = |id: &str| Track { video_id: VideoId(id.into()), title: id.into(), ..Default::default() };
        player.play_queue(vec![track("a"), track("b")], 0);

        let deadline = Instant::now() + Duration::from_secs(20);
        let wait_pos = |min: f64| {
            while player.state().position_secs < min {
                assert!(Instant::now() < deadline, "position bloquée à {}", player.state().position_secs);
                while let Ok(ev) = events.try_recv() {
                    assert!(!matches!(ev, PlayerEvent::Error(_)), "erreur du lecteur : {ev:?}");
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        };
        wait_pos(2.0);
        let st = player.state();
        assert!(st.playing && st.duration_secs.is_some(), "{st:?}");
        assert_eq!(st.index, Some(0));

        player.seek(1.0);
        std::thread::sleep(Duration::from_millis(300));
        wait_pos(1.5);

        player.play_pause();
        std::thread::sleep(Duration::from_millis(300));
        assert!(!player.state().playing);
        let frozen = player.state().position_secs;
        std::thread::sleep(Duration::from_millis(500));
        assert!((player.state().position_secs - frozen).abs() < 0.2, "la position avance en pause");
        player.play_pause();

        player.next();
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(player.state().index, Some(1));
        while let Ok(ev) = events.try_recv() {
            assert!(!matches!(ev, PlayerEvent::Error(_)), "erreur du lecteur : {ev:?}");
        }
    }
}
