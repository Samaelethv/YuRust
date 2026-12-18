//! Client HTTP bloquant de l'API interne de YouTube Music (InnerTube).
//!
//! **Contrat figé** : les signatures publiques historiques ne changent pas.
//! Toutes les méthodes sont bloquantes : l'appelant (UI) les exécute hors du
//! thread de rendu. Seule addition : [`Client::search_filtered`] et
//! [`SearchFilter`].
//!
//! * Requêtes `POST https://music.youtube.com/youtubei/v1/{endpoint}` avec le
//!   client `WEB_REMIX` (hl=fr, gl=FR). Avec une [`Session`] : `Cookie`,
//!   `Authorization` (SAPISIDHASH), `X-Goog-AuthUser: 0` et
//!   `X-Goog-Visitor-Id` ; sans session, le client fonctionne en anonyme
//!   (accueil, recherche, playlists publiques, flux audio).
//! * Les réponses sont analysées par [`parse`] (sans panique sur JSON inattendu).
//! * La résolution du flux audio est dans [`stream`] (ordre des clients, vérification
//!   des flux) ; le déchiffrement `s` / `n` exécute le player JS ([`jsplayer`],
//!   [`jsengine`], processus enfant `--js-solver`).

mod account;
mod edit;
mod cover;
mod history;
pub use history::{new_cpn, playback_ping_url, watchtime_ping_url, HistorySection, TrackingUrls};
pub mod jsengine;
mod jsplayer;
mod lyrics;
pub use lyrics::SOURCE_GENIUS_MANUAL;
pub mod parse;
mod stream;

use std::collections::HashMap;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};

use crate::session::Session;
use crate::model::*;
pub use edit::{AddOutcome, Privacy};

const BASE_URL: &str = "https://music.youtube.com/youtubei/v1";
const ORIGIN: &str = "https://music.youtube.com";
/// Version du client web YouTube Music (novembre 2026).
const CLIENT_VERSION: &str = "1.20261102.01.00";
const USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:128.0) Gecko/20100101 Firefox/128.0";
/// Pages de continuation suivies au maximum pour l'accueil / la bibliothèque.
const HOME_EXTRA_PAGES: usize = 2;
const LIBRARY_MAX_PAGES: usize = 10;

/// Filtre de recherche (paramètre `params` d'InnerTube).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchFilter {
    Songs,
    Albums,
    Artists,
    Playlists,
    Videos,
}

impl SearchFilter {
    fn params(self) -> &'static str {
        match self {
            SearchFilter::Songs => "EgWKAQIIAWoSEAUQCRADEAoQBBAQEBUQDhAR",
            SearchFilter::Albums => "EgWKAQIYAWoSEAUQCRADEAoQBBAQEBUQDhAR",
            SearchFilter::Artists => "EgWKAQIgAWoSEAUQCRADEAoQBBAQEBUQDhAR",
            SearchFilter::Playlists => "EgeKAQQoAEABahIQBRAJEAMQChAEEBAQFRAOEBE%3D",
            SearchFilter::Videos => "EgWKAQIQAWoSEAUQCRADEAoQBBAQEBUQDhAR",
        }
    }
}

/// User-Agent de navigateur standard (Genius refuse les clients non identifiés).
const BROWSER_UA: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36";

/// Durée pendant laquelle un « paroles introuvables » (sans erreur) est mémorisé.
const LYRICS_MISS_TTL: Duration = Duration::from_secs(10 * 60);

/// Les vraies sources de paroles d'un titre (voir [`lyrics::resolve`]).
struct LiveSources<'a> {
    client: &'a Client,
    track: &'a Track,
}

impl lyrics::LyricsSources for LiveSources<'_> {
    fn youtube(&self) -> Result<Option<Lyrics>> {
        self.client.youtube_lyrics(&self.track.video_id)
    }
    fn lrclib(&self) -> Result<(Option<Lyrics>, Option<Lyrics>)> {
        self.client.lrclib_lyrics(self.track)
    }
    fn genius(&self) -> Result<Option<Lyrics>> {
        self.client.genius_lyrics(self.track)
    }
}

/// Constructeur du client HTTP. Sur Android, `rustls-platform-verifier` (vérificateur par
/// défaut de reqwest) exige une initialisation JNI : on valide plutôt les certificats avec
/// les racines Mozilla embarquées (`webpki-roots`), ALPN `h2` compris (Genius l'exige).
#[cfg(target_os = "android")]
fn http_client_builder() -> reqwest::blocking::ClientBuilder {
    let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    let provider = std::sync::Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("versions TLS par défaut")
        .with_root_certificates(roots)
        .with_no_client_auth();
    tls.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    reqwest::blocking::Client::builder().tls_backend_preconfigured(tls)
}

/// Constructeur du client HTTP (bureau : vérificateur de certificats du système).
#[cfg(not(target_os = "android"))]
fn http_client_builder() -> reqwest::blocking::ClientBuilder {
    reqwest::blocking::Client::builder()
}

/// Client InnerTube. Partageable entre threads (`Arc<Client>`).
pub struct Client {
    session: Option<Session>,
    http: reqwest::blocking::Client,
    streams: stream::StreamResolver,
    /// Paroles déjà cherchées, par titre (`None` = introuvables, valable [`LYRICS_MISS_TTL`]).
    lyrics_cache: parking_lot::Mutex<HashMap<VideoId, (Option<Lyrics>, std::time::Instant)>>,
    /// Liens Genius saisis à la main, par titre (persistés).
    genius_links: parking_lot::Mutex<crate::genius_links::GeniusLinks>,
}

/// Client HTTP simple (mêmes réglages TLS que [`Client`]), pour les appels hors InnerTube.
pub fn http_client() -> anyhow::Result<reqwest::blocking::Client> {
    http_client_builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .build()
        .context("création du client HTTP")
}

impl Client {
    /// Crée un client, authentifié si `session` est fournie, anonyme sinon. Données
    /// (cache du player, `genius_links.json`) dans le dossier par défaut
    /// ([`crate::default_data_dir`] : `%LOCALAPPDATA%\YuRust` sur Windows).
    pub fn new(session: Option<Session>) -> anyhow::Result<Self> {
        Self::with_data_dir(session, crate::default_data_dir())
    }

    /// Comme [`Client::new`], avec le dossier de données imposé (Android : dossier privé de
    /// l'application). `None` : liens Genius non persistés, player en cache dans le dossier
    /// temporaire du système.
    pub fn with_data_dir(session: Option<Session>, data_dir: Option<std::path::PathBuf>) -> anyhow::Result<Self> {
        let http = http_client_builder()
            .gzip(true)
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .build()
            .context("création du client HTTP")?;
        let player_cache = data_dir.as_ref().map(|d| d.join("player"));
        let streams = stream::StreamResolver::with_cache_dir(http.clone(), session.clone(), player_cache);
        let genius_links = crate::genius_links::GeniusLinks::load(data_dir.as_ref().map(|d| d.join("genius_links.json")));
        Ok(Client { session, http, streams, lyrics_cache: Default::default(), genius_links: parking_lot::Mutex::new(genius_links) })
    }

