//! Helpers purs (sans egui) : durées, cache LRU, choix de vignette, mélange.

use std::collections::HashMap;
use std::hash::Hash;

use crate::model::{BrowseId, SearchResults, Thumbnail};

/// Formate une durée : `mm:ss` en dessous d'une heure, `h:mm:ss` au-delà.
pub fn fmt_duration(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// Durée en secondes flottantes (position de lecture), négatifs/NaN ramenés à 0.
pub fn fmt_position(secs: f64) -> String {
    if secs.is_finite() && secs > 0.0 {
        fmt_duration(secs as u64)
    } else {
        fmt_duration(0)
    }
}

/// Cache LRU borné. Éviction linéaire (O(n)) : suffisant pour quelques centaines
/// d'entrées, et sans dépendance.
pub struct Lru<K, V> {
    cap: usize,
    tick: u64,
    map: HashMap<K, (V, u64)>,
}

impl<K: Hash + Eq + Clone, V> Lru<K, V> {
    pub fn new(cap: usize) -> Self {
        Lru { cap: cap.max(1), tick: 0, map: HashMap::new() }
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn contains(&self, k: &K) -> bool {
        self.map.contains_key(k)
    }

    /// Lecture qui marque l'entrée comme récemment utilisée.
    pub fn get(&mut self, k: &K) -> Option<&V> {
        self.tick += 1;
        let t = self.tick;
        self.map.get_mut(k).map(|e| {
            e.1 = t;
            &e.0
        })
    }

    /// Insère (ou remplace) puis évince les moins récemment utilisées au-delà de la capacité.
    pub fn insert(&mut self, k: K, v: V) {
        self.tick += 1;
        self.map.insert(k, (v, self.tick));
        while self.map.len() > self.cap {
            let oldest = self
                .map
                .iter()
                .min_by_key(|(_, (_, t))| *t)
                .map(|(k, _)| k.clone());
            match oldest {
                Some(k) => {
                    self.map.remove(&k);
                }
                None => break,
            }
        }
    }
}

/// URL de la vignette la plus grande dont la largeur ne dépasse pas `max_width`,
/// sinon la plus petite disponible (largeur inconnue = 0 comptée comme petite).
pub fn thumb_url(thumbs: &[Thumbnail], max_width: u32) -> Option<&str> {
    thumbs
        .iter()
        .filter(|t| !t.url.is_empty() && t.width <= max_width)
        .max_by_key(|t| t.width)
        .or_else(|| thumbs.iter().filter(|t| !t.url.is_empty()).min_by_key(|t| t.width))
        .map(|t| t.url.as_str())
}

/// Mélange de Fisher–Yates avec un xorshift graîné par l'horloge (pas de dépendance `rand`).
pub fn shuffled<T>(mut v: Vec<T>) -> Vec<T> {
    let mut x = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x9E37_79B9_7F4A_7C15)
        | 1;
    for i in (1..v.len()).rev() {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        v.swap(i, (x % (i as u64 + 1)) as usize);
    }
    v
}

/// Premier artiste des résultats de recherche (filtre « artistes ») dont le nom est celui
/// demandé, sans tenir compte de la casse ni des espaces autour.
pub fn pick_artist(results: &SearchResults, name: &str) -> Option<BrowseId> {
    let want = name.trim().to_lowercase();
    if want.is_empty() {
        return None;
    }
    results
        .artists
        .iter()
        .find(|a| a.name.trim().to_lowercase() == want && !a.id.0.is_empty())
        .map(|a| a.id.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duration_formats() {
        assert_eq!(fmt_duration(0), "00:00");
        assert_eq!(fmt_duration(5), "00:05");
        assert_eq!(fmt_duration(65), "01:05");
        assert_eq!(fmt_duration(3599), "59:59");
        assert_eq!(fmt_duration(3600), "1:00:00");
        assert_eq!(fmt_duration(3725), "1:02:05");
        assert_eq!(fmt_duration(36000), "10:00:00");
    }

    #[test]
    fn position_handles_bad_values() {
        assert_eq!(fmt_position(-3.0), "00:00");
        assert_eq!(fmt_position(f64::NAN), "00:00");
        assert_eq!(fmt_position(61.9), "01:01");
    }

    #[test]
    fn lru_evicts_least_recently_used() {
        let mut c = Lru::new(2);
        c.insert("a", 1);
        c.insert("b", 2);
        assert_eq!(c.get(&"a"), Some(&1)); // « a » devient récent
        c.insert("c", 3); // évince « b »
        assert!(c.contains(&"a"));
        assert!(!c.contains(&"b"));
        assert!(c.contains(&"c"));
        assert_eq!(c.len(), 2);
    }

    #[test]
    fn lru_is_bounded_and_replaces() {
        let mut c = Lru::new(3);
        for i in 0..100 {
            c.insert(i, i);
            assert!(c.len() <= 3);
        }
        assert!(c.contains(&99) && c.contains(&98) && c.contains(&97));
        c.insert(99, 0);
        assert_eq!(c.len(), 3);
        assert_eq!(c.get(&99), Some(&0));
    }

    fn th(w: u32) -> Thumbnail {
        Thumbnail { url: format!("u{w}"), width: w, height: w }
    }

    #[test]
    fn thumb_url_picks_largest_under_limit() {
        let t = [th(60), th(120), th(226), th(544)];
        assert_eq!(thumb_url(&t, 226), Some("u226"));
        assert_eq!(thumb_url(&t, 130), Some("u120"));
        assert_eq!(thumb_url(&[th(544), th(400)], 226), Some("u400"));
        assert_eq!(thumb_url(&[], 226), None);
    }

    #[test]
    fn shuffle_keeps_elements() {
        let mut s = shuffled((0..50).collect::<Vec<_>>());
        s.sort();
        assert_eq!(s, (0..50).collect::<Vec<_>>());
        assert!(shuffled(Vec::<u8>::new()).is_empty());
    }

    #[test]
    fn pick_artist_matches_name_case_insensitively() {
        use crate::model::{ArtistSummary, SearchResults};
        let mk = |n: &str, id: &str| ArtistSummary { id: BrowseId(id.into()), name: n.into(), ..Default::default() };
        let r = SearchResults { artists: vec![mk("Daft Punk Tribute", "UC1"), mk("DAFT punk ", "UC2"), mk("Daft Punk", "UC3")], ..Default::default() };
        assert_eq!(super::pick_artist(&r, " daft punk").unwrap().0, "UC2");
        assert!(super::pick_artist(&r, "Justice").is_none());
        assert!(super::pick_artist(&r, "  ").is_none());
        assert!(super::pick_artist(&SearchResults::default(), "x").is_none());
    }
}
