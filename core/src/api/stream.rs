//! Résolution d'un flux audio lisible **en entier** via l'endpoint `player`.
//!
//! # Problème (constaté le 9 novembre 2026 depuis l'IP de la personne)
//!
//! Les URLs des clients mobiles `IOS` / `ANDROID` répondent HTTP 403 pour tout
//! octet ≥ 1 048 576 (jeton PO « GVS » exigé) : un titre s'arrêtait vers 1 min 05.
//! `ANDROID_VR` et `TVHTML5_SIMPLY` anonymes répondent `LOGIN_REQUIRED`
//! (« confirmez que vous n'êtes pas un robot ») quand la requête n'a pas de
//! `visitorData`.
//!
//! # Clients testés (9 novembre 2026, requêtes réelles, `visitorData` envoyé)
//!
//! Vérification : `GET Range: bytes=3000000-3001023` sur l'itag 140.
//!
//! | Client InnerTube                   | Réponse `player`               | URL | Range 3 Mo |
//! |------------------------------------|--------------------------------|-----|------------|
//! | `VISIONOS` 1.02                    | OK (5/5 titres) ; sans visitorData : `LOGIN_REQUIRED` | directe, sans `n` | **206** |
//! | `TVHTML5` 5.20260707 (Samsung)     | OK, anonyme et connecté (cookies) | `signatureCipher` + `n` | **206** une fois `s`/`n` déchiffrés |
//! | `WEB_EMBEDDED_PLAYER` 2.20260708   | « vidéo non disponible », anonyme **et connecté** (cookies) | – | – |
//! | `TVHTML5` 7.20260707               | `UNPLAYABLE` « la page doit être actualisée » | – | – |
//! | `TVHTML5_SIMPLY` 1.0               | OK                             | `signatureCipher` | (jeton PO exigé, d'après yt-dlp) |
//! | `WEB_REMIX`, `MWEB`, `WEB`         | OK                             | `signatureCipher` ou SABR | jeton PO exigé |
//! | `ANDROID_VR` 1.60.19               | OK ou `LOGIN_REQUIRED` selon le titre | directe | 206 ou 403 |
//! | `IOS` 20.10.4 / `ANDROID` 20.10.38 | OK                             | directe | 403 sur la plupart des titres |
//!
//! # Ordre des clients ([`CLIENTS`])
//!
//! 1. **`VISIONOS`** : URLs directes sans JavaScript ni jeton PO, `visitorData`
//!    obligatoire. N'accepte pas les cookies : envoyé sans session. Le plus rapide.
//! 2. **`TV_SAMSUNG`** (`TVHTML5` 5.x) : **accepte les cookies** — connecté, la
//!    requête porte `Cookie`, `Authorization: SAPISIDHASH …` (origine
//!    `https://www.youtube.com`), `X-Goog-AuthUser: 0` et le `visitorData` de la
//!    session. Formats en `signatureCipher` + paramètre `n` : déchiffrés en
//!    exécutant le player JavaScript (voir [`super::jsplayer`] et
//!    [`super::jsengine`]), avec le `signatureTimestamp` du player.
//! 3. `ANDROID_VR`, `IOS`, `ANDROID` : anciens clients, en dernier recours.
//!
//! `VISIONOS` passe avant le client à cookies même connecté : il ne demande ni le
//! player JS (~5 s au premier titre) ni le processus enfant du moteur JS. Les titres
//! qu'il refuse (âge, contenu réservé au compte…) passent par `TV_SAMSUNG` avec
//! les cookies. `WEB_EMBEDDED` (premier choix de yt-dlp connecté) a été écarté :
//! « vidéo non disponible » même avec la session, le 9/11/2026.
//!
//! Diagnostic : la variable d'environnement `YTMUSIC_STREAM_CLIENTS` (noms séparés
//! par des virgules, ex. `TV_SAMSUNG`) restreint et ordonne les clients essayés.
//!
//! Chaque flux candidat est **vérifié** avant d'être retenu ([`verify_stream`]) :
//! une plage au-delà de 2 Mio doit répondre 206, sinon on passe au client suivant.
//! Les URLs `TVHTML5` ne sont actives que 3 à 5 s après la réponse `player` (403
//! avant, y compris sur l'octet 0) : pour ce client la vérification réessaie
//! pendant 8 s.
//! Si aucun ne passe la vérification, le premier flux obtenu est rendu tel quel
//! (lecture partielle plutôt que rien) avec un avertissement dans le journal.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, bail, Context, Result};
use parking_lot::Mutex;
use serde_json::{json, Value};

use super::jsengine::{self, Solved, Solver};
use super::jsplayer;
use crate::session::Session;
use crate::model::{StreamInfo, VideoId};

const PLAYER_URL: &str = "https://www.youtube.com/youtubei/v1/player?prettyPrint=false";
const VISITOR_URL: &str = "https://music.youtube.com/youtubei/v1/visitor_id?prettyPrint=false";
const IFRAME_API_URL: &str = "https://www.youtube.com/iframe_api";
const YT_ORIGIN: &str = "https://www.youtube.com";
/// Variante du player téléchargée (celle validée par les tests réseau).
const PLAYER_VARIANT: &str = "player_es6.vflset/fr_FR/base.js";
/// Durée après laquelle on revérifie la version du player.
const PLAYER_RECHECK: Duration = Duration::from_secs(6 * 3600);
/// Seuil de la vérification : les URLs bridées échouent dès 1 048 576.
const VERIFY_OFFSET: u64 = 2_200_000;
/// Les URLs du client TV répondent 403 pendant 3 à 5 s après la réponse `player`
/// (mesuré le 9/11/2026 ; yt-dlp attend de même 6 s, option `playback_wait`) :
/// la vérification réessaie jusqu'à ce délai.
const JS_CLIENT_URL_WAIT: Duration = Duration::from_secs(8);

/// Un client InnerTube de l'endpoint `player`.
pub(crate) struct PlayerClient {
    pub name: &'static str,
    client_name: &'static str,
    client_version: &'static str,
    /// Valeur de l'en-tête `X-YouTube-Client-Name`.
    client_id: &'static str,
    user_agent: &'static str,
    /// Champs supplémentaires de `context.client` (appareil, OS).
    extra: fn() -> Value,
    /// Formats chiffrés : player JS + `signatureTimestamp` nécessaires.
    pub needs_js: bool,
    /// Envoie les cookies / SAPISIDHASH de la session si elle existe.
    pub cookies: bool,
}

