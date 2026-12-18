//! Une « session » = la lecture d'un titre à partir d'une position : un thread
//! résout le flux, lit en HTTP par plages, décode l'AAC avec symphonia et pousse
//! du PCM `f32` entrelacé dans un channel borné (≈ 3 s d'avance, donc mémoire
//! bornée). [`PcmSource`] est la `rodio::Source` qui consomme ce channel.

use std::fs::File;
use std::num::NonZero;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use crossbeam_channel::{Receiver, Sender, SendTimeoutError, TryRecvError};
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, SeekMode, SeekTo, TrackType};
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::Time;

use super::http::{HttpRangeSource, Refresh};
use super::StreamResolver;
use crate::model::VideoId;

/// Nombre de paquets décodés (≈ 1024 trames chacun) gardés d'avance (~3 s à 44,1 kHz).
const PCM_CHANNEL_CAPACITY: usize = 128;

/// État partagé entre la source rodio, le thread de décodage et le thread audio.
#[derive(Default)]
pub struct Shared {
    /// Nombre d'échantillons (tous canaux confondus) réellement joués.
    pub played: AtomicU64,
    /// La source a épuisé tout le PCM (fin de piste ou erreur).
    pub ended: AtomicBool,
    /// Demande d'arrêt du thread de décodage.
    pub stop: AtomicBool,
}

/// Événements de session vers le thread audio.
pub enum SessionEvent {
    /// Premier PCM décodé : format connu, la lecture peut commencer.
    Ready { id: u64, rate: u32, channels: u16, duration: Option<f64> },
    /// Échec (résolution, réseau, décodage).
    Failed { id: u64, message: String },
}

/// Source rodio alimentée par le PCM décodé.
pub struct PcmSource {
    rx: Receiver<Vec<f32>>,
    cur: Vec<f32>,
    idx: usize,
    shared: Arc<Shared>,
    rate: NonZero<u32>,
    channels: NonZero<u16>,
}

impl PcmSource {
    pub fn new(rx: Receiver<Vec<f32>>, shared: Arc<Shared>, rate: u32, channels: u16) -> Option<Self> {
        Some(PcmSource {
            rx,
            cur: Vec::new(),
            idx: 0,
            shared,
            rate: NonZero::new(rate)?,
            channels: NonZero::new(channels)?,
        })
    }
}

impl Iterator for PcmSource {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        while self.idx >= self.cur.len() {
            match self.rx.try_recv() {
                Ok(chunk) => {
                    self.cur = chunk;
                    self.idx = 0;
                }
                // Sous-alimentation (réseau lent) : silence, sans compter la position.
                Err(TryRecvError::Empty) => return Some(0.0),
                Err(TryRecvError::Disconnected) => {
                    self.shared.ended.store(true, Ordering::Release);
                    return None;
                }
            }
        }
        let s = self.cur[self.idx];
        self.idx += 1;
        self.shared.played.fetch_add(1, Ordering::Relaxed);
        Some(s)
    }
}

impl rodio::Source for PcmSource {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> rodio::ChannelCount {
        self.channels
    }