    fn is_logged_in(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|s| s.authorization(ORIGIN).is_some())
    }

    /// POST d'un endpoint InnerTube de `music.youtube.com` ; `body` reçoit le `context`.
    fn post(&self, endpoint: &str, body: Value) -> Result<Value> {
        self.post_as(endpoint, body, "WEB_REMIX", CLIENT_VERSION, "67")
    }

    /// Comme [`Self::post`] avec un autre client InnerTube (nom, version, id numérique).
    fn post_as(&self, endpoint: &str, mut body: Value, client: &str, version: &str, client_id: &str) -> Result<Value> {
        body["context"] = json!({"client": {
            "clientName": client,
            "clientVersion": version,
            "hl": "fr",
            "gl": "FR",
        }});
        let url = format!("{BASE_URL}/{endpoint}?prettyPrint=false");
        let mut req = self
            .http
            .post(&url)
            .header("User-Agent", USER_AGENT)
            .header("Origin", ORIGIN)
            .header("X-Origin", ORIGIN)
            .header("Referer", format!("{ORIGIN}/"))
            .header("X-YouTube-Client-Name", client_id)
            .header("X-YouTube-Client-Version", version)
            .json(&body);
        if let Some(s) = &self.session {
            let cookie = s.cookie_header();
            if !cookie.is_empty() {
                req = req.header("Cookie", cookie);
            }
            if let Some(auth) = s.authorization(ORIGIN) {
                req = req.header("Authorization", auth).header("X-Goog-AuthUser", "0");
            }
            if let Some(v) = &s.visitor_data {
                req = req.header("X-Goog-Visitor-Id", v.as_str());
            }
        }
        let resp = req.send().with_context(|| format!("requête {endpoint}"))?;
        let status = resp.status();
        let text = resp.text().with_context(|| format!("lecture de la réponse {endpoint}"))?;
        if !status.is_success() {
            let snippet: String = text.chars().take(200).collect();
            bail!("{endpoint} : HTTP {status} {snippet}");
        }
        if text.trim().is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_str(&text).with_context(|| format!("réponse {endpoint} non JSON"))
    }

    fn browse(&self, browse_id: &str) -> Result<Value> {
        self.post("browse", json!({ "browseId": browse_id }))
    }

    fn browse_continuation(&self, token: &str) -> Result<Value> {
        self.post("browse", json!({ "continuation": token }))
    }

    /// Page d'accueil : étagères (première page + quelques continuations).
    pub fn home(&self) -> anyhow::Result<Vec<Shelf>> {
        let first = self.browse("FEmusic_home")?;
        let mut shelves = parse::parse_shelves(&first);
        let mut token = parse::continuation_token(&first);
        for _ in 0..HOME_EXTRA_PAGES {
            let Some(t) = token.take() else { break };
            // Les pages suivantes sont facultatives : une erreur ne fait pas échouer l'accueil.
            match self.browse_continuation(&t) {
                Ok(next) => {
                    shelves.extend(parse::parse_shelves(&next));
                    token = parse::continuation_token(&next);
                }
                Err(e) => {
                    log::warn!("continuation d'accueil : {e:#}");
                    break;
                }
            }
        }
        if shelves.is_empty() {
            bail!("l'accueil ne contient aucune étagère reconnue");
        }
        Ok(shelves)
    }

    /// Recherche mixte.
    pub fn search(&self, query: &str) -> anyhow::Result<SearchResults> {
        let v = self.post("search", json!({ "query": query }))?;
        Ok(parse::parse_search(&v))
    }

    /// Recherche restreinte à un type de résultat.
    pub fn search_filtered(&self, query: &str, filter: SearchFilter) -> anyhow::Result<SearchResults> {
        let v = self.post("search", json!({ "query": query, "params": filter.params() }))?;
        Ok(parse::parse_search(&v))
    }

    /// Playlists de la bibliothèque (connecté).
    pub fn library_playlists(&self) -> anyhow::Result<Vec<PlaylistSummary>> {
        if !self.is_logged_in() {
            bail!("connexion requise pour lire la bibliothèque");
        }
        let mut out: Vec<PlaylistSummary> = Vec::new();
        let mut v = self.browse("FEmusic_liked_playlists")?;
        for _ in 0..LIBRARY_MAX_PAGES {
            for p in parse::parse_library_playlists(&v) {
                if !out.iter().any(|x| x.id == p.id) {
                    out.push(p);
                }
            }
            match parse::continuation_token(&v) {
                Some(t) => v = self.browse_continuation(&t)?,
                None => break,
            }
        }
        Ok(out)
    }

    /// Playlists de la personne où l'on peut ajouter `video_id` (connecté), « Titres aimés »
    /// exclue. Bloquant.
    pub fn playlists_for_add(&self, video_id: &VideoId) -> anyhow::Result<Vec<PlaylistSummary>> {
        if !self.is_logged_in() {
            bail!("connexion requise pour lister les playlists");
        }
        let v = self.post("playlist/get_add_to_playlist", json!({ "videoIds": [video_id.0] }))?;
        Ok(edit::parse_add_options(&v))
    }

    /// Ajoute un titre à une playlist de la personne (connecté). Un titre déjà présent
    /// n'est pas dupliqué : [`AddOutcome::Duplicate`].
    pub fn add_to_playlist(&self, playlist_id: &PlaylistId, video_id: &VideoId) -> anyhow::Result<AddOutcome> {
        if !self.is_logged_in() {
            bail!("connexion requise pour modifier une playlist");
        }
        let id = playlist_id.0.strip_prefix("VL").unwrap_or(&playlist_id.0);
        let v = self.post(
            "browse/edit_playlist",
            json!({
                "playlistId": id,
                "actions": [{
                    "action": "ACTION_ADD_VIDEO",
                    "addedVideoId": video_id.0,
                    "dedupeOption": "DEDUPE_OPTION_CHECK",
                }],
            }),
        )?;
        edit::parse_edit_result(&v)
    }

    /// Retire un titre d'une playlist de la personne (connecté). `set_video_id` désigne
    /// l'entrée précise (voir `Playlist::remove_ids`) : un titre présent deux fois n'est
    /// retiré qu'une fois.
    pub fn remove_from_playlist(&self, playlist_id: &PlaylistId, video_id: &VideoId, set_video_id: &str) -> anyhow::Result<()> {
        if !self.is_logged_in() {
            bail!("connexion requise pour modifier une playlist");
        }
        if set_video_id.is_empty() {
            bail!("ce titre ne peut pas être retiré de cette playlist");
        }
        self.edit_playlist(
            playlist_id,
            json!([{
                "action": "ACTION_REMOVE_VIDEO",
                "setVideoId": set_video_id,
                "removedVideoId": video_id.0,
            }]),
            "le retrait",
        )
    }

    /// Envoie des actions `browse/edit_playlist` ; erreur si YouTube ne répond pas
    /// `STATUS_SUCCEEDED` (il répond 200 même quand il refuse). `what` nomme l'opération.
    fn edit_playlist(&self, playlist_id: &PlaylistId, actions: Value, what: &str) -> anyhow::Result<()> {
        let id = playlist_id.0.strip_prefix("VL").unwrap_or(&playlist_id.0);
        let v = self.post("browse/edit_playlist", json!({ "playlistId": id, "actions": actions }))?;
        match v.get("status").and_then(Value::as_str) {
            Some("STATUS_SUCCEEDED") => Ok(()),
            Some(other) => bail!("{what} a échoué ({other})"),
            None => bail!("réponse d'édition sans statut"),
        }
    }

    /// Renomme une playlist de la personne connectée.
    pub fn rename_playlist(&self, playlist_id: &PlaylistId, title: &str) -> anyhow::Result<()> {
        if !self.is_logged_in() {
            bail!("connexion requise pour modifier une playlist");
        }
        let title = title.trim();
        if title.is_empty() {
            bail!("le nom de la playlist est vide");
        }
        if title.chars().count() > 150 {
            bail!("nom trop long (150 caractères maximum)");
        }
        self.edit_playlist(
            playlist_id,
            json!([{ "action": "ACTION_SET_PLAYLIST_NAME", "playlistName": title }]),
            "le renommage",
        )
    }

    /// Remplace la photo d'une playlist de la personne connectée par `image` (PNG, JPEG ou
    /// WebP, recadrée au carré). YouTube peut refuser si le compte n'a pas validé de numéro
    /// de téléphone.
    pub fn set_playlist_cover(&self, playlist_id: &PlaylistId, image: &[u8]) -> anyhow::Result<()> {
        if !self.is_logged_in() {
            bail!("connexion requise pour modifier une playlist");
        }
        let jpeg = cover::prepare_cover(image)?;
        let blob = self.upload_playlist_image(jpeg)?;
        self.edit_playlist(
            playlist_id,
            json!([{
                "action": "ACTION_SET_CUSTOM_THUMBNAIL",
                "addedCustomThumbnail": {
                    "imageKey": cover_slot(),
                    "playlistScottyEncryptedBlobId": blob,
                },
            }]),
            "le changement de photo (le compte doit peut-être valider un numéro de téléphone sur YouTube)",
        )
    }

    /// Retire la photo personnalisée : YouTube remet sa mosaïque automatique.
    pub fn reset_playlist_cover(&self, playlist_id: &PlaylistId) -> anyhow::Result<()> {
        if !self.is_logged_in() {
            bail!("connexion requise pour modifier une playlist");
        }
        self.edit_playlist(
            playlist_id,
            json!([{ "action": "ACTION_REMOVE_CUSTOM_THUMBNAIL", "deletedCustomThumbnail": cover_slot() }]),
            "le retrait de la photo",
        )
    }

    /// Envoie une image par le protocole « resumable » de Google (démarrage puis envoi
    /// unique) et renvoie l'identifiant chiffré que `edit_playlist` attache à la playlist.
    fn upload_playlist_image(&self, jpeg: Vec<u8>) -> anyhow::Result<String> {
        const UPLOAD: &str = "https://music.youtube.com/playlist_image_upload/playlist_custom_thumbnail";
        let s = self.session.as_ref().context("connexion requise")?;
        let auth = s.authorization(ORIGIN).context("session sans SAPISID")?;
        let signed = |req: reqwest::blocking::RequestBuilder| {
            let mut req = req
                .header("User-Agent", USER_AGENT)
                .header("Origin", ORIGIN)
                .header("X-Origin", ORIGIN)
                .header("Referer", format!("{ORIGIN}/"))
                .header("X-YouTube-Client-Name", "67")
                .header("X-YouTube-Client-Version", CLIENT_VERSION)
                .header("Authorization", auth.clone())
                .header("X-Goog-AuthUser", "0");
            let cookie = s.cookie_header();
            if !cookie.is_empty() {
                req = req.header("Cookie", cookie);
            }
            req
        };
        let start = signed(self.http.post(UPLOAD))
            .header("Content-Type", "application/x-www-form-urlencoded;charset=utf-8")
            .header("X-Goog-Upload-Command", "start")
            .header("X-Goog-Upload-Protocol", "resumable")
            .header("X-Goog-Upload-Header-Content-Length", jpeg.len().to_string())
            .body(Vec::new())
            .send()
            .context("début de l'envoi de la photo")?;
        if !start.status().is_success() {
            bail!("envoi de la photo refusé (HTTP {})", start.status());
        }
        let header = |name: &str| start.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_string);
        let target = match header("X-Goog-Upload-URL") {
            Some(url) => url,
            None => {
                let id = header("X-GUploader-UploadID").context("YouTube n'a pas indiqué où envoyer la photo")?;
                format!("{UPLOAD}?upload_id={id}&upload_protocol=resumable")
            }
        };
        let sent = signed(self.http.post(&target))
            .header("X-Goog-Upload-Command", "upload, finalize")
            .header("X-Goog-Upload-Offset", "0")
            .body(jpeg)
            .send()
            .context("envoi de la photo")?;
        let status = sent.status();
        let text = sent.text().context("lecture de la réponse d'envoi")?;
        if !status.is_success() {
            bail!("envoi de la photo refusé (HTTP {status})");
        }
        upload_blob_id(&text).context("réponse d'envoi sans identifiant d'image")
    }

    /// Crée une playlist contenant `video_ids` (connecté) et renvoie son identifiant.
    pub fn create_playlist(&self, title: &str, privacy: Privacy, video_ids: &[VideoId]) -> anyhow::Result<PlaylistId> {
        if !self.is_logged_in() {
            bail!("connexion requise pour créer une playlist");
        }
        let title = title.trim();
        if title.is_empty() {
            bail!("le nom de la playlist est vide");
        }
        let ids: Vec<&str> = video_ids.iter().map(|v| v.0.as_str()).collect();
        let v = self.post(
            "playlist/create",
            json!({ "title": title, "description": "", "privacyStatus": privacy.api_value(), "videoIds": ids }),
        )?;
        edit::parse_created_id(&v).ok_or_else(|| anyhow!("YouTube n'a pas renvoyé d'identifiant de playlist"))
    }

    /// Supprime une playlist de la personne (connecté). Utilisé par le test réseau pour
    /// nettoyer sa playlist de test ; l'interface ne le propose pas.
    #[allow(dead_code)]
    pub fn delete_playlist(&self, playlist_id: &PlaylistId) -> anyhow::Result<()> {
        if !self.is_logged_in() {
            bail!("connexion requise pour supprimer une playlist");
        }
        let id = playlist_id.0.strip_prefix("VL").unwrap_or(&playlist_id.0);
        let v = self.post("playlist/delete", json!({ "playlistId": id }))?;
        // Succès : la réponse porte `handlePlaylistDeletionCommand` (pas de champ `status`).
        match parse::find(&v, "handlePlaylistDeletionCommand") {
            Some(_) => Ok(()),
            None => bail!("suppression de la playlist refusée"),
        }
    }

    /// Titres aimés (playlist `LM`).
    pub fn liked_songs(&self) -> anyhow::Result<Playlist> {
        if !self.is_logged_in() {
            bail!("connexion requise pour lire les titres aimés");
        }
        let id = PlaylistId("LM".to_string());
        let v = self.browse("VLLM")?;
        Ok(parse::parse_playlist(&v, &id, Some(LikeStatus::Like)))
    }

    /// Playlist (première page ; voir `Playlist::continuation`).
    pub fn playlist(&self, id: &PlaylistId) -> anyhow::Result<Playlist> {
        let browse_id = if id.0.starts_with("VL") { id.0.clone() } else { format!("VL{}", id.0) };
        let v = self.browse(&browse_id)?;
        let p = parse::parse_playlist(&v, id, (id.0 == "LM").then_some(LikeStatus::Like));
        if p.title.is_empty() && p.tracks.is_empty() {
            bail!("playlist {} introuvable ou vide", id.0);
        }
        Ok(p)
    }

    /// Page suivante d'une playlist à partir d'un jeton `continuation`.
    pub fn playlist_continuation(&self, token: &str) -> anyhow::Result<Playlist> {
        let v = self.browse_continuation(token)?;
        Ok(parse::parse_playlist_continuation(&v, &PlaylistId::default(), None))
    }

    /// Album.
    pub fn album(&self, id: &BrowseId) -> anyhow::Result<Album> {
        let v = self.browse(&id.0)?;
        let a = parse::parse_album(&v, id);
        if a.title.is_empty() && a.tracks.is_empty() {
            bail!("album {} introuvable", id.0);
        }
        Ok(a)
    }

    /// Page artiste.
    pub fn artist(&self, id: &BrowseId) -> anyhow::Result<ArtistPage> {
        let v = self.browse(&id.0)?;
        let a = parse::parse_artist(&v, id);
        if a.name.is_empty() {
            bail!("artiste {} introuvable", id.0);
        }
        Ok(a)
    }

    /// Métadonnées d'un titre telles que les donne `next` (titre, artistes, album, durée) :
    /// l'entrée du panneau de lecture qui porte ce `videoId`.
    pub fn track_metadata(&self, video_id: &VideoId) -> anyhow::Result<Option<Track>> {
        let v = self.post("next", json!({ "videoId": video_id.0, "isAudioOnly": true }))?;
        Ok(parse::parse_radio(&v).into_iter().find(|t| t.video_id == *video_id))
    }

    /// Radio : titres suggérés à partir d'un titre (endpoint `next`, `RDAMVM{id}`).
    /// Le titre de départ n'est pas repris dans le résultat.
    ///
    /// La requête n'envoie que le `playlistId` : avec en plus `videoId`, YouTube
    /// Music renvoie une file vide aux requêtes anonymes.
    pub fn radio(&self, video_id: &VideoId) -> anyhow::Result<Vec<Track>> {
        let v = self.post(
            "next",
            json!({
                "playlistId": format!("RDAMVM{}", video_id.0),
                "isAudioOnly": true,
            }),
        )?;
        let tracks: Vec<Track> = parse::parse_radio(&v)
            .into_iter()
            .filter(|t| t.video_id != *video_id)
            .collect();
        if tracks.is_empty() {
            bail!("aucune suggestion de radio pour {}", video_id.0);
        }
        Ok(tracks)
    }

    /// Aime / n'aime pas / retire l'appréciation d'un titre (connecté).
    pub fn rate(&self, video_id: &VideoId, status: LikeStatus) -> anyhow::Result<()> {
        if !self.is_logged_in() {
            bail!("connexion requise pour noter un titre");
        }
        let endpoint = match status {
            LikeStatus::Like => "like/like",
            LikeStatus::Dislike => "like/dislike",
            LikeStatus::Indifferent => "like/removelike",
        };
        self.post(endpoint, json!({ "target": { "videoId": video_id.0 } }))
            .map(|_| ())
    }

    /// Envoie des jetons de retour (`feedbackTokens`), ex. « Pas intéressé » (connecté).
    pub fn feedback(&self, tokens: &[String]) -> anyhow::Result<()> {
        if tokens.is_empty() {
            return Ok(());
        }
        if !self.is_logged_in() {
            bail!("connexion requise pour envoyer un retour");
        }
        self.post("feedback", json!({ "feedbackTokens": tokens })).map(|_| ())
    }

    /// Paroles d'un titre, `Ok(None)` si aucune source n'en a. Bloquant (quelques
    /// requêtes) ; résultat mis en cache par `videoId`.
    ///
    /// Ordre (voir [`lyrics::resolve`]) : synchronisées YouTube Music (`next` → onglet
    /// `MPLYt…` → `browse` en client `ANDROID_MUSIC`), synchronisées LRCLIB (`get` puis
    /// `search`), simples YouTube Music, simples LRCLIB, puis Genius en dernier recours.
    pub fn lyrics(&self, track: &Track) -> anyhow::Result<Option<Lyrics>> {
        self.lyrics_impl(track, false)
    }

    /// Comme [`Self::lyrics`], mais une source en échec (réseau, HTTP 429…) sans paroles
    /// trouvées ailleurs est une **erreur** et non `Ok(None)` : pour les tâches de fond,
    /// qui doivent alors s'interrompre au lieu de conclure « pas de paroles ».
    pub fn lyrics_strict(&self, track: &Track) -> anyhow::Result<Option<Lyrics>> {
        self.lyrics_impl(track, true)
    }

    fn lyrics_impl(&self, track: &Track, strict: bool) -> anyhow::Result<Option<Lyrics>> {
        if track.video_id.0.is_empty() {
            return Err(anyhow!("identifiant de vidéo vide"));
        }
        if let Some((hit, at)) = self.lyrics_cache.lock().get(&track.video_id) {
            // Un « introuvable » n'est valable que LYRICS_MISS_TTL (les paroles peuvent
            // apparaître, les sources peuvent avoir été momentanément indisponibles).
            if hit.is_some() || at.elapsed() < LYRICS_MISS_TTL {
                return Ok(hit.clone());
            }
        }
        let completed = self.complete_track(track);
        let track = &completed;
        let manual_url = self.genius_links.lock().get(&track.video_id.0).map(str::to_string);
        let manual_fetch = || self.genius_page_lyrics(manual_url.as_deref().unwrap_or_default(), true);
        let manual: Option<&dyn Fn() -> Result<Option<Lyrics>>> = manual_url.as_ref().map(|_| &manual_fetch as _);
        let (found, failures) = lyrics::resolve_with_manual(manual, &LiveSources { client: self, track })?;
        match &found {
            Some(l) => log::info!("paroles : source {} (synchronisées = {})", l.source, l.synced),
            None if failures > 0 => {
                // Pas de mise en cache : un « Réessayer » doit refaire les requêtes.
                log::info!("paroles introuvables pour {} mais {failures} source(s) en échec : résultat non mémorisé", track.video_id.0);
                if strict {
                    bail!("{failures} source(s) de paroles indisponible(s)");
                }
                return Ok(None);
            }
            None => {}
        }
        Ok(self.cache_lyrics(track, found))
    }

    /// Titre prêt pour la recherche de paroles : liste d'artistes vide complétée par les
    /// métadonnées de `next` (pour ne pas chercher sur le seul titre), et préfixe
    /// « Artiste - » retiré du titre. Échec réseau : le titre est rendu tel quel.
    fn complete_track(&self, track: &Track) -> Track {
        let mut out = track.clone();
        if out.artists.iter().all(|a| a.name.is_empty()) {
            self.fill_from_next(&mut out);
        }
        let names: Vec<String> = out.artists.iter().map(|a| a.name.clone()).collect();
        out.title = lyrics::strip_artist_prefix(&out.title, &names);
        out
    }

    fn fill_from_next(&self, out: &mut Track) {
        let track = out.clone();
        match self.track_metadata(&track.video_id) {
            Ok(found) => match found {
                Some(meta) => {
                    log::info!("paroles : artistes complétés via next pour {}", track.video_id.0);
                    out.artists = meta.artists;
                    if out.album.is_none() {
                        out.album = meta.album;
                    }
                    if out.duration_secs.is_none() {
                        out.duration_secs = meta.duration_secs;
                    }
                }
                None => log::info!("paroles : titre {} absent de next, artistes inconnus", track.video_id.0),
            },
            Err(e) => log::info!("paroles : métadonnées next indisponibles pour {} : {e:#}", track.video_id.0),
        }
    }

    /// Genius (sans clé) : recherche, meilleure correspondance titre + artiste, puis
    /// extraction des conteneurs de paroles de la page. Paroles non synchronisées.
    fn genius_lyrics(&self, track: &Track) -> Result<Option<Lyrics>> {
        const SEARCH: &str = "https://genius.com/api/search/multi";
        let artists: Vec<String> = track.artists.iter().map(|a| a.name.clone()).filter(|n| !n.is_empty()).collect();
        let clean_title = lyrics::normalize_title(&track.title);
        if clean_title.is_empty() {
            return Ok(None);
        }
        let query = match artists.first() {
            Some(a) => format!("{a} {clean_title}"),
            None => clean_title,
        };
        let fetch = |url: reqwest::Url| self.genius_fetch(url);

        // Les échecs (HTTP 403 Cloudflare, réseau…) sont journalisés en INFO sans la requête,
        // et comptés : « rien trouvé » avec un échec n'est pas un vrai « introuvable ».
        let mut failures: Vec<String> = Vec::new();
        let mut page_url: Option<String> = None;
        match fetch(reqwest::Url::parse_with_params(SEARCH, &[("q", query.as_str())])?) {
            Ok(body) => match serde_json::from_str::<Value>(&body) {
                Ok(v) => page_url = lyrics::pick_genius_hit(&v, &track.title, &artists),
                Err(e) => {
                    log::info!("Genius : recherche API, réponse non JSON : {e}");
                    failures.push(format!("réponse non JSON : {e}"));
                }
            },
            Err(e) => {
                log::info!("Genius : recherche API en échec : {e:#}");
                failures.push(format!("{e:#}"));
            }
        }
        if page_url.is_none() {
            // Repli : page de recherche HTML (liens `…-lyrics`).
            let url = reqwest::Url::parse_with_params("https://genius.com/search", &[("q", query.as_str())])?;
            match fetch(url) {
                Ok(html) => page_url = lyrics::pick_genius_from_html(&html, &track.title, &artists),
                Err(e) => {
                    log::info!("Genius : recherche HTML en échec : {e:#}");
                    failures.push(format!("{e:#}"));
                }
            }
        }
        let Some(page_url) = page_url else {
            if !failures.is_empty() {
                bail!("Genius : recherche en échec ({})", failures.join(" ; "));
            }
            log::info!("Genius : aucune page correspondante");
            return Ok(None);
        };
        self.genius_page_lyrics(&page_url, false)
    }

    /// GET d'une URL Genius. Cloudflare (devant Genius) renvoie 403 aux requêtes HTTP/1.1 de
    /// reqwest : la feature `http2` (négociée par ALPN) est nécessaire ; l'User-Agent doit être
    /// celui d'un navigateur.
    fn genius_fetch(&self, url: reqwest::Url) -> Result<String> {
        let resp = self
            .http
            .get(url)
            .header("User-Agent", BROWSER_UA)
            .timeout(Duration::from_secs(15))
            .send()
            .context("requête Genius")?;
        let status = resp.status();
        if !status.is_success() {
            bail!("Genius : HTTP {status}");
        }
        resp.text().context("lecture de la réponse Genius")
    }

    /// Télécharge une page de paroles Genius et en extrait les paroles (`Ok(None)` : page sans
    /// paroles). `manual` : source affichée « Genius (lien manuel) ».
    fn genius_page_lyrics(&self, page_url: &str, manual: bool) -> Result<Option<Lyrics>> {
        let html = self.genius_fetch(reqwest::Url::parse(page_url)?).with_context(|| format!("page Genius {page_url}"))?;
        let mut found = lyrics::extract_genius_lyrics(&html);
        if manual {
            if let Some(l) = found.as_mut() {
                l.source = lyrics::SOURCE_GENIUS_MANUAL.to_string();
            }
        }
        log::info!("paroles Genius {page_url} : {}", if found.is_some() { "extraites" } else { "page sans paroles" });
        Ok(found)
    }

    /// Lien Genius saisi par l'utilisateur pour ce titre : valide `url` (aucune requête si
    /// invalide), télécharge la page, et seulement si elle contient des paroles retient le lien
    /// (persisté) et met le cache à jour. Bloquant.
    pub fn set_genius_link(&self, video_id: &VideoId, url: &str) -> anyhow::Result<Lyrics> {
        let url = crate::genius_links::normalize_genius_url(url).map_err(|e| anyhow!(e))?;
        let Some(found) = self.genius_page_lyrics(&url, true)? else {
            bail!("Cette page Genius ne contient pas de paroles.");
        };
        self.genius_links.lock().set(&video_id.0, &url);
        let mut cache = self.lyrics_cache.lock();
        cache.insert(video_id.clone(), (Some(found.clone()), std::time::Instant::now()));
        Ok(found)
    }

    /// Oublie le lien manuel d'un titre et vide son cache : retour à la recherche automatique.
    pub fn forget_genius_link(&self, video_id: &VideoId) {
        self.genius_links.lock().remove(&video_id.0);
        self.lyrics_cache.lock().remove(video_id);
    }

    fn cache_lyrics(&self, track: &Track, l: Option<Lyrics>) -> Option<Lyrics> {
        let mut cache = self.lyrics_cache.lock();
        if cache.len() >= 200 {
            cache.clear();
        }
        cache.insert(track.video_id.clone(), (l.clone(), std::time::Instant::now()));
        l
    }

    fn youtube_lyrics(&self, id: &VideoId) -> Result<Option<Lyrics>> {
        let next = self.post("next", json!({ "videoId": id.0, "isAudioOnly": true }))?;
        let Some(browse_id) = lyrics::lyrics_browse_id(&next) else {
            return Ok(None);
        };
        // Le client mobile renvoie le modèle horodaté ; en cas d'échec, client web (texte simple).
        match self.post_as("browse", json!({ "browseId": browse_id }), "ANDROID_MUSIC", "7.27.52", "21") {
            Ok(v) => {
                if let Some(l) = lyrics::parse_youtube_lyrics(&v) {
                    log::info!("paroles YouTube Music (ANDROID_MUSIC) : {} lignes, synchronisées = {}", l.lines.len(), l.synced);
                    return Ok(Some(l));
                }
            }
            Err(e) => log::debug!("paroles ANDROID_MUSIC : {e:#}"),
        }
        let web = self.browse(&browse_id)?;
        Ok(lyrics::parse_youtube_lyrics(&web))
    }

    /// LRCLIB : `(synchronisées, simples)`.
    fn lrclib_lyrics(&self, track: &Track) -> Result<(Option<Lyrics>, Option<Lyrics>)> {
        const LRCLIB: &str = "https://lrclib.net/api";
        const LRCLIB_UA: &str = "yurust/0.9";
        let get = |url: reqwest::Url| -> Result<Option<Value>> {
            let resp = self
                .http
                .get(url)
                .header("User-Agent", LRCLIB_UA)
                .timeout(Duration::from_secs(10))
                .send()
                .context("requête LRCLIB")?;
            let status = resp.status();
            if status == reqwest::StatusCode::NOT_FOUND {
                return Ok(None);
            }
            if !status.is_success() {
                bail!("LRCLIB : HTTP {status}");
            }
            Ok(Some(resp.json::<Value>().context("réponse LRCLIB non JSON")?))
        };
        let artist = track.artists.first().map(|a| a.name.clone()).unwrap_or_default();
        let album = track.album.as_ref().map(|a| a.name.clone()).unwrap_or_default();
        let mut plain: Option<Lyrics> = None;

        // 1. Correspondance exacte (artiste, titre, album, durée).
        if !artist.is_empty() && !track.title.is_empty() {
            let mut q = vec![("artist_name", artist.clone()), ("track_name", track.title.clone())];
            if !album.is_empty() {
                q.push(("album_name", album));
            }
            if let Some(d) = track.duration_secs {
                q.push(("duration", d.to_string()));
            }
            let url = reqwest::Url::parse_with_params(&format!("{LRCLIB}/get"), &q)?;
            if let Some(entry) = get(url)?.as_ref().and_then(lyrics::parse_lrclib_entry) {
                if entry.synced.is_some() {
                    return Ok((entry.synced, None));
                }
                plain = entry.plain;
            }
        }

        // 2. Recherche : meilleure entrée synchronisée dont la durée colle.
        let url = if artist.is_empty() {
            reqwest::Url::parse_with_params(&format!("{LRCLIB}/search"), &[("q", track.title.as_str())])?
        } else {
            reqwest::Url::parse_with_params(
                &format!("{LRCLIB}/search"),
                &[("artist_name", artist.as_str()), ("track_name", track.title.as_str())],
            )?
        };
        if let Some(results) = get(url)? {
            if let Some(entry) = lyrics::pick_lrclib_search(&results, track.duration_secs) {
                return Ok((entry.synced, None));
            }
        }
        Ok((None, plain))
    }

    /// Résout un flux audio directement lisible pour un titre (endpoint `player`).
    /// C'est ce que le lecteur utilise comme `stream_resolver`.
    ///
    /// Voir [`stream`] pour les clients InnerTube essayés et leur état.
    pub fn stream_info(&self, id: &VideoId) -> anyhow::Result<StreamInfo> {
        if id.0.is_empty() {
            return Err(anyhow!("identifiant de vidéo vide"));
        }
        self.streams.resolve(id)
    }

    /// Démarrage rapide pour le lecteur du bureau (voir `StreamResolver::resolve_fast`) :
    /// flux rapide servi tout de suite, flux de secours préparé par [`Self::upgrade_stream`].
    pub fn stream_info_fast(&self, id: &VideoId) -> anyhow::Result<StreamInfo> {
        if id.0.is_empty() {
            return Err(anyhow!("identifiant de vidéo vide"));
        }
        self.streams.resolve_fast(id)
    }

    /// Prépare le flux de secours du titre démarré par [`Self::stream_info_fast`] (bloquant).
    pub fn upgrade_stream(&self, id: &VideoId) {
        if !id.0.is_empty() {
            self.streams.upgrade(id);
        }
    }

    /// Prépare le flux d'un titre à venir (bloquant ; à appeler hors du thread de l'UI).
    pub fn prepare_stream(&self, id: &VideoId) {
        if !id.0.is_empty() {
            self.streams.prepare(id);
        }
    }
}

