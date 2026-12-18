//! Historique d'écoute YouTube Music : lecture de `FEmusic_history` et remontée des écoutes
//! (pings `videostatsPlaybackUrl` / `videostatsWatchtimeUrl`, comme le client web).
//!
//! Aucun cookie ni jeton n'est journalisé ici ; les échecs de ping sont renvoyés à l'appelant,
//! qui les ignore.

use anyhow::{bail, Result};
use serde_json::{json, Value};

use super::{parse, Client, CLIENT_VERSION, ORIGIN, USER_AGENT};
use crate::model::{Track, VideoId};

/// Une section de l'historique du compte (« Aujourd'hui », « Hier »…).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HistorySection {
    pub title: String,
    pub tracks: Vec<Track>,
}

/// Adresses de suivi données par la réponse `player`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrackingUrls {
    pub playback: String,
    pub watchtime: String,
}

/// Sections non vides d'une réponse `browse` de `FEmusic_history`.
pub(crate) fn parse_history(v: &Value) -> Vec<HistorySection> {
    let mut shelves = Vec::new();
    parse::find_all(v, "musicShelfRenderer", &mut shelves);
    shelves
        .into_iter()
        .filter_map(|sh| {
            let title = sh.get("title").map(parse::text_of).unwrap_or_default();
            let tracks: Vec<Track> = sh
                .get("contents")?
                .as_array()?
                .iter()
                .filter_map(|w| w.get("musicResponsiveListItemRenderer"))
                .filter_map(|r| parse::track_from_responsive(r, false))
                .collect();
            (!tracks.is_empty()).then_some(HistorySection { title, tracks })
        })
        .collect()
}

/// Adresses de suivi d'une réponse `player` (`None` si absentes).
pub(crate) fn parse_tracking(v: &Value) -> Option<TrackingUrls> {
    let base = |k: &str| {
        v.pointer(&format!("/playbackTracking/{k}/baseUrl"))
            .and_then(Value::as_str)
            .filter(|s| s.starts_with("https://"))
            .map(str::to_string)
    };
    Some(TrackingUrls { playback: base("videostatsPlaybackUrl")?, watchtime: base("videostatsWatchtimeUrl")? })
}

/// Identifiant de lecture client (`cpn`) : 16 caractères de l'alphabet URL-safe.
pub fn new_cpn() -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut x = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(1)
        ^ (std::process::id() as u64).rotate_left(32)
        ^ 0x9E37_79B9_7F4A_7C15;
    (0..16)
        .map(|_| {
            // xorshift64*
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            let r = x.wrapping_mul(0x2545_F491_4F6C_DD1D);
            ALPHABET[(r >> 58) as usize % ALPHABET.len()] as char
        })
        .collect()
}

/// Ajoute (ou remplace) des paramètres de requête sur `base`.
fn with_params(base: &str, params: &[(&str, String)]) -> Result<String> {
    let mut url = url::Url::parse(base)?;
    let kept: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(k, _)| !params.iter().any(|(p, _)| p == k))
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    {
        let mut q = url.query_pairs_mut();
        q.clear();
        for (k, v) in &kept {
            q.append_pair(k, v);
        }
        for (k, v) in params {
            q.append_pair(k, v);
        }
    }
    Ok(url.into())
}

fn common_params(cpn: &str, len: Option<f64>) -> Vec<(&'static str, String)> {
    let mut p = vec![
        ("ver", "2".to_string()),
        ("c", "WEB_REMIX".to_string()),
        ("cver", CLIENT_VERSION.to_string()),
        ("cpn", cpn.to_string()),
        ("cplayer", "UNIPLAYER".to_string()),
        ("cplatform", "DESKTOP".to_string()),
        ("hl", "fr_FR".to_string()),
    ];
    if let Some(l) = len.filter(|l| *l > 0.0) {
        p.push(("len", format!("{l:.3}")));
    }
    p
}

/// URL du ping de démarrage (`videostatsPlaybackUrl`).
pub fn playback_ping_url(base: &str, cpn: &str, len: Option<f64>) -> Result<String> {
    let mut p = common_params(cpn, len);
    p.push(("cmt", "0".to_string()));
    p.push(("rt", "0.5".to_string()));
    with_params(base, &p)
}

