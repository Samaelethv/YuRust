//! Statistiques d'écoute, propres à l'application.
//!
//! * **Journal** (`stats.jsonl`, une écoute par ligne) : chaque titre écouté au moins
//!   [`MIN_LISTEN_SECS`] secondes sur cet appareil, avec le temps réellement écouté.
//! * **Compte Google** : l'historique YouTube Music du compte (`FEmusic_history`) contient aussi
//!   ce qui a été écouté ailleurs (téléphone, autre PC, application officielle). À chaque
//!   synchronisation, les titres de l'historique absents du journal à la même période y sont
//!   ajoutés (source [`Source::Account`], date estimée d'après la section : « Hier », « Cette
//!   semaine », « novembre »…, durée = durée du titre).
//! * **Calcul** ([`compute`]) : pur, testable, mêmes règles sur PC et Android.
//!
//! Les dates « locales » utilisent le décalage horaire passé par l'appelant (secondes à ajouter à
//! l'heure UTC), pour rester sans dépendance de fuseau.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::api::HistorySection;
use crate::model::{AlbumRef, ArtistRef, BrowseId, LikeStatus, Thumbnail, Track, VideoId};

/// Secondes d'écoute avant qu'un titre compte.
pub const MIN_LISTEN_SECS: f64 = 10.0;
/// Taille maximale du journal (les plus anciennes écoutes sont oubliées au-delà).
pub const MAX_EVENTS: usize = 100_000;
/// Durée supposée d'un titre importé du compte dont la durée est inconnue.
const DEFAULT_TRACK_SECS: u32 = 180;
const DAY: i64 = 86_400;

/// Origine d'une écoute.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// Écoutée dans l'application, sur cet appareil (durée et heure exactes).
    #[default]
    Local,
    /// Ajoutée depuis l'historique du compte (date approximative, durée du titre).
    Account,
    /// Écoutée dans l'application sur un autre appareil (exacte).
    Device,
}

/// Une écoute du journal (clés courtes : le fichier peut compter des dizaines de milliers de lignes).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlayEvent {
    /// Identifiant stable (« début:vidéo »), le même sur tous les appareils.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(rename = "v")]
    pub video_id: String,
    #[serde(rename = "t")]
    pub title: String,
    #[serde(rename = "a", default)]
    pub artists: Vec<ArtistRef>,
    #[serde(rename = "al", default, skip_serializing_if = "Option::is_none")]
    pub album: Option<AlbumRef>,
    #[serde(rename = "th", default, skip_serializing_if = "Vec::is_empty")]
    pub thumbnails: Vec<Thumbnail>,
    #[serde(rename = "d", default, skip_serializing_if = "Option::is_none")]
    pub duration_secs: Option<u32>,
    /// Secondes écoutées.
    #[serde(rename = "s")]
    pub secs: u32,
    /// Début de l'écoute (secondes Unix).
    #[serde(rename = "at")]
    pub at: u64,
    #[serde(rename = "src", default)]
    pub source: Source,
    /// Écoute importée du compte : période de sa section (pour la remplacer par l'écoute exacte
    /// d'un autre appareil quand elle arrive).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lo: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hi: Option<u64>,
}

impl PlayEvent {
    pub fn from_track(track: &Track, secs: u32, at: u64, source: Source) -> PlayEvent {
        PlayEvent {
            id: event_id(at, &track.video_id.0, source),
            video_id: track.video_id.0.clone(),
            title: track.title.clone(),
            artists: track.artists.clone(),
            album: track.album.clone(),
            thumbnails: keep_thumbnails(&track.thumbnails),
            duration_secs: track.duration_secs,
            secs,
            at,
            source,
            lo: None,
            hi: None,
        }
    }

    pub fn track(&self) -> Track {
        Track {
            video_id: VideoId(self.video_id.clone()),
            title: self.title.clone(),
            artists: self.artists.clone(),
            album: self.album.clone(),
            duration_secs: self.duration_secs,
            thumbnails: self.thumbnails.clone(),
            like_status: LikeStatus::Indifferent,
            not_interested: None,
        }
    }
}

/// Identifiant d'une écoute : début et vidéo suffisent (le même titre ne démarre pas à la même
/// seconde sur deux appareils).
fn event_id(at: u64, video_id: &str, source: Source) -> String {
    match source {
        Source::Account => format!("acct:{at}:{video_id}"),
        _ => format!("{at}:{video_id}"),
    }
}

