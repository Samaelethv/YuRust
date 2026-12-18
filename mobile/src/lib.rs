//! Bibliothèque native Android : expose le cœur `ytm-core` à Kotlin via uniffi (macros
//! procédurales, sans UDL). Voir `README.md` pour la compilation et les bindings.
//!
//! Toutes les méthodes de [`YtmCore`] sont **bloquantes** (requêtes HTTP, déchiffrement
//! JavaScript du flux) : Kotlin les appelle depuis un thread d'E/S (`Dispatchers.IO`).
//! L'objet est partageable entre threads.
//!
//! Aucune valeur de session (cookie, visitor data) n'est journalisée ni écrite sur disque
//! par cette bibliothèque ; les messages d'erreur réseau ne contiennent pas d'URL.

use std::path::PathBuf;
use std::sync::Arc;

use ytm_core::api;
use ytm_core::model::{BrowseId, PlaylistId, VideoId};
use ytm_core::session::Session;

mod types;
pub use types::*;

uniffi::setup_scaffolding!();


// ------------------------------------------------------------------ erreurs

/// Erreur renvoyée à Kotlin (`YtmException`), avec un message lisible (`reason`).
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum YtmError {
    /// Action réservée à un compte connecté (bibliothèque, likes, historique…).
    #[error("{reason}")]
    LoginRequired { reason: String },
    /// Réseau indisponible, délai dépassé, réponse HTTP en erreur.
    #[error("{reason}")]
    Network { reason: String },
    /// Contenu introuvable (playlist, album, artiste, radio vide…).
    #[error("{reason}")]
    NotFound { reason: String },
    /// Paramètre refusé (identifiant vide, lien Genius invalide…).
    #[error("{reason}")]
    InvalidInput { reason: String },
    /// Autre échec (réponse non reconnue, flux indéchiffrable…).
    #[error("{reason}")]
    Api { reason: String },
}

/// Cause d'une erreur reqwest sans son URL (les URLs de flux et de suivi portent des
/// paramètres de lecture).
fn describe_reqwest(e: &reqwest::Error) -> String {
    if let Some(s) = e.status() {
        format!("HTTP {s}")
    } else if e.is_timeout() {
        "délai dépassé".to_string()
    } else if e.is_connect() {
        "connexion impossible".to_string()
    } else if e.is_decode() {
        "réponse illisible".to_string()
    } else {
        "erreur réseau".to_string()
    }
}

impl From<anyhow::Error> for YtmError {
    fn from(e: anyhow::Error) -> Self {
        let mut network = false;
        let mut parts: Vec<String> = Vec::new();
        for cause in e.chain() {
            let text = match cause.downcast_ref::<reqwest::Error>() {
                Some(r) => {
                    network = true;
                    describe_reqwest(r)
                }
                None => cause.to_string(),
            };
            if !parts.last().is_some_and(|p| *p == text) {
                parts.push(text);
            }
        }
        let reason = parts.join(" : ");
        let lower = reason.to_lowercase();
        if lower.contains("connexion requise") {
            YtmError::LoginRequired { reason }
        } else if network || lower.contains(": http ") {
            YtmError::Network { reason }
        } else if lower.contains("introuvable") || lower.contains("aucune suggestion") {
            YtmError::NotFound { reason }
        } else if lower.contains("identifiant de vidéo vide") || lower.contains("est vide") {
            YtmError::InvalidInput { reason }
        } else {
            YtmError::Api { reason }
        }
    }
}

type Result<T> = std::result::Result<T, YtmError>;

fn non_empty(what: &str, v: &str) -> Result<()> {
    if v.trim().is_empty() {
        return Err(YtmError::InvalidInput { reason: format!("{what} vide") });
    }
    Ok(())
}

// ------------------------------------------------------------------ fonctions libres

/// Valide et normalise un lien de page de paroles Genius saisi par l'utilisateur
/// (`https://genius.com/…-lyrics`). Aucune requête.
#[uniffi::export]
pub fn normalize_genius_url(url: String) -> Result<String> {
    ytm_core::genius_links::normalize_genius_url(&url).map_err(|reason| YtmError::InvalidInput { reason })
}

/// Valeur de `Lyrics.source` pour des paroles venant d'un lien Genius manuel (le lecteur
/// propose alors « Oublier le lien »).
#[uniffi::export]
pub fn genius_manual_source() -> String {
    api::SOURCE_GENIUS_MANUAL.to_string()
}