/// URL d'un ping de temps d'écoute (`videostatsWatchtimeUrl`) : de `st` à `et` secondes de
/// média ; `final_ping` à la fin du titre.
pub fn watchtime_ping_url(base: &str, cpn: &str, len: Option<f64>, st: f64, et: f64, final_ping: bool) -> Result<String> {
    let mut p = common_params(cpn, len);
    p.push(("st", format!("{st:.3}")));
    p.push(("et", format!("{et:.3}")));
    p.push(("cmt", format!("{et:.3}")));
    p.push(("rt", format!("{:.3}", et.max(1.0))));
    p.push(("state", if final_ping { "paused" } else { "playing" }.to_string()));
    if final_ping {
        p.push(("final", "1".to_string()));
    }
    with_params(base, &p)
}

impl Client {
    /// Historique du compte (connecté), sections dans l'ordre de YouTube (récent d'abord).
    pub fn account_history(&self) -> Result<Vec<HistorySection>> {
        if !self.is_logged_in() {
            bail!("connexion requise pour lire l'historique du compte");
        }
        let v = self.browse("FEmusic_history")?;
        let sections = parse_history(&v);
        if sections.is_empty() && parse::find(&v, "sectionListRenderer").is_none() {
            bail!("réponse d'historique non reconnue");
        }
        Ok(sections)
    }

    /// Adresses de suivi de lecture d'un titre (connecté).
    pub fn tracking_urls(&self, video_id: &VideoId) -> Result<TrackingUrls> {
        if !self.is_logged_in() {
            bail!("connexion requise");
        }
        // Sans `signatureTimestamp` (version du player JS), WEB_REMIX répond par une erreur de
        // lecture sans `playbackTracking` : les écoutes n'arrivaient jamais dans l'historique.
        let mut body = json!({ "videoId": video_id.0, "contentCheckOk": true, "racyCheckOk": true });
        match self.streams.signature_timestamp() {
            Ok(sts) => {
                body["playbackContext"] = json!({"contentPlaybackContext": {"signatureTimestamp": sts}});
            }
            Err(e) => log::info!("historique YouTube : version du player indisponible : {e:#}"),
        }
        let v = self.post("player", body)?;
        parse_tracking(&v).ok_or_else(|| {
            let status = v.pointer("/playabilityStatus/status").and_then(Value::as_str).unwrap_or("?");
            anyhow::anyhow!("adresses de suivi absentes (statut {status})")
        })
    }

    /// Envoie un ping de suivi (GET authentifié). Le corps de la réponse est ignoré.
    pub fn send_ping(&self, url: &str) -> Result<()> {
        let mut req = self
            .http
            .get(url)
            .header("User-Agent", USER_AGENT)
            .header("Origin", ORIGIN)
            .header("Referer", format!("{ORIGIN}/"));
        if let Some(s) = &self.session {
            let cookie = s.cookie_header();
            if !cookie.is_empty() {
                req = req.header("Cookie", cookie);
            }
            if let Some(auth) = s.authorization(ORIGIN) {
                req = req.header("Authorization", auth).header("X-Goog-AuthUser", "0");
            }
        }
        req.send()?.error_for_status()?;
        Ok(())
    }

    /// Le client a une session connectée.
    pub fn logged_in(&self) -> bool {
        self.is_logged_in()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn fixture(name: &str) -> Value {
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name);
        serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
    }

    #[test]
    fn parses_history_sections() {
        let s = parse_history(&fixture("history.json"));
        let titles: Vec<&str> = s.iter().map(|x| x.title.as_str()).collect();
        // « Cette semaine » est vide : ignorée.
        assert_eq!(titles, ["Aujourd'hui", "Hier", "Mars"]);
        assert_eq!(s[0].tracks.len(), 2);
        let t = &s[0].tracks[0];
        assert_eq!(t.video_id.0, "AAAAAAAAA01");
        assert_eq!(t.title, "Titre Un");
        assert_eq!(t.artists[0].name, "Artiste A");
        assert!(t.artists[0].browse_id.is_some());
        assert_eq!(t.duration_secs, Some(201));
        assert!(!t.thumbnails.is_empty());
    }

    #[test]
    fn parses_empty_history() {
        assert!(parse_history(&json!({})).is_empty());
    }

    #[test]
    fn parses_tracking_urls() {
        let t = parse_tracking(&fixture("player_tracking.json")).unwrap();
        assert!(t.playback.contains("/api/stats/playback"));
        assert!(t.watchtime.contains("/api/stats/watchtime"));
        assert!(parse_tracking(&json!({"playbackTracking": {}})).is_none());
    }