/// Garde deux vignettes : une petite (listes) et une grande (pochettes), pour un journal léger.
fn keep_thumbnails(all: &[Thumbnail]) -> Vec<Thumbnail> {
    let mut sorted: Vec<&Thumbnail> = all.iter().collect();
    sorted.sort_by_key(|t| t.width);
    let small = sorted.iter().find(|t| t.width >= 100).or(sorted.last()).copied();
    let large = sorted.iter().rev().find(|t| t.width <= 600).or(sorted.first()).copied();
    let mut out: Vec<Thumbnail> = small.into_iter().cloned().collect();
    if let Some(l) = large {
        if out.first() != Some(l) {
            out.push(l.clone());
        }
    }
    out
}

// ------------------------------------------------------------------ journal

/// Journal d'écoutes sur disque.
pub struct StatsStore {
    path: PathBuf,
    events: Vec<PlayEvent>,
}

impl StatsStore {
    /// Ouvre (ou crée à la première écoute) le journal ; les lignes illisibles sont ignorées.
    pub fn open(path: impl Into<PathBuf>) -> StatsStore {
        let path = path.into();
        let mut events: Vec<PlayEvent> = fs::read_to_string(&path)
            .map(|s| s.lines().filter_map(|l| serde_json::from_str(l).ok()).collect())
            .unwrap_or_default();
        for e in &mut events {
            if e.id.is_empty() {
                e.id = event_id(e.at, &e.video_id, e.source);
            }
        }
        events.sort_by_key(|e| e.at);
        let mut store = StatsStore { path, events };
        if store.events.len() > MAX_EVENTS {
            let extra = store.events.len() - MAX_EVENTS;
            store.events.drain(..extra);
            if let Err(e) = store.rewrite() {
                log::warn!("statistiques : réécriture impossible : {e}");
            }
        }
        store
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Écoutes, de la plus ancienne à la plus récente.
    pub fn events(&self) -> &[PlayEvent] {
        &self.events
    }

    /// Ajoute une écoute de cet appareil (ignorée sous [`MIN_LISTEN_SECS`]). Renvoie `true` si
    /// elle a été retenue.
    pub fn record(&mut self, track: &Track, played_secs: f64, at: u64) -> std::io::Result<bool> {
        if !(played_secs >= MIN_LISTEN_SECS) {
            return Ok(false);
        }
        let ev = PlayEvent::from_track(track, played_secs.round() as u32, at, Source::Local);
        let line = serde_json::to_string(&ev).map_err(std::io::Error::other)?;
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        let mut f = fs::OpenOptions::new().create(true).append(true).open(&self.path)?;
        writeln!(f, "{line}")?;
        let pos = self.events.partition_point(|e| e.at <= at);
        self.events.insert(pos, ev);
        Ok(true)
    }

    /// Ajoute les écoutes de l'historique du compte absentes du journal. Renvoie leur nombre.
    pub fn import_account(&mut self, sections: &[HistorySection], now: u64, offset: i64) -> std::io::Result<usize> {
        let new = account_imports(&self.events, sections, now, offset);
        if new.is_empty() {
            return Ok(0);
        }
        let n = new.len();
        self.events.extend(new);
        self.events.sort_by_key(|e| e.at);
        if self.events.len() > MAX_EVENTS {
            let extra = self.events.len() - MAX_EVENTS;
            self.events.drain(..extra);
        }
        self.rewrite()?;
        Ok(n)
    }

    /// Écoutes de cet appareil commencées à partir de `since` (à envoyer aux autres appareils).
    pub fn local_since(&self, since: u64) -> Vec<PlayEvent> {
        self.events.iter().filter(|e| e.source == Source::Local && e.at >= since).cloned().collect()
    }

    /// Ajoute les écoutes reçues des autres appareils (celles déjà connues sont ignorées) et retire
    /// les écoutes approximatives du compte qu'elles remplacent. Renvoie le nombre d'ajouts.
    pub fn merge_device(&mut self, incoming: Vec<PlayEvent>) -> std::io::Result<usize> {
        let (events, added) = merge_device_events(std::mem::take(&mut self.events), incoming);
        self.events = events;
        if added > 0 {
            if self.events.len() > MAX_EVENTS {
                let extra = self.events.len() - MAX_EVENTS;
                self.events.drain(..extra);
            }
            self.rewrite()?;
        }
        Ok(added)
    }

    /// Réécrit tout le fichier (écriture atomique : fichier temporaire puis renommage).
    fn rewrite(&self) -> std::io::Result<()> {
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        let mut out = String::with_capacity(self.events.len() * 200);
        for e in &self.events {
            out.push_str(&serde_json::to_string(e).map_err(std::io::Error::other)?);
            out.push('\n');
        }
        let tmp = self.path.with_extension("jsonl.tmp");
        fs::write(&tmp, out)?;
        fs::rename(&tmp, &self.path)
    }
}

/// Fusion des écoutes reçues d'autres appareils (logique pure) : voir [`StatsStore::merge_device`].
pub fn merge_device_events(mut events: Vec<PlayEvent>, incoming: Vec<PlayEvent>) -> (Vec<PlayEvent>, usize) {
    let mut ids: HashSet<String> = events.iter().map(|e| e.id.clone()).collect();
    let mut added = 0;
    for mut ev in incoming {
        if ev.video_id.is_empty() || ev.secs == 0 {
            continue;
        }
        if ev.id.is_empty() {
            ev.id = event_id(ev.at, &ev.video_id, Source::Local);
        }
        if !ids.insert(ev.id.clone()) {
            continue;
        }
        ev.source = Source::Device;
        ev.lo = None;
        ev.hi = None;
        // L'écoute exacte remplace l'écoute du compte qui la représentait.
        let at = ev.at;
        if let Some(pos) = events.iter().position(|e| {
            e.source == Source::Account && e.video_id == ev.video_id && {
                let (lo, hi) = match (e.lo, e.hi) {
                    (Some(lo), Some(hi)) => (lo, hi),
                    _ => (e.at.saturating_sub(36 * 3600), e.at + 36 * 3600),
                };
                at + DAY as u64 / 2 >= lo && at <= hi + DAY as u64 / 2
            }
        }) {
            events.remove(pos);
        }
        events.push(ev);
        added += 1;
    }
    events.sort_by_key(|e| e.at);
    (events, added)
}

/// Écoutes à ajouter depuis l'historique du compte (logique pure).
///
/// Un titre de l'historique n'est ajouté que si le journal n'a aucune écoute de ce titre dans la
/// période de sa section (élargie d'une demi-journée) : une écoute déjà comptée, ou déjà importée
/// lors d'une synchronisation précédente, n'est jamais comptée deux fois.
pub fn account_imports(existing: &[PlayEvent], sections: &[HistorySection], now: u64, offset: i64) -> Vec<PlayEvent> {
    let mut by_id: HashMap<&str, Vec<u64>> = HashMap::new();
    for e in existing {
        by_id.entry(e.video_id.as_str()).or_default().push(e.at);
    }
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for section in sections {
        let Some(w) = section_window(&section.title, now, offset) else { continue };
        let lo = w.lo.saturating_sub(DAY as u64 / 2);
        let hi = w.hi + DAY as u64 / 2;
        for t in &section.tracks {
            let id = t.video_id.0.as_str();
            if id.is_empty() || !seen.insert(id.to_string()) {
                continue;
            }
            let known = by_id.get(id).is_some_and(|ats| ats.iter().any(|&a| a >= lo && a <= hi));
            if !known {
                let secs = t.duration_secs.filter(|&d| d > 0).unwrap_or(DEFAULT_TRACK_SECS);
                let mut ev = PlayEvent::from_track(t, secs, w.at, Source::Account);
                ev.lo = Some(w.lo);
                ev.hi = Some(w.hi);
                out.push(ev);
            }
        }
    }
    out
}

/// Période couverte par une section de l'historique et date estimée de ses écoutes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SectionWindow {
    pub lo: u64,
    pub hi: u64,
    pub at: u64,
}