/// Emplacement de la photo personnalisée d'une playlist.
fn cover_slot() -> Value {
    json!({ "name": "studio_square_thumbnail", "type": "PLAYLIST_IMAGE_TYPE_CUSTOM_THUMBNAIL" })
}

/// Identifiant chiffré renvoyé par l'envoi d'une photo.
fn upload_blob_id(text: &str) -> Option<String> {
    let v: Value = serde_json::from_str(text).ok()?;
    v.get("encryptedBlobId").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string)
}

#[cfg(test)]
mod tests {
    #[test]
    fn upload_blob_id_is_read() {
        assert_eq!(super::upload_blob_id(r#"{"encryptedBlobId":"AbC"}"#).as_deref(), Some("AbC"));
        assert_eq!(super::upload_blob_id("{}"), None);
        assert_eq!(super::upload_blob_id("<html>"), None);
    }

    use super::*;
    use serde_json::Value;
    use std::path::PathBuf;

    /// Charge une réponse InnerTube réelle enregistrée sans compte (anonyme).
    fn fixture(name: &str) -> Value {
        let p: PathBuf = [env!("CARGO_MANIFEST_DIR"), "tests", "fixtures", name].iter().collect();
        let s = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        serde_json::from_str(&s).unwrap_or_else(|e| panic!("{name}: {e}"))
    }

    #[test]
    fn home_shelves() {
        let shelves = parse::parse_shelves(&fixture("home.json"));
        assert_eq!(shelves.len(), 3);
        assert_eq!(shelves[0].title, "100% hits");
        assert_eq!(shelves[0].items.len(), 10);
        match &shelves[0].items[0] {
            ShelfItem::Playlist(p) => {
                assert_eq!(p.id.0, "RDCLAK5uy_nkiTFoMVcVE0v8LuzpEcfjHH0WLFhDF1I");
                assert_eq!(p.title, "Hits 10");
                assert!(!p.thumbnails.is_empty());
            }
            other => panic!("playlist attendue, obtenu {other:?}"),
        }
        assert_eq!(shelves[2].title, "Sélection rapide");
        match &shelves[2].items[0] {
            ShelfItem::Track(t) => {
                assert_eq!(t.video_id.0, "IO_GLvVB5Vc");
                assert_eq!(t.title, "Fille à Papa");
                assert_eq!(t.artists_label(), "Vacra, La Rvfleuze");
                assert_eq!(t.album.as_ref().unwrap().browse_id.as_ref().unwrap().0, "MPREb_7aQV1yscEQn");
            }
            other => panic!("titre attendu, obtenu {other:?}"),
        }
        assert!(parse::continuation_token(&fixture("home.json")).is_some());
    }

    #[test]
    fn search_mixed() {
        let r = parse::parse_search(&fixture("search.json"));
        assert!(r.tracks.len() >= 5, "{} titres", r.tracks.len());
        assert_eq!(r.tracks[0].video_id.0, "ARfJ55bUAw0");
        assert_eq!(r.tracks[0].title, "Around the World (Radio Edit)");
        assert_eq!(r.tracks[0].artists_label(), "Daft Punk");
        assert_eq!(r.tracks[0].duration_secs, Some(242));
        let a = r.artists.iter().find(|a| a.name == "Daft Punk").expect("artiste Daft Punk");
        assert_eq!(a.id.0, "UCRr1xG_2WIDs18a6cIiCxeA");
        assert!(a.subscribers.as_deref().unwrap_or("").contains("auditeurs"));
        let alb = r.albums.iter().find(|a| a.title == "Random Access Memories").expect("album RAM");
        assert_eq!(alb.id.0, "MPREb_K8qWMWVqXGi");
        assert_eq!(alb.year.as_deref(), Some("2013"));
        assert_eq!(alb.artists[0].name, "Daft Punk");
        assert!(!r.playlists.is_empty());
        assert!(r.playlists.iter().all(|p| !p.id.0.starts_with("VL") && !p.title.is_empty()));
    }

    #[test]
    fn search_filtered_songs() {
        let r = parse::parse_search(&fixture("search_songs.json"));
        assert!(r.tracks.len() >= 10);
        assert!(r.albums.is_empty() && r.artists.is_empty());
        let t = &r.tracks[0];
        assert_eq!(t.video_id.0, "YWYJxrN6RD8");
        assert_eq!(t.artists_label(), "Daft Punk");
        assert_eq!(t.album.as_ref().unwrap().name, "Random Access Memories (Drumless Edition)");
        assert_eq!(t.duration_secs, Some(323));
    }

    #[test]
    fn playlist_with_continuation() {
        let id = PlaylistId("PLMC9KNkIncKtPzgY-5rmhvj7fax8fdxoj".into());
        let p = parse::parse_playlist(&fixture("playlist.json"), &id, None);
        assert_eq!(p.id, id);
        assert_eq!(p.title, "Pop Music Playlist - Timeless Pop Songs (Updated Weekly 2026)");
        assert_eq!(p.author.as_deref(), Some("Redlist - Just Hits"));
        assert_eq!(p.tracks.len(), 24);
        assert_eq!(p.tracks[0].video_id.0, "kPa7bsKwL-c");
        assert_eq!(p.tracks[0].artists_label(), "Lady Gaga, Bruno Mars");
        assert_eq!(p.tracks[0].duration_secs, Some(253));
        let token = p.continuation.expect("jeton de continuation");
        assert!(token.starts_with("4qmF"));

        let c = parse::parse_playlist_continuation(&fixture("playlist_continuation.json"), &PlaylistId::default(), None);
        assert_eq!(c.id, id);
        assert_eq!(c.tracks.len(), 24);
        assert_ne!(c.tracks[0].video_id, p.tracks[0].video_id);
    }

    #[test]
    fn playlist_remove_ids() {
        // Playlist d'autrui : aucun titre retirable, mais une entrée par titre.
        let id = PlaylistId("PLMC9KNkIncKtPzgY-5rmhvj7fax8fdxoj".into());
        let p = parse::parse_playlist(&fixture("playlist.json"), &id, None);
        assert_eq!(p.remove_ids.len(), p.tracks.len());
        assert!(p.remove_ids.iter().all(Option::is_none));
        assert!(!p.editable, "playlist d'un autre compte : non modifiable");
        // Menu d'un titre de sa propre playlist : action de retrait avec `setVideoId`.
        let menu = json!({"menuRenderer": {"items": [
            {"menuServiceItemRenderer": {"serviceEndpoint": {"playlistEditEndpoint": {
                "playlistId": "PLx", "actions": [{"action": "ACTION_ADD_VIDEO", "addedVideoId": "v"}]}}}},
            {"menuServiceItemRenderer": {"serviceEndpoint": {"playlistEditEndpoint": {
                "playlistId": "PLx", "actions": [{"setVideoId": "56B44F6D10557CC6",
                "action": "ACTION_REMOVE_VIDEO", "removedVideoId": "v"}]}}}}
        ]}});
        assert_eq!(parse::remove_set_video_id(&menu).as_deref(), Some("56B44F6D10557CC6"));
        assert_eq!(parse::remove_set_video_id(&json!({"action": "ACTION_REMOVE_VIDEO_BY_VIDEO_ID"})), None);
    }

    #[test]
    fn playlist_header_thumbnail() {
        let id = PlaylistId("PLMC9KNkIncKtPzgY-5rmhvj7fax8fdxoj".into());
        let p = parse::parse_playlist(&fixture("playlist.json"), &id, None);
        assert!(!p.thumbnails.is_empty(), "image d'en-tête de playlist");
        assert!(p.thumbnails.iter().all(|t| t.url.starts_with("https://")));
        // Les lignes de titres ont leur propre miniature.
        assert!(p.tracks.iter().all(|t| !t.thumbnails.is_empty()));
        // La continuation n'a pas d'en-tête.
        let c = parse::parse_playlist_continuation(&fixture("playlist_continuation.json"), &PlaylistId::default(), None);
        assert!(c.thumbnails.is_empty());
    }

    #[test]
    fn home_not_interested_tokens() {
        let shelves = parse::parse_shelves(&fixture("home.json"));
        let with_token = shelves
            .iter()
            .flat_map(|s| &s.items)
            .filter(|i| match i {
                ShelfItem::Track(t) => t.not_interested.is_some(),
                ShelfItem::Album(a) => a.not_interested.is_some(),
                ShelfItem::Playlist(p) => p.not_interested.is_some(),
                ShelfItem::Artist(a) => a.not_interested.is_some(),
            })
            .count();
        assert!(with_token > 0, "au moins un élément d'accueil porte un jeton « Pas intéressé »");
    }

    #[test]
    fn album_page() {
        let id = BrowseId("MPREb_9nqEki4ZDpp".into());
        let a = parse::parse_album(&fixture("album.json"), &id);
        assert_eq!(a.title, "(What's The Story) Morning Glory? (Remastered)");
        assert_eq!(a.artists[0].name, "Oasis");
        assert_eq!(a.artists[0].browse_id.as_ref().unwrap().0, "UCmMUZbaYdNH0bEd1PAlAqsA");
        assert_eq!(a.year.as_deref(), Some("1995"));
        assert_eq!(a.tracks.len(), 40);
        assert!(!a.thumbnails.is_empty());
        let t = &a.tracks[0];
        assert_eq!((t.video_id.0.as_str(), t.title.as_str()), ("7HF1Sfos3v4", "Hello"));
        assert_eq!(t.artists_label(), "Oasis"); // héritée de l'en-tête
        assert_eq!(t.duration_secs, Some(204));
        assert_eq!(t.album.as_ref().unwrap().browse_id.as_ref(), Some(&id));
    }

    #[test]
    fn artist_page() {
        let id = BrowseId("UCRr1xG_2WIDs18a6cIiCxeA".into());
        let a = parse::parse_artist(&fixture("artist.json"), &id);
        assert_eq!(a.name, "Daft Punk");
        assert!(a.description.as_deref().unwrap_or("").starts_with("Daft Punk est un groupe"));
        assert!(!a.thumbnails.is_empty());
        assert_eq!(a.top_tracks.len(), 5);
        assert_eq!(a.top_tracks[0].video_id.0, "khnokW3Mw24");
        assert_eq!(a.albums.len(), 10);
        assert_eq!(a.albums[0].title, "Random Access Memories (Drumless Edition)");
        assert_eq!(a.singles.len(), 10);
        assert_eq!(a.singles[0].title, "GLBTM (Studio Outtakes)");
        assert_eq!(a.related.len(), 10);
        assert_eq!(a.related[0].name, "Bag Raiders");
    }

    #[test]
    fn radio_queue() {
        let t = parse::parse_radio(&fixture("next.json"));
        assert_eq!(t.len(), 12);
        assert_eq!(t[0].video_id.0, "RhuDoCHmzpU");
        assert_eq!(t[1].video_id.0, "o4fZLqx8ttk");
        assert_eq!(t[1].title, "Macronie");
        assert_eq!(t[1].artists_label(), "Niska");
        assert_eq!(t[1].album.as_ref().unwrap().name, "Macronie");
        assert_eq!(t[1].duration_secs, Some(170));
        assert!(!t[1].thumbnails.is_empty());
    }

    #[test]
    fn stream_pick_format_prefers_itag_140() {
        let s = stream::pick_format(&fixture("player_android_vr.json"), 1_794_189_000).unwrap();
        assert!(s.url.starts_with("https://") && s.url.contains("itag=140"));
        assert!(s.mime.starts_with("audio/mp4"));
        assert_eq!(s.content_length, 3_449_447);
        assert_eq!(s.expires_at, 1_794_211_276);
        assert!(s.bitrate > 100_000);
    }

    #[test]
    fn stream_cipher_only_is_a_clear_error() {
        let mut v = fixture("player_android_vr.json");
        for f in v["streamingData"]["adaptiveFormats"].as_array_mut().unwrap() {
            let u = f.as_object_mut().unwrap().remove("url").unwrap();
            f["signatureCipher"] = u;
        }
        let e = stream::pick_format(&v, 0).unwrap_err().to_string();
        assert!(e.contains("signatureCipher"), "{e}");
    }

    #[test]
    fn stream_unplayable_is_an_error() {
        let v = serde_json::json!({"playabilityStatus": {"status": "UNPLAYABLE", "reason": "Vidéo non disponible"}});
        assert!(stream::pick_format(&v, 0).unwrap_err().to_string().contains("UNPLAYABLE"));
    }

    #[test]
    fn parsers_never_panic_on_unexpected_json() {
        let weird = [
            Value::Null,
            serde_json::json!({}),
            serde_json::json!([]),
            serde_json::json!("x"),
            serde_json::json!({"contents": [1, null, {"musicCarouselShelfRenderer": 3}]}),
            serde_json::json!({"musicCarouselShelfRenderer": {"contents": [{"musicTwoRowItemRenderer": {"title": 5}}]}}),
            serde_json::json!({"musicPlaylistShelfRenderer": {"contents": [{"musicResponsiveListItemRenderer": {"flexColumns": "x"}}]}}),
            serde_json::json!({"sectionListRenderer": {"contents": [{"itemSectionRenderer": {"contents": [null]}}, {"musicCardShelfRenderer": []}]}}),
            serde_json::json!({"playlistPanelRenderer": {"contents": [{"playlistPanelVideoRenderer": {"videoId": 1}}]}}),
        ];
        let pid = PlaylistId("x".into());
        let bid = BrowseId("y".into());
        for v in &weird {
            let _ = parse::parse_shelves(v);
            let _ = parse::parse_search(v);
            let _ = parse::parse_library_playlists(v);
            let _ = parse::parse_playlist(v, &pid, None);
            let _ = parse::parse_playlist_continuation(v, &pid, None);
            let _ = parse::parse_album(v, &bid);
            let _ = parse::parse_artist(v, &bid);
            let _ = parse::parse_radio(v);
            let _ = parse::continuation_token(v);
            let _ = stream::pick_format(v, 0);
        }
        // Chaque parseur renvoie du vide, pas des éléments inventés.
        assert!(parse::parse_shelves(&weird[0]).is_empty());
        assert!(parse::parse_radio(&weird[1]).is_empty());
    }

    #[test]
    fn durations() {
        assert_eq!(parse::parse_duration("3:26"), Some(206));
        assert_eq!(parse::parse_duration("1:02:03"), Some(3723));
        assert_eq!(parse::parse_duration("120:05"), Some(7205));
        assert_eq!(parse::parse_duration("2013"), None);
        assert_eq!(parse::parse_duration("a:bc"), None);
    }

    #[test]
    fn authenticated_calls_require_a_session() {
        let c = Client::new(None).unwrap();
        assert!(c.library_playlists().unwrap_err().to_string().contains("connexion"));
        assert!(c.liked_songs().is_err());
        assert!(c.rate(&VideoId("x".into()), LikeStatus::Like).is_err());
        assert!(c.stream_info(&VideoId(String::new())).is_err());
    }

    /// Test réseau : `cargo test api::tests::network -- --ignored --nocapture`.
    #[test]
    #[ignore = "réseau : appelle YouTube Music"]
    fn network_search_then_stream_range() {
        let c = Client::new(None).unwrap();
        let r = c.search("daft punk").unwrap();
        assert!(!r.tracks.is_empty(), "aucun titre dans la recherche");
        eprintln!(
            "recherche : {} titres, {} albums, {} artistes, {} playlists",
            r.tracks.len(),
            r.albums.len(),
            r.artists.len(),
            r.playlists.len()
        );

        // Premier résultat qui se résout et dépasse 3 Mo (un titre peut être indisponible).
        let mut last_err = None;
        for t in r.tracks.iter().take(8) {
            match c.stream_info(&t.video_id) {
                Ok(s) if s.content_length > 3_001_024 => {
                    let client = s.url.split(['?', '&']).find(|p| p.starts_with("c=")).unwrap_or("c=?").to_string();
                    eprintln!(
                        "flux {} « {} » : {} octets, {}, client {client}",
                        t.video_id.0, t.title, s.content_length, s.mime
                    );
                    let resp = reqwest::blocking::Client::new()
                        .get(&s.url)
                        .header("Range", "bytes=3000000-3001023")
                        .send()
                        .unwrap();
                    let status = resp.status().as_u16();
                    let bytes = resp.bytes().unwrap();
                    eprintln!("GET Range bytes=3000000-3001023 -> {status}, {} octets", bytes.len());
                    assert_eq!(status, 206, "au-delà de 1 Mio : statut {status}");
                    assert_eq!(bytes.len(), 1024);
                    return;
                }
                Ok(s) => eprintln!("{} : trop court pour le test ({} octets)", t.video_id.0, s.content_length),
                Err(e) => last_err = Some(e),
            }
        }
        panic!("aucun flux résolu : {:#?}", last_err);
    }

    /// Test réseau connecté (session DPAPI existante) : crée une playlist privée de test,
    /// y ajoute un titre, vérifie, puis la supprime. Ne touche jamais aux playlists existantes.
    /// `cargo test network_playlist_add -- --ignored --nocapture`
    #[test]
    #[ignore = "réseau connecté : crée puis supprime une playlist de test"]
    fn network_playlist_add_roundtrip() {
        let session = crate::testutil::saved_session().unwrap().expect("aucune session enregistrée");
        let c = Client::new(Some(session)).unwrap();
        assert!(c.is_logged_in());
        let (first, second) = (VideoId("ARfJ55bUAw0".into()), VideoId("YWYJxrN6RD8".into()));
        let id = c
            .create_playlist("ytmusic-native test", Privacy::Private, std::slice::from_ref(&first))
            .unwrap();
        eprintln!("playlist de test créée : {}", id.0);
        let result = (|| -> anyhow::Result<()> {
            // La nouvelle playlist met un instant à apparaître dans le choix.
            let mut listed = false;
            for _ in 0..6 {
                if c.playlists_for_add(&second)?.iter().any(|p| p.id == id) {
                    listed = true;
                    break;
                }
                std::thread::sleep(Duration::from_secs(2));
            }
            assert!(listed, "playlist de test absente du choix");
            assert_eq!(c.add_to_playlist(&id, &second)?, AddOutcome::Added);
            assert_eq!(c.add_to_playlist(&id, &second)?, AddOutcome::Duplicate);
            let mut last = Vec::new();
            for _ in 0..5 {
                last = c.playlist(&id)?.tracks.into_iter().map(|t| t.video_id).collect();
                if last.contains(&first) && last.contains(&second) {
                    return Ok(());
                }
                std::thread::sleep(Duration::from_secs(2));
            }
            anyhow::bail!("titres attendus absents de la playlist : {last:?}")
        })();
        // Nettoyage dans tous les cas, uniquement la playlist créée ici.
        let deleted = c.delete_playlist(&id);
        eprintln!("suppression de la playlist de test : {deleted:?}");
        result.unwrap();
        deleted.unwrap();
    }

    #[test]
    #[ignore = "réseau : appelle YouTube Music"]
    fn network_home_and_pages() {
        let c = Client::new(None).unwrap();
        assert!(!c.home().unwrap().is_empty());
        let r = c.search("daft punk").unwrap();
        let alb = c.album(&r.albums[0].id).unwrap();
        assert!(!alb.tracks.is_empty());
        let radio = c.radio(&r.tracks[0].video_id).unwrap();
        assert!(!radio.is_empty());
        let ar = c.artist(&r.artists[0].id).unwrap();
        assert!(!ar.top_tracks.is_empty());
        let pl = c.playlist(&PlaylistId("PLMC9KNkIncKtPzgY-5rmhvj7fax8fdxoj".into())).unwrap();
        assert!(!pl.tracks.is_empty());
        if let Some(tok) = pl.continuation {
            assert!(!c.playlist_continuation(&tok).unwrap().tracks.is_empty());
        }
    }
}

