//! Source symphonia seekable au-dessus de requêtes HTTP `Range` par blocs.
//!
//! * Jamais de requête sans plage (YouTube bride le débit) : chaque requête demande
//!   au plus [`BLOCK_SIZE`] octets (≪ 10 Mo).
//! * Mémoire bornée : un bloc courant + au plus un bloc lu en avance.
//! * Lecture en avance : dès qu'un bloc est entamé, le suivant est demandé par un
//!   thread secondaire.
//! * URL expirée (HTTP 403) : le `refresh` fourni (re-résolution) donne une nouvelle
//!   URL et la requête est rejouée.

use std::io::{self, Read, Seek, SeekFrom};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, Result};
use crossbeam_channel::Receiver;
use reqwest::blocking::Client;
use symphonia::core::io::MediaSource;

use crate::model::StreamInfo;

/// Taille d'un bloc demandé au serveur.
pub const BLOCK_SIZE: u64 = 512 * 1024;

/// Fournit une URL fraîche (re-résolution du flux) quand l'actuelle a expiré.
pub type Refresh = Arc<dyn Fn() -> Result<StreamInfo> + Send + Sync>;

#[derive(Debug)]
pub(crate) enum FetchError {
    /// HTTP 403/410 : URL expirée.
    Expired,
    /// HTTP 200 au lieu de 206 : le serveur ignore l'en-tête `Range`.
    RangeIgnored,
    Other(anyhow::Error),
}

impl From<anyhow::Error> for FetchError {
    fn from(e: anyhow::Error) -> Self {
        FetchError::Other(e)
    }
}

/// Génère l'URL pour une plage quand le serveur ignore l'en-tête `Range`.
fn with_query_range(url: &str, start: u64, end: u64) -> String {
    let sep = if url.contains('?') { '&' } else { '?' };
    format!("{url}{sep}range={start}-{end}")
}

/// Télécharge `[start, end]` (bornes incluses). `query_range` : utilise `&range=`.
pub(crate) fn fetch_block(
    client: &Client,
    url: &str,
    start: u64,
    end: u64,
    query_range: bool,
) -> Result<Vec<u8>, FetchError> {
    let want = (end - start + 1) as usize;
    let mut req = if query_range {
        client.get(with_query_range(url, start, end))
    } else {
        client.get(url).header("Range", format!("bytes={start}-{end}"))
    };
    req = req.header("Accept", "*/*");
    let resp = req.send().map_err(|e| FetchError::Other(anyhow!("requête audio : {}", e.without_url())))?;
    let status = resp.status();
    if status.as_u16() == 403 || status.as_u16() == 410 {
        let c = url.split(['?', '&']).find(|p| p.starts_with("c=")).unwrap_or("c=?");
        log::warn!("lecteur : HTTP {status} sur {start}-{end} (query_range={query_range}, {c})");
        return Err(FetchError::Expired);
    }
    if !status.is_success() {
        return Err(FetchError::Other(anyhow!("serveur audio : HTTP {status}")));
    }
    if !query_range && status.as_u16() == 200 && resp.content_length().is_some_and(|l| l > want as u64) {
        return Err(FetchError::RangeIgnored);
    }
    // `take` : même si le serveur ignore la plage et renvoie tout, on ne garde que `want`.
    let mut buf = Vec::with_capacity(want);
    resp.take(want as u64)
        .read_to_end(&mut buf)
        .map_err(|e| FetchError::Other(anyhow!("lecture audio : {e}")))?;
    Ok(buf)
}

struct Prefetch {
    start: u64,
    rx: Receiver<Result<Vec<u8>, FetchError>>,
}

/// `MediaSource` HTTP par plages. Voir la documentation du module.
pub struct HttpRangeSource {
    client: Client,
    url: String,
    len: u64,
    pos: u64,
    block_start: u64,
    block: Vec<u8>,
    prefetch: Option<Prefetch>,
    refresh: Refresh,
    /// Le serveur ignore l'en-tête `Range` : passer par `&range=`.
    query_range: bool,
}

impl HttpRangeSource {
    pub fn new(info: &StreamInfo, refresh: Refresh) -> Result<Self> {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .build()?;
        let len = info.content_length;
        if len == 0 {
            return Err(anyhow!("taille du flux inconnue (content_length = 0)"));
        }
        Ok(HttpRangeSource {
            client,
            url: info.url.clone(),
            len,
            pos: 0,
            block_start: 0,
            block: Vec::new(),
            prefetch: None,
            refresh,
            query_range: false,
        })
    }

    fn block_end(&self) -> u64 {
        self.block_start + self.block.len() as u64
    }

    fn block_range(&self, start: u64) -> (u64, u64) {
        (start, (start + BLOCK_SIZE - 1).min(self.len - 1))
    }

    /// Lance la lecture en avance du bloc qui suit le bloc courant.
    fn start_prefetch(&mut self) {
        let next = self.block_end();
        if self.prefetch.is_some() || next >= self.len {
            return;
        }
        let (start, end) = self.block_range(next);
        let (tx, rx) = crossbeam_channel::bounded(1);
        let client = self.client.clone();
        let url = self.url.clone();
        let query_range = self.query_range;
        let spawned = std::thread::Builder::new().name("audio-prefetch".into()).spawn(move || {
            let _ = tx.send(fetch_block(&client, &url, start, end, query_range));
        });
        if spawned.is_ok() {
            self.prefetch = Some(Prefetch { start, rx });
        }
    }

