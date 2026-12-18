//! Téléchargeur en arrière-plan : file d'attente, 2 téléchargements simultanés au plus,
//! blocs HTTP `Range` (comme `player::http`), nouvelle résolution du flux si l'URL
//! expire (403). Le fichier est écrit en `<videoId>.m4a.part` puis renommé par le
//! [`Store`] ; en cas d'échec ou d'annulation le `.part` est supprimé.
//!
//! Jamais d'URL de flux dans les journaux ni dans les messages d'échec.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use parking_lot::{Condvar, Mutex};
use reqwest::blocking::Client;

use super::store::{is_safe_id, Store};
use crate::model::{best_thumbnail, StreamInfo, Track, VideoId};
use crate::player::http::{fetch_block, FetchError, BLOCK_SIZE};
use crate::player::StreamResolver;

/// Nombre maximal de téléchargements simultanés.
pub const MAX_CONCURRENT: usize = 2;
/// Au-delà, la pochette n'est pas enregistrée (protection contre une réponse démesurée).
const MAX_COVER_BYTES: u64 = 8 * 1024 * 1024;

/// État d'un titre vu par l'UI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadStatus {
    EnFile,
    EnCours { octets: u64, total: u64 },
    Terminé,
    Échec(String),
}

#[derive(Clone, Debug)]
pub(crate) struct Options {
    pub workers: usize,
    /// Pause entre deux blocs (tests : rendre un téléchargement annulable).
    pub block_delay: Duration,
    /// Pause entre deux essais après une erreur réseau.
    pub retry_delay: Duration,
}

impl Default for Options {
    fn default() -> Self {
        Options { workers: MAX_CONCURRENT, block_delay: Duration::ZERO, retry_delay: Duration::from_millis(500) }
    }
}

#[derive(Default)]
struct State {
    queue: VecDeque<Track>,
    statuses: HashMap<VideoId, DownloadStatus>,
    /// Métadonnées des titres demandés (pour lister les téléchargements en cours dans l'UI).
    tracks: HashMap<VideoId, Track>,
    /// Titres dont l'annulation est demandée alors qu'ils sont en cours.
    cancelled: HashSet<VideoId>,
    shutdown: bool,
}

struct Inner {
    store: Arc<Store>,
    resolver: StreamResolver,
    http: Client,
    state: Mutex<State>,
    cv: Condvar,
    opts: Options,
}

#[derive(Debug)]
struct Cancelled;

impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("téléchargement annulé")
    }
}

impl std::error::Error for Cancelled {}

pub struct Downloader {
    inner: Arc<Inner>,
}

impl Downloader {
    pub fn new(store: Arc<Store>, resolver: StreamResolver) -> Result<Downloader> {
        Self::with_options(store, resolver, Options::default())
    }

    pub(crate) fn with_options(store: Arc<Store>, resolver: StreamResolver, opts: Options) -> Result<Downloader> {
        let http = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .build()
            .context("client HTTP du téléchargeur")?;
        let inner = Arc::new(Inner {
            store,
            resolver,
            http,
            state: Mutex::new(State::default()),
            cv: Condvar::new(),
            opts,
        });
        for n in 0..inner.opts.workers.max(1) {
            let w = Arc::clone(&inner);
            std::thread::Builder::new()
                .name(format!("offline-dl-{n}"))
                .spawn(move || w.worker())
                .context("démarrage d'un thread de téléchargement")?;
        }
        Ok(Downloader { inner })
    }

    /// Ajoute un titre à la file (ignoré s'il est déjà téléchargé, en file ou en cours ;
    /// un titre en échec est relancé).
    pub fn enqueue(&self, track: Track) {
        self.enqueue_many(vec![track]);
    }

    pub fn enqueue_many(&self, tracks: Vec<Track>) {
        let mut added = false;
        {
            let mut st = self.inner.state.lock();
            for t in tracks {
                let id = t.video_id.clone();
                if !is_safe_id(&id) || self.inner.store.is_downloaded(&id) {
                    continue;
                }
                match st.statuses.get(&id) {
                    Some(DownloadStatus::EnFile | DownloadStatus::EnCours { .. }) => continue,
                    _ => {}
                }
                st.cancelled.remove(&id);
                st.statuses.insert(id.clone(), DownloadStatus::EnFile);
                st.tracks.insert(id, t.clone());
                st.queue.push_back(t);
                added = true;
            }
        }
        if added {
            self.inner.store.bump();
            self.inner.cv.notify_all();
        }
    }