    fn q(url: &str) -> std::collections::HashMap<String, String> {
        url::Url::parse(url).unwrap().query_pairs().map(|(k, v)| (k.into_owned(), v.into_owned())).collect()
    }

    #[test]
    fn playback_url_has_web_client_params() {
        let t = parse_tracking(&fixture("player_tracking.json")).unwrap();
        let u = playback_ping_url(&t.playback, "abcdefghijklmnop", Some(201.0)).unwrap();
        assert!(u.starts_with("https://s.youtube.com/api/stats/playback?"));
        let p = q(&u);
        assert_eq!(p["ver"], "2");
        assert_eq!(p["c"], "WEB_REMIX");
        assert_eq!(p["cver"], CLIENT_VERSION);
        assert_eq!(p["cpn"], "abcdefghijklmnop");
        assert_eq!(p["len"], "201.000");
        // Les paramètres d'origine sont conservés.
        assert_eq!(p["docid"], "AAAAAAAAA01");
        assert_eq!(p["ei"], "EI");
    }

    #[test]
    fn watchtime_url_has_st_et_and_replaces_duplicates() {
        let base = "https://s.youtube.com/api/stats/watchtime?docid=X&ver=1&cpn=old";
        let u = watchtime_ping_url(base, "newcpn0000000000", None, 0.0, 12.5, false).unwrap();
        let p = q(&u);
        assert_eq!(p["st"], "0.000");
        assert_eq!(p["et"], "12.500");
        assert_eq!(p["ver"], "2");
        assert_eq!(p["cpn"], "newcpn0000000000");
        assert_eq!(p["docid"], "X");
        assert_eq!(p["state"], "playing");
        assert!(!p.contains_key("final"));
        // Pas de doublon de paramètre.
        let pairs: Vec<(String, String)> =
            url::Url::parse(&u).unwrap().query_pairs().map(|(k, v)| (k.into_owned(), v.into_owned())).collect();
        for key in ["ver", "cpn"] {
            assert_eq!(pairs.iter().filter(|(k, _)| k == key).count(), 1, "{key} en double");
        }
        let f = watchtime_ping_url(base, "newcpn0000000000", Some(180.0), 12.5, 180.0, true).unwrap();
        assert_eq!(q(&f)["final"], "1");
    }

    #[test]
    fn cpn_shape() {
        let a = new_cpn();
        assert_eq!(a.len(), 16);
        assert!(a.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
    }

    /// Réseau + session enregistrée : un titre « lu » (pings) apparaît en tête de `FEmusic_history`.
    /// `cargo test -- --ignored network_report_listen_shows_in_history`
    #[test]
    #[ignore]
    fn network_report_listen_shows_in_history() {
        let session = crate::testutil::saved_session().ok().flatten().expect("session enregistrée requise");
        let c = Client::new(Some(session)).unwrap();
        // Choisit un titre absent de la tête de l'historique actuel.
        let before = c.account_history().unwrap();
        let head = before.first().and_then(|s| s.tracks.first()).map(|t| t.video_id.0.clone());
        let id = ["dQw4w9WgXcQ", "kPa7bsKwL-c"].into_iter().find(|i| Some(*i) != head.as_deref()).unwrap();
        let vid = VideoId(id.to_string());
        let urls = c.tracking_urls(&vid).unwrap();
        let cpn = new_cpn();
        c.send_ping(&playback_ping_url(&urls.playback, &cpn, Some(200.0)).unwrap()).unwrap();
        c.send_ping(&watchtime_ping_url(&urls.watchtime, &cpn, Some(200.0), 0.0, 31.0, false).unwrap()).unwrap();
        c.send_ping(&watchtime_ping_url(&urls.watchtime, &cpn, Some(200.0), 31.0, 60.0, true).unwrap()).unwrap();
        let mut seen = false;
        for _ in 0..6 {
            std::thread::sleep(std::time::Duration::from_secs(5));
            let h = c.account_history().unwrap();
            if h.first().and_then(|s| s.tracks.first()).is_some_and(|t| t.video_id.0 == id) {
                seen = true;
                break;
            }
        }
        assert!(seen, "le titre {id} n'apparaît pas en tête de l'historique");
    }
}