fn visionos_extra() -> Value {
    json!({"deviceMake": "Apple", "deviceModel": "RealityDevice17,1", "osName": "visionOS", "osVersion": "26.5.23O471"})
}

fn tv_samsung_extra() -> Value {
    json!({"deviceMake": "Samsung", "deviceModel": "UKS9800", "osName": "Tizen", "osVersion": "2.4.0"})
}

fn android_vr_extra() -> Value {
    json!({"deviceMake": "Oculus", "deviceModel": "Quest 3", "androidSdkVersion": 32, "osName": "Android", "osVersion": "12L"})
}

fn ios_extra() -> Value {
    json!({"deviceMake": "Apple", "deviceModel": "iPhone16,2", "osName": "iPhone", "osVersion": "18.3.2.22D82"})
}

fn android_extra() -> Value {
    json!({"androidSdkVersion": 30, "osName": "Android", "osVersion": "11"})
}

/// Clients dans l'ordre d'essai (voir la documentation du module).
pub(crate) const CLIENTS: [PlayerClient; 5] = [
    PlayerClient {
        name: "VISIONOS",
        client_name: "VISIONOS",
        client_version: "1.02",
        client_id: "101",
        user_agent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15",
        extra: visionos_extra,
        needs_js: false,
        cookies: false,
    },
    PlayerClient {
        name: "TV_SAMSUNG",
        client_name: "TVHTML5",
        client_version: "5.20260707",
        client_id: "7",
        user_agent: "Mozilla/5.0 (SMART-TV; Linux; Tizen 2.4.0) AppleWebKit/538.1 (KHTML, like Gecko) Version/2.4.0 TV Safari/538.1",
        extra: tv_samsung_extra,
        needs_js: true,
        cookies: true,
    },
    PlayerClient {
        name: "ANDROID_VR",
        client_name: "ANDROID_VR",
        client_version: "1.60.19",
        client_id: "28",
        user_agent: "com.google.android.apps.youtube.vr.oculus/1.60.19 (Linux; U; Android 12L; eureka-user Build/SQ3A.220605.009.A1) gzip",
        extra: android_vr_extra,
        needs_js: false,
        cookies: false,
    },
    PlayerClient {
        name: "IOS",
        client_name: "IOS",
        client_version: "20.10.4",
        client_id: "5",
        user_agent: "com.google.ios.youtube/20.10.4 (iPhone16,2; U; CPU iOS 18_3_2 like Mac OS X;)",
        extra: ios_extra,
        needs_js: false,
        cookies: false,
    },
    PlayerClient {
        name: "ANDROID",
        client_name: "ANDROID",
        client_version: "20.10.38",
        client_id: "3",
        user_agent: "com.google.android.youtube/20.10.38 (Linux; U; Android 11) gzip",
        extra: android_extra,
        needs_js: false,
        cookies: false,
    },
];

/// Clients à essayer : [`CLIENTS`], ou la liste de `YTMUSIC_STREAM_CLIENTS`.
fn clients_in_order() -> Vec<&'static PlayerClient> {
    match std::env::var("YTMUSIC_STREAM_CLIENTS") {
        Ok(list) if !list.trim().is_empty() => list.split(',').filter_map(|n| client_by_name(n.trim())).collect(),
        _ => CLIENTS.iter().collect(),
    }
}

pub(crate) fn client_by_name(name: &str) -> Option<&'static PlayerClient> {
    CLIENTS.iter().find(|c| c.name == name)
}

/// Player préparé, enregistré sur disque.
#[derive(Clone, Debug)]
struct PlayerScript {
    id: String,
    path: PathBuf,
    sts: u32,
    checked: Instant,
}

#[derive(Default)]
struct State {
    visitor_data: Option<String>,
    player: Option<PlayerScript>,
    /// Flux vérifiés à l'avance (titre suivant), servis une seule fois par [`StreamResolver::resolve`].
    prepared: std::collections::HashMap<String, (StreamInfo, &'static str)>,
    /// Titres démarrés par [`StreamResolver::resolve_fast`] avec le client sans JavaScript :
    /// taille du fichier, que doit avoir le flux de secours préparé par [`StreamResolver::upgrade`].
    served: std::collections::HashMap<String, u64>,
    /// Titres dont le flux de secours est en cours de préparation par [`StreamResolver::upgrade`].
    upgrading: std::collections::HashSet<String>,
}

/// Marge avant expiration sous laquelle un flux préparé n'est plus servi.
const PREPARED_MARGIN_SECS: u64 = 20 * 60;

/// Vrai si un flux préparé peut encore servir à `now` (secondes Unix).
fn prepared_usable(info: &StreamInfo, now: u64) -> bool {
    info.expires_at == 0 || info.expires_at > now + PREPARED_MARGIN_SECS
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Résolveur de flux, partagé par `api::Client`.
pub(crate) struct StreamResolver {
    http: reqwest::blocking::Client,
    session: Option<Session>,
    state: Mutex<State>,
    solver: Solver,
    cache_dir: Option<PathBuf>,
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Valeur d'un paramètre de requête d'une URL (sans décodage).
fn query_param<'a>(url: &'a str, name: &str) -> Option<&'a str> {
    let q = url.split_once('?')?.1;
    q.split('&')
        .find_map(|kv| kv.strip_prefix(name)?.strip_prefix('='))
}

impl StreamResolver {
    /// Résolveur dont le player est mis en cache dans le dossier de données par défaut
    /// (`<données>/player`, voir [`crate::default_data_dir`]). Tests et diagnostic.
    #[cfg(test)]
    pub fn new(http: reqwest::blocking::Client, session: Option<Session>) -> Self {
        Self::with_cache_dir(http, session, crate::default_data_dir().map(|d| d.join("player")))
    }

    /// Résolveur dont le player préparé est enregistré dans `cache_dir` (dossier temporaire
    /// du système si `None`).
    pub fn with_cache_dir(http: reqwest::blocking::Client, session: Option<Session>, cache_dir: Option<PathBuf>) -> Self {
        StreamResolver {
            http,
            session,
            state: Mutex::new(State::default()),
            solver: Solver::new(jsengine::Mode::auto()),
            cache_dir,
        }
    }

    /// Premier flux vérifié selon l'ordre de [`CLIENTS`].
    pub fn resolve(&self, id: &VideoId) -> Result<StreamInfo> {
        self.resolve_detailed(id).map(|(info, _)| info)
    }