/// Index de la ligne en cours à `position_ms` (dernière ligne démarrée) ; `null` si les
/// paroles ne sont pas synchronisées ou si la première ligne n'a pas commencé.
#[uniffi::export]
pub fn lyrics_current_index(lyrics: Lyrics, position_ms: i64) -> Option<i32> {
    let pos = u32::try_from(position_ms.max(0)).unwrap_or(u32::MAX);
    let l: ytm_core::model::Lyrics = lyrics.into();
    l.current_index(pos).and_then(|i| i32::try_from(i).ok())
}

/// Plus petite vignette de largeur ≥ `min_width`, sinon la plus grande.
#[uniffi::export]
pub fn best_thumbnail(thumbnails: Vec<Thumbnail>, min_width: i32) -> Option<Thumbnail> {
    let t: Vec<ytm_core::model::Thumbnail> = thumbnails.into_iter().map(Into::into).collect();
    ytm_core::model::best_thumbnail(&t, u32::try_from(min_width).unwrap_or(0)).cloned().map(Into::into)
}

/// Version de la bibliothèque native (celle du crate).
#[uniffi::export]
pub fn core_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// Journal des statistiques, partagé par les instances successives de [`YtmCore`].
static STATS: std::sync::OnceLock<std::sync::Mutex<ytm_core::stats::StatsStore>> = std::sync::OnceLock::new();

// ------------------------------------------------------------------ objet principal

/// Client YouTube Music (InnerTube) partagé par l'application. Une instance par session :
/// après connexion / déconnexion, en créer une nouvelle.
#[derive(uniffi::Object)]
pub struct YtmCore {
    client: api::Client,
}

#[uniffi::export]
impl YtmCore {
    /// `data_dir` : dossier privé de l'application (ex. `context.filesDir/ytm`), créé si
    /// besoin ; il reçoit le cache du player YouTube (`player/`) et `genius_links.json`.
    /// `cookies` : cookies `.youtube.com` du compte (`null` ou vide : mode anonyme).
    #[uniffi::constructor]
    pub fn new(
        data_dir: String,
        cookies: Option<Vec<Cookie>>,
        visitor_data: Option<String>,
        datasync_id: Option<String>,
    ) -> Result<Arc<Self>> {
        non_empty("dossier de données", &data_dir)?;
        let dir = PathBuf::from(&data_dir);
        std::fs::create_dir_all(&dir).map_err(|e| YtmError::InvalidInput {
            reason: format!("dossier de données inutilisable : {e}"),
        })?;
        let cookies: Vec<(String, String)> = cookies
            .unwrap_or_default()
            .into_iter()
            .filter(|c| !c.name.is_empty())
            .map(|c| (c.name, c.value))
            .collect();
        let visitor_data = visitor_data.filter(|v| !v.is_empty());
        let datasync_id = datasync_id.filter(|v| !v.is_empty());
        let session = (!cookies.is_empty() || visitor_data.is_some() || datasync_id.is_some())
            .then_some(Session { cookies, visitor_data, datasync_id });
        STATS.get_or_init(|| std::sync::Mutex::new(ytm_core::stats::StatsStore::open(dir.join("stats.jsonl"))));
        let client = api::Client::with_data_dir(session, Some(dir))?;
        Ok(Arc::new(YtmCore { client }))
    }

    /// La session contient les cookies d'un compte (SAPISID) : actions connectées possibles.
    pub fn logged_in(&self) -> bool {
        self.client.logged_in()
    }

    // ---------------------------------------------------------------- navigation

    /// Page d'accueil : étagères (première page + quelques continuations).
    pub fn home(&self) -> Result<Vec<Shelf>> {
        Ok(self.client.home()?.into_iter().map(Into::into).collect())
    }

    /// Recherche mixte (titres, albums, artistes, playlists).
    pub fn search(&self, query: String) -> Result<SearchResults> {
        Ok(self.client.search(&query)?.into())
    }

    /// Recherche restreinte aux titres.
    pub fn search_songs(&self, query: String) -> Result<SearchResults> {
        Ok(self.client.search_filtered(&query, api::SearchFilter::Songs)?.into())
    }