    /// Annule un titre en file ou en cours (efface aussi un échec). Sans effet sur un titre
    /// déjà terminé : utiliser [`Store::remove`].
    pub fn cancel(&self, id: &VideoId) {
        let changed = {
            let mut st = self.inner.state.lock();
            match st.statuses.get(id) {
                Some(DownloadStatus::EnFile) => {
                    st.queue.retain(|t| &t.video_id != id);
                    st.statuses.remove(id);
                    true
                }
                Some(DownloadStatus::EnCours { .. }) => {
                    st.cancelled.insert(id.clone());
                    false
                }
                Some(DownloadStatus::Échec(_)) => {
                    st.statuses.remove(id);
                    true
                }
                _ => false,
            }
        };
        if changed {
            self.inner.store.bump();
        }
    }

    /// `None` : titre inconnu du téléchargeur et non téléchargé.
    pub fn status(&self, id: &VideoId) -> Option<DownloadStatus> {
        if let Some(s) = self.inner.state.lock().statuses.get(id) {
            return Some(s.clone());
        }
        self.inner.store.is_downloaded(id).then_some(DownloadStatus::Terminé)
    }

    /// Titres en file, en cours ou en échec, avec leur statut (ordre : en cours, en file,
    /// échecs ; puis par titre). Les titres terminés sont dans [`Store::list`].
    pub fn active(&self) -> Vec<(Track, DownloadStatus)> {
        let st = self.inner.state.lock();
        let mut v: Vec<(Track, DownloadStatus)> = st
            .statuses
            .iter()
            .filter(|(_, s)| !matches!(s, DownloadStatus::Terminé))
            .filter_map(|(id, s)| st.tracks.get(id).map(|t| (t.clone(), s.clone())))
            .collect();
        let rank = |s: &DownloadStatus| match s {
            DownloadStatus::EnCours { .. } => 0,
            DownloadStatus::EnFile => 1,
            _ => 2,
        };
        v.sort_by(|a, b| rank(&a.1).cmp(&rank(&b.1)).then_with(|| a.0.title.cmp(&b.0.title)));
        v
    }

    /// Titres en file ou en cours (hors terminés et échecs).
    pub fn pending(&self) -> usize {
        self.inner
            .state
            .lock()
            .statuses
            .values()
            .filter(|s| matches!(s, DownloadStatus::EnFile | DownloadStatus::EnCours { .. }))
            .count()
    }

    /// Voir [`Store::generation`] : change à chaque évolution d'un statut ou de l'index.
    pub fn generation(&self) -> u64 {
        self.inner.store.generation()
    }
}

impl Drop for Downloader {
    fn drop(&mut self) {
        self.inner.state.lock().shutdown = true;
        self.inner.cv.notify_all();
    }
}

impl Inner {
    fn worker(&self) {
        loop {
            let track = {
                let mut st = self.state.lock();
                loop {
                    if st.shutdown {
                        return;
                    }
                    if let Some(t) = st.queue.pop_front() {
                        st.statuses.insert(t.video_id.clone(), DownloadStatus::EnCours { octets: 0, total: 0 });
                        break t;
                    }
                    self.cv.wait(&mut st);
                }
            };
            self.store.bump();
            let result = self.download(&track);
            let id = track.video_id.clone();
            let mut was_cancelled = {
                let mut st = self.state.lock();
                let c = st.cancelled.remove(&id);
                match &result {
                    Ok(()) if !c => {
                        st.statuses.insert(id.clone(), DownloadStatus::Terminé);
                        st.tracks.remove(&id);
                    }
                    Err(e) if !c && e.downcast_ref::<Cancelled>().is_none() => {
                        log::warn!("hors ligne : échec du téléchargement de {} : {e:#}", id.0);
                        st.statuses.insert(id.clone(), DownloadStatus::Échec(format!("{e:#}")));
                    }
                    _ => {
                        st.statuses.remove(&id);
                    }
                }
                c
            };
            // Annulé alors que tout était fini : on ne garde pas le titre.
            if was_cancelled && result.is_ok() {
                self.store.remove(&id);
                was_cancelled = false;
            }
            let _ = was_cancelled;
            self.store.bump();
        }
    }

    fn is_cancelled(&self, id: &VideoId) -> bool {
        let st = self.state.lock();
        st.cancelled.contains(id) || st.shutdown
    }

    fn set_progress(&self, id: &VideoId, octets: u64, total: u64) {
        self.state.lock().statuses.insert(id.clone(), DownloadStatus::EnCours { octets, total });
        self.store.bump();
    }