const MONTHS_FR: [&str; 12] =
    ["janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août", "septembre", "octobre", "novembre", "décembre"];
const MONTHS_EN: [&str; 12] =
    ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];

/// Reconnaît le titre d'une section (« Aujourd'hui », « Hier », « Cette semaine », « La semaine
/// dernière », « Ce mois-ci », « Le mois dernier », « novembre », « décembre 2025 », ou leurs
/// équivalents anglais). `None` si le titre est inconnu : la section est alors ignorée.
pub fn section_window(title: &str, now: u64, offset: i64) -> Option<SectionWindow> {
    let t = title.to_lowercase().replace('’', "'");
    let now_i = now as i64;
    let day0 = local_midnight(now_i, offset);
    let w = |lo: i64, hi: i64, at: i64| SectionWindow { lo: lo.max(0) as u64, hi: hi.max(0) as u64, at: at.clamp(0, now_i) as u64 };
    if t.contains("aujourd") || t.contains("today") {
        return Some(w(day0, now_i, (now_i - 3600).max(day0)));
    }
    if t.contains("hier") || t.contains("yesterday") {
        return Some(w(day0 - DAY, day0 - 1, day0 - DAY / 2));
    }
    if t.contains("semaine dernière") || t.contains("semaine derniere") || t.contains("last week") {
        return Some(w(now_i - 15 * DAY, now_i, day0 - 10 * DAY + DAY / 2));
    }
    if t.contains("semaine") || t.contains("this week") {
        return Some(w(now_i - 8 * DAY, now_i, day0 - 3 * DAY + DAY / 2));
    }
    if t.contains("mois dernier") || t.contains("last month") {
        return Some(w(now_i - 63 * DAY, now_i, day0 - 45 * DAY));
    }
    if t.contains("ce mois") || t.contains("this month") {
        return Some(w(now_i - 32 * DAY, now_i, day0 - 15 * DAY + DAY / 2));
    }
    let words: Vec<&str> = t.split(|c: char| !c.is_alphanumeric()).filter(|s| !s.is_empty()).collect();
    let month = words.iter().find_map(|wd| {
        MONTHS_FR.iter().position(|m| m == wd).or_else(|| MONTHS_EN.iter().position(|m| m == wd))
    })? as u32
        + 1;
    let (cy, cm, _) = civil_from_days((now_i + offset).div_euclid(DAY));
    let year = words
        .iter()
        .find_map(|wd| wd.parse::<i64>().ok().filter(|y| (2000..=2100).contains(y)))
        .unwrap_or(if month <= cm { cy } else { cy - 1 });
    let lo = days_from_civil(year, month, 1) * DAY - offset;
    let (ny, nm) = if month == 12 { (year + 1, 1) } else { (year, month + 1) };
    let hi = days_from_civil(ny, nm, 1) * DAY - offset - 1;
    Some(w(lo, hi, (lo + 14 * DAY + DAY / 2).min(hi)))
}

