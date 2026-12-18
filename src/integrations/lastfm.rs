//! Scrobbling Last.fm : « now playing » au début d'un titre, scrobble une fois la règle officielle
//! atteinte (titre > 30 s et écouté ≥ min(50 % de la durée, 240 s)).
//!
//! Tout le réseau se fait sur le thread des intégrations (`Lastfm::on_event`) ou sur des threads
//! dédiés pour l'authentification lancée depuis la page Paramètres : jamais sur le thread UI.
//! Les scrobbles en échec temporaire sont conservés dans `lastfm_queue.json` (500 max) et renvoyés
//! par lots de 50 au plus. Aucune clé, aucun secret ni aucune session n'est écrit dans les journaux.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use eframe::egui::{self, RichText, Ui};
use md5::{Digest, Md5};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use super::{Integration, PlaybackEvent, SharedSettings, SEEK_THRESHOLD_SECS};
use crate::model::Track;
use crate::settings::LastfmSettings;

const API_URL: &str = "https://ws.audioscrobbler.com/2.0/";
const AUTH_URL: &str = "https://www.last.fm/api/auth/";
const CREATE_KEY_URL: &str = "https://www.last.fm/api/account/create";
/// Taille maximale d'un lot `track.scrobble`.
pub const BATCH_SIZE: usize = 50;
/// Taille maximale de la file persistée.
pub const QUEUE_MAX: usize = 500;
/// Délai avant de retenter l'envoi de la file après un échec temporaire.
const RETRY_DELAY: Duration = Duration::from_secs(60);

// ------------------------------------------------------------ signature (pure)

/// Chaîne à hacher : paramètres triés par nom (sans `format`, `callback` ni `api_sig`), noms et
/// valeurs concaténés, puis le secret.
pub fn signature_base(params: &BTreeMap<String, String>, secret: &str) -> String {
    let mut s = String::new();
    for (k, v) in params {
        if matches!(k.as_str(), "format" | "callback" | "api_sig") {
            continue;
        }
        s.push_str(k);
        s.push_str(v);
    }
    s.push_str(secret);
    s
}

/// `api_sig` : MD5 hexadécimal minuscule de `signature_base`.
pub fn api_sig(params: &BTreeMap<String, String>, secret: &str) -> String {
    md5_hex(signature_base(params, secret).as_bytes())
}

fn md5_hex(data: &[u8]) -> String {
    Md5::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

// ------------------------------------------------------------ règle de scrobble (pure)

/// Un titre est scrobblable s'il dure plus de 30 s et a été écouté au moins la moitié de sa durée
/// ou 4 minutes. Durée inconnue : non scrobblable (la règle ne peut pas être vérifiée).
pub fn qualifies(duration: Option<f64>, played: f64) -> bool {
    match duration {
        Some(d) if d > 30.0 => played >= (d * 0.5).min(240.0),
        _ => false,
    }
}

/// Cumule le temps réellement écouté d'un titre (pauses et sauts exclus).
#[derive(Clone, Debug)]
pub struct PlayTracker {
    pub duration: Option<f64>,
    pub started_at: u64,
    played: f64,
    last_pos: Option<f64>,
    playing: bool,
    scrobbled: bool,
}

impl PlayTracker {
    pub fn new(duration: Option<f64>, started_at: u64) -> PlayTracker {
        PlayTracker { duration, started_at, played: 0.0, last_pos: None, playing: true, scrobbled: false }
    }

    pub fn played(&self) -> f64 {
        self.played
    }

    fn advance(&mut self, pos: f64) {
        if self.playing {
            if let Some(last) = self.last_pos {
                let d = pos - last;
                if d > 0.0 && d <= SEEK_THRESHOLD_SECS {
                    self.played += d;
                }
            }
        }
        self.last_pos = Some(pos);
    }

    pub fn progress(&mut self, pos: f64) {
        self.advance(pos);
    }

    pub fn paused(&mut self, pos: f64) {
        self.advance(pos);
        self.playing = false;
    }

    pub fn resumed(&mut self, pos: f64) {
        self.playing = true;
        self.last_pos = Some(pos);
    }

    /// Un saut ne compte pas comme du temps écouté.
    pub fn seeked(&mut self, pos: f64) {
        self.last_pos = Some(pos);
    }

    /// `true` une seule fois : au moment où la règle est atteinte. `final_played` (temps donné par
    /// `TrackEnded`) sert de repli si le suivi par `Progress` a manqué du temps.
    pub fn take_scrobble(&mut self, final_played: Option<f64>) -> bool {
        if self.scrobbled {
            return false;
        }
        let played = final_played.map_or(self.played, |f| f.max(self.played));
        if qualifies(self.duration, played) {
            self.scrobbled = true;
            return true;
        }
        false
    }
}

// ------------------------------------------------------------ file persistée (pure + E/S)

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QueuedScrobble {
    pub artist: String,
    pub track: String,
    pub album: Option<String>,
    pub duration: Option<u32>,
    pub timestamp: u64,
}

/// Ajoute à la file en respectant `QUEUE_MAX` (les plus anciens sont abandonnés).
pub fn push_capped(queue: &mut Vec<QueuedScrobble>, item: QueuedScrobble) {
    queue.push(item);
    if queue.len() > QUEUE_MAX {
        let extra = queue.len() - QUEUE_MAX;
        queue.drain(..extra);
    }
}

/// Découpe la file en lots d'au plus `BATCH_SIZE` éléments, dans l'ordre.
pub fn batches(queue: &[QueuedScrobble]) -> Vec<&[QueuedScrobble]> {
    queue.chunks(BATCH_SIZE).collect()
}

fn queue_path() -> Option<PathBuf> {
    dirs::data_local_dir().map(|d| d.join("YuRust").join("lastfm_queue.json"))
}

fn load_queue(path: &std::path::Path) -> Vec<QueuedScrobble> {
    let mut q: Vec<QueuedScrobble> =
        std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    if q.len() > QUEUE_MAX {
        let extra = q.len() - QUEUE_MAX;
        q.drain(..extra);
    }
    q
}

fn save_queue(path: &std::path::Path, q: &[QueuedScrobble]) {
    let write = || -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let json = serde_json::to_string(q).map_err(std::io::Error::other)?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json)?;
        std::fs::rename(&tmp, path)
    };
    if let Err(e) = write() {
        log::warn!("Last.fm : file d'attente non enregistrée : {e}");
    }
}