    /// Recherche restreinte à un type de résultat.
    pub fn search_filtered(&self, query: String, filter: SearchFilter) -> Result<SearchResults> {
        Ok(self.client.search_filtered(&query, filter.into())?.into())
    }

    /// Playlist (première page ; suite avec `playlist_continuation`). Préfixe `VL` accepté.
    pub fn playlist(&self, playlist_id: String) -> Result<Playlist> {
        non_empty("identifiant de playlist", &playlist_id)?;
        Ok(self.client.playlist(&PlaylistId(playlist_id))?.into())
    }

    /// Page suivante d'une playlist (`Playlist.continuation`).
    pub fn playlist_continuation(&self, token: String) -> Result<Playlist> {
        non_empty("jeton de continuation", &token)?;
        Ok(self.client.playlist_continuation(&token)?.into())
    }

    /// Album (`browseId` `MPRE…`).
    pub fn album(&self, browse_id: String) -> Result<Album> {
        non_empty("identifiant d'album", &browse_id)?;
        Ok(self.client.album(&BrowseId(browse_id))?.into())
    }

    /// Page artiste (`browseId` `UC…`).
    pub fn artist(&self, browse_id: String) -> Result<ArtistPage> {
        non_empty("identifiant d'artiste", &browse_id)?;
        Ok(self.client.artist(&BrowseId(browse_id))?.into())
    }

    /// File « À suivre » / radio d'un titre : suggestions, sans le titre de départ.
    pub fn radio(&self, video_id: String) -> Result<Vec<Track>> {
        non_empty("identifiant de vidéo", &video_id)?;
        Ok(tracks(self.client.radio(&VideoId(video_id))?))
    }

    /// Métadonnées d'un titre (titre, artistes, album, durée), `null` si inconnu.
    pub fn track_metadata(&self, video_id: String) -> Result<Option<Track>> {
        non_empty("identifiant de vidéo", &video_id)?;
        Ok(self.client.track_metadata(&VideoId(video_id))?.map(Into::into))
    }

    // ---------------------------------------------------------------- lecture

    /// Flux audio lisible en entier (URL signée, MIME, taille, expiration). Le premier
    /// appel peut prendre quelques secondes (player JavaScript à télécharger et exécuter).
    /// À rappeler quand l'URL expire ou répond 403.
    pub fn stream_info(&self, video_id: String) -> Result<StreamInfo> {
        non_empty("identifiant de vidéo", &video_id)?;
        Ok(self.client.stream_info(&VideoId(video_id))?.into())
    }

    // ---------------------------------------------------------------- paroles

    /// Paroles d'un titre (`null` si aucune source n'en a) : YouTube Music, LRCLIB, puis
    /// Genius ; un lien Genius manuel enregistré passe en premier. Résultat mis en cache.
    pub fn lyrics(&self, track: Track) -> Result<Option<Lyrics>> {
        non_empty("identifiant de vidéo", &track.video_id)?;
        Ok(self.client.lyrics(&track.into())?.map(Into::into))
    }

    /// Retient un lien Genius saisi à la main pour ce titre (persisté dans `data_dir`)
    /// si la page contient des paroles, et renvoie ces paroles.
    pub fn set_genius_link(&self, video_id: String, url: String) -> Result<Lyrics> {
        non_empty("identifiant de vidéo", &video_id)?;
        let url = normalize_genius_url(url)?;
        Ok(self.client.set_genius_link(&VideoId(video_id), &url)?.into())
    }

    /// Oublie le lien Genius manuel d'un titre : retour à la recherche automatique.
    pub fn forget_genius_link(&self, video_id: String) {
        self.client.forget_genius_link(&VideoId(video_id));
    }

    // ---------------------------------------------------------------- compte

    /// Informations du compte connecté (nom, `@identifiant`, photo).
    pub fn account_info(&self) -> Result<AccountInfo> {
        Ok(self.client.account_info()?.into())
    }

    // ---------------------------------------------------------------- statistiques

    /// Retient une écoute de cet appareil (ignorée sous 10 s). `started_at_ms` : début de
    /// l'écoute (horloge murale, millisecondes).
    pub fn record_play(&self, track: Track, played_secs: f64, started_at_ms: i64) {
        let Some(store) = STATS.get() else { return };
        let at = (started_at_ms.max(0) / 1000) as u64;
        // Un échec d'écriture (disque plein…) fait seulement perdre cette écoute.
        let _ = store.lock().unwrap_or_else(|e| e.into_inner()).record(&track.into(), played_secs, at);
    }

