//! Stockage des titres téléchargés : un fichier audio par titre (`<videoId>.m4a`), une
//! pochette locale (`<videoId>.jpg`) et un index `downloads.json` (écriture atomique) qui
//! porte les métadonnées complètes du [`Track`].
//!
//! Le [`Store`] est partagé (`Arc<Store>`) : l'index est protégé par un `Mutex`, et un
//! compteur de génération ([`Store::generation`]) change à chaque modification pour que
//! l'UI sache quand redessiner.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, Context, Result};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::model::{Lyrics, Track, VideoId};

const INDEX_FILE: &str = "downloads.json";

/// Un titre téléchargé, tel qu'il figure dans l'index.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DownloadedTrack {
    /// Métadonnées complètes (titre, artistes, album, durée, miniatures distantes).
    pub track: Track,
    /// Taille du fichier audio en octets.
    pub size_bytes: u64,
    /// Date du téléchargement, secondes depuis l'epoch Unix.
    pub downloaded_at: u64,
    /// Une pochette locale (`<videoId>.jpg`) a été enregistrée.
    #[serde(default)]
    pub has_cover: bool,
}

#[derive(Default, Serialize, Deserialize)]
struct IndexFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    tracks: Vec<DownloadedTrack>,
}

pub struct Store {
    dir: PathBuf,
    index: Mutex<BTreeMap<String, DownloadedTrack>>,
    generation: AtomicU64,
}