// ------------------------------------------------------------ client HTTP

#[derive(Clone, Debug, PartialEq)]
pub enum ApiError {
    /// Panne réseau, réponse illisible, HTTP 5xx, erreurs 11 / 16 / 29 : on réessaiera plus tard.
    Retry(String),
    /// Erreur 9 : session invalide.
    InvalidSession,
    /// Autre erreur définitive de l'API (code, message).
    Api(u32, String),
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ApiError::Retry(m) => write!(f, "{m}"),
            ApiError::InvalidSession => write!(f, "session Last.fm invalide"),
            ApiError::Api(c, m) => write!(f, "erreur Last.fm {c} : {m}"),
        }
    }
}

/// Interprète une réponse JSON de l'API : `Ok(valeur)` ou l'erreur classée.
pub fn parse_response(body: &str) -> Result<serde_json::Value, ApiError> {
    let v: serde_json::Value =
        serde_json::from_str(body).map_err(|_| ApiError::Retry("réponse Last.fm illisible".into()))?;
    if let Some(code) = v.get("error").and_then(|c| c.as_u64()) {
        let msg = v.get("message").and_then(|m| m.as_str()).unwrap_or("").to_string();
        return Err(match code {
            9 => ApiError::InvalidSession,
            11 | 16 | 29 => ApiError::Retry(format!("Last.fm indisponible ou limite atteinte ({code})")),
            c => ApiError::Api(c as u32, msg),
        });
    }
    Ok(v)
}

/// Appel signé en POST (`format=json`). Ne journalise aucun paramètre.
fn call(method: &str, extra: &[(String, String)], api_key: &str, secret: &str) -> Result<serde_json::Value, ApiError> {
    let mut params: BTreeMap<String, String> = extra.iter().cloned().collect();
    params.insert("method".into(), method.into());
    params.insert("api_key".into(), api_key.into());
    let sig = api_sig(&params, secret);
    let mut ser = url::form_urlencoded::Serializer::new(String::new());
    for (k, v) in &params {
        ser.append_pair(k, v);
    }
    ser.append_pair("api_sig", &sig).append_pair("format", "json");
    let body = ser.finish();

    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(15))
        .user_agent("yurust/0.9")
        .build()
        .map_err(|_| ApiError::Retry("client HTTP indisponible".into()))?;
    let resp = client
        .post(API_URL)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .map_err(|e| ApiError::Retry(format!("réseau : {}", if e.is_timeout() { "délai dépassé" } else { "échec de connexion" })))?;
    let status = resp.status();
    let text = resp.text().map_err(|_| ApiError::Retry("réponse Last.fm illisible".into()))?;
    if status.is_server_error() {
        return Err(ApiError::Retry(format!("HTTP {status}")));
    }
    parse_response(&text)
}