    /// Charge le bloc contenant `self.pos` (depuis le prefetch si possible).
    fn load_block(&mut self) -> Result<()> {
        let start = self.pos - self.pos % BLOCK_SIZE;
        let data = match self.prefetch.take() {
            Some(p) if p.start == start => match p.rx.recv() {
                Ok(Ok(d)) if !d.is_empty() => Some(d),
                // Échec du prefetch (dont 403) : on retente en direct ci-dessous.
                _ => None,
            },
            // Prefetch obsolète (seek) : abandonné, son thread finira seul.
            _ => None,
        };
        let data = match data {
            Some(d) => d,
            None => self.fetch_with_retry(start)?,
        };
        if data.is_empty() {
            return Err(anyhow!("bloc audio vide à l'offset {start}"));
        }
        self.block_start = start;
        self.block = data;
        self.start_prefetch();
        Ok(())
    }

    fn fetch_with_retry(&mut self, start: u64) -> Result<Vec<u8>> {
        let (s, e) = self.block_range(start);
        let mut refreshed = false;
        let mut attempts = 0;
        loop {
            match fetch_block(&self.client, &self.url, s, e, self.query_range) {
                Ok(d) => {
                    // Réponse plus courte que demandé alors que ce n'est pas la fin :
                    // normal sur un flux qui coupe, on redemandera la suite.
                    return Ok(d);
                }
                Err(FetchError::RangeIgnored) if !self.query_range => {
                    log::info!("lecteur : en-tête Range ignoré, passage à &range=");
                    self.query_range = true;
                }
                Err(FetchError::RangeIgnored) => {
                    return Err(anyhow!("le serveur ignore les plages demandées"))
                }
                Err(FetchError::Expired) if !refreshed => {
                    refreshed = true;
                    log::info!("lecteur : URL audio expirée, nouvelle résolution");
                    let info = (self.refresh)()?;
                    self.url = info.url;
                    if info.content_length > 0 {
                        self.len = info.content_length;
                    }
                }
                Err(FetchError::Expired) => {
                    return Err(anyhow!("URL audio refusée (403) même après re-résolution"))
                }
                Err(FetchError::Other(err)) => {
                    attempts += 1;
                    if attempts >= 3 {
                        return Err(err);
                    }
                    log::warn!("lecteur : {err:#} (nouvel essai {attempts})");
                    std::thread::sleep(Duration::from_millis(300 * attempts));
                }
            }
        }
    }
}

impl Read for HttpRangeSource {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() || self.pos >= self.len {
            return Ok(0);
        }
        if self.pos < self.block_start || self.pos >= self.block_end() {
            self.load_block().map_err(|e| io::Error::other(format!("{e:#}")))?;
        }
        let off = (self.pos - self.block_start) as usize;
        if off >= self.block.len() {
            // Bloc plus court que prévu et on est après sa fin : recharger depuis `pos`.
            return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
        }
        let n = out.len().min(self.block.len() - off);
        out[..n].copy_from_slice(&self.block[off..off + n]);
        self.pos += n as u64;
        // Dès qu'on avance dans un bloc, on prépare le suivant.
        if self.prefetch.is_none() && self.pos - self.block_start >= self.block.len() as u64 / 4 {
            self.start_prefetch();
        }
        Ok(n)
    }
}

impl Seek for HttpRangeSource {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let new = match to {
            SeekFrom::Start(p) => p as i128,
            SeekFrom::Current(d) => self.pos as i128 + d as i128,
            SeekFrom::End(d) => self.len as i128 + d as i128,
        };
        if new < 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "seek avant le début"));
        }
        self.pos = (new as u64).min(self.len);
        Ok(self.pos)
    }
}

impl MediaSource for HttpRangeSource {
    fn is_seekable(&self) -> bool {
        true
    }