/// Un identifiant sert de nom de fichier : on n'accepte que `[A-Za-z0-9_-]`.
pub fn is_safe_id(id: &VideoId) -> bool {
    !id.0.is_empty()
        && id.0.len() <= 64
        && id.0.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

impl Store {
    /// Ouvre (et crée au besoin) le dossier `dir`, charge l'index, oublie les entrées dont
    /// le fichier audio a disparu et supprime les `.part` laissés par un arrêt brutal.
    pub fn open(dir: impl Into<PathBuf>) -> Result<Arc<Store>> {
        let dir = dir.into();
        fs::create_dir_all(&dir).with_context(|| format!("création de {}", dir.display()))?;
        let mut index = BTreeMap::new();
        match fs::read(dir.join(INDEX_FILE)) {
            Ok(bytes) => match serde_json::from_slice::<IndexFile>(&bytes) {
                Ok(file) => {
                    for t in file.tracks {
                        if is_safe_id(&t.track.video_id) {
                            index.insert(t.track.video_id.0.clone(), t);
                        }
                    }
                }
                Err(e) => log::warn!("hors ligne : index illisible, ignoré : {e}"),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => log::warn!("hors ligne : lecture de l'index impossible : {e}"),
        }
        let before = index.len();
        index.retain(|id, _| dir.join(format!("{id}.m4a")).is_file());
        if index.len() != before {
            log::warn!("hors ligne : {} entrée(s) sans fichier audio oubliée(s)", before - index.len());
        }
        if let Ok(rd) = fs::read_dir(&dir) {
            for e in rd.flatten() {
                if e.file_name().to_string_lossy().ends_with(".part") {
                    let _ = fs::remove_file(e.path());
                }
            }
        }
        Ok(Arc::new(Store { dir, index: Mutex::new(index), generation: AtomicU64::new(1) }))
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Compteur qui change à chaque modification (index ou téléchargements) : l'UI le
    /// compare à la dernière valeur vue pour savoir s'il faut redessiner.
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    pub(crate) fn bump(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
    }

    /// Chemin du fichier audio final d'un titre (sans vérifier qu'il existe).
    pub fn audio_path(&self, id: &VideoId) -> Option<PathBuf> {
        is_safe_id(id).then(|| self.dir.join(format!("{}.m4a", id.0)))
    }

    /// Chemin du fichier temporaire de téléchargement.
    pub fn part_path(&self, id: &VideoId) -> Option<PathBuf> {
        is_safe_id(id).then(|| self.dir.join(format!("{}.m4a.part", id.0)))
    }

    fn cover_file(&self, id: &VideoId) -> Option<PathBuf> {
        is_safe_id(id).then(|| self.dir.join(format!("{}.jpg", id.0)))
    }

    /// Paroles enregistrées avec le titre (`<videoId>.lyrics.json`).
    fn lyrics_file(&self, id: &VideoId) -> Option<PathBuf> {
        is_safe_id(id).then(|| self.dir.join(format!("{}.lyrics.json", id.0)))
    }

    fn no_lyrics_file(&self, id: &VideoId) -> Option<PathBuf> {
        is_safe_id(id).then(|| self.dir.join(format!("{}.nolyrics", id.0)))
    }

    /// Note qu'aucune source n'a de paroles pour ce titre (évite de redemander à chaque lancement).
    pub fn mark_no_lyrics(&self, id: &VideoId) {
        if !self.is_downloaded(id) {
            return;
        }
        if let Some(p) = self.no_lyrics_file(id) {
            if let Err(e) = fs::write(&p, b"") {
                log::warn!("hors ligne : marque « sans paroles » impossible : {e}");
            }
        }
    }

    /// `true` si le titre a été trouvé sans paroles il y a moins de `max_age`.
    pub fn no_lyrics_recently(&self, id: &VideoId, max_age: std::time::Duration) -> bool {
        self.no_lyrics_file(id)
            .and_then(|p| fs::metadata(p).ok())
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age < max_age)
    }

    /// `true` si des paroles sont enregistrées pour ce titre.
    pub fn has_lyrics(&self, id: &VideoId) -> bool {
        self.lyrics_file(id).is_some_and(|p| p.is_file())
    }

    /// Paroles enregistrées (`None` si absentes ou illisibles).
    pub fn load_lyrics(&self, id: &VideoId) -> Option<Lyrics> {
        let bytes = fs::read(self.lyrics_file(id)?).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    /// Enregistre les paroles d'un titre téléchargé (ignoré s'il ne l'est pas).
    pub fn save_lyrics(&self, id: &VideoId, lyrics: &Lyrics) -> Result<()> {
        if !self.is_downloaded(id) {
            return Ok(());
        }
        let path = self.lyrics_file(id).ok_or_else(|| anyhow!("identifiant de titre invalide"))?;
        let tmp = path.with_extension("json.part");
        fs::write(&tmp, serde_json::to_vec(lyrics)?).context("écriture des paroles")?;
        fs::rename(&tmp, &path).context("finalisation des paroles")?;
        Ok(())
    }

    pub fn is_downloaded(&self, id: &VideoId) -> bool {
        self.index.lock().contains_key(&id.0)
    }

    /// Chemin local du titre s'il est téléchargé et que le fichier existe encore.
    pub fn local_path(&self, id: &VideoId) -> Option<PathBuf> {
        if !self.is_downloaded(id) {
            return None;
        }
        self.audio_path(id).filter(|p| p.is_file())
    }

    /// Chemin de la pochette locale, si elle existe.
    pub fn cover_path(&self, id: &VideoId) -> Option<PathBuf> {
        let has = self.index.lock().get(&id.0).is_some_and(|t| t.has_cover);
        if !has {
            return None;
        }
        self.cover_file(id).filter(|p| p.is_file())
    }

    /// Titres téléchargés, du plus récent au plus ancien.
    pub fn list(&self) -> Vec<DownloadedTrack> {
        let mut v: Vec<_> = self.index.lock().values().cloned().collect();
        v.sort_by(|a, b| {
            b.downloaded_at.cmp(&a.downloaded_at).then_with(|| a.track.title.cmp(&b.track.title))
        });
        v
    }

    /// Taille cumulée des fichiers audio, en octets.
    pub fn total_size(&self) -> u64 {
        self.index.lock().values().map(|t| t.size_bytes).sum()
    }

    /// Enregistre un téléchargement terminé : `part` est renommé en `<videoId>.m4a`, la
    /// pochette (si fournie) écrite en `<videoId>.jpg`, puis l'index sauvé.
    pub fn commit(&self, track: &Track, part: &Path, cover: Option<&[u8]>) -> Result<DownloadedTrack> {
        let id = &track.video_id;
        let audio = self.audio_path(id).ok_or_else(|| anyhow!("identifiant de titre invalide"))?;
        let size = fs::metadata(part).context("fichier téléchargé introuvable")?.len();
        if size == 0 {
            return Err(anyhow!("fichier téléchargé vide"));
        }
        fs::rename(part, &audio).context("finalisation du fichier audio")?;
        let mut has_cover = false;
        if let (Some(bytes), Some(cover_path)) = (cover, self.cover_file(id)) {
            let tmp = cover_path.with_extension("jpg.part");
            if fs::write(&tmp, bytes).and_then(|_| fs::rename(&tmp, &cover_path)).is_ok() {
                has_cover = true;
            } else {
                let _ = fs::remove_file(&tmp);
            }
        }
        let entry = DownloadedTrack { track: track.clone(), size_bytes: size, downloaded_at: now_secs(), has_cover };
        {
            let mut index = self.index.lock();
            index.insert(id.0.clone(), entry.clone());
            self.save_locked(&index)?;
        }
        self.bump();
        Ok(entry)
    }

    /// Supprime le fichier audio, la pochette et l'entrée d'index. `true` si le titre
    /// était connu.
    pub fn remove(&self, id: &VideoId) -> bool {
        let removed = {
            let mut index = self.index.lock();
            let existed = index.remove(&id.0).is_some();
            if existed {
                if let Err(e) = self.save_locked(&index) {
                    log::warn!("hors ligne : sauvegarde de l'index impossible : {e:#}");
                }
            }
            existed
        };
        for p in [self.audio_path(id), self.cover_file(id), self.part_path(id), self.lyrics_file(id), self.no_lyrics_file(id)]
            .into_iter()
            .flatten()
        {
            if let Err(e) = fs::remove_file(&p) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    log::warn!("hors ligne : suppression de {} impossible : {e}", p.display());
                }
            }
        }
        if removed {
            self.bump();
        }
        removed
    }

    /// Écriture atomique : fichier temporaire puis renommage.
    fn save_locked(&self, index: &BTreeMap<String, DownloadedTrack>) -> Result<()> {
        let file = IndexFile { version: 1, tracks: index.values().cloned().collect() };
        let json = serde_json::to_vec_pretty(&file)?;
        let tmp = self.dir.join(format!("{INDEX_FILE}.tmp"));
        fs::write(&tmp, json).context("écriture de l'index")?;
        fs::rename(&tmp, self.dir.join(INDEX_FILE)).context("remplacement de l'index")?;
        Ok(())
    }
}

#[cfg(test)]
pub(crate) fn test_dir(name: &str) -> PathBuf {
    use std::sync::atomic::AtomicUsize;
    static N: AtomicUsize = AtomicUsize::new(0);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "ytm-offline-{name}-{}-{}-{nanos}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ArtistRef;

    fn track(id: &str) -> Track {
        Track {
            video_id: VideoId(id.into()),
            title: format!("Titre {id}"),
            artists: vec![ArtistRef { name: "Artiste".into(), browse_id: None }],
            duration_secs: Some(200),
            ..Default::default()
        }
    }

    fn add(store: &Store, id: &str, bytes: &[u8], cover: Option<&[u8]>) -> DownloadedTrack {
        let t = track(id);
        let part = store.part_path(&t.video_id).unwrap();
        fs::write(&part, bytes).unwrap();
        store.commit(&t, &part, cover).unwrap()
    }

    #[test]
    fn lyrics_saved_loaded_and_removed_with_track() {
        let dir = test_dir("lyrics");
        let store = Store::open(&dir).unwrap();
        let a = VideoId("lyr".into());
        let lyrics = Lyrics {
            lines: vec![crate::model::LyricLine { start_ms: Some(1000), text: "Bonjour".into() }],
            synced: true,
            source: "LRCLIB".into(),
        };
        // Titre non téléchargé : rien n'est écrit.
        store.save_lyrics(&a, &lyrics).unwrap();
        assert!(!store.has_lyrics(&a));

        add(&store, "lyr", &[1; 10], None);
        store.save_lyrics(&a, &lyrics).unwrap();
        assert!(store.has_lyrics(&a));
        assert_eq!(Store::open(&dir).unwrap().load_lyrics(&a), Some(lyrics));

        assert!(store.remove(&a));
        assert!(!dir.join("lyr.lyrics.json").exists() && store.load_lyrics(&a).is_none());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn no_lyrics_mark_is_remembered_then_removed_with_track() {
        let dir = test_dir("nolyrics");
        let store = Store::open(&dir).unwrap();
        let a = VideoId("nol".into());
        let month = std::time::Duration::from_secs(30 * 24 * 3600);
        // Titre non téléchargé : pas de marque.
        store.mark_no_lyrics(&a);
        assert!(!store.no_lyrics_recently(&a, month));

        add(&store, "nol", &[1; 10], None);
        store.mark_no_lyrics(&a);
        assert!(store.no_lyrics_recently(&a, month));
        assert!(!store.no_lyrics_recently(&a, std::time::Duration::ZERO));

        assert!(store.remove(&a));
        assert!(!dir.join("nol.nolyrics").exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn add_list_remove() {
        let dir = test_dir("store");
        let store = Store::open(&dir).unwrap();
        let g0 = store.generation();
        assert!(store.list().is_empty() && store.total_size() == 0);

        let e = add(&store, "aaa", &[1; 100], Some(b"jpeg"));
        add(&store, "bbb", &[2; 50], None);
        assert!(e.has_cover && e.size_bytes == 100);
        assert!(store.generation() > g0);

        let a = VideoId("aaa".into());
        assert!(store.is_downloaded(&a));
        assert_eq!(store.local_path(&a).unwrap(), dir.join("aaa.m4a"));
        assert_eq!(fs::read(store.local_path(&a).unwrap()).unwrap(), vec![1; 100]);
        assert_eq!(fs::read(store.cover_path(&a).unwrap()).unwrap(), b"jpeg");
        assert!(store.cover_path(&VideoId("bbb".into())).is_none());
        assert_eq!(store.list().len(), 2);
        assert_eq!(store.total_size(), 150);
        assert!(!dir.join("aaa.m4a.part").exists());

        assert!(store.remove(&a));
        assert!(!store.is_downloaded(&a) && store.local_path(&a).is_none());
        assert!(!dir.join("aaa.m4a").exists() && !dir.join("aaa.jpg").exists());
        assert_eq!(store.total_size(), 50);
        assert!(!store.remove(&a));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn index_persists_between_loads() {
        let dir = test_dir("persist");
        {
            let store = Store::open(&dir).unwrap();
            add(&store, "aaa", &[1; 10], Some(b"c"));
            add(&store, "bbb", &[2; 20], None);
            store.remove(&VideoId("bbb".into()));
        }
        // Un `.part` orphelin est nettoyé à l'ouverture.
        fs::write(dir.join("zzz.m4a.part"), b"x").unwrap();
        let store = Store::open(&dir).unwrap();
        let list = store.list();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].track, track("aaa"));
        assert!(list[0].has_cover && list[0].size_bytes == 10);
        assert!(store.cover_path(&VideoId("aaa".into())).is_some());
        assert!(!dir.join("zzz.m4a.part").exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn missing_audio_file_drops_entry_and_corrupt_index_is_tolerated() {
        let dir = test_dir("prune");
        let store = Store::open(&dir).unwrap();
        add(&store, "aaa", &[1; 10], None);
        fs::remove_file(dir.join("aaa.m4a")).unwrap();
        assert!(store.local_path(&VideoId("aaa".into())).is_none());
        assert!(Store::open(&dir).unwrap().list().is_empty());
        fs::write(dir.join(INDEX_FILE), b"{ pas du json").unwrap();
        assert!(Store::open(&dir).unwrap().list().is_empty());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn unsafe_ids_are_rejected() {
        let dir = test_dir("unsafe");
        let store = Store::open(&dir).unwrap();
        for bad in ["", "../x", "a/b", "a\\b", "a.b"] {
            let id = VideoId(bad.into());
            assert!(store.audio_path(&id).is_none() && store.part_path(&id).is_none(), "{bad}");
        }
        let _ = fs::remove_dir_all(dir);
    }
}