/// Appel de lecture en GET, sans signature (clé API seule), pour les statistiques. Ne journalise
/// rien et n'inclut jamais l'URL (qui contient la clé) dans les erreurs.
pub(crate) fn read_call(method: &str, extra: &[(&str, &str)], api_key: &str) -> Result<serde_json::Value, ApiError> {
    let mut url = url::Url::parse(API_URL).expect("URL constante valide");
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("method", method);
        for (k, v) in extra {
            q.append_pair(k, v);
        }
        q.append_pair("api_key", api_key).append_pair("format", "json");
    }
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(15))
        .user_agent("yurust/0.9")
        .build()
        .map_err(|_| ApiError::Retry("client HTTP indisponible".into()))?;
    let resp = client
        .get(url)
        .send()
        .map_err(|e| ApiError::Retry(format!("réseau : {}", if e.is_timeout() { "délai dépassé" } else { "échec de connexion" })))?;
    let status = resp.status();
    let text = resp.text().map_err(|_| ApiError::Retry("réponse Last.fm illisible".into()))?;
    if status.is_server_error() {
        return Err(ApiError::Retry(format!("HTTP {status}")));
    }
    parse_response(&text)
}

// ------------------------------------------------------------ construction des paramètres (pure)

/// Premier artiste, sans le suffixe « - Topic » des chaînes auto-générées de YouTube.
fn first_artist(t: &Track) -> Option<String> {
    let name = t.artists.first()?.name.trim();
    let name = name.strip_suffix(" - Topic").unwrap_or(name).trim();
    (!name.is_empty()).then(|| name.to_string())
}

fn queued_from(track: &Track, duration: Option<f64>, timestamp: u64) -> Option<QueuedScrobble> {
    Some(QueuedScrobble {
        artist: first_artist(track)?,
        track: track.title.clone(),
        album: track.album.as_ref().map(|a| a.name.clone()).filter(|n| !n.is_empty()),
        duration: duration.map(|d| d.round() as u32).filter(|d| *d > 0),
        timestamp,
    })
}

fn scrobble_params(batch: &[QueuedScrobble], sk: &str) -> Vec<(String, String)> {
    let mut p = vec![("sk".to_string(), sk.to_string())];
    for (i, s) in batch.iter().enumerate() {
        p.push((format!("artist[{i}]"), s.artist.clone()));
        p.push((format!("track[{i}]"), s.track.clone()));
        p.push((format!("timestamp[{i}]"), s.timestamp.to_string()));
        if let Some(a) = &s.album {
            p.push((format!("album[{i}]"), a.clone()));
        }
        if let Some(d) = s.duration {
            p.push((format!("duration[{i}]"), d.to_string()));
        }
    }
    p
}

// ------------------------------------------------------------ intégration

pub struct Lastfm {
    /// Réglages partagés (à lire dans `on_event` / `settings_changed`).
    pub settings: SharedSettings,
    tracker: Option<(Track, PlayTracker)>,
    queue: Vec<QueuedScrobble>,
    queue_path: Option<PathBuf>,
    next_flush: Option<Instant>,
}

impl Lastfm {
    pub fn new(settings: SharedSettings) -> Lastfm {
        let queue_path = queue_path();
        let queue = queue_path.as_deref().map(load_queue).unwrap_or_default();
        Lastfm { settings, tracker: None, queue, queue_path, next_flush: None }
    }

    /// (clé API, secret, session) si le scrobbling est actif et connecté.
    fn credentials(&self) -> Option<(String, String, String)> {
        let s = self.settings.lock();
        let l = &s.lastfm;
        let sk = l.session_key.clone().filter(|k| !k.is_empty())?;
        (l.enabled && !l.api_key.is_empty() && !l.api_secret.is_empty())
            .then(|| (l.api_key.clone(), l.api_secret.clone(), sk))
    }

    fn persist(&self) {
        if let Some(p) = &self.queue_path {
            save_queue(p, &self.queue);
        }
    }

    fn handle_auth_error(&mut self, e: &ApiError) -> bool {
        if *e == ApiError::InvalidSession {
            disconnect_invalid_session(&self.settings);
            return true;
        }
        false
    }