    fn download(&self, track: &Track) -> Result<()> {
        let id = &track.video_id;
        let part = self.store.part_path(id).ok_or_else(|| anyhow!("identifiant de titre invalide"))?;
        let info = (self.resolver)(id).context("résolution du flux audio")?;
        if self.is_cancelled(id) {
            return Err(Cancelled.into());
        }
        let result = self.fetch_all(id, info, &part);
        if result.is_err() {
            let _ = fs::remove_file(&part);
            return result;
        }
        if self.is_cancelled(id) {
            let _ = fs::remove_file(&part);
            return Err(Cancelled.into());
        }
        let cover = self.fetch_cover(track);
        self.store.commit(track, &part, cover.as_deref()).map_err(|e| {
            let _ = fs::remove_file(&part);
            e
        })?;
        Ok(())
    }

    /// Télécharge tout le flux dans `part`, bloc par bloc.
    fn fetch_all(&self, id: &VideoId, mut info: StreamInfo, part: &Path) -> Result<()> {
        let total = info.content_length;
        if total == 0 {
            bail!("taille du flux inconnue");
        }
        let mut file = File::create(part).context("création du fichier temporaire")?;
        let (mut pos, mut query_range, mut refreshes, mut attempts) = (0u64, false, 0u32, 0u32);
        self.set_progress(id, 0, total);
        while pos < total {
            if self.is_cancelled(id) {
                return Err(Cancelled.into());
            }
            let end = (pos + BLOCK_SIZE - 1).min(total - 1);
            match fetch_block(&self.http, &info.url, pos, end, query_range) {
                Ok(data) if data.is_empty() => bail!("bloc audio vide à l'offset {pos}"),
                Ok(data) => {
                    file.write_all(&data).context("écriture du fichier audio")?;
                    pos += data.len() as u64;
                    attempts = 0;
                    self.set_progress(id, pos, total);
                    if !self.opts.block_delay.is_zero() {
                        std::thread::sleep(self.opts.block_delay);
                    }
                }
                Err(FetchError::RangeIgnored) if !query_range => query_range = true,
                Err(FetchError::RangeIgnored) => bail!("le serveur ignore les plages demandées"),
                Err(FetchError::Expired) if refreshes < 2 => {
                    refreshes += 1;
                    log::info!("hors ligne : URL expirée pour {}, nouvelle résolution", id.0);
                    info = (self.resolver)(id).context("nouvelle résolution du flux")?;
                    if info.content_length != 0 && info.content_length != total {
                        bail!("la taille du flux a changé pendant le téléchargement");
                    }
                }
                Err(FetchError::Expired) => bail!("URL audio refusée (403) même après re-résolution"),
                Err(FetchError::Other(e)) => {
                    attempts += 1;
                    if attempts >= 3 {
                        return Err(e);
                    }
                    log::warn!("hors ligne : {e:#} (nouvel essai {attempts})");
                    std::thread::sleep(self.opts.retry_delay);
                }
            }
        }
        file.flush().context("écriture du fichier audio")?;
        file.sync_all().ok();
        Ok(())
    }