    /// Statistiques de la période. `now_unix` : secondes ; `utc_offset_secs` : décalage local.
    pub fn listening_stats(&self, period: StatsPeriod, now_unix: i64, utc_offset_secs: i64) -> StatsReport {
        let Some(store) = STATS.get() else {
            return ytm_core::stats::StatsReport::default().into();
        };
        let s = store.lock().unwrap_or_else(|e| e.into_inner());
        ytm_core::stats::compute(s.events(), period.into(), now_unix.max(0) as u64, utc_offset_secs).into()
    }

    /// Ajoute au journal les écoutes de l'historique du compte (autres appareils) ; renvoie leur
    /// nombre. Connexion requise.
    pub fn sync_stats_from_account(&self, now_unix: i64, utc_offset_secs: i64) -> Result<u32> {
        let sections = self.client.account_history()?;
        let Some(store) = STATS.get() else { return Ok(0) };
        let n = store
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .import_account(&sections, now_unix.max(0) as u64, utc_offset_secs)
            .map_err(|e| YtmError::InvalidInput { reason: format!("journal des statistiques : {e}") })?;
        Ok(n as u32)
    }

    /// Historique d'écoute du compte (sections, récent d'abord).
    pub fn account_history(&self) -> Result<Vec<HistorySection>> {
        Ok(self.client.account_history()?.into_iter().map(Into::into).collect())
    }

    /// Signale le début d'une écoute à l'historique YouTube (connecté) : demande les
    /// adresses de suivi du titre et envoie le ping de lecture. Garder le résultat pour
    /// les pings de temps d'écoute (`report_watchtime`).
    pub fn report_listen_start(&self, video_id: String, length_secs: Option<f64>) -> Result<ListenReport> {
        non_empty("identifiant de vidéo", &video_id)?;
        let urls = self.client.tracking_urls(&VideoId(video_id.clone()))?;
        let cpn = api::new_cpn();
        let url = api::playback_ping_url(&urls.playback, &cpn, length_secs)?;
        self.client.send_ping(&url)?;
        Ok(ListenReport { video_id, cpn, length_secs, watchtime_url: urls.watchtime })
    }

    /// Ping de temps d'écoute : de `from_secs` à `to_secs` secondes du titre (comme le client
    /// web : d'abord vers 30 s puis régulièrement) ; `is_final` à la fin / à l'arrêt.
    pub fn report_watchtime(&self, report: ListenReport, from_secs: f64, to_secs: f64, is_final: bool) -> Result<()> {
        let url = api::watchtime_ping_url(&report.watchtime_url, &report.cpn, report.length_secs, from_secs, to_secs, is_final)?;
        self.client.send_ping(&url)?;
        Ok(())
    }

    // ---------------------------------------------------------------- bibliothèque

    /// Playlists de la bibliothèque (connecté).
    pub fn library_playlists(&self) -> Result<Vec<PlaylistSummary>> {
        Ok(playlist_summaries(self.client.library_playlists()?))
    }

    /// Titres aimés (playlist `LM`, connecté).
    pub fn liked_songs(&self) -> Result<Playlist> {
        Ok(self.client.liked_songs()?.into())
    }

    /// Aime / n'aime pas / retire l'appréciation d'un titre (connecté).
    pub fn rate(&self, video_id: String, status: LikeStatus) -> Result<()> {
        non_empty("identifiant de vidéo", &video_id)?;
        Ok(self.client.rate(&VideoId(video_id), status.into())?)
    }

    /// Playlists de l'utilisateur où ajouter ce titre (« Titres aimés » exclue).
    pub fn playlists_for_add(&self, video_id: String) -> Result<Vec<PlaylistSummary>> {
        non_empty("identifiant de vidéo", &video_id)?;
        Ok(playlist_summaries(self.client.playlists_for_add(&VideoId(video_id))?))
    }

    /// Ajoute un titre à une playlist de l'utilisateur ; un doublon n'est pas ajouté.
    pub fn add_to_playlist(&self, playlist_id: String, video_id: String) -> Result<AddOutcome> {
        non_empty("identifiant de playlist", &playlist_id)?;
        non_empty("identifiant de vidéo", &video_id)?;
        Ok(self.client.add_to_playlist(&PlaylistId(playlist_id), &VideoId(video_id))?.into())
    }

