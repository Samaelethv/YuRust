//! Moteur hors ligne : téléchargement des titres sur disque et lecture locale.
//!
//! * [`Store`] : dossier `downloads/`, un `<videoId>.m4a` (+ `<videoId>.jpg`) par titre et
//!   l'index `downloads.json`.
//! * [`Downloader`] : file d'attente, 2 téléchargements simultanés, statuts observables.
//! * Lecture : `player::session` appelle [`local_path`] et ouvre le fichier au lieu de
//!   résoudre le flux.
//!
//! Le moteur est global : [`init`] (appelé une fois au démarrage, dans `main`) crée le
//! store et le téléchargeur. Tant qu'il n'est pas initialisé (tests, mode `--smoke`),
//! [`store`] / [`downloader`] renvoient `None` et rien n'est lu ni écrit sur le disque.
//!
//! API pour l'UI :
//! `offline::store()?.list() / is_downloaded(&id) / local_path(&id) / cover_path(&id) /
//! remove(&id) / total_size() / generation()` et
//! `offline::downloader()?.enqueue(track) / enqueue_many(tracks) / cancel(&id) /
//! status(&id) / pending() / generation()`.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use anyhow::Result;

use crate::model::{Lyrics, Track, VideoId};
use crate::player::StreamResolver;

/// Récupère les paroles d'un titre (typiquement `api::Client::lyrics`).
pub type LyricsFetcher = Arc<dyn Fn(&Track) -> Result<Option<Lyrics>> + Send + Sync>;

mod downloader;
mod store;

pub use downloader::{DownloadStatus, Downloader};
pub use store::{DownloadedTrack, Store};

struct Engine {
    store: Arc<Store>,
    downloader: Arc<Downloader>,
}

static ENGINE: OnceLock<Engine> = OnceLock::new();

/// Initialise le moteur global : `data_dir` est le dossier de l'application ; les
/// téléchargements vont dans `data_dir/downloads`. Sans effet si déjà initialisé.
pub fn init(data_dir: &Path, resolver: StreamResolver, lyrics: LyricsFetcher) -> Result<()> {
    if ENGINE.get().is_some() {
        return Ok(());
    }
    let store = Store::open(data_dir.join("downloads"))?;
    let downloader = Arc::new(Downloader::new(Arc::clone(&store), resolver)?);
    spawn_lyrics_worker(Arc::clone(&store), lyrics);
    let _ = ENGINE.set(Engine { store, downloader });
    Ok(())
}

/// Pause entre deux recherches de paroles en tâche de fond.
const LYRICS_SPACING: std::time::Duration = std::time::Duration::from_millis(2500);
/// Pause après une source en échec (souvent HTTP 429 : trop de requêtes).
const LYRICS_PAUSE_ON_ERROR: std::time::Duration = std::time::Duration::from_secs(600);
/// Un titre sans paroles n'est revérifié qu'après ce délai.
const NO_LYRICS_RECHECK: std::time::Duration = std::time::Duration::from_secs(30 * 24 * 3600);

/// Thread qui enregistre les paroles de chaque titre téléchargé qui n'en a pas encore
/// (nouveaux téléchargements et titres téléchargés avant cette fonctionnalité). Un titre
/// sans paroles trouvées n'est revérifié qu'après 30 jours (fichier `.nolyrics`) ; une erreur
/// (réseau coupé…) est retentée plus tard.
fn spawn_lyrics_worker(store: Arc<Store>, fetch: LyricsFetcher) {
    let spawned = std::thread::Builder::new().name("offline-lyrics".into()).spawn(move || {
        let mut done: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut seen_generation = u64::MAX;
        let mut retry_at: Option<std::time::Instant> = None;
        loop {
            std::thread::sleep(std::time::Duration::from_secs(3));
            let generation = store.generation();
            let retry_due = retry_at.is_some_and(|t| std::time::Instant::now() >= t);
            if generation == seen_generation && !retry_due {
                continue;
            }
            seen_generation = generation;
            retry_at = None;
            let missing = lyrics_to_fetch(&store, &done);
            for (n, track) in missing.into_iter().enumerate() {
                // Requêtes espacées : Genius et LRCLIB bloquent (HTTP 429) les rafales.
                if n > 0 {
                    std::thread::sleep(LYRICS_SPACING);
                }
                match fetch(&track) {
                    Ok(Some(l)) => {
                        if let Err(e) = store.save_lyrics(&track.video_id, &l) {
                            log::warn!("hors ligne : paroles de {} non enregistrées : {e:#}", track.video_id.0);
                        }
                        done.insert(track.video_id.0.clone());
                    }
                    Ok(None) => {
                        store.mark_no_lyrics(&track.video_id);
                        done.insert(track.video_id.0.clone());
                    }
                    Err(e) => {
                        log::info!("hors ligne : paroles de {} reportées (pause de 10 min) : {e:#}", track.video_id.0);
                        retry_at = Some(std::time::Instant::now() + LYRICS_PAUSE_ON_ERROR);
                        break;
                    }
                }
            }
        }
    });
    if let Err(e) = spawned {
        log::warn!("hors ligne : thread des paroles non démarré : {e}");
    }
}

/// Titres téléchargés sans paroles enregistrées et pas encore traités.
fn lyrics_to_fetch(store: &Store, done: &std::collections::HashSet<String>) -> Vec<Track> {
    store
        .list()
        .into_iter()
        .map(|d| d.track)
        .filter(|t| {
            !done.contains(&t.video_id.0)
                && !store.has_lyrics(&t.video_id)
                && !store.no_lyrics_recently(&t.video_id, NO_LYRICS_RECHECK)
        })
        .collect()
}

/// Paroles enregistrées avec un titre téléchargé.
pub fn local_lyrics(id: &VideoId) -> Option<Lyrics> {
    store()?.load_lyrics(id)
}

/// Met à jour les paroles enregistrées d'un titre téléchargé (sans effet sinon).
pub fn update_lyrics(id: &VideoId, lyrics: &Lyrics) {
    if let Some(s) = store() {
        if let Err(e) = s.save_lyrics(id, lyrics) {
            log::warn!("hors ligne : paroles de {} non mises à jour : {e:#}", id.0);
        }
    }
}

pub fn store() -> Option<&'static Arc<Store>> {
    ENGINE.get().map(|e| &e.store)
}

pub fn downloader() -> Option<&'static Arc<Downloader>> {
    ENGINE.get().map(|e| &e.downloader)
}

/// Fichier local d'un titre téléchargé (`None` si le moteur n'est pas initialisé, si le
/// titre n'est pas téléchargé ou si le fichier a disparu).
pub fn local_path(id: &VideoId) -> Option<PathBuf> {
    store()?.local_path(id)
}

pub fn is_downloaded(id: &VideoId) -> bool {
    store().is_some_and(|s| s.is_downloaded(id))
}