    fn byte_len(&self) -> Option<u64> {
        Some(self.len)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn bind() -> TcpListener {
        // Ports réservés à l'agent si disponibles, sinon éphémère.
        if let Ok(base) = std::env::var("HANGAR_PORT_BASE") {
            if let Ok(base) = base.parse::<u16>() {
                for p in base..base + 20 {
                    if let Ok(l) = TcpListener::bind(("127.0.0.1", p)) {
                        return l;
                    }
                }
            }
        }
        TcpListener::bind("127.0.0.1:0").unwrap()
    }

    /// Mini serveur : `data` servi par plages ; renvoie 403 tant que le chemin est
    /// `/old` ; compte les requêtes ; refuse toute requête sans `Range`.
    pub(crate) fn serve(data: Arc<Vec<u8>>, hits: Arc<AtomicUsize>) -> u16 {
        let listener = bind();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let data = Arc::clone(&data);
                let hits = Arc::clone(&hits);
                std::thread::spawn(move || {
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    let path = line.split_whitespace().nth(1).unwrap_or("/").to_string();
                    let mut range = None;
                    loop {
                        let mut h = String::new();
                        if reader.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() {
                            break;
                        }
                        if let Some(v) = h.to_ascii_lowercase().strip_prefix("range: bytes=") {
                            let (a, b) = v.trim().split_once('-').unwrap();
                            range = Some((a.parse::<usize>().unwrap(), b.parse::<usize>().unwrap()));
                        }
                    }
                    hits.fetch_add(1, Ordering::SeqCst);
                    if path.starts_with("/old") {
                        let _ = stream.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                        return;
                    }
                    let Some((a, b)) = range else {
                        let _ = stream.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                        return;
                    };
                    let b = b.min(data.len() - 1);
                    let body = &data[a..=b];
                    let head = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {a}-{b}/{}\r\nConnection: close\r\n\r\n",
                        body.len(),
                        data.len()
                    );
                    let _ = stream.write_all(head.as_bytes());
                    let _ = stream.write_all(body);
                });
            }
        });
        port
    }

    fn sample_data(n: usize) -> Arc<Vec<u8>> {
        Arc::new((0..n).map(|i| (i * 31 % 251) as u8).collect())
    }

    fn info(port: u16, path: &str, len: usize) -> StreamInfo {
        StreamInfo {
            url: format!("http://127.0.0.1:{port}{path}"),
            content_length: len as u64,
            ..Default::default()
        }
    }

    fn no_refresh() -> Refresh {
        Arc::new(|| Err(anyhow!("pas de re-résolution attendue")))
    }

    #[test]
    fn reads_whole_file_sequentially_across_blocks() {
        let data = sample_data(BLOCK_SIZE as usize * 2 + 12_345);
        let hits = Arc::new(AtomicUsize::new(0));
        let port = serve(Arc::clone(&data), Arc::clone(&hits));
        let mut src = HttpRangeSource::new(&info(port, "/a", data.len()), no_refresh()).unwrap();
        let mut got = Vec::new();
        src.read_to_end(&mut got).unwrap();
        assert_eq!(got.len(), data.len());
        assert!(got == *data);
        assert!(src.is_seekable());
        assert_eq!(src.byte_len(), Some(data.len() as u64));
    }

    #[test]
    fn seek_then_read_returns_right_bytes() {
        let data = sample_data(BLOCK_SIZE as usize * 3);
        let hits = Arc::new(AtomicUsize::new(0));
        let port = serve(Arc::clone(&data), hits);
        let mut src = HttpRangeSource::new(&info(port, "/a", data.len()), no_refresh()).unwrap();
        let mut buf = [0u8; 100];
        src.seek(SeekFrom::Start(BLOCK_SIZE * 2 + 7)).unwrap();
        src.read_exact(&mut buf).unwrap();
        assert_eq!(&buf[..], &data[(BLOCK_SIZE * 2 + 7) as usize..][..100]);
        src.seek(SeekFrom::End(-50)).unwrap();
        let mut tail = Vec::new();
        src.read_to_end(&mut tail).unwrap();
        assert_eq!(&tail[..], &data[data.len() - 50..]);
        src.seek(SeekFrom::Start(3)).unwrap();
        src.read_exact(&mut buf).unwrap();
        assert_eq!(&buf[..], &data[3..103]);
        assert!(src.seek(SeekFrom::Current(-1_000_000_000)).is_err());
    }

    #[test]
    fn expired_url_is_re_resolved_on_403() {
        let data = sample_data(10_000);
        let hits = Arc::new(AtomicUsize::new(0));
        let port = serve(Arc::clone(&data), hits);
        let calls = Arc::new(AtomicUsize::new(0));
        let c = Arc::clone(&calls);
        let fresh = info(port, "/new", data.len());
        let refresh: Refresh = Arc::new(move || {
            c.fetch_add(1, Ordering::SeqCst);
            Ok(fresh.clone())
        });
        let mut src = HttpRangeSource::new(&info(port, "/old", data.len()), refresh).unwrap();
        let mut got = Vec::new();
        src.read_to_end(&mut got).unwrap();
        assert!(got == *data);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn persistent_403_is_an_error() {
        let data = sample_data(1000);
        let hits = Arc::new(AtomicUsize::new(0));
        let port = serve(Arc::clone(&data), hits);
        let still_old = info(port, "/old2", data.len());
        let refresh: Refresh = Arc::new(move || Ok(still_old.clone()));
        let mut src = HttpRangeSource::new(&info(port, "/old", data.len()), refresh).unwrap();
        let mut buf = [0u8; 10];
        assert!(src.read(&mut buf).is_err());
    }

    #[test]
    fn unknown_length_is_rejected() {
        let i = StreamInfo { url: "http://x".into(), content_length: 0, ..Default::default() };
        assert!(HttpRangeSource::new(&i, no_refresh()).is_err());
    }

    #[test]
    fn query_range_url_building() {
        assert_eq!(with_query_range("http://a/b?x=1", 0, 9), "http://a/b?x=1&range=0-9");
        assert_eq!(with_query_range("http://a/b", 5, 9), "http://a/b?range=5-9");
    }
}