    /// Prépare à l'avance le flux d'un titre (le suivant de la file), pour que son
    /// démarrage soit immédiat. Sans effet s'il est déjà prêt.
    pub fn prepare(&self, id: &VideoId) {
        {
            let st = self.state.lock();
            if st.prepared.get(&id.0).is_some_and(|(i, _)| prepared_usable(i, unix_now())) {
                return;
            }
        }
        match self.resolve_uncached(id) {
            Ok(found) => {
                log::info!("stream_info {} : préparé à l'avance ({})", id.0, found.1);
                let mut st = self.state.lock();
                // Pas d'accumulation : on ne garde que les quelques derniers préparés.
                if st.prepared.len() >= 8 {
                    st.prepared.clear();
                }
                st.prepared.insert(id.0.clone(), found);
            }
            Err(e) => log::info!("stream_info {} : préparation impossible : {e:#}", id.0),
        }
    }

    /// Comme [`Self::resolve`], avec le nom du client retenu.
    pub fn resolve_detailed(&self, id: &VideoId) -> Result<(StreamInfo, &'static str)> {
        let ready = self.state.lock().prepared.remove(&id.0);
        if let Some((info, name)) = ready {
            if prepared_usable(&info, unix_now()) {
                log::info!("stream_info {} : flux préparé utilisé ({name})", id.0);
                return Ok((info, name));
            }
        }
        self.resolve_uncached(id)
    }

    /// Démarrage rapide (lecteur du bureau) : le flux du client sans JavaScript est servi
    /// tout de suite, même s'il est limité (YouTube le coupe parfois au-delà de ~1 à 2 Mo,
    /// dès le départ ou au bout de quelques secondes). Le flux du client TV — même fichier,
    /// octets identiques — est préparé en arrière-plan par [`Self::upgrade`] ; au premier
    /// 403, le lecteur redemande un flux et reçoit celui-ci, sans coupure audible.
    pub fn resolve_fast(&self, id: &VideoId) -> Result<StreamInfo> {
        let ready = {
            let mut st = self.state.lock();
            if st.served.contains_key(&id.0) {
                // Flux de secours du titre en cours : gardé pour les sauts dans le titre.
                st.prepared.get(&id.0).cloned()
            } else {
                st.prepared.remove(&id.0)
            }
        };
        if let Some((info, name)) = ready {
            if prepared_usable(&info, unix_now()) {
                log::info!("stream_info {} : flux préparé utilisé ({name})", id.0);
                return Ok(info);
            }
        }
        if self.state.lock().served.contains_key(&id.0) {
            // Re-résolution d'un titre déjà démarré (403 après un saut ou en cours de
            // lecture) : redonner le flux rapide échouerait de nouveau. On attend le flux de
            // secours en préparation, sinon on le résout directement.
            for _ in 0..60 {
                let (ready, busy) = {
                    let st = self.state.lock();
                    (st.prepared.get(&id.0).cloned(), st.upgrading.contains(&id.0))
                };
                if let Some((info, name)) = ready {
                    if prepared_usable(&info, unix_now()) {
                        log::info!("stream_info {} : bascule vers le flux de secours ({name})", id.0);
                        return Ok(info);
                    }
                }
                if !busy {
                    break;
                }
                std::thread::sleep(Duration::from_millis(250));
            }
            log::info!("stream_info {} : flux de secours résolu à la demande", id.0);
            return self.resolve_clients(id, true).map(|(i, _)| i);
        }
        if let Some(c) = clients_in_order().into_iter().find(|c| !c.needs_js) {
            match self.try_client(c, id) {
                Ok(info) if info.content_length > 0 => {
                    match verify_once(&self.http, &info) {
                        Ok(()) => log::info!("stream_info {} : client {} (vérifié)", id.0, c.name),
                        Err(VerifyError::Forbidden(msg)) => log::info!(
                            "stream_info {} : client {} limité ({msg}) : démarrage immédiat, bascule prévue",
                            id.0,
                            c.name
                        ),
                        Err(VerifyError::Other(e)) => log::info!("stream_info {} : vérification {} : {e:#}", id.0, c.name),
                    }
                    let mut st = self.state.lock();
                    if st.served.len() >= 200 {
                        st.served.clear();
                    }
                    st.served.insert(id.0.clone(), info.content_length);
                    return Ok(info);
                }
                Ok(_) => log::warn!("stream_info {} via {} : taille inconnue", id.0, c.name),
                Err(e) => log::warn!("stream_info {} via {} : {e:#}", id.0, c.name),
            }
        }
        self.resolve_clients(id, true).map(|(i, _)| i)
    }