    fn now_playing(&mut self, track: &Track, duration: Option<f64>) {
        let Some((key, secret, sk)) = self.credentials() else { return };
        let Some(artist) = first_artist(track) else { return };
        let mut p = vec![("sk".to_string(), sk), ("artist".into(), artist), ("track".into(), track.title.clone())];
        if let Some(a) = track.album.as_ref().filter(|a| !a.name.is_empty()) {
            p.push(("album".into(), a.name.clone()));
        }
        if let Some(d) = duration.filter(|d| *d > 0.0) {
            p.push(("duration".into(), (d.round() as u32).to_string()));
        }
        if let Err(e) = call("track.updateNowPlaying", &p, &key, &secret) {
            log::debug!("Last.fm : updateNowPlaying : {e}");
            self.handle_auth_error(&e);
        }
    }

    fn enqueue(&mut self, track: &Track, tr: &PlayTracker) {
        if let Some(item) = queued_from(track, tr.duration, tr.started_at) {
            push_capped(&mut self.queue, item);
            self.persist();
        }
    }

    /// Envoie la file par lots ; s'arrête au premier échec temporaire (nouvel essai plus tard).
    fn flush(&mut self) {
        if self.queue.is_empty() {
            return;
        }
        if self.next_flush.is_some_and(|t| Instant::now() < t) {
            return;
        }
        let Some((key, secret, sk)) = self.credentials() else { return };
        while !self.queue.is_empty() {
            let n = self.queue.len().min(BATCH_SIZE);
            let params = scrobble_params(&self.queue[..n], &sk);
            match call("track.scrobble", &params, &key, &secret) {
                Ok(_) => {
                    self.queue.drain(..n);
                    self.persist();
                    self.next_flush = None;
                }
                Err(ApiError::Retry(m)) => {
                    log::info!("Last.fm : envoi reporté ({m}), {} scrobble(s) en file", self.queue.len());
                    self.next_flush = Some(Instant::now() + RETRY_DELAY);
                    return;
                }
                Err(ApiError::InvalidSession) => {
                    disconnect_invalid_session(&self.settings);
                    return;
                }
                Err(ApiError::Api(code, msg)) => {
                    // Lot refusé définitivement : on l'abandonne pour ne pas bloquer la file.
                    log::warn!("Last.fm : lot de {n} scrobble(s) refusé ({code} : {msg})");
                    self.queue.drain(..n);
                    self.persist();
                }
            }
        }
    }

    fn check_scrobble(&mut self, final_played: Option<f64>) {
        let ready = match self.tracker.as_mut() {
            Some((_, tr)) => tr.take_scrobble(final_played),
            None => false,
        };
        if ready && self.credentials().is_some() {
            if let Some((track, tr)) = self.tracker.clone() {
                self.enqueue(&track, &tr);
                self.flush();
            }
        }
    }
}

impl Integration for Lastfm {
    fn on_event(&mut self, ev: &PlaybackEvent) {
        match ev {
            PlaybackEvent::TrackStarted { track, duration_secs, started_at_unix } => {
                self.tracker = Some((track.clone(), PlayTracker::new(*duration_secs, *started_at_unix)));
                self.now_playing(track, *duration_secs);
                self.flush();
            }
            PlaybackEvent::Paused { position } => {
                if let Some((_, t)) = self.tracker.as_mut() {
                    t.paused(*position);
                }
                self.check_scrobble(None);
            }
            PlaybackEvent::Resumed { position } => {
                if let Some((_, t)) = self.tracker.as_mut() {
                    t.resumed(*position);
                }
            }
            PlaybackEvent::Seeked { position } => {
                if let Some((_, t)) = self.tracker.as_mut() {
                    t.seeked(*position);
                }
            }
            PlaybackEvent::Progress { position } => {
                if let Some((_, t)) = self.tracker.as_mut() {
                    t.progress(*position);
                }
                self.check_scrobble(None);
            }
            PlaybackEvent::TrackEnded { played_secs, .. } => {
                self.check_scrobble(Some(*played_secs));
                self.tracker = None;
            }
            PlaybackEvent::Stopped => self.tracker = None,
        }
    }

    fn name(&self) -> &str {
        "lastfm"
    }

    fn settings_changed(&mut self) {
        // Nouvelle connexion ou réglages modifiés : on retente la file sans attendre.
        self.next_flush = None;
        self.flush();
    }
}

// ------------------------------------------------------------ session invalide / authentification

static SESSION_INVALID: AtomicBool = AtomicBool::new(false);

