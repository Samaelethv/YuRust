//! Pochettes : téléchargement/décodage sur des threads, textures dans un cache LRU borné.

use std::collections::HashSet;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender};
use eframe::egui::{self, Color32, ColorImage, Context, TextureHandle, TextureOptions};

use super::util::Lru;

/// Nombre maximal de textures gardées en mémoire.
pub const CACHE_CAPACITY: usize = 200;
const WORKERS: usize = 4;
/// Côté maximal gardé après décodage (les miniatures demandées font ≤ 226 px).
const MAX_SIDE: u32 = 256;
/// Préfixe des clés d'image désignant un fichier local (pochettes téléchargées).
pub const LOCAL_PREFIX: &str = "local:";

type Decoded = (String, Option<(ColorImage, Color32)>);

pub struct ImageStore {
    cache: Lru<String, (TextureHandle, Color32)>,
    pending: HashSet<String>,
    failed: HashSet<String>,
    req_tx: Sender<String>,
    res_rx: Receiver<Decoded>,
    ctx: Context,
}

impl ImageStore {
    pub fn new(ctx: &Context) -> ImageStore {
        let (req_tx, req_rx) = crossbeam_channel::unbounded::<String>();
        let (res_tx, res_rx) = crossbeam_channel::unbounded::<Decoded>();
        for n in 0..WORKERS {
            let rx = req_rx.clone();
            let tx = res_tx.clone();
            let ctx = ctx.clone();
            let _ = std::thread::Builder::new()
                .name(format!("cover-{n}"))
                .spawn(move || worker(rx, tx, ctx));
        }
        ImageStore {
            cache: Lru::new(CACHE_CAPACITY),
            pending: HashSet::new(),
            failed: HashSet::new(),
            req_tx,
            res_rx,
            ctx: ctx.clone(),
        }
    }

    /// Transforme les images décodées en textures (à appeler une fois par frame).
    pub fn poll(&mut self) {
        while let Ok((url, img)) = self.res_rx.try_recv() {
            self.pending.remove(&url);
            match img {
                Some((img, color)) => {
                    let tex = self.ctx.load_texture(&url, img, TextureOptions::LINEAR);
                    self.cache.insert(url, (tex, color));
                }
                None => {
                    self.failed.insert(url);
                }
            }
        }
    }

    /// Texture de la pochette si elle est prête ; sinon lance le chargement.
    pub fn get(&mut self, url: &str) -> Option<TextureHandle> {
        let key = url.to_string();
        if let Some((t, _)) = self.cache.get(&key) {
            return Some(t.clone());
        }
        self.request(key);
        None
    }

    /// Couleur d'ambiance de la pochette (teinte dominante, assombrie) si elle est prête.
    pub fn color(&mut self, url: &str) -> Option<Color32> {
        let key = url.to_string();
        if let Some((_, c)) = self.cache.get(&key) {
            return Some(*c);
        }
        self.request(key);
        None
    }

    fn request(&mut self, key: String) {
        if !self.pending.contains(&key) && !self.failed.contains(&key) {
            self.pending.insert(key.clone());
            let _ = self.req_tx.send(key);
        }
    }

    #[allow(dead_code)]
    pub fn cached(&self) -> usize {
        self.cache.len()
    }
}

fn worker(rx: Receiver<String>, tx: Sender<Decoded>, ctx: Context) {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64)")
        .build()
        .ok();
    while let Ok(url) = rx.recv() {
        let img = client.as_ref().and_then(|c| fetch(c, &url));
        if let Err(e) = &img.as_ref().map(|_| ()).ok_or("échec") {
            log::debug!("pochette {url} : {e}");
        }
        if tx.send((url, img)).is_err() {
            break;
        }
        ctx.request_repaint();
    }
}

fn fetch(client: &reqwest::blocking::Client, url: &str) -> Option<(ColorImage, Color32)> {
    let bytes = match url.strip_prefix(LOCAL_PREFIX) {
        Some(path) => std::fs::read(path).ok()?,
        None => client.get(url).send().ok()?.error_for_status().ok()?.bytes().ok()?.to_vec(),
    };
    let mut img = image::load_from_memory(&bytes).ok()?;
    if img.width() > MAX_SIDE || img.height() > MAX_SIDE {
        img = img.thumbnail(MAX_SIDE, MAX_SIDE);
    }
    let rgba = img.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    let color = ambient_color(rgba.as_raw());
    Some((egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()), color))
}

/// Teinte d'ambiance d'une image RGBA : moyenne pondérée par la saturation (les pixels
/// colorés comptent plus que les gris), ramenée à une luminosité sombre lisible sous du texte blanc.
pub fn ambient_color(rgba: &[u8]) -> Color32 {
    let (mut r, mut g, mut b, mut w) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    let (mut sat_sum, mut n) = (0.0f32, 0.0f32);
    for px in rgba.chunks_exact(4).step_by(3) {
        let (pr, pg, pb) = (px[0] as f32, px[1] as f32, px[2] as f32);
        let max = pr.max(pg).max(pb);
        let min = pr.min(pg).min(pb);
        let sat = if max > 0.0 { (max - min) / max } else { 0.0 };
        // Évite que les pixels presque noirs ou blancs dominent.
        let k = 0.05 + sat * sat * (max / 255.0);
        sat_sum += sat;
        n += 1.0;
        r += pr * k;
        g += pg * k;
        b += pb * k;
        w += k;
    }
    if w <= 0.0 {
        return Color32::from_gray(40);
    }
    let (r, g, b) = (r / w, g / w, b / w);
    let max = r.max(g).max(b).max(1.0);
    // Luminosité cible : ~125 pour une pochette colorée, ~60 pour une pochette grise
    // (sinon le fond vire au gris clair).
    let colorful = (sat_sum / n.max(1.0) * 2.5).min(1.0);
    let f = (60.0 + 65.0 * colorful) / max;
    Color32::from_rgb((r * f).min(255.0) as u8, (g * f).min(255.0) as u8, (b * f).min(255.0) as u8)
}

#[cfg(test)]
mod tests {
    use super::ambient_color;

    #[test]
    fn ambient_color_keeps_hue_and_is_dark() {
        let red: Vec<u8> = (0..64).flat_map(|_| [220u8, 30, 30, 255]).collect();
        let c = ambient_color(&red);
        assert!(c.r() > c.g() * 3 && c.r() <= 130, "{c:?}");
        let gray: Vec<u8> = (0..64).flat_map(|_| [200u8, 200, 200, 255]).collect();
        assert!(ambient_color(&gray).r() <= 70, "une pochette grise donne un fond sombre");
        let mut mixed: Vec<u8> = (0..60).flat_map(|_| [128u8, 128, 128, 255]).collect();
        mixed.extend((0..60).flat_map(|_| [20u8, 60, 230, 255]));
        let c = ambient_color(&mixed);
        assert!(c.b() > c.r() && c.b() > c.g(), "le bleu saturé domine le gris : {c:?}");
    }
}