    /// Prépare le flux de secours (client TV) d'un titre démarré par [`Self::resolve_fast`]
    /// (bloquant ; sans effet si le titre n'a pas démarré ainsi).
    pub fn upgrade(&self, id: &VideoId) {
        // Le lecteur peut ne pas avoir encore obtenu son flux de démarrage : on l'attend
        // (au plus ~10 s).
        let mut expected = None;
        for _ in 0..40 {
            {
                let st = self.state.lock();
                if st.prepared.contains_key(&id.0) {
                    return;
                }
                expected = st.served.get(&id.0).copied();
            }
            if expected.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        let Some(expected) = expected else { return };
        if !self.state.lock().upgrading.insert(id.0.clone()) {
            return; // déjà en cours
        }
        let result = self.resolve_clients(id, true);
        self.state.lock().upgrading.remove(&id.0);
        match result {
            Ok((info, name)) => {
                if info.content_length != expected {
                    log::warn!(
                        "stream_info {} : flux de secours de taille différente ({} ≠ {expected}), bascule impossible",
                        id.0,
                        info.content_length
                    );
                    return;
                }
                log::info!("stream_info {} : flux de secours prêt ({name})", id.0);
                self.state.lock().prepared.insert(id.0.clone(), (info, name));
            }
            Err(e) => log::warn!("stream_info {} : flux de secours indisponible : {e:#}", id.0),
        }
    }

    fn resolve_uncached(&self, id: &VideoId) -> Result<(StreamInfo, &'static str)> {
        self.resolve_clients(id, false)
    }

    /// Essaie les clients dans l'ordre ; `skip_direct` : sans les clients sans JavaScript
    /// (déjà essayés et limités).
    fn resolve_clients(&self, id: &VideoId, skip_direct: bool) -> Result<(StreamInfo, &'static str)> {
        let mut errors = Vec::new();
        let mut unverified: Option<(StreamInfo, &'static str)> = None;
        let skip_first_direct = skip_direct;
        let mut skipped = false;
        for c in clients_in_order() {
            if skip_first_direct && !skipped && !c.needs_js {
                skipped = true;
                continue;
            }
            match self.try_client(c, id) {
                Ok(info) => match verify_stream(&self.http, &info, if c.needs_js { JS_CLIENT_URL_WAIT } else { Duration::ZERO }) {
                    Ok(()) => {
                        log::info!("stream_info {} : client {} (vérifié)", id.0, c.name);
                        return Ok((info, c.name));
                    }
                    Err(e) => {
                        log::warn!("stream_info {} via {} : flux non vérifié : {e:#}", id.0, c.name);
                        errors.push(format!("{} : {e:#}", c.name));
                        unverified.get_or_insert((info, c.name));
                    }
                },
                Err(e) => {
                    log::warn!("stream_info {} via {} : {e:#}", id.0, c.name);
                    errors.push(format!("{} : {e:#}", c.name));
                }
            }
        }
        if let Some((info, name)) = unverified {
            log::warn!("stream_info {} : aucun flux vérifié, flux partiel de {name}", id.0);
            return Ok((info, name));
        }
        bail!(
            "impossible d'obtenir un flux audio pour {} ({})",
            id.0,
            errors.join(" ; ")
        )
    }

    /// Résout avec un client précis (tests, diagnostic), sans vérification.
    #[cfg(test)]
    pub fn resolve_with(&self, client: &PlayerClient, id: &VideoId) -> Result<StreamInfo> {
        self.try_client(client, id)
    }

    /// `visitorData` : celui de la session, sinon obtenu une fois par `visitor_id`.
    fn visitor_data(&self) -> Option<String> {
        if let Some(v) = self.session.as_ref().and_then(|s| s.visitor_data.clone()).filter(|v| !v.is_empty()) {
            return Some(v);
        }
        let mut st = self.state.lock();
        if st.visitor_data.is_none() {
            match fetch_visitor_data(&self.http) {
                Ok(v) => st.visitor_data = Some(v),
                Err(e) => log::warn!("visitorData : {e:#}"),
            }
        }
        st.visitor_data.clone()
    }

    /// Player JS préparé (téléchargé et mis en cache disque par version).
    fn player(&self) -> Result<PlayerScript> {
        let mut st = self.state.lock();
        if let Some(p) = &st.player {
            if p.checked.elapsed() < PLAYER_RECHECK {
                return Ok(p.clone());
            }
        }
        let iframe = self
            .http
            .get(IFRAME_API_URL)
            .send()
            .and_then(|r| r.error_for_status())
            .and_then(|r| r.text())
            .context("iframe_api")?;
        let id = jsplayer::player_id_from_iframe_api(&iframe).ok_or_else(|| anyhow!("version du player introuvable dans iframe_api"))?;
        if let Some(p) = &mut st.player {
            if p.id == id {
                p.checked = Instant::now();
                return Ok(p.clone());
            }
        }
        let dir = self.cache_dir.clone().unwrap_or_else(|| std::env::temp_dir().join("YuRust-player"));
        let path = dir.join(format!("{id}.js"));
        let sts = match read_cached_sts(&path) {
            Some(sts) => sts,
            None => {
                let url = format!("{YT_ORIGIN}/s/player/{id}/{PLAYER_VARIANT}");
                let t = Instant::now();
                let js = self
                    .http
                    .get(&url)
                    .timeout(Duration::from_secs(60))
                    .send()
                    .and_then(|r| r.error_for_status())
                    .and_then(|r| r.text())
                    .with_context(|| format!("téléchargement du player {id}"))?;
                let prepared = jsplayer::prepare(&js).with_context(|| format!("préparation du player {id}"))?;
                std::fs::create_dir_all(&dir).with_context(|| format!("création de {}", dir.display()))?;
                let content = format!("// sts={}\n{}", prepared.signature_timestamp, prepared.script);
                std::fs::write(&path, content).with_context(|| format!("écriture de {}", path.display()))?;
                log::info!(
                    "player {id} préparé en {:?} (sts {}, {} candidat(s))",
                    t.elapsed(),
                    prepared.signature_timestamp,
                    prepared.candidates
                );
                prepared.signature_timestamp
            }
        };
        let p = PlayerScript { id, path, sts, checked: Instant::now() };
        st.player = Some(p.clone());
        Ok(p)
    }

    /// `signatureTimestamp` du player JS courant (requête `player` WEB_REMIX du suivi d'écoute).
    pub(crate) fn signature_timestamp(&self) -> Result<u32> {
        self.player().map(|p| p.sts)
    }

    fn try_client(&self, c: &PlayerClient, id: &VideoId) -> Result<StreamInfo> {
        let player = if c.needs_js { Some(self.player().context("player JS indisponible")?) } else { None };
        let visitor = self.visitor_data();
        let session = if c.cookies { self.session.as_ref() } else { None };
        let req = build_player_request(&self.http, c, id, session, visitor.as_deref(), player.as_ref().map(|p| p.sts));
        let resp = req.send().context("requête player")?;
        let status = resp.status();
        if !status.is_success() {
            bail!("HTTP {status}");
        }
        let v: Value = resp.json().context("réponse player illisible")?;
        match &player {
            Some(p) => {
                let path = p.path.clone();
                let mut decipher = |s: Option<&str>, n: Option<&str>| self.solver.solve(&path, s, n);
                pick_format_with(&v, now_secs(), Some(&mut decipher))
            }
            None => pick_format(&v, now_secs()),
        }
    }
}

/// Lit `// sts=NNN` en tête d'un player préparé en cache.
fn read_cached_sts(path: &Path) -> Option<u32> {
    use std::io::{BufRead, BufReader};
    let f = std::fs::File::open(path).ok()?;
    let mut first = String::new();
    BufReader::new(f).read_line(&mut first).ok()?;
    first.trim().strip_prefix("// sts=")?.parse().ok()
}

/// `visitorData` anonyme (endpoint InnerTube `visitor_id`).
fn fetch_visitor_data(http: &reqwest::blocking::Client) -> Result<String> {
    let body = json!({"context": {"client": {
        "clientName": "WEB_REMIX", "clientVersion": super::CLIENT_VERSION, "hl": "fr", "gl": "FR"
    }}});
    let v: Value = http
        .post(VISITOR_URL)
        .header("User-Agent", super::USER_AGENT)
        .header("Origin", super::ORIGIN)
        .json(&body)
        .send()
        .and_then(|r| r.error_for_status())
        .context("requête visitor_id")?
        .json()
        .context("réponse visitor_id illisible")?;
    let raw = v
        .pointer("/responseContext/visitorData")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("visitorData absent"))?;
    Ok(percent_decode(raw))
}

fn percent_decode(s: &str) -> String {
    url::form_urlencoded::parse(format!("x={}", s.replace('+', "%2B")).as_bytes())
        .next()
        .map(|(_, v)| v.into_owned())
        .unwrap_or_else(|| s.to_string())
}

/// Requête `player` d'un client (pure : construite sans être envoyée, testable).
pub(crate) fn build_player_request(
    http: &reqwest::blocking::Client,
    c: &PlayerClient,
    id: &VideoId,
    session: Option<&Session>,
    visitor_data: Option<&str>,
    signature_timestamp: Option<u32>,
) -> reqwest::blocking::RequestBuilder {
    let mut client = json!({
        "clientName": c.client_name,
        "clientVersion": c.client_version,
        "hl": "fr",
        "gl": "FR",
    });
    if let (Some(obj), Some(extra)) = (client.as_object_mut(), (c.extra)().as_object()) {
        for (k, v) in extra {
            obj.insert(k.clone(), v.clone());
        }
    }
    if let Some(vd) = visitor_data {
        client["visitorData"] = json!(vd);
    }
    let mut body = json!({
        "context": {"client": client},
        "videoId": id.0,
        "contentCheckOk": true,
        "racyCheckOk": true,
    });
    if let Some(sts) = signature_timestamp {
        body["playbackContext"] = json!({"contentPlaybackContext": {
            "signatureTimestamp": sts, "html5Preference": "HTML5_PREF_WANTS"
        }});
    }
    let mut req = http
        .post(PLAYER_URL)
        .header("User-Agent", c.user_agent)
        .header("X-YouTube-Client-Name", c.client_id)
        .header("X-YouTube-Client-Version", c.client_version)
        .header("Origin", YT_ORIGIN)
        .json(&body);
    if let Some(vd) = visitor_data {
        req = req.header("X-Goog-Visitor-Id", vd);
    }
    if let Some(s) = session.filter(|_| c.cookies) {
        let cookie = s.cookie_header();
        if !cookie.is_empty() {
            req = req.header("Cookie", cookie);
        }
        if let Some(auth) = s.authorization(YT_ORIGIN) {
            req = req
                .header("Authorization", auth)
                .header("X-Goog-AuthUser", "0")
                .header("X-Origin", YT_ORIGIN);
        }
    }
    req
}

/// Vérifie qu'un flux se lit au-delà de la limite de 1 Mio : `GET Range` sur
/// 1 Kio à partir de 2,2 Mo (ou sur la fin du fichier s'il est plus court) → 206.
/// Un 403 est réessayé chaque seconde tant que `wait` n'est pas écoulé (URL
/// pas encore active).
pub(crate) fn verify_stream(http: &reqwest::blocking::Client, info: &StreamInfo, wait: Duration) -> Result<()> {
    let started = Instant::now();
    loop {
        match verify_once(http, info) {
            Err(VerifyError::Forbidden(msg)) if started.elapsed() + Duration::from_secs(1) <= wait => {
                log::debug!("vérification : {msg}, nouvel essai");
                std::thread::sleep(Duration::from_secs(1));
            }
            Err(VerifyError::Forbidden(msg)) => bail!("{msg}"),
            Err(VerifyError::Other(e)) => return Err(e),
            Ok(()) => {
                if started.elapsed() > Duration::from_millis(500) {
                    log::info!("flux actif après {:?}", started.elapsed());
                }
                return Ok(());
            }
        }
    }
}

enum VerifyError {
    Forbidden(String),
    Other(anyhow::Error),
}

fn verify_once(http: &reqwest::blocking::Client, info: &StreamInfo) -> Result<(), VerifyError> {
    let len = info.content_length;
    if len == 0 {
        return Err(VerifyError::Other(anyhow!("taille inconnue")));
    }
    let start = if len > VERIFY_OFFSET + 1024 { VERIFY_OFFSET } else { len.saturating_sub(1024) };
    let end = (start + 1023).min(len - 1);
    let resp = http
        .get(&info.url)
        .header("Range", format!("bytes={start}-{end}"))
        .timeout(Duration::from_secs(15))
        .send()
        .map_err(|e| VerifyError::Other(anyhow!("requête de vérification : {e}")))?;
    let status = resp.status().as_u16();
    match status {
        206 => Ok(()),
        403 => Err(VerifyError::Forbidden(format!("Range bytes={start}-{end} → HTTP 403"))),
        _ => Err(VerifyError::Other(anyhow!("Range bytes={start}-{end} → HTTP {status}"))),
    }
}

/// Choisit le format audio dans une réponse `player` (pur, testable hors ligne).
/// Sans déchiffreur : un format qui n'a qu'un `signatureCipher` est refusé.
pub(crate) fn pick_format(v: &Value, now: u64) -> Result<StreamInfo> {
    pick_format_with(v, now, None)
}

/// Déchiffreur : `(s, n)` → valeurs transformées.
pub(crate) type Decipher<'a> = &'a mut dyn FnMut(Option<&str>, Option<&str>) -> Result<Solved>;

/// Comme [`pick_format`] ; avec `decipher`, les formats `signatureCipher` sont
/// acceptés (signature placée dans le paramètre `sp`) et le paramètre `n` de
/// l'URL est transformé.
///
/// Priorité à l'itag 140 (`audio/mp4`, AAC-LC 128 kbit/s), sinon l'`audio/mp4`
/// de plus haut débit.
pub(crate) fn pick_format_with(v: &Value, now: u64, decipher: Option<Decipher<'_>>) -> Result<StreamInfo> {
    let status = v.pointer("/playabilityStatus/status").and_then(Value::as_str);
    if let Some(s) = status {
        if s != "OK" {
            let reason = v
                .pointer("/playabilityStatus/reason")
                .and_then(Value::as_str)
                .unwrap_or("");
            bail!("lecture refusée ({s}) {reason}");
        }
    }
    let formats: &[Value] = v
        .pointer("/streamingData/adaptiveFormats")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mp4_audio: Vec<&Value> = formats
        .iter()
        .filter(|f| {
            f.get("mimeType")
                .and_then(Value::as_str)
                .is_some_and(|m| m.starts_with("audio/mp4"))
        })
        .collect();
    if mp4_audio.is_empty() {
        bail!("aucun format audio/mp4 dans la réponse");
    }
    let cipher_of = |f: &Value| f.get("signatureCipher").or_else(|| f.get("cipher")).and_then(Value::as_str).map(str::to_string);
    let usable: Vec<&&Value> = mp4_audio
        .iter()
        .filter(|f| f.get("url").and_then(Value::as_str).is_some() || (decipher.is_some() && cipher_of(f).is_some()))
        .collect();
    if usable.is_empty() {
        if mp4_audio.iter().any(|f| cipher_of(f).is_some()) {
            bail!("les formats audio n'ont qu'un signatureCipher : déchiffrement de signature indisponible pour ce client");
        }
        bail!("aucun format audio/mp4 avec URL directe");
    }
    let best = usable
        .iter()
        .find(|f| f.get("itag").and_then(Value::as_u64) == Some(140))
        .or_else(|| {
            usable
                .iter()
                .max_by_key(|f| f.get("bitrate").and_then(Value::as_u64).unwrap_or(0))
        })
        .ok_or_else(|| anyhow!("aucun format exploitable"))?;

    // URL de base, signature chiffrée et nom de son paramètre.
    let (base_url, s, sp) = match best.get("url").and_then(Value::as_str) {
        Some(u) => (u.to_string(), None, None),
        None => {
            let cipher = cipher_of(best).ok_or_else(|| anyhow!("URL absente"))?;
            let mut url = None;
            let mut s = None;
            let mut sp = None;
            for (k, val) in url::form_urlencoded::parse(cipher.as_bytes()) {
                match k.as_ref() {
                    "url" => url = Some(val.into_owned()),
                    "s" => s = Some(val.into_owned()),
                    "sp" => sp = Some(val.into_owned()),
                    _ => {}
                }
            }
            let url = url.ok_or_else(|| anyhow!("signatureCipher sans url"))?;
            let s = s.ok_or_else(|| anyhow!("signatureCipher sans s"))?;
            (url, Some(s), Some(sp.unwrap_or_else(|| "signature".to_string())))
        }
    };
    let n = url_param_decoded(&base_url, "n");
    let url = match decipher {
        Some(d) if s.is_some() || n.is_some() => {
            let solved = d(s.as_deref(), n.as_deref()).context("déchiffrement s/n")?;
            rebuild_url(&base_url, solved.n.as_deref(), sp.as_deref().zip(solved.sig.as_deref()))?
        }
        _ => base_url,
    };
    let content_length = best
        .get("contentLength")
        .and_then(Value::as_str)
        .and_then(|s| s.parse::<u64>().ok())
        .or_else(|| query_param(&url, "clen").and_then(|s| s.parse().ok()))
        .ok_or_else(|| anyhow!("taille du flux inconnue (contentLength absent)"))?;
    let expires_at = query_param(&url, "expire")
        .and_then(|s| s.parse::<u64>().ok())
        .or_else(|| {
            v.pointer("/streamingData/expiresInSeconds")
                .and_then(Value::as_str)
                .and_then(|s| s.parse::<u64>().ok())
                .map(|d| now + d)
        })
        .unwrap_or(now + 1800);
    Ok(StreamInfo {
        url,
        mime: best
            .get("mimeType")
            .and_then(Value::as_str)
            .unwrap_or("audio/mp4")
            .to_string(),
        bitrate: best
            .get("averageBitrate")
            .or_else(|| best.get("bitrate"))
            .and_then(Value::as_u64)
            .unwrap_or(0) as u32,
        content_length,
        expires_at,
    })
}

fn url_param_decoded(url: &str, name: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    parsed.query_pairs().find(|(k, _)| k == name).map(|(_, v)| v.into_owned())
}

/// Remplace `n` et ajoute la signature (`sp=sig`) dans l'URL.
fn rebuild_url(base: &str, n: Option<&str>, sig: Option<(&str, &str)>) -> Result<String> {
    let mut u = url::Url::parse(base).context("URL de flux invalide")?;
    let pairs: Vec<(String, String)> = u
        .query_pairs()
        .filter(|(k, _)| sig.is_none_or(|(sp, _)| k != sp))
        .map(|(k, v)| {
            let v = if k == "n" { n.map(str::to_string).unwrap_or_else(|| v.into_owned()) } else { v.into_owned() };
            (k.into_owned(), v)
        })
        .collect();
    {
        let mut q = u.query_pairs_mut();
        q.clear();
        for (k, v) in &pairs {
            q.append_pair(k, v);
        }
        if let Some((sp, value)) = sig {
            q.append_pair(sp, value);
        }
    }
    Ok(u.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::jsengine::Engine;
    use std::path::PathBuf;

    fn fixture_path(name: &str) -> PathBuf {
        [env!("CARGO_MANIFEST_DIR"), "tests", "fixtures", name].iter().collect()
    }

    fn fixture_json(name: &str) -> Value {
        serde_json::from_str(&std::fs::read_to_string(fixture_path(name)).unwrap()).unwrap()
    }

    /// Entrées réelles de la réponse `player` TV_SAMSUNG enregistrée
    /// (`player_tv_samsung.json`, itag 140) et sorties obtenues avec le player
    /// `a5c2aafe` : l'URL ainsi déchiffrée a répondu 206 à `Range: bytes=3000000-`.
    const CIPHER_S: &str = "uuE0s2JYwRAIgEFSNT-Is0CP60mVoxv2NcETA-Z7LnWdv6npgcFzw-GkCICeM0eFiYXc6VlH9MSNJdyBQ0ooVZoVjJ0hHUSMGe1bTT";
    const CIPHER_N: &str = "2lZRbYUkPFlEP6Bx4_";
    const SOLVED_S: &str = "AE0s2JYwRAIgEFSNT-Is0CP60mVoxv2NcETu-Z7LnWdv6npgcFzw-GkCICeM0eFiYXc6VlH9MSNJdyBQ0ooVZoVjJ0hHUSMGe1bT";
    const SOLVED_N: &str = "ytv13k3lvhLqpQ";

    #[test]
    fn decipher_with_recorded_player() {
        std::thread::Builder::new()
            .stack_size(crate::api::jsengine::ENGINE_STACK)
            .spawn(decipher_with_recorded_player_inner)
            .unwrap()
            .join()
            .unwrap();
    }

    fn decipher_with_recorded_player_inner() {
        let js = std::fs::read_to_string(fixture_path("player_a5c2aafe_base.js")).unwrap();
        let prepared = jsplayer::prepare(&js).unwrap();
        assert_eq!(prepared.signature_timestamp, 20760);
        assert_eq!(prepared.candidates, 1);

        let mut engine = Engine::new();
        engine.load_script(&prepared.script).unwrap();
        let solved = engine.solve(Some(CIPHER_S), Some(CIPHER_N)).unwrap();
        assert_eq!(solved.sig.as_deref(), Some(SOLVED_S));
        assert_eq!(solved.n.as_deref(), Some(SOLVED_N));
        // n seul (formats à URL directe avec `n`).
        assert_eq!(engine.solve(None, Some(CIPHER_N)).unwrap().n.as_deref(), Some(SOLVED_N));

        // Réponse TV chiffrée → URL finale avec signature et n transformés.
        let v = fixture_json("player_tv_samsung.json");
        let mut decipher = |s: Option<&str>, n: Option<&str>| engine.solve(s, n);
        let info = pick_format_with(&v, 0, Some(&mut decipher)).unwrap();
        assert!(info.url.contains("itag=140"));
        assert!(info.url.contains(&format!("&n={SOLVED_N}")), "{}", info.url);
        assert!(info.url.ends_with(&format!("&sig={SOLVED_S}")), "{}", info.url);
        assert!(!info.url.contains(CIPHER_N));
        assert!(info.content_length > 3_000_000);
        assert!(info.mime.starts_with("audio/mp4"));
    }

    #[test]
    fn cipher_without_decipher_is_refused() {
        let e = pick_format(&fixture_json("player_tv_samsung.json"), 0).unwrap_err().to_string();
        assert!(e.contains("signatureCipher"), "{e}");
    }

    #[test]
    fn rebuild_url_replaces_n_and_appends_sig() {
        let u = rebuild_url(
            "https://x.googlevideo.com/videoplayback?a=1&n=old&c=TVHTML5",
            Some("new"),
            Some(("sig", "S/+=")),
        )
        .unwrap();
        assert_eq!(u, "https://x.googlevideo.com/videoplayback?a=1&n=new&c=TVHTML5&sig=S%2F%2B%3D");
        assert_eq!(url_param_decoded(&u, "sig").as_deref(), Some("S/+="));
    }

    fn fake_session() -> Session {
        Session {
            cookies: vec![("SAPISID".into(), "fake".into()), ("SID".into(), "fakesid".into())],
            visitor_data: Some("VDsession".into()),
            datasync_id: None,
        }
    }

    /// Réseau : démarrage rapide sur un titre au flux limité, puis flux complet préparé ;
    /// les octets des deux URLs doivent être identiques pour que la bascule soit sans couture.
    /// `cargo test -p ytm-core network_fast_start_then_upgrade -- --ignored --nocapture`
    #[test]
    #[ignore = "réseau : appelle YouTube"]
    fn network_fast_start_then_upgrade() {
        let ids = std::env::var("DIAG_IDS").unwrap_or_else(|_| "fSd2-yg0JFA,5kf53YGy-aE".into());
        let http = reqwest::blocking::Client::new();
        let get = |url: &str, a: u64, b: u64| -> (u16, Vec<u8>) {
            let r = http.get(url).header("Range", format!("bytes={a}-{b}")).send().unwrap();
            let st = r.status().as_u16();
            (st, r.bytes().map(|b| b.to_vec()).unwrap_or_default())
        };
        for id in ids.split(',') {
            let r = StreamResolver::new(reqwest::blocking::Client::new(), None);
            let vid = VideoId(id.into());
            let t = Instant::now();
            let fast = r.resolve_fast(&vid).unwrap();
            let limited = r.state.lock().served.contains_key(id);
            eprintln!("{id} : démarrage en {:?} (servi rapide : {limited}), {} octets", t.elapsed(), fast.content_length);
            let t = Instant::now();
            r.upgrade(&vid);
            let full = r.resolve_fast(&vid).unwrap();
            eprintln!("{id} : flux de secours en {:?}, URL différente (TV) : {}", t.elapsed(), full.url != fast.url);
            for (a, b) in [(0u64, 4095u64), (1_500_000, 1_504_095)] {
                let (s1, d1) = get(&fast.url, a, b);
                let (s2, d2) = get(&full.url, a, b);
                eprintln!("  plage {a}-{b} : rapide {s1}, secours {s2}, octets identiques : {}", d1 == d2 && !d1.is_empty());
            }
            let (s, _) = get(&full.url, 3_000_000, 3_001_023);
            eprintln!("  secours au-delà de la limite (3 Mo) : HTTP {s}");
            // Cas réel de bascule : flux rapide (VISIONOS) puis flux du client TV.
            let tv = r.resolve_with(client_by_name("TV_SAMSUNG").unwrap(), &vid).unwrap();
            let _ = verify_stream(&http, &tv, JS_CLIENT_URL_WAIT);
            eprintln!("  TV : {} octets (rapide : {}), mime identique : {}", tv.content_length, fast.content_length, tv.mime == fast.mime);
            for (a, b) in [(0u64, 4095u64), (1_500_000, 1_504_095), (2_000_000, 2_004_095)] {
                let (s1, d1) = get(&fast.url, a, b);
                let (s2, d2) = get(&tv.url, a, b);
                eprintln!("  plage {a}-{b} : rapide {s1}, TV {s2}, octets identiques : {}", d1 == d2 && !d1.is_empty());
            }
        }
    }

    /// Réseau : saut loin dans un titre juste après son démarrage rapide ; la
    /// re-résolution doit donner un flux lisible au-delà de la limite, jamais le flux bridé.
    /// `cargo test -p ytm-core network_seek_right_after_fast_start -- --ignored --nocapture`
    #[test]
    #[ignore = "réseau : appelle YouTube"]
    fn network_seek_right_after_fast_start() {
        let ids = std::env::var("DIAG_IDS").unwrap_or_else(|_| "fSd2-yg0JFA,5kf53YGy-aE".into());
        let http = reqwest::blocking::Client::new();
        for id in ids.split(',') {
            let r = std::sync::Arc::new(StreamResolver::new(reqwest::blocking::Client::new(), None));
            let vid = VideoId(id.into());
            let fast = r.resolve_fast(&vid).unwrap();
            let (r2, v2) = (std::sync::Arc::clone(&r), vid.clone());
            let up = std::thread::spawn(move || r2.upgrade(&v2));
            std::thread::sleep(Duration::from_millis(1500));
            let t = Instant::now();
            let again = r.resolve_fast(&vid).unwrap();
            let st = http.get(&again.url).header("Range", "bytes=3000000-3001023").send().unwrap().status().as_u16();
            eprintln!("{id} : re-résolution en {:?}, autre URL : {}, HTTP au-delà de 3 Mo : {st}", t.elapsed(), again.url != fast.url);
            assert_eq!(st, 206);
            up.join().unwrap();
        }
    }

    #[test]
    fn prepared_stream_is_served_only_well_before_expiry() {
        let info = |expires_at| StreamInfo { url: String::new(), mime: String::new(), bitrate: 0, content_length: 1, expires_at };
        let now = 1_000_000;
        assert!(prepared_usable(&info(now + 6 * 3600), now));
        assert!(!prepared_usable(&info(now + 60), now));
        assert!(!prepared_usable(&info(now - 1), now));
        assert!(prepared_usable(&info(0), now)); // expiration inconnue
    }

    #[test]
    fn cookies_go_only_to_clients_that_accept_them() {
        let http = reqwest::blocking::Client::new();
        let s = fake_session();
        let id = VideoId("abc".into());
        for c in &CLIENTS {
            let req = build_player_request(&http, c, &id, Some(&s), Some("VD"), Some(20760)).build().unwrap();
            let h = req.headers();
            assert_eq!(h.get("X-Goog-Visitor-Id").unwrap(), "VD", "{}", c.name);
            if c.cookies {
                assert_eq!(h.get("Cookie").unwrap(), "SAPISID=fake; SID=fakesid", "{}", c.name);
                assert!(h.get("Authorization").unwrap().to_str().unwrap().starts_with("SAPISIDHASH "));
                assert_eq!(h.get("X-Goog-AuthUser").unwrap(), "0");
            } else {
                assert!(h.get("Cookie").is_none() && h.get("Authorization").is_none(), "{}", c.name);
            }
            let body: Value = serde_json::from_slice(req.body().unwrap().as_bytes().unwrap()).unwrap();
            assert_eq!(body["context"]["client"]["visitorData"], "VD");
            assert_eq!(body["playbackContext"]["contentPlaybackContext"]["signatureTimestamp"], 20760);
        }
        // Ordre documenté.
        let names: Vec<&str> = CLIENTS.iter().map(|c| c.name).collect();
        assert_eq!(names, ["VISIONOS", "TV_SAMSUNG", "ANDROID_VR", "IOS", "ANDROID"]);
        assert!(client_by_name("TV_SAMSUNG").unwrap().needs_js);
    }

    #[test]
    fn cached_sts_header() {
        let p = std::env::temp_dir().join(format!("ytm-sts-{}.js", std::process::id()));
        std::fs::write(&p, "// sts=20760\nvar x;").unwrap();
        assert_eq!(read_cached_sts(&p), Some(20760));
        let _ = std::fs::remove_file(&p);
        assert_eq!(percent_decode("Cgt%3D%3D"), "Cgt==");
    }

    fn range_status(url: &str, range: &str) -> u16 {
        reqwest::blocking::Client::new().get(url).header("Range", range).send().unwrap().status().as_u16()
    }

    /// `cargo test api::stream::tests::network -- --ignored --nocapture`
    #[test]
    #[ignore = "réseau : appelle YouTube"]
    fn network_tv_deciphered_stream_reads_past_1mib() {
        let r = StreamResolver::new(reqwest::blocking::Client::new(), None);
        let tv = client_by_name("TV_SAMSUNG").unwrap();
        let info = r.resolve_with(tv, &VideoId("ARfJ55bUAw0".into())).unwrap();
        assert!(info.url.contains("c=TVHTML5"));
        verify_stream(&reqwest::blocking::Client::new(), &info, JS_CLIENT_URL_WAIT).unwrap();
        let st = range_status(&info.url, "bytes=3000000-3001023");
        eprintln!("TV_SAMSUNG anonyme, URL déchiffrée : Range 3000000- → {st}");
        assert_eq!(st, 206);
    }

    /// Diagnostic : TV_SAMSUNG sur plusieurs titres avec un même résolveur,
    /// anonyme puis connecté si une session existe. `resolve_with` ne vérifie
    /// pas : on applique ici `verify_stream` (attente d'activation de l'URL)
    /// avant de lire la plage à 3 Mo.
    #[test]
    #[ignore = "réseau : diagnostic"]
    fn network_diag_tv_several_titles() {
        let ids = ["ARfJ55bUAw0", "YWYJxrN6RD8", "RRMbhEdmhYw", "QmR4zLcORNc", "4j064xpolDw"];
        let mut sessions = vec![("anonyme", None)];
        if let Ok(Some(s)) = crate::testutil::saved_session() {
            sessions.push(("connecté", Some(s)));
        }
        for (label, s) in sessions {
            let r = StreamResolver::new(reqwest::blocking::Client::new(), s);
            for id in ids {
                let res = r.resolve_with(client_by_name("TV_SAMSUNG").unwrap(), &VideoId(id.into()));
                match res {
                    Ok(info) => {
                        let t = Instant::now();
                        let verified = verify_stream(&reqwest::blocking::Client::new(), &info, JS_CLIENT_URL_WAIT);
                        eprintln!(
                            "{label} {id} : {} octets, vérification {:?} en {:?}, Range 3M → {}",
                            info.content_length,
                            verified.map_err(|e| e.to_string()),
                            t.elapsed(),
                            range_status(&info.url, "bytes=3000000-3001023")
                        )
                    }
                    Err(e) => eprintln!("{label} {id} : {e:#}"),
                }
            }
        }
    }

    /// Chemin connecté : lit la session DPAPI existante (`auth::load`) ; sans
    /// session, le test le signale et s'arrête. Aucune valeur de session n'est
    /// affichée.
    #[test]
    #[ignore = "réseau + session connectée"]
    fn network_logged_in_cookie_clients() {
        let Some(session) = crate::testutil::saved_session().unwrap() else {
            eprintln!("pas de session enregistrée : test connecté non exécuté");
            return;
        };
        assert!(session.authorization(YT_ORIGIN).is_some(), "session sans SAPISID");
        let r = StreamResolver::new(reqwest::blocking::Client::new(), Some(session));
        let id = VideoId("ARfJ55bUAw0".into());
        let mut ok = 0;
        for name in ["TV_SAMSUNG"] {
            match r.resolve_with(client_by_name(name).unwrap(), &id) {
                Ok(info) => {
                    let _ = verify_stream(&reqwest::blocking::Client::new(), &info, JS_CLIENT_URL_WAIT);
                    let st = range_status(&info.url, "bytes=3000000-3001023");
                    eprintln!("{name} connecté (cookies) : Range 3000000- → {st}");
                    if st == 206 {
                        ok += 1;
                    }
                }
                Err(e) => eprintln!("{name} connecté : {e:#}"),
            }
        }
        let (info, client) = r.resolve_detailed(&id).unwrap();
        eprintln!("resolve connecté : client retenu {client}, {} octets", info.content_length);
        assert!(ok >= 1, "aucun client à cookies n'a donné de flux complet");
    }
}