    /// Retire un titre d'une playlist de l'utilisateur ; `remove_id` vient de
    /// `Playlist.remove_ids` (entrée précise, un doublon n'est retiré qu'une fois).
    pub fn remove_from_playlist(&self, playlist_id: String, video_id: String, remove_id: String) -> Result<()> {
        non_empty("identifiant de playlist", &playlist_id)?;
        non_empty("identifiant de vidéo", &video_id)?;
        Ok(self.client.remove_from_playlist(&PlaylistId(playlist_id), &VideoId(video_id), &remove_id)?)
    }

    /// Renomme une playlist de la personne (`Playlist.editable`).
    pub fn rename_playlist(&self, playlist_id: String, title: String) -> Result<()> {
        non_empty("identifiant de playlist", &playlist_id)?;
        Ok(self.client.rename_playlist(&PlaylistId(playlist_id), &title)?)
    }

    /// Remplace la photo d'une playlist de la personne par `image` (octets PNG, JPEG ou WebP,
    /// recadrés au carré par le cœur).
    pub fn set_playlist_cover(&self, playlist_id: String, image: Vec<u8>) -> Result<()> {
        non_empty("identifiant de playlist", &playlist_id)?;
        Ok(self.client.set_playlist_cover(&PlaylistId(playlist_id), &image)?)
    }

    /// Retire la photo personnalisée d'une playlist (retour à la mosaïque de YouTube).
    pub fn reset_playlist_cover(&self, playlist_id: String) -> Result<()> {
        non_empty("identifiant de playlist", &playlist_id)?;
        Ok(self.client.reset_playlist_cover(&PlaylistId(playlist_id))?)
    }

    /// Crée une playlist contenant `video_ids` ; renvoie son identifiant.
    pub fn create_playlist(&self, title: String, privacy: Privacy, video_ids: Vec<String>) -> Result<String> {
        let ids: Vec<VideoId> = video_ids.into_iter().map(VideoId).collect();
        Ok(self.client.create_playlist(&title, privacy.into(), &ids)?.0)
    }

    /// « Pas intéressé » sur un élément de l'accueil (`not_interested` de l'élément).
    pub fn not_interested(&self, token: String) -> Result<()> {
        non_empty("jeton « Pas intéressé »", &token)?;
        Ok(self.client.feedback(&[token])?)
    }