// ------------------------------------------------------------------ calcul

/// Période affichée.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Period {
    /// 7 derniers jours (barres par jour).
    Week,
    /// 30 derniers jours (barres par jour).
    Month,
    /// 12 derniers mois (barres par mois).
    Year,
    /// Tout le journal (barres par mois).
    All,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TopTrack {
    pub track: Track,
    pub plays: u32,
    pub secs: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TopArtist {
    pub artist: ArtistRef,
    pub plays: u32,
    pub secs: u64,
    /// Pochette de son titre le plus écouté (le journal n'a pas les photos d'artistes).
    pub thumbnails: Vec<Thumbnail>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TopAlbum {
    pub album: AlbumRef,
    pub artist: String,
    pub plays: u32,
    pub secs: u64,
    pub thumbnails: Vec<Thumbnail>,
}

/// Une barre de la frise.
#[derive(Clone, Debug, PartialEq)]
pub struct Bucket {
    /// Début (secondes Unix).
    pub start: u64,
    /// Étiquette courte sous la barre (« lun. », « 14 », « janv. »).
    pub label: String,
    /// Étiquette complète (infobulle : « lundi 14 décembre », « janvier 2026 »).
    pub detail: String,
    pub secs: u64,
    pub plays: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StatsReport {
    pub total_secs: u64,
    pub plays: u32,
    pub unique_tracks: u32,
    pub unique_artists: u32,
    pub top_tracks: Vec<TopTrack>,
    pub top_artists: Vec<TopArtist>,
    pub top_albums: Vec<TopAlbum>,
    pub timeline: Vec<Bucket>,
    /// Secondes écoutées par heure de la journée (écoutes de l'app, tous appareils : l'heure des
    /// écoutes importées du compte est inconnue).
    pub by_hour: [u64; 24],
    /// Part des écoutes venues de l'historique du compte (0 à 1).
    pub account_share: f32,
    /// Première écoute du journal.
    pub since: Option<u64>,
}

const DAYS_SHORT: [&str; 7] = ["lun.", "mar.", "mer.", "jeu.", "ven.", "sam.", "dim."];
const DAYS_LONG: [&str; 7] = ["lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche"];
const MONTHS_SHORT: [&str; 12] =
    ["janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc."];

/// Statistiques de la période. `now` en secondes Unix, `offset` : décalage horaire local.
pub fn compute(events: &[PlayEvent], period: Period, now: u64, offset: i64) -> StatsReport {
    let now_i = now as i64;
    let today = (now_i + offset).div_euclid(DAY);
    let (cy, cm, _) = civil_from_days(today);
    let first_day = events.iter().map(|e| (e.at as i64 + offset).div_euclid(DAY)).min();

    // Frise : début de chaque barre en jours locaux depuis 1970.
    let mut timeline: Vec<Bucket> = Vec::new();
    let by_day = matches!(period, Period::Week | Period::Month);
    if by_day {
        let n = if period == Period::Week { 7 } else { 30 };
        for i in (0..n).rev() {
            let d = today - i;
            let (_, m, dd) = civil_from_days(d);
            let wd = weekday(d);
            timeline.push(Bucket {
                start: (d * DAY - offset).max(0) as u64,
                label: if period == Period::Week { DAYS_SHORT[wd].to_string() } else { dd.to_string() },
                detail: format!("{} {} {}", DAYS_LONG[wd], dd, MONTHS_FR[m as usize - 1]),
                secs: 0,
                plays: 0,
            });
        }
    } else {
        let months_back = match period {
            Period::Year => 11,
            _ => {
                let (fy, fm, _) = civil_from_days(first_day.unwrap_or(today));
                ((cy - fy) * 12 + cm as i64 - fm as i64).clamp(0, 59)
            }
        };
        for i in (0..=months_back).rev() {
            let idx = cy * 12 + (cm as i64 - 1) - i;
            let (y, m) = (idx.div_euclid(12), idx.rem_euclid(12) as u32 + 1);
            timeline.push(Bucket {
                start: (days_from_civil(y, m, 1) * DAY - offset).max(0) as u64,
                label: MONTHS_SHORT[m as usize - 1].to_string(),
                detail: format!("{} {}", MONTHS_FR[m as usize - 1], y),
                secs: 0,
                plays: 0,
            });
        }
    }
    let from = match period {
        Period::All => 0,
        _ => timeline.first().map(|b| b.start).unwrap_or(0),
    };

    let mut r = StatsReport { since: events.iter().map(|e| e.at).min(), ..Default::default() };
    let mut tracks: HashMap<&str, (usize, u32, u64)> = HashMap::new();
    let mut artists: HashMap<String, (ArtistRef, u32, u64, HashMap<&str, u32>)> = HashMap::new();
    let mut albums: HashMap<String, (usize, u32, u64)> = HashMap::new();
    let mut from_account = 0u32;

    for (i, e) in events.iter().enumerate() {
        if e.at < from || e.at > now + 60 {
            continue;
        }
        let secs = e.secs as u64;
        r.plays += 1;
        r.total_secs += secs;
        if e.source == Source::Account {
            from_account += 1;
        } else {
            // Écoutes exactes (cet appareil ou un autre) : l'heure est connue.
            let hour = (e.at as i64 + offset).rem_euclid(DAY) / 3600;
            r.by_hour[hour as usize] += secs;
        }
        if let Some(pos) = timeline.iter().rposition(|b| b.start <= e.at) {
            timeline[pos].secs += secs;
            timeline[pos].plays += 1;
        }
        let t = tracks.entry(e.video_id.as_str()).or_insert((i, 0, 0));
        t.0 = i; // la plus récente donne titre et pochette
        t.1 += 1;
        t.2 += secs;
        for a in &e.artists {
            let key = artist_key(a);
            if key.is_empty() {
                continue;
            }
            let entry = artists.entry(key).or_insert_with(|| (a.clone(), 0, 0, HashMap::new()));
            if entry.0.browse_id.is_none() && a.browse_id.is_some() {
                entry.0 = a.clone();
            }
            entry.1 += 1;
            entry.2 += secs;
            *entry.3.entry(e.video_id.as_str()).or_default() += 1;
        }
        if let Some(al) = &e.album {
            let key = al.browse_id.as_ref().map(|b| b.0.clone()).unwrap_or_else(|| al.name.to_lowercase());
            if !key.is_empty() {
                let entry = albums.entry(key).or_insert((i, 0, 0));
                entry.0 = i;
                entry.1 += 1;
                entry.2 += secs;
            }
        }
    }

    r.unique_tracks = tracks.len() as u32;
    r.unique_artists = artists.len() as u32;
    r.account_share = if r.plays > 0 { from_account as f32 / r.plays as f32 } else { 0.0 };
    r.timeline = timeline;

    let mut top_tracks: Vec<TopTrack> =
        tracks.values().map(|&(i, plays, secs)| TopTrack { track: events[i].track(), plays, secs }).collect();
    top_tracks.sort_by(|a, b| b.plays.cmp(&a.plays).then(b.secs.cmp(&a.secs)).then(a.track.title.cmp(&b.track.title)));
    top_tracks.truncate(10);
    r.top_tracks = top_tracks;

    let mut top_artists: Vec<TopArtist> = artists
        .into_values()
        .map(|(artist, plays, secs, per_track)| {
            let best = per_track.iter().max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0))).map(|(id, _)| *id);
            let thumbnails = best
                .and_then(|id| tracks.get(id))
                .map(|&(i, _, _)| events[i].thumbnails.clone())
                .unwrap_or_default();
            TopArtist { artist, plays, secs, thumbnails }
        })
        .collect();
    top_artists.sort_by(|a, b| b.plays.cmp(&a.plays).then(b.secs.cmp(&a.secs)).then(a.artist.name.cmp(&b.artist.name)));
    top_artists.truncate(10);
    r.top_artists = top_artists;

    let mut top_albums: Vec<TopAlbum> = albums
        .into_values()
        .filter_map(|(i, plays, secs)| {
            let e = &events[i];
            Some(TopAlbum {
                album: e.album.clone()?,
                artist: e.artists.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", "),
                plays,
                secs,
                thumbnails: e.thumbnails.clone(),
            })
        })
        .collect();
    top_albums.sort_by(|a, b| b.plays.cmp(&a.plays).then(b.secs.cmp(&a.secs)).then(a.album.name.cmp(&b.album.name)));
    top_albums.truncate(8);
    r.top_albums = top_albums;
    r
}