    fn sample_rate(&self) -> rodio::SampleRate {
        self.rate
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

/// Session en cours côté thread audio.
pub struct ActiveSession {
    pub id: u64,
    pub shared: Arc<Shared>,
    /// Position de départ (secondes) de cette session (seek).
    pub start_secs: f64,
    /// Récepteur PCM, tant que la source rodio n'est pas créée.
    pub pcm_rx: Option<Receiver<Vec<f32>>>,
    /// `(rate, channels)` une fois `Ready`.
    pub format: Option<(u32, u16)>,
    pub duration: Option<f64>,
    pub player: Option<rodio::Player>,
}

impl ActiveSession {
    /// Position de lecture en secondes.
    pub fn position_secs(&self) -> f64 {
        match self.format {
            Some((rate, ch)) => {
                let samples = self.shared.played.load(Ordering::Relaxed) as f64;
                self.start_secs + samples / (f64::from(rate) * f64::from(ch))
            }
            None => self.start_secs,
        }
    }

    /// Arrête le décodage ; la source rodio est détruite avec le `Player`.
    pub fn stop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        if let Some(p) = self.player.take() {
            p.stop();
        }
    }
}

impl Drop for ActiveSession {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Démarre le thread de la session `id` pour `video_id`, à `start_secs`.
pub fn spawn(
    id: u64,
    video_id: VideoId,
    start_secs: f64,
    resolver: StreamResolver,
    events: Sender<SessionEvent>,
) -> Result<ActiveSession> {
    let shared = Arc::new(Shared::default());
    // Titre téléchargé : fichier local, aucune résolution réseau.
    let local = crate::offline::local_path(&video_id);
    let (pcm_tx, pcm_rx) = crossbeam_channel::bounded::<Vec<f32>>(PCM_CHANNEL_CAPACITY);
    let thread_shared = Arc::clone(&shared);
    std::thread::Builder::new()
        .name("audio-decode".into())
        .spawn(move || {
            let result = run(id, &video_id, start_secs, local.as_deref(), &resolver, &thread_shared, &events, &pcm_tx);
            if let Err(e) = result {
                if !thread_shared.stop.load(Ordering::Acquire) {
                    log::warn!("lecteur : session {id} en échec : {e:#}");
                    let _ = events.send(SessionEvent::Failed { id, message: format!("{e:#}") });
                }
            }
            // `pcm_tx` abandonné ici : la source rodio se termine une fois le tampon vidé.
        })
        .context("démarrage du thread de décodage")?;
    Ok(ActiveSession {
        id,
        shared,
        start_secs,
        pcm_rx: Some(pcm_rx),
        format: None,
        duration: None,
        player: None,
    })
}

#[allow(clippy::too_many_arguments)]
fn run(
    id: u64,
    video_id: &VideoId,
    start_secs: f64,
    local: Option<&Path>,
    resolver: &StreamResolver,
    shared: &Arc<Shared>,
    events: &Sender<SessionEvent>,
    pcm_tx: &Sender<Vec<f32>>,
) -> Result<()> {
    let mut hint = Hint::new();
    hint.with_extension("m4a");

    // Lecture locale : pas la moindre requête réseau. Si le fichier est illisible
    // (absent, corrompu) et que rien n'a encore été joué, on retombe sur le streaming.
    if let Some(path) = local {
        match File::open(path) {
            Ok(file) => {
                let mut local_hint = Hint::new();
                local_hint.with_extension("m4a").mime_type("audio/mp4");
                let mut started = false;
                match decode_tracked(id, Box::new(file), &local_hint, start_secs, shared, events, pcm_tx, &mut started) {
                    Ok(()) => return Ok(()),
                    Err(e) if started || shared.stop.load(Ordering::Acquire) => return Err(e),
                    Err(e) => log::warn!("lecteur : fichier local illisible pour {}, streaming : {e:#}", video_id.0),
                }
            }
            Err(e) => log::warn!("lecteur : ouverture du fichier local impossible pour {}, streaming : {e}", video_id.0),
        }
    }

    let info = resolver(video_id).context("résolution du flux audio")?;
    if shared.stop.load(Ordering::Acquire) {
        return Ok(());
    }
    let mime = info.mime.split(';').next().unwrap_or("").trim().to_string();
    if !mime.is_empty() {
        hint.mime_type(&mime);
    }

    let (r, vid) = (Arc::clone(resolver), video_id.clone());
    let refresh: Refresh = Arc::new(move || r(&vid));
    let source = HttpRangeSource::new(&info, refresh)?;
    decode(id, Box::new(source), &hint, start_secs, shared, events, pcm_tx)
}

/// Décode `source` jusqu'à la fin (ou l'arrêt). Séparé du réseau pour être réutilisable.
pub fn decode(
    id: u64,
    source: Box<dyn MediaSource>,
    hint: &Hint,
    start_secs: f64,
    shared: &Shared,
    events: &Sender<SessionEvent>,
    pcm_tx: &Sender<Vec<f32>>,
) -> Result<()> {
    decode_tracked(id, source, hint, start_secs, shared, events, pcm_tx, &mut false)
}

/// Comme [`decode`] ; `started` passe à `true` dès que `Ready` a été émis (après quoi un
/// échec ne peut plus être rattrapé par un autre flux).
#[allow(clippy::too_many_arguments)]
fn decode_tracked(
    id: u64,
    source: Box<dyn MediaSource>,
    hint: &Hint,
    start_secs: f64,
    shared: &Shared,
    events: &Sender<SessionEvent>,
    pcm_tx: &Sender<Vec<f32>>,
    started: &mut bool,
) -> Result<()> {
    let mss = MediaSourceStream::new(source, Default::default());
    let mut format = symphonia::default::get_probe()
        .probe(hint, mss, FormatOptions::default(), MetadataOptions::default())
        .context("format audio non reconnu")?;

    let (track_id, params, time_base, duration_ticks, num_frames) = {
        let track = format
            .default_track(TrackType::Audio)
            .or_else(|| format.first_track_known_codec(TrackType::Audio))
            .ok_or_else(|| anyhow!("aucune piste audio"))?;
        let params = track
            .codec_params
            .as_ref()
            .and_then(|p| p.audio())
            .ok_or_else(|| anyhow!("paramètres audio manquants"))?
            .clone();
        (track.id, params, track.time_base, track.duration, track.num_frames)
    };
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(&params, &AudioDecoderOptions::default())
        .context("codec non pris en charge")?;

    let duration = time_base
        .zip(duration_ticks)
        .and_then(|(tb, d)| tb.calc_duration(d))
        .map(|t| t.as_secs_f64())
        .or_else(|| num_frames.zip(params.sample_rate).map(|(n, r)| n as f64 / f64::from(r)))
        .filter(|d| *d > 0.0);

    // Seek : positionnement par le conteneur, puis saut des trames jusqu'à l'instant exact.
    let mut skip_frames: u64 = 0;
    if start_secs > 0.05 {
        let target = match duration {
            Some(d) => start_secs.min((d - 0.1).max(0.0)),
            None => start_secs,
        };
        let time = Time::try_from_secs_f64(target).ok_or_else(|| anyhow!("position invalide"))?;
        let seeked = format
            .seek(SeekMode::Accurate, SeekTo::Time { time, track_id: Some(track_id) })
            .context("positionnement dans le flux")?;
        decoder.reset();
        let ticks = seeked.required_ts.get().saturating_sub(seeked.actual_ts.get()).max(0) as f64;
        if let (Some(tb), Some(rate)) = (time_base, params.sample_rate) {
            skip_frames = (ticks * f64::from(tb.numer.get()) / f64::from(tb.denom.get()) * f64::from(rate)) as u64;
        }
    }

    let mut announced = false;
    let mut samples: Vec<f32> = Vec::new();
    loop {
        if shared.stop.load(Ordering::Acquire) {
            return Ok(());
        }
        let packet = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => return Ok(()),
            Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(SymError::ResetRequired) => return Ok(()),
            Err(e) => return Err(anyhow!(e)).context("lecture du flux"),
        };
        if packet.track_id != track_id {
            continue;
        }
        let buf = match decoder.decode(&packet) {
            Ok(b) => b,
            // Paquet corrompu : on l'ignore et on continue.
            Err(SymError::DecodeError(_)) | Err(SymError::IoError(_)) => continue,
            Err(e) => return Err(anyhow!(e)).context("décodage AAC"),
        };
        let frames = buf.frames();
        if frames == 0 {
            continue;
        }
        let channels = buf.spec().channels().count();
        let rate = buf.spec().rate();
        if skip_frames >= frames as u64 {
            skip_frames -= frames as u64;
            continue;
        }
        samples.clear();
        samples.resize(buf.samples_interleaved(), 0.0);
        buf.copy_to_slice_interleaved(&mut samples);
        if skip_frames > 0 {
            samples.drain(..(skip_frames as usize * channels).min(samples.len()));
            skip_frames = 0;
        }
        if !announced {
            announced = true;
            *started = true;
            let _ = events.send(SessionEvent::Ready {
                id,
                rate,
                channels: u16::try_from(channels).unwrap_or(2),
                duration,
            });
        }
        if !push(pcm_tx, std::mem::take(&mut samples), shared) {
            return Ok(());
        }
    }
}

/// Envoie un bloc de PCM en attendant de la place ; `false` si on doit s'arrêter.
fn push(tx: &Sender<Vec<f32>>, mut chunk: Vec<f32>, shared: &Shared) -> bool {
    loop {
        if shared.stop.load(Ordering::Acquire) {
            return false;
        }
        match tx.send_timeout(chunk, Duration::from_millis(50)) {
            Ok(()) => return true,
            Err(SendTimeoutError::Timeout(c)) => chunk = c,
            Err(SendTimeoutError::Disconnected(_)) => return false,
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn bx(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut v = ((payload.len() + 8) as u32).to_be_bytes().to_vec();
        v.extend_from_slice(kind);
        v.extend_from_slice(payload);
        v
    }

    fn u32s(vals: &[u32]) -> Vec<u8> {
        vals.iter().flat_map(|v| v.to_be_bytes()).collect()
    }

    /// Petit fichier `.m4a` valide (AAC-LC mono 44,1 kHz) fait de `frames` trames de
    /// silence (≈ `frames` × 23 ms), construit à la main : pas de fixture binaire.
    pub(crate) fn tiny_m4a(frames: u32) -> Vec<u8> {
        // Trame AAC-LC mono silencieuse : SCE vide (gain 0, max_sfb 0) puis END.
        let frame = [0u8, 0, 0, 7];
        let mut ftyp = b"M4A ".to_vec();
        ftyp.extend(u32s(&[0]));
        ftyp.extend_from_slice(b"M4A mp42isom");
        let ftyp = bx(b"ftyp", &ftyp);

        let build_moov = |chunk_offset: u32| {
            let dur = frames * 1024;
            let mut mvhd = u32s(&[0, 0, 0, 44100, dur, 0x0001_0000, 0x0100_0000, 0, 0]);
            mvhd.extend(u32s(&[0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000]));
            mvhd.extend(u32s(&[0; 6]));
            mvhd.extend(u32s(&[2]));
            let mut tkhd = u32s(&[3, 0, 0, 1, 0, dur, 0, 0, 0, 0x0100_0000]);
            tkhd.extend(u32s(&[0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000, 0, 0]));
            let mut mdhd = u32s(&[0, 0, 0, 44100, dur]);
            mdhd.extend([0x55, 0xC4, 0, 0]);
            let mut hdlr = u32s(&[0, 0]);
            hdlr.extend_from_slice(b"soun");
            hdlr.extend([0u8; 13]);
            let smhd = u32s(&[0, 0]);
            let dref = {
                let mut p = u32s(&[0, 1]);
                p.extend(bx(b"url ", &u32s(&[1])));
                bx(b"dref", &p)
            };
            let esds = {
                let mut dec = vec![0x40, 0x15, 0, 0, 0];
                dec.extend(u32s(&[0, 0]));
                dec.extend([0x05, 0x02, 0x12, 0x08]);
                let mut es = vec![0, 0, 0];
                es.extend([0x04, dec.len() as u8]);
                es.extend(dec);
                es.extend([0x06, 0x01, 0x02]);
                let mut p = u32s(&[0]);
                p.extend([0x03, es.len() as u8]);
                p.extend(es);
                bx(b"esds", &p)
            };
            let mp4a = {
                let mut p = vec![0u8; 6];
                p.extend([0, 1]);
                p.extend([0u8; 8]);
                p.extend([0, 1, 0, 16, 0, 0, 0, 0]);
                p.extend(u32s(&[44100 << 16]));
                p.extend(esds);
                bx(b"mp4a", &p)
            };
            let mut stsd = u32s(&[0, 1]);
            stsd.extend(mp4a);
            let mut sizes = u32s(&[0, 0, frames]);
            sizes.extend(vec![0u8; 0]);
            for _ in 0..frames {
                sizes.extend(u32s(&[frame.len() as u32]));
            }
            let stbl = [
                bx(b"stsd", &stsd),
                bx(b"stts", &u32s(&[0, 1, frames, 1024])),
                bx(b"stsc", &u32s(&[0, 1, 1, frames, 1])),
                bx(b"stsz", &sizes),
                bx(b"stco", &u32s(&[0, 1, chunk_offset])),
            ]
            .concat();
            let minf = [bx(b"smhd", &smhd), bx(b"dinf", &dref), bx(b"stbl", &stbl)].concat();
            let mdia = [bx(b"mdhd", &mdhd), bx(b"hdlr", &hdlr), bx(b"minf", &minf)].concat();
            let trak = [bx(b"tkhd", &tkhd), bx(b"mdia", &mdia)].concat();
            bx(b"moov", &[bx(b"mvhd", &mvhd), bx(b"trak", &trak)].concat())
        };
        let moov_len = build_moov(0).len();
        let offset = (ftyp.len() + moov_len + 8) as u32;
        let mut out = ftyp;
        out.extend(build_moov(offset));
        out.extend(bx(b"mdat", &frame.repeat(frames as usize)));
        out
    }

    fn temp_file(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("ytm-session-{name}-{}.m4a", std::process::id()));
        std::fs::write(&p, bytes).unwrap();
        p
    }

    fn run_local(local: Option<&Path>, resolver: StreamResolver) -> (Result<()>, Vec<SessionEvent>, usize) {
        let (ev_tx, ev_rx) = crossbeam_channel::unbounded();
        let (pcm_tx, pcm_rx) = crossbeam_channel::bounded(10_000);
        let shared = Arc::new(Shared::default());
        let r = run(1, &VideoId("local1".into()), 0.0, local, &resolver, &shared, &ev_tx, &pcm_tx);
        drop(pcm_tx);
        let samples: usize = pcm_rx.try_iter().map(|c: Vec<f32>| c.len()).sum();
        (r, ev_rx.try_iter().collect(), samples)
    }

    #[test]
    fn local_file_plays_without_any_network_request() {
        let path = temp_file("ok", &tiny_m4a(40));
        // Le résolveur panique : le moindre appel réseau ferait échouer le test.
        let resolver: StreamResolver = Arc::new(|_| panic!("aucune résolution attendue pour un titre local"));
        let (r, events, samples) = run_local(Some(&path), resolver);
        r.unwrap();
        assert!(matches!(events.first(), Some(SessionEvent::Ready { rate: 44100, channels: 1, .. })));
        assert_eq!(samples, 40 * 1024);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn local_file_seek_is_supported() {
        let path = temp_file("seek", &tiny_m4a(200));
        let resolver: StreamResolver = Arc::new(|_| panic!("aucune résolution attendue"));
        let (ev_tx, _ev_rx) = crossbeam_channel::unbounded();
        let (pcm_tx, pcm_rx) = crossbeam_channel::bounded(10_000);
        let shared = Arc::new(Shared::default());
        run(1, &VideoId("local2".into()), 2.0, Some(&path), &resolver, &shared, &ev_tx, &pcm_tx).unwrap();
        drop(pcm_tx);
        let samples: usize = pcm_rx.try_iter().map(|c: Vec<f32>| c.len()).sum();
        // 200 trames ≈ 4,64 s ; départ à 2 s : il reste moins que le total.
        assert!(samples > 0 && samples < 200 * 1024, "{samples}");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn unreadable_local_file_falls_back_to_streaming() {
        let path = temp_file("bad", b"ceci n'est pas de l'audio");
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let c = Arc::clone(&calls);
        let resolver: StreamResolver = Arc::new(move |_| {
            c.fetch_add(1, Ordering::SeqCst);
            Err(anyhow!("hors ligne dans ce test"))
        });
        let (r, _, _) = run_local(Some(&path), Arc::clone(&resolver));
        assert!(format!("{:#}", r.unwrap_err()).contains("résolution du flux"));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        // Fichier absent : même repli.
        let (r, _, _) = run_local(Some(&path.with_extension("absent")), resolver);
        assert!(r.is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        let _ = std::fs::remove_file(path);
    }
}