    /// Envoie des jetons de retour (`feedbackTokens`) quelconques (connecté).
    pub fn feedback(&self, tokens: Vec<String>) -> Result<()> {
        Ok(self.client.feedback(&tokens)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn fixture(name: &str) -> Value {
        let p: PathBuf = [env!("CARGO_MANIFEST_DIR"), "..", "core", "tests", "fixtures", name].iter().collect();
        let s = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        serde_json::from_str(&s).unwrap()
    }

    fn temp_dir(name: &str) -> String {
        let d = std::env::temp_dir().join(format!("ytm-mobile-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d.to_string_lossy().into_owned()
    }

    #[test]
    fn anonymous_core_and_fixture_parse() {
        let dir = temp_dir("anon");
        let core = YtmCore::new(dir.clone(), None, None, None).unwrap();
        assert!(!core.logged_in());
        assert!(std::path::Path::new(&dir).is_dir(), "dossier de données créé");

        // Analyse d'une vraie réponse de recherche, convertie en types Kotlin.
        let r: SearchResults = api::parse::parse_search(&fixture("search.json")).into();
        assert_eq!(r.tracks[0].video_id, "ARfJ55bUAw0");
        assert_eq!(r.tracks[0].title, "Around the World (Radio Edit)");
        assert_eq!(r.tracks[0].duration_secs, Some(242));
        assert_eq!(r.tracks[0].artists[0].name, "Daft Punk");
        assert!(r.artists.iter().any(|a| a.id == "UCRr1xG_2WIDs18a6cIiCxeA"));

        let shelves: Vec<Shelf> = api::parse::parse_shelves(&fixture("home.json")).into_iter().map(Into::into).collect();
        assert_eq!(shelves[0].title, "100% hits");
        assert!(matches!(&shelves[0].items[0], ShelfItem::PlaylistItem { playlist } if playlist.title == "Hits 10"));
        assert!(matches!(&shelves[2].items[0], ShelfItem::TrackItem { track } if track.video_id == "IO_GLvVB5Vc"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn errors_are_classified_without_network() {
        let dir = temp_dir("errors");
        let core = YtmCore::new(dir.clone(), None, None, None).unwrap();
        assert!(matches!(core.library_playlists(), Err(YtmError::LoginRequired { .. })));
        assert!(matches!(core.account_history(), Err(YtmError::LoginRequired { .. })));
        assert!(matches!(core.account_info(), Err(YtmError::LoginRequired { .. })));
        assert!(matches!(core.liked_songs(), Err(YtmError::LoginRequired { .. })));
        assert!(matches!(core.rate("x".into(), LikeStatus::Like), Err(YtmError::LoginRequired { .. })));
        assert!(matches!(core.stream_info(String::new()), Err(YtmError::InvalidInput { .. })));
        assert!(matches!(core.set_genius_link("x".into(), "https://exemple.com".into()), Err(YtmError::InvalidInput { .. })));
        let e = core.library_playlists().unwrap_err();
        assert!(e.to_string().contains("connexion requise"), "{e}");
        assert!(YtmCore::new(String::new(), None, None, None).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cookies_make_a_logged_in_session() {
        let dir = temp_dir("cookies");
        let cookies = vec![
            Cookie { name: "SAPISID".into(), value: "fictif".into() },
            Cookie { name: "SID".into(), value: "fictif".into() },
        ];
        let core = YtmCore::new(dir.clone(), Some(cookies), Some("VD".into()), None).unwrap();
        assert!(core.logged_in());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn track_and_lyrics_roundtrip() {
        let t = api::parse::parse_radio(&fixture("next.json")).remove(1);
        let k: Track = t.clone().into();
        assert_eq!(k.duration_secs, Some(170));
        let back: ytm_core::model::Track = k.into();
        assert_eq!(back, t);

        let l = Lyrics {
            lines: vec![
                LyricLine { start_ms: Some(0), text: "a".into() },
                LyricLine { start_ms: Some(2_000), text: "b".into() },
            ],
            synced: true,
            source: "LRCLIB".into(),
        };
        assert_eq!(lyrics_current_index(l.clone(), 2_500), Some(1));
        assert_eq!(lyrics_current_index(Lyrics { synced: false, ..l }, 2_500), None);
        assert_eq!(normalize_genius_url(" https://www.genius.com/A-b-lyrics?x=1 ".into()).unwrap(), "https://genius.com/A-b-lyrics");
        let th = vec![
            Thumbnail { url: "a".into(), width: 60, height: 60 },
            Thumbnail { url: "b".into(), width: 544, height: 544 },
        ];
        assert_eq!(best_thumbnail(th, 100).unwrap().url, "b");
    }

    #[test]
    fn reqwest_errors_have_no_url() {
        let e = reqwest::blocking::Client::new().get("http://127.0.0.1:21039/secret-path?cpn=xyz").send().unwrap_err();
        let y: YtmError = anyhow::Error::new(e).context("requête next").into();
        let msg = y.to_string();
        assert!(matches!(y, YtmError::Network { .. }), "{msg}");
        assert!(!msg.contains("secret-path") && !msg.contains("cpn"), "{msg}");
    }

    /// `cargo test -p ytm-mobile network -- --ignored --nocapture`
    #[test]
    #[ignore = "réseau : appelle YouTube Music"]
    fn network_search_then_stream_info() {
        let dir = temp_dir("network");
        let core = YtmCore::new(dir.clone(), None, None, None).unwrap();
        let r = core.search_songs("daft punk".into()).unwrap();
        assert!(!r.tracks.is_empty(), "aucun titre");
        let mut last = None;
        for t in r.tracks.iter().take(5) {
            match core.stream_info(t.video_id.clone()) {
                Ok(s) => {
                    eprintln!("flux {} : {} octets, {}, expire à {}", t.video_id, s.content_length, s.mime, s.expires_at);
                    assert!(s.url.starts_with("https://"));
                    assert!(s.content_length > 0 && s.expires_at > 0);
                    let _ = std::fs::remove_dir_all(&dir);
                    return;
                }
                Err(e) => last = Some(e),
            }
        }
        panic!("aucun flux résolu : {last:?}");
    }
}