fn artist_key(a: &ArtistRef) -> String {
    match &a.browse_id {
        Some(BrowseId(id)) if !id.is_empty() => id.clone(),
        _ => a.name.trim().to_lowercase(),
    }
}

/// Durée lisible : « 42 min », « 3 h 05 », « 0 min ».
pub fn format_duration(secs: u64) -> String {
    let mins = secs / 60;
    if mins < 60 {
        format!("{mins} min")
    } else {
        format!("{} h {:02}", mins / 60, mins % 60)
    }
}

// ------------------------------------------------------------------ dates (calendrier civil)

/// Minuit local (secondes Unix) du jour contenant `t`.
fn local_midnight(t: i64, offset: i64) -> i64 {
    (t + offset).div_euclid(DAY) * DAY - offset
}

/// 0 = lundi.
fn weekday(days: i64) -> usize {
    (days + 3).rem_euclid(7) as usize
}

/// Jours depuis le 1970-01-01 (algorithme de H. Hinnant).
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    (y, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    // 2026-12-17 10:00 UTC (jeudi), heure de Paris (UTC+1).
    const NOW: u64 = 1_797_501_600;
    const OFF: i64 = 3600;

    fn track(id: &str, artist: &str, album: Option<&str>) -> Track {
        Track {
            video_id: VideoId(id.into()),
            title: format!("Titre {id}"),
            artists: vec![ArtistRef { name: artist.into(), browse_id: Some(BrowseId(format!("UC{artist}"))) }],
            album: album.map(|a| AlbumRef { name: a.into(), browse_id: Some(BrowseId(format!("MPRE{a}"))) }),
            duration_secs: Some(200),
            thumbnails: vec![Thumbnail { url: format!("https://i/{id}"), width: 120, height: 120 }],
            ..Default::default()
        }
    }

    fn ev(id: &str, artist: &str, secs: u32, at: u64, source: Source) -> PlayEvent {
        PlayEvent::from_track(&track(id, artist, Some("Album")), secs, at, source)
    }

    #[test]
    fn civil_dates_round_trip() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(civil_from_days(days_from_civil(2026, 12, 17)), (2026, 12, 17));
        assert_eq!(civil_from_days(days_from_civil(2024, 2, 29)), (2024, 2, 29));
        assert_eq!(civil_from_days((NOW as i64 + OFF).div_euclid(DAY)), (2026, 12, 17));
        assert_eq!(DAYS_LONG[weekday((NOW as i64).div_euclid(DAY))], "jeudi");
    }

    #[test]
    fn section_titles_are_recognised() {
        let day0 = local_midnight(NOW as i64, OFF) as u64;
        let today = section_window("Aujourd'hui", NOW, OFF).unwrap();
        assert_eq!(today.lo, day0);
        assert!(today.at >= day0 && today.at <= NOW);
        let y = section_window("Hier", NOW, OFF).unwrap();
        assert!(y.hi < day0 && y.lo == day0 - 86_400);
        assert!(section_window("Cette semaine", NOW, OFF).is_some());
        let lw = section_window("La semaine dernière", NOW, OFF).unwrap();
        assert!(lw.at < day0 - 7 * 86_400);
        // « mai » est dans « semaine » : seuls les mots entiers désignent un mois.
        let nov = section_window("Novembre", NOW, OFF).unwrap();
        assert_eq!(civil_from_days((nov.at as i64 + OFF).div_euclid(DAY)).1, 11);
        let jan = section_window("janvier", NOW, OFF).unwrap(); // janvier 2026, pas 2027
        assert_eq!(civil_from_days((jan.at as i64 + OFF).div_euclid(DAY)).0, 2026);
        let dec25 = section_window("décembre 2025", NOW, OFF).unwrap();
        assert_eq!(civil_from_days((dec25.lo as i64 + OFF).div_euclid(DAY)), (2025, 12, 1));
        assert!(section_window("Recommandations", NOW, OFF).is_none());
    }

    #[test]
    fn account_history_is_merged_without_double_counting() {
        let local = vec![ev("a", "X", 150, NOW - 3600, Source::Local)];
        let sections = vec![
            HistorySection { title: "Aujourd'hui".into(), tracks: vec![track("a", "X", None), track("b", "Y", None)] },
            HistorySection { title: "Hier".into(), tracks: vec![track("c", "Y", None)] },
            HistorySection { title: "Inconnu".into(), tracks: vec![track("d", "Z", None)] },
        ];
        let new = account_imports(&local, &sections, NOW, OFF);
        let ids: Vec<&str> = new.iter().map(|e| e.video_id.as_str()).collect();
        assert_eq!(ids, ["b", "c"], "« a » est déjà compté, la section inconnue est ignorée");
        assert!(new.iter().all(|e| e.source == Source::Account && e.secs == 200));

        // Le lendemain, « b » passe dans « Hier » : déjà importé, il n'est pas recompté.
        let mut all = local.clone();
        all.extend(new);
        let tomorrow = NOW + 86_400;
        let sections2 = vec![HistorySection { title: "Hier".into(), tracks: vec![track("b", "Y", None)] }];
        assert!(account_imports(&all, &sections2, tomorrow, OFF).is_empty());
        // Réécouté le lendemain sur un autre appareil : nouvelle écoute.
        let sections3 = vec![HistorySection { title: "Aujourd'hui".into(), tracks: vec![track("b", "Y", None)] }];
        assert_eq!(account_imports(&all, &sections3, tomorrow, OFF).len(), 1);
    }

    #[test]
    fn report_ranks_and_buckets() {
        let events = vec![
            ev("a", "X", 200, NOW - 2 * 86_400, Source::Local),
            ev("a", "X", 100, NOW - 3600, Source::Local),
            ev("b", "Y", 200, NOW - 3600 * 2, Source::Account),
            ev("c", "X", 60, NOW - 40 * 86_400, Source::Local), // hors des 7 jours
        ];
        let r = compute(&events, Period::Week, NOW, OFF);
        assert_eq!(r.plays, 3);
        assert_eq!(r.total_secs, 500);
        assert_eq!(r.unique_tracks, 2);
        assert_eq!(r.unique_artists, 2);
        assert_eq!(r.top_tracks[0].track.video_id.0, "a");
        assert_eq!(r.top_tracks[0].plays, 2);
        assert_eq!(r.top_artists[0].artist.name, "X");
        assert_eq!(r.timeline.len(), 7);
        assert_eq!(r.timeline[6].label, "jeu.");
        assert_eq!(r.timeline[6].secs, 300);
        assert_eq!(r.timeline[4].secs, 200);
        assert_eq!(r.by_hour.iter().sum::<u64>(), 300, "les écoutes du compte n'ont pas d'heure");
        assert!((r.account_share - 1.0 / 3.0).abs() < 1e-6);

        let all = compute(&events, Period::All, NOW, OFF);
        assert_eq!(all.plays, 4);
        assert_eq!(all.timeline.len(), 2, "novembre et décembre");
        assert_eq!(all.timeline[0].detail, "novembre 2026");
        assert_eq!(compute(&events, Period::Year, NOW, OFF).timeline.len(), 12);
    }

    #[test]
    fn store_records_and_reloads() {
        let dir = std::env::temp_dir().join(format!("ytm-stats-{}", std::process::id()));
        let path = dir.join("stats.jsonl");
        let _ = fs::remove_file(&path);
        let mut s = StatsStore::open(&path);
        assert!(!s.record(&track("a", "X", None), 4.0, NOW).unwrap(), "trop court");
        assert!(s.record(&track("a", "X", None), 95.4, NOW).unwrap());
        let sections = vec![HistorySection { title: "Hier".into(), tracks: vec![track("b", "Y", None)] }];
        assert_eq!(s.import_account(&sections, NOW, OFF).unwrap(), 1);
        assert!(s.record(&track("c", "X", None), 30.0, NOW + 10).unwrap());
        let s2 = StatsStore::open(&path);
        assert_eq!(s2.events().len(), 3);
        assert_eq!(s2.events()[0].video_id, "b");
        assert_eq!(s2.events()[1].secs, 95);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn device_plays_replace_account_guesses_and_are_not_duplicated() {
        // Le PC avait importé du compte une écoute faite sur le téléphone hier.
        let sections = vec![HistorySection { title: "Hier".into(), tracks: vec![track("b", "Y", None)] }];
        let mut events = account_imports(&[], &sections, NOW, OFF);
        events.push(ev("a", "X", 120, NOW - 600, Source::Local));
        // Le téléphone envoie son écoute exacte (hier à 21 h) et une autre ; la première arrive deux fois.
        let yesterday_21h = (local_midnight(NOW as i64, OFF) - 3 * 3600) as u64;
        let phone_b = ev("b", "Y", 95, yesterday_21h, Source::Local);
        let phone_c = ev("c", "Z", 200, NOW - 7200, Source::Local);
        let (events, added) = merge_device_events(events, vec![phone_b.clone(), phone_c, phone_b]);
        assert_eq!(added, 2);
        let b: Vec<&PlayEvent> = events.iter().filter(|e| e.video_id == "b").collect();
        assert_eq!(b.len(), 1, "l'écoute exacte remplace celle du compte");
        assert_eq!((b[0].source, b[0].secs), (Source::Device, 95));
        // Le PC reçoit ensuite ses propres écoutes en retour : ignorées.
        let own = events.iter().find(|e| e.video_id == "a").unwrap().clone();
        let (events, added) = merge_device_events(events, vec![own]);
        assert_eq!(added, 0);
        assert_eq!(events.len(), 3);
        // Et un import du compte ultérieur ne recompte pas « b ».
        assert!(account_imports(&events, &sections, NOW, OFF).is_empty());
        let r = compute(&events, Period::Week, NOW, OFF);
        assert_eq!(r.plays, 3);
        assert_eq!(r.by_hour.iter().sum::<u64>(), 120 + 95 + 200);
    }

    #[test]
    fn durations_are_readable() {
        assert_eq!(format_duration(59), "0 min");
        assert_eq!(format_duration(42 * 60), "42 min");
        assert_eq!(format_duration(3 * 3600 + 5 * 60), "3 h 05");
    }
}