/// Erreur 9 : déconnexion propre (session effacée, message affiché dans la page Paramètres).
fn disconnect_invalid_session(settings: &SharedSettings) {
    {
        let mut s = settings.lock();
        s.lastfm.session_key = None;
        s.lastfm.username = None;
        s.save();
    }
    SESSION_INVALID.store(true, Ordering::SeqCst);
    log::warn!("Last.fm : session invalide, compte déconnecté");
}

#[derive(Clone, Debug, PartialEq)]
enum AuthState {
    Idle,
    GettingToken,
    /// Jeton obtenu : l'UI doit ouvrir le navigateur.
    OpenBrowser(String),
    /// Navigateur ouvert, en attente de « J'ai autorisé ».
    WaitingUser(String),
    GettingSession,
    Done { session: String, username: String },
    Failed(String),
}

struct AuthShared {
    state: AuthState,
    /// Message d'information affiché sous les boutons (par ex. autorisation pas encore donnée).
    note: Option<String>,
}

static AUTH: Mutex<AuthShared> = Mutex::new(AuthShared { state: AuthState::Idle, note: None });

fn set_state(state: AuthState, note: Option<String>, ctx: &egui::Context) {
    let mut a = AUTH.lock();
    a.state = state;
    a.note = note;
    ctx.request_repaint();
}

fn start_get_token(key: String, secret: String, ctx: egui::Context) {
    set_state(AuthState::GettingToken, None, &ctx);
    std::thread::spawn(move || {
        match call("auth.getToken", &[], &key, &secret) {
            Ok(v) => match v.get("token").and_then(|t| t.as_str()) {
                Some(t) => set_state(AuthState::OpenBrowser(t.to_string()), None, &ctx),
                None => set_state(AuthState::Failed("Réponse Last.fm inattendue (pas de jeton).".into()), None, &ctx),
            },
            Err(e) => set_state(AuthState::Failed(format!("Connexion impossible : {e}")), None, &ctx),
        }
    });
}

fn start_get_session(key: String, secret: String, token: String, ctx: egui::Context) {
    set_state(AuthState::GettingSession, None, &ctx);
    std::thread::spawn(move || {
        match call("auth.getSession", &[("token".to_string(), token.clone())], &key, &secret) {
            Ok(v) => {
                let s = v.get("session");
                let name = s.and_then(|s| s.get("name")).and_then(|n| n.as_str());
                let sk = s.and_then(|s| s.get("key")).and_then(|n| n.as_str());
                match (name, sk) {
                    (Some(n), Some(k)) => {
                        set_state(AuthState::Done { session: k.to_string(), username: n.to_string() }, None, &ctx)
                    }
                    _ => set_state(AuthState::Failed("Réponse Last.fm inattendue (pas de session).".into()), None, &ctx),
                }
            }
            // 14 : jeton non autorisé ; 15 : jeton expiré.
            Err(ApiError::Api(14, _)) => set_state(
                AuthState::WaitingUser(token),
                Some("Autorisation pas encore reçue : validez l'accès dans le navigateur, puis réessayez.".into()),
                &ctx,
            ),
            Err(ApiError::Api(15, _)) => {
                set_state(AuthState::Failed("Le jeton a expiré : relancez « Connecter Last.fm ».".into()), None, &ctx)
            }
            Err(e) => set_state(AuthState::WaitingUser(token), Some(format!("Échec : {e}. Réessayez.")), &ctx),
        }
    });
}

/// Ne garde que les caractères alphanumériques ASCII (une clé/un secret Last.fm est
/// hexadécimal) : supprime espaces, retours à la ligne et caractères invisibles.
fn clean_credential(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric()).collect()
}

fn looks_like_credential(s: &str) -> bool {
    s.len() == 32 && s.chars().all(|c| c.is_ascii_hexdigit())
}

fn auth_url(api_key: &str, token: &str) -> String {
    let mut u = url::Url::parse(AUTH_URL).expect("URL constante valide");
    u.query_pairs_mut().append_pair("api_key", api_key).append_pair("token", token);
    u.into()
}