    /// Pochette en meilleur effort : un échec n'empêche pas le téléchargement du titre.
    fn fetch_cover(&self, track: &Track) -> Option<Vec<u8>> {
        let thumb = best_thumbnail(&track.thumbnails, 226)?;
        let resp = match self.http.get(&thumb.url).send() {
            Ok(r) if r.status().is_success() => r,
            Ok(r) => {
                log::info!("hors ligne : pochette de {} refusée (HTTP {})", track.video_id.0, r.status());
                return None;
            }
            Err(e) => {
                log::info!("hors ligne : pochette de {} indisponible : {}", track.video_id.0, e.without_url());
                return None;
            }
        };
        let mut buf = Vec::new();
        resp.take(MAX_COVER_BYTES + 1).read_to_end(&mut buf).ok()?;
        (!buf.is_empty() && buf.len() as u64 <= MAX_COVER_BYTES).then_some(buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Thumbnail;
    use crate::offline::store::test_dir;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Instant;

    fn data(n: usize) -> Arc<Vec<u8>> {
        Arc::new((0..n).map(|i| (i * 31 % 251) as u8).collect())
    }

    fn track(id: &str) -> Track {
        Track { video_id: VideoId(id.into()), title: format!("T {id}"), ..Default::default() }
    }

    fn resolver_for(port: u16, path: &'static str, len: usize) -> StreamResolver {
        Arc::new(move |_| {
            Ok(StreamInfo {
                url: format!("http://127.0.0.1:{port}{path}"),
                content_length: len as u64,
                ..Default::default()
            })
        })
    }

    fn wait_for(what: &str, mut cond: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !cond() {
            assert!(Instant::now() < deadline, "délai dépassé : {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn part_files(dir: &Path) -> Vec<String> {
        fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".part"))
            .collect()
    }

    /// Serveur qui répond 200 avec `body` à toute requête (pochettes).
    fn serve_plain(body: &'static [u8]) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for s in listener.incoming().flatten() {
                std::thread::spawn(move || {
                    let mut s = s;
                    let mut r = BufReader::new(s.try_clone().unwrap());
                    loop {
                        let mut h = String::new();
                        if r.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() {
                            break;
                        }
                    }
                    let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                    let _ = s.write_all(head.as_bytes());
                    let _ = s.write_all(body);
                });
            }
        });
        port
    }

    #[test]
    fn downloads_full_file_with_cover() {
        let dir = test_dir("dl-full");
        let store = Store::open(&dir).unwrap();
        let bytes = data(BLOCK_SIZE as usize * 2 + 777);
        let port = crate::player::http::tests::serve(Arc::clone(&bytes), Arc::new(AtomicUsize::new(0)));
        let cover_port = serve_plain(b"JPEGDATA");
        let dl = Downloader::new(Arc::clone(&store), resolver_for(port, "/new", bytes.len())).unwrap();

        let mut t = track("vid1");
        t.thumbnails = vec![Thumbnail { url: format!("http://127.0.0.1:{cover_port}/c.jpg"), width: 300, height: 300 }];
        let g0 = dl.generation();
        dl.enqueue(t.clone());
        assert!(dl.status(&t.video_id).is_some());
        wait_for("terminé", || dl.status(&t.video_id) == Some(DownloadStatus::Terminé));

        assert!(dl.generation() > g0);
        assert_eq!(fs::read(dir.join("vid1.m4a")).unwrap(), *bytes);
        assert_eq!(fs::read(store.cover_path(&t.video_id).unwrap()).unwrap(), b"JPEGDATA");
        assert!(part_files(&dir).is_empty());
        assert!(store.is_downloaded(&t.video_id) && store.total_size() == bytes.len() as u64);
        assert_eq!(store.list()[0].track, t);
        // Déjà téléchargé : un nouvel enqueue ne relance rien.
        dl.enqueue(t.clone());
        assert_eq!(dl.pending(), 0);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn expired_url_is_re_resolved() {
        let dir = test_dir("dl-403");
        let store = Store::open(&dir).unwrap();
        let bytes = data(BLOCK_SIZE as usize + 10);
        let port = crate::player::http::tests::serve(Arc::clone(&bytes), Arc::new(AtomicUsize::new(0)));
        let calls = Arc::new(AtomicUsize::new(0));
        let c = Arc::clone(&calls);
        let len = bytes.len() as u64;
        let resolver: StreamResolver = Arc::new(move |_| {
            let path = if c.fetch_add(1, Ordering::SeqCst) == 0 { "/old" } else { "/new" };
            Ok(StreamInfo { url: format!("http://127.0.0.1:{port}{path}"), content_length: len, ..Default::default() })
        });
        let dl = Downloader::new(Arc::clone(&store), resolver).unwrap();
        dl.enqueue(track("vid2"));
        wait_for("terminé", || dl.status(&VideoId("vid2".into())) == Some(DownloadStatus::Terminé));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(fs::read(dir.join("vid2.m4a")).unwrap(), *bytes);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn persistent_403_fails_and_leaves_no_part() {
        let dir = test_dir("dl-fail");
        let store = Store::open(&dir).unwrap();
        let bytes = data(1000);
        let port = crate::player::http::tests::serve(Arc::clone(&bytes), Arc::new(AtomicUsize::new(0)));
        let dl = Downloader::new(Arc::clone(&store), resolver_for(port, "/old", bytes.len())).unwrap();
        let id = VideoId("vid3".into());
        dl.enqueue(track("vid3"));
        wait_for("échec", || matches!(dl.status(&id), Some(DownloadStatus::Échec(_))));
        let Some(DownloadStatus::Échec(msg)) = dl.status(&id) else { unreachable!() };
        assert!(!msg.contains("http://") && !msg.contains("127.0.0.1"), "URL dans le message : {msg}");
        assert!(part_files(&dir).is_empty());
        assert!(!store.is_downloaded(&id) && !dir.join("vid3.m4a").exists());
        // L'échec peut être effacé, ou relancé.
        dl.cancel(&id);
        assert_eq!(dl.status(&id), None);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn resolver_failure_is_reported() {
        let dir = test_dir("dl-resolve");
        let store = Store::open(&dir).unwrap();
        let resolver: StreamResolver = Arc::new(|_| Err(anyhow!("pas de réseau")));
        let dl = Downloader::new(store, resolver).unwrap();
        let id = VideoId("vid4".into());
        dl.enqueue(track("vid4"));
        wait_for("échec", || matches!(dl.status(&id), Some(DownloadStatus::Échec(_))));
        assert!(part_files(&dir).is_empty());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn cancel_in_progress_removes_part_file() {
        let dir = test_dir("dl-cancel");
        let store = Store::open(&dir).unwrap();
        let bytes = data(BLOCK_SIZE as usize * 8);
        let port = crate::player::http::tests::serve(Arc::clone(&bytes), Arc::new(AtomicUsize::new(0)));
        let opts = Options { block_delay: Duration::from_millis(150), ..Options::default() };
        let dl = Downloader::with_options(Arc::clone(&store), resolver_for(port, "/new", bytes.len()), opts).unwrap();
        let id = VideoId("vid5".into());
        dl.enqueue(track("vid5"));
        wait_for("en cours", || matches!(dl.status(&id), Some(DownloadStatus::EnCours { octets, .. }) if octets > 0));
        assert!(dir.join("vid5.m4a.part").exists());
        dl.cancel(&id);
        wait_for("annulé", || dl.status(&id).is_none());
        wait_for("part supprimé", || part_files(&dir).is_empty());
        assert!(!store.is_downloaded(&id) && !dir.join("vid5.m4a").exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn cancel_queued_track_and_limit_concurrency() {
        let dir = test_dir("dl-queue");
        let store = Store::open(&dir).unwrap();
        let bytes = data(2000);
        let port = crate::player::http::tests::serve(Arc::clone(&bytes), Arc::new(AtomicUsize::new(0)));
        let (active, peak) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (a, p) = (Arc::clone(&active), Arc::clone(&peak));
        let len = bytes.len() as u64;
        let resolver: StreamResolver = Arc::new(move |_| {
            let now = a.fetch_add(1, Ordering::SeqCst) + 1;
            p.fetch_max(now, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(250));
            a.fetch_sub(1, Ordering::SeqCst);
            Ok(StreamInfo { url: format!("http://127.0.0.1:{port}/new"), content_length: len, ..Default::default() })
        });
        let dl = Downloader::new(Arc::clone(&store), resolver).unwrap();
        let ids = ["q1", "q2", "q3", "q4", "q5"];
        dl.enqueue_many(ids.iter().map(|i| track(i)).collect());
        dl.cancel(&VideoId("q5".into()));
        assert_eq!(dl.status(&VideoId("q5".into())), None);
        assert_eq!(dl.status(&VideoId("q4".into())), Some(DownloadStatus::EnFile));
        for i in &ids[..4] {
            wait_for(i, || dl.status(&VideoId((*i).into())) == Some(DownloadStatus::Terminé));
        }
        assert_eq!(peak.load(Ordering::SeqCst), MAX_CONCURRENT);
        assert!(!store.is_downloaded(&VideoId("q5".into())));
        assert_eq!(store.list().len(), 4);
        let _ = fs::remove_dir_all(dir);
    }

    /// Vérification manuelle : télécharge réellement un titre court depuis YouTube.
    ///
    /// ```text
    /// set YTM_TEST_VIDEO=jNQXAC9IVRw
    /// cargo test --release offline::downloader::tests::real_download -- --ignored --nocapture
    /// ```
    #[test]
    #[ignore = "accès réseau réel ; YTM_TEST_VIDEO=<videoId court> (défaut : jNQXAC9IVRw)"]
    fn real_download() {
        let vid = std::env::var("YTM_TEST_VIDEO").unwrap_or_else(|_| "jNQXAC9IVRw".into());
        let dir = test_dir("dl-real");
        let store = Store::open(&dir).unwrap();
        let api = Arc::new(crate::api::Client::new(None).unwrap());
        let resolver: StreamResolver = Arc::new(move |id| api.stream_info(id));
        let dl = Downloader::new(Arc::clone(&store), resolver).unwrap();
        let id = VideoId(vid.clone());
        dl.enqueue(track(&vid));
        let deadline = Instant::now() + Duration::from_secs(180);
        loop {
            match dl.status(&id) {
                Some(DownloadStatus::Terminé) => break,
                Some(DownloadStatus::Échec(m)) => panic!("échec : {m}"),
                s => {
                    assert!(Instant::now() < deadline, "trop long : {s:?}");
                    std::thread::sleep(Duration::from_millis(500));
                }
            }
        }
        let path = store.local_path(&id).unwrap();
        let size = fs::metadata(&path).unwrap().len();
        println!("téléchargé : {} ({size} octets)", path.display());
        assert!(size > 10_000);
        assert!(part_files(&dir).is_empty());
        let _ = fs::remove_dir_all(dir);
    }
}