/// Contenu de la section « Last.fm » des Paramètres. Retourne `true` si un réglage a changé.
pub fn settings_ui(ui: &mut Ui, settings: &mut LastfmSettings) -> bool {
    let mut changed = false;
    let ctx = ui.ctx().clone();

    // Session invalidée par l'intégration (erreur 9) : on aligne la copie de la page.
    let invalid = SESSION_INVALID.load(Ordering::SeqCst);
    if invalid && settings.session_key.is_some() {
        settings.session_key = None;
        settings.username = None;
        changed = true;
    }

    // Résultats de l'authentification en arrière-plan.
    let state = AUTH.lock().state.clone();
    match &state {
        AuthState::OpenBrowser(token) => {
            ctx.open_url(egui::OpenUrl::new_tab(auth_url(&settings.api_key, token)));
            AUTH.lock().state = AuthState::WaitingUser(token.clone());
        }
        AuthState::Done { session, username } => {
            settings.session_key = Some(session.clone());
            settings.username = Some(username.clone());
            settings.enabled = true;
            SESSION_INVALID.store(false, Ordering::SeqCst);
            AUTH.lock().state = AuthState::Idle;
            changed = true;
        }
        _ => {}
    }
    let (state, note) = {
        let a = AUTH.lock();
        (a.state.clone(), a.note.clone())
    };
    if matches!(state, AuthState::GettingToken | AuthState::GettingSession) {
        ctx.request_repaint_after(Duration::from_millis(300));
    }

    let connected = settings.session_key.is_some();

    if connected {
        let user = settings.username.as_deref().unwrap_or("?");
        ui.label(RichText::new(format!("Connecté en tant que {user}")).strong());
        changed |= ui.checkbox(&mut settings.enabled, "Scrobbler mes écoutes").changed();
        if ui.button("Déconnecter").clicked() {
            settings.session_key = None;
            settings.username = None;
            *AUTH.lock() = AuthShared { state: AuthState::Idle, note: None };
            SESSION_INVALID.store(false, Ordering::SeqCst);
            changed = true;
        }
    } else {
        if invalid {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "La session Last.fm n'est plus valide : le compte a été déconnecté. Reconnectez-le.",
            );
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("Créez une clé API sur");
            ui.hyperlink(CREATE_KEY_URL);
            ui.label("puis copiez la clé et le secret partagé ci-dessous.");
        });
        egui::Grid::new("lastfm_keys").num_columns(2).show(ui, |ui| {
            ui.label("Clé API");
            changed |= ui.add(egui::TextEdit::singleline(&mut settings.api_key).desired_width(320.0)).changed();
            ui.end_row();
            ui.label("Secret partagé");
            changed |= ui
                .add(egui::TextEdit::singleline(&mut settings.api_secret).password(true).desired_width(320.0))
                .changed();
            ui.end_row();
        });
        // Clé et secret Last.fm = 32 caractères hexadécimaux : on retire tout le reste
        // (espaces, retours, caractères invisibles collés avec le texte).
        let k = clean_credential(&settings.api_key);
        if k != settings.api_key {
            settings.api_key = k;
            changed = true;
        }
        let s = clean_credential(&settings.api_secret);
        if s != settings.api_secret {
            settings.api_secret = s;
            changed = true;
        }
        for (label, value) in [("La clé API", &settings.api_key), ("Le secret partagé", &settings.api_secret)] {
            if !value.is_empty() && !looks_like_credential(value) {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    format!("{label} fait {} caractères au lieu de 32 : vérifiez la copie.", value.chars().count()),
                );
            }
        }
        if !settings.api_key.is_empty() && settings.api_key == settings.api_secret {
            ui.colored_label(ui.visuals().warn_fg_color, "La clé API et le secret partagé sont identiques : ce sont deux valeurs différentes.");
        }

        let has_keys = !settings.api_key.is_empty() && !settings.api_secret.is_empty();
        let busy = matches!(state, AuthState::GettingToken | AuthState::GettingSession);
        match &state {
            AuthState::WaitingUser(token) => {
                ui.label("Autorisez l'accès dans le navigateur qui vient de s'ouvrir, puis cliquez ci-dessous.");
                ui.horizontal(|ui| {
                    if ui.add_enabled(has_keys, egui::Button::new("J'ai autorisé")).clicked() {
                        start_get_session(
                            settings.api_key.clone(),
                            settings.api_secret.clone(),
                            token.clone(),
                            ctx.clone(),
                        );
                    }
                    if ui.button("Rouvrir le navigateur").clicked() {
                        ctx.open_url(egui::OpenUrl::new_tab(auth_url(&settings.api_key, token)));
                    }
                    if ui.button("Annuler").clicked() {
                        *AUTH.lock() = AuthShared { state: AuthState::Idle, note: None };
                    }
                });
            }
            _ => {
                ui.horizontal(|ui| {
                    if ui.add_enabled(has_keys && !busy, egui::Button::new("Connecter Last.fm")).clicked() {
                        SESSION_INVALID.store(false, Ordering::SeqCst);
                        start_get_token(settings.api_key.clone(), settings.api_secret.clone(), ctx.clone());
                    }
                    if busy {
                        ui.spinner();
                    }
                });
            }
        }
        if let AuthState::Failed(msg) = &state {
            ui.colored_label(ui.visuals().error_fg_color, msg);
        }
        if let Some(n) = note {
            ui.label(n);
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AlbumRef, ArtistRef, VideoId};

    fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn md5_known_vector() {
        // Vecteur RFC 1321.
        assert_eq!(md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(md5_hex(b""), "d41d8cd98f00b204e9800998ecf8427e");
    }

    #[test]
    fn signature_sorted_secret_appended_and_excludes_format() {
        let p = map(&[("method", "auth.getSession"), ("api_key", "K"), ("token", "T"), ("format", "json"), ("callback", "x")]);
        assert_eq!(signature_base(&p, "S"), "api_keyKmethodauth.getSessiontokenTS");
        // Signature = MD5 de la chaîne ci-dessus ; vecteur connu avec « abc ».
        assert_eq!(api_sig(&map(&[("a", "b")]), "c"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(api_sig(&map(&[("a", "b"), ("format", "json")]), "c"), "900150983cd24fb0d6963f7d28e17f72");
        // Les paramètres indexés sont triés lexicographiquement.
        let p = map(&[("track[1]", "y"), ("artist[0]", "x"), ("sk", "s")]);
        assert_eq!(signature_base(&p, ""), "artist[0]xskstrack[1]y");
    }

    #[test]
    fn scrobble_rule_thresholds() {
        // Titres de 30 s ou moins : jamais.
        assert!(!qualifies(Some(30.0), 30.0));
        assert!(!qualifies(Some(20.0), 20.0));
        // 31 s : 50 % = 15,5 s.
        assert!(!qualifies(Some(31.0), 15.0));
        assert!(qualifies(Some(31.0), 15.5));
        // 200 s : 100 s.
        assert!(!qualifies(Some(200.0), 99.9));
        assert!(qualifies(Some(200.0), 100.0));
        // Titre long : plafond de 240 s.
        assert!(!qualifies(Some(900.0), 239.0));
        assert!(qualifies(Some(900.0), 240.0));
        // Durée inconnue : non.
        assert!(!qualifies(None, 1000.0));
    }

    #[test]
    fn tracker_counts_playing_time_only() {
        let mut t = PlayTracker::new(Some(200.0), 1000);
        for s in 0..=60 {
            t.progress(s as f64);
        }
        assert!((t.played() - 60.0).abs() < 1e-9);
        // Pause : rien ne s'ajoute, même après un long délai.
        t.paused(60.0);
        t.resumed(60.0);
        for s in 61..=80 {
            t.progress(s as f64);
        }
        assert!((t.played() - 80.0).abs() < 1e-9);
        assert!(!t.take_scrobble(None));
    }

    #[test]
    fn tracker_seek_does_not_count() {
        let mut t = PlayTracker::new(Some(200.0), 1000);
        for s in 0..=10 {
            t.progress(s as f64);
        }
        t.seeked(150.0);
        t.progress(150.5);
        t.progress(151.5);
        assert!((t.played() - 11.5).abs() < 1e-9);
        // Un grand écart sans événement Seeked ne compte pas non plus.
        t.progress(190.0);
        assert!((t.played() - 11.5).abs() < 1e-9);
        assert!(!t.take_scrobble(None));
        // Repli : le temps final fourni par TrackEnded suffit s'il est plus grand.
        assert!(t.take_scrobble(Some(100.0)));
        // Une seule fois.
        assert!(!t.take_scrobble(Some(150.0)));
    }

    #[test]
    fn tracker_scrobbles_once_at_threshold_and_short_track_never() {
        let mut t = PlayTracker::new(Some(120.0), 1000);
        let mut fired = 0;
        for s in 0..=119 {
            t.progress(s as f64);
            if t.take_scrobble(None) {
                fired += 1;
                assert!(s >= 60);
            }
        }
        assert_eq!(fired, 1);

        let mut short = PlayTracker::new(Some(25.0), 1000);
        for s in 0..=25 {
            short.progress(s as f64);
        }
        assert!(!short.take_scrobble(Some(25.0)));
    }

    #[test]
    fn tracker_pause_position_counts_until_pause() {
        let mut t = PlayTracker::new(Some(100.0), 0);
        t.progress(0.0);
        t.progress(1.0);
        t.paused(1.6);
        assert!((t.played() - 1.6).abs() < 1e-9);
        t.progress(30.0); // ignoré : en pause
        assert!((t.played() - 1.6).abs() < 1e-9);
    }

    fn item(i: u64) -> QueuedScrobble {
        QueuedScrobble { artist: "A".into(), track: format!("T{i}"), album: None, duration: Some(200), timestamp: i }
    }

    #[test]
    fn queue_cap_drops_oldest() {
        let mut q = Vec::new();
        for i in 0..(QUEUE_MAX as u64 + 7) {
            push_capped(&mut q, item(i));
        }
        assert_eq!(q.len(), QUEUE_MAX);
        assert_eq!(q[0].timestamp, 7);
        assert_eq!(q.last().unwrap().timestamp, QUEUE_MAX as u64 + 6);
    }

    #[test]
    fn queue_batches_of_at_most_50() {
        let q: Vec<_> = (0..120).map(item).collect();
        let b = batches(&q);
        assert_eq!(b.iter().map(|c| c.len()).collect::<Vec<_>>(), vec![50, 50, 20]);
        assert_eq!(b[1][0].timestamp, 50);
        assert!(batches(&[]).is_empty());
        let q: Vec<_> = (0..QUEUE_MAX as u64).map(item).collect();
        assert_eq!(batches(&q).len(), 10);
    }

    #[test]
    fn queue_file_roundtrip() {
        let dir = std::env::temp_dir().join(format!("ytmn-lastfm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = dir.join("lastfm_queue.json");
        assert!(load_queue(&p).is_empty());
        let q: Vec<_> = (0..3).map(item).collect();
        save_queue(&p, &q);
        assert_eq!(load_queue(&p), q);
        std::fs::write(&p, "pas du json").unwrap();
        assert!(load_queue(&p).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn response_errors_are_classified() {
        assert!(parse_response(r#"{"token":"x"}"#).is_ok());
        assert_eq!(parse_response(r#"{"error":9,"message":"Invalid session key"}"#), Err(ApiError::InvalidSession));
        for c in [11, 16, 29] {
            let r = parse_response(&format!(r#"{{"error":{c},"message":"m"}}"#));
            assert!(matches!(r, Err(ApiError::Retry(_))), "code {c}");
        }
        assert!(matches!(parse_response(r#"{"error":6,"message":"bad"}"#), Err(ApiError::Api(6, _))));
        assert!(matches!(parse_response("<html>"), Err(ApiError::Retry(_))));
    }

    #[test]
    fn scrobble_params_are_indexed() {
        let mut a = item(5);
        a.album = Some("Alb".into());
        let p = scrobble_params(&[a, item(6)], "SK");
        let get = |k: &str| p.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        assert_eq!(get("sk"), Some("SK"));
        assert_eq!(get("artist[0]"), Some("A"));
        assert_eq!(get("track[1]"), Some("T6"));
        assert_eq!(get("timestamp[0]"), Some("5"));
        assert_eq!(get("album[0]"), Some("Alb"));
        assert_eq!(get("album[1]"), None);
        assert_eq!(get("duration[1]"), Some("200"));
    }

    #[test]
    fn queued_from_uses_first_artist_and_album() {
        let t = Track {
            video_id: VideoId("v".into()),
            title: "Titre".into(),
            artists: vec![
                ArtistRef { name: "Premier - Topic".into(), browse_id: None },
                ArtistRef { name: "Second".into(), browse_id: None },
            ],
            album: Some(AlbumRef { name: "Alb".into(), browse_id: None }),
            ..Default::default()
        };
        let q = queued_from(&t, Some(199.6), 42).unwrap();
        assert_eq!((q.artist.as_str(), q.album.as_deref(), q.duration, q.timestamp), ("Premier", Some("Alb"), Some(200), 42));
        let no_artist = Track { title: "x".into(), ..Default::default() };
        assert!(queued_from(&no_artist, Some(100.0), 1).is_none());
    }

    #[test]
    fn auth_url_contains_key_and_token() {
        assert_eq!(auth_url("K", "T"), "https://www.last.fm/api/auth/?api_key=K&token=T");
    }

    #[test]
    fn credentials_are_cleaned_of_invisible_characters() {
        let hex = "0123456789abcdef0123456789abcdef";
        let pasted = format!(" \u{200B}{}\u{00A0}\r\n", hex);
        assert_eq!(clean_credential(&pasted), hex);
        assert!(looks_like_credential(hex));
        assert!(!looks_like_credential(&hex[..31]));
        assert!(!looks_like_credential("0123456789abcdef0123456789abcdeZ"));
    }
}
