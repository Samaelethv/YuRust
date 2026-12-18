//! Paroles : analyse des réponses YouTube Music (`next` / `browse`) et de LRCLIB,
//! et format LRC. Aucune E/S ici (le réseau est dans `Client::lyrics`), aucun
//! parseur ne panique sur un JSON inattendu.

use anyhow::Result;
use serde_json::Value;

use crate::model::{LyricLine, Lyrics};

pub const SOURCE_YTMUSIC: &str = "YouTube Music";
pub const SOURCE_LRCLIB: &str = "LRCLIB";

/// Écart maximal toléré (secondes) entre la durée du titre et celle d'une entrée
/// LRCLIB trouvée par recherche.
pub const MAX_DURATION_GAP_SECS: f64 = 5.0;

// ---------------------------------------------------------------- LRC

/// Analyse un texte LRC (`[mm:ss.xx]texte`).
///
/// * plusieurs horodatages sur une ligne : une entrée par horodatage ;
/// * `[offset:±ms]` : décale tous les temps (positif = les paroles arrivent plus tôt,
///   convention LRC : `temps - offset`) ;
/// * les balises de métadonnées (`[ar:]`, `[ti:]`…) et les lignes sans horodatage sont ignorées ;
/// * une ligne horodatée au texte vide est conservée (pause instrumentale).
///
/// Résultat trié par temps (tri stable).
pub fn parse_lrc(input: &str) -> Vec<LyricLine> {
    let mut offset_ms: i64 = 0;
    let mut raw: Vec<(i64, String)> = Vec::new();
    for line in input.lines() {
        let mut rest = line.trim_start_matches('\u{feff}').trim();
        let mut stamps: Vec<i64> = Vec::new();
        while rest.starts_with('[') {
            let Some(end) = rest.find(']') else { break };
            let tag = &rest[1..end];
            if let Some(t) = parse_timestamp(tag) {
                stamps.push(t);
            } else if let Some((k, v)) = tag.split_once(':') {
                if k.trim().eq_ignore_ascii_case("offset") {
                    offset_ms = v.trim().parse().unwrap_or(0);
                }
                // autres balises (ar, ti, al, by, length…) : ignorées
            } else {
                break; // pas une balise : fait partie du texte
            }
            rest = rest[end + 1..].trim_start();
        }
        if stamps.is_empty() {
            continue;
        }
        let text = strip_word_timestamps(rest);
        for t in stamps {
            raw.push((t, text.clone()));
        }
    }
    raw.sort_by_key(|(t, _)| *t);
    raw.into_iter()
        .map(|(t, text)| LyricLine {
            start_ms: Some((t - offset_ms).clamp(0, u32::MAX as i64) as u32),
            text,
        })
        .collect()
}

/// `mm:ss`, `mm:ss.x`, `mm:ss.xx`, `mm:ss.xxx` (ou `:` au lieu de `.`) → millisecondes.
fn parse_timestamp(tag: &str) -> Option<i64> {
    let (m, rest) = tag.split_once(':')?;
    if m.is_empty() || !m.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (s, frac) = match rest.split_once(['.', ':']) {
        Some((s, f)) => (s, f),
        None => (rest, ""),
    };
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) || !frac.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let minutes: i64 = m.parse().ok()?;
    let secs: i64 = s.parse().ok()?;
    let ms: i64 = if frac.is_empty() {
        0
    } else {
        // 1 chiffre = dixièmes, 2 = centièmes, 3+ = millièmes
        let f: String = frac.chars().take(3).collect();
        let v: i64 = f.parse().ok()?;
        v * 10_i64.pow(3 - f.len() as u32)
    };
    Some(minutes * 60_000 + secs * 1000 + ms)
}

/// Retire les horodatages mot à mot `<mm:ss.xx>` du format LRC étendu.
fn strip_word_timestamps(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('<') {
        match rest[i..].find('>') {
            Some(j) if parse_timestamp(&rest[i + 1..i + j]).is_some() => {
                out.push_str(&rest[..i]);
                rest = &rest[i + j + 1..];
            }
            _ => {
                out.push_str(&rest[..=i]);
                rest = &rest[i + 1..];
            }
        }
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Paroles simples : une ligne par ligne de texte (les lignes vides séparent les couplets).
pub fn plain_lines(text: &str) -> Vec<LyricLine> {
    let mut lines: Vec<LyricLine> = text
        .lines()
        .map(|l| LyricLine { start_ms: None, text: l.trim().to_string() })
        .collect();
    while lines.last().is_some_and(|l| l.text.is_empty()) {
        lines.pop();
    }
    while lines.first().is_some_and(|l| l.text.is_empty()) {
        lines.remove(0);
    }
    lines
}

// ---------------------------------------------------------------- YouTube Music

/// `browseId` (`MPLYt…`) de l'onglet « Paroles » dans une réponse `next`.
pub fn lyrics_browse_id(next: &Value) -> Option<String> {
    fn walk(v: &Value) -> Option<String> {
        match v {
            Value::Object(m) => {
                if let Some(Value::String(id)) = m.get("browseId") {
                    if id.starts_with("MPLYt") {
                        return Some(id.clone());
                    }
                }
                m.values().find_map(walk)
            }
            Value::Array(a) => a.iter().find_map(walk),
            _ => None,
        }
    }
    walk(next)
}

fn find_key<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    match v {
        Value::Object(m) => m.get(key).or_else(|| m.values().find_map(|x| find_key(x, key))),
        Value::Array(a) => a.iter().find_map(|x| find_key(x, key)),
        _ => None,
    }
}

fn millis(v: &Value) -> Option<u32> {
    match v {
        Value::String(s) => s.trim().parse::<u64>().ok(),
        Value::Number(n) => n.as_u64(),
        _ => None,
    }
    .map(|n| n.min(u32::MAX as u64) as u32)
}

/// Paroles d'une réponse `browse` de l'onglet paroles :
/// * `timedLyricsModel` (clients mobiles) : synchronisées si chaque ligne a un
///   `cueRange.startTimeMilliseconds` (sans compte, YouTube ne renvoie que le texte) ;
/// * sinon `musicDescriptionShelfRenderer` (client web) : texte simple.
pub fn parse_youtube_lyrics(browse: &Value) -> Option<Lyrics> {
    if let Some(data) = find_key(browse, "timedLyricsData").and_then(Value::as_array) {
        let mut lines: Vec<LyricLine> = data
            .iter()
            .filter_map(|e| {
                let text = e.get("lyricLine")?.as_str()?.trim().to_string();
                let start = e
                    .get("cueRange")
                    .and_then(|c| c.get("startTimeMilliseconds").or_else(|| c.get("startTimeMs")))
                    .or_else(|| e.get("startTimeMs"))
                    .and_then(millis);
                Some(LyricLine { start_ms: start, text })
            })
            .collect();
        if lines.iter().any(|l| !l.text.is_empty()) {
            let synced = !lines.is_empty() && lines.iter().all(|l| l.start_ms.is_some());
            if synced {
                lines.sort_by_key(|l| l.start_ms);
            } else {
                for l in &mut lines {
                    l.start_ms = None;
                }
            }
            return Some(Lyrics { lines, synced, source: SOURCE_YTMUSIC.to_string() });
        }
    }
    let shelf = find_key(browse, "musicDescriptionShelfRenderer")?;
    let runs = shelf.get("description")?.get("runs")?.as_array()?;
    let text: String = runs.iter().filter_map(|r| r.get("text")?.as_str()).collect();
    let lines = plain_lines(&text);
    if lines.is_empty() {
        return None;
    }
    Some(Lyrics { lines, synced: false, source: SOURCE_YTMUSIC.to_string() })
}

// ---------------------------------------------------------------- LRCLIB

/// Ce qu'une entrée LRCLIB apporte.
pub struct LrclibEntry {
    pub synced: Option<Lyrics>,
    pub plain: Option<Lyrics>,
    pub duration: Option<f64>,
}

pub fn parse_lrclib_entry(v: &Value) -> Option<LrclibEntry> {
    let obj = v.as_object()?;
    let text = |k: &str| obj.get(k).and_then(Value::as_str).filter(|s| !s.trim().is_empty());
    let synced = text("syncedLyrics").and_then(|s| {
        let lines = parse_lrc(s);
        (!lines.is_empty()).then(|| Lyrics { lines, synced: true, source: SOURCE_LRCLIB.to_string() })
    });
    let plain = text("plainLyrics").and_then(|s| {
        let lines = plain_lines(s);
        (!lines.is_empty()).then(|| Lyrics { lines, synced: false, source: SOURCE_LRCLIB.to_string() })
    });
    let duration = obj.get("duration").and_then(Value::as_f64);
    Some(LrclibEntry { synced, plain, duration })
}

/// Parmi les résultats de `/api/search`, l'entrée synchronisée dont la durée est la
/// plus proche de `duration_secs` (si connue, écart ≤ [`MAX_DURATION_GAP_SECS`]).
pub fn pick_lrclib_search(results: &Value, duration_secs: Option<u32>) -> Option<LrclibEntry> {
    let mut best: Option<(f64, LrclibEntry)> = None;
    for e in results.as_array()?.iter().filter_map(parse_lrclib_entry) {
        if e.synced.is_none() {
            continue;
        }
        let gap = match (duration_secs, e.duration) {
            (Some(want), Some(got)) => (want as f64 - got).abs(),
            (Some(_), None) => MAX_DURATION_GAP_SECS,
            (None, _) => 0.0,
        };
        if duration_secs.is_some() && gap > MAX_DURATION_GAP_SECS {
            continue;
        }
        if best.as_ref().map_or(true, |(g, _)| gap < *g) {
            best = Some((gap, e));
        }
    }
    best.map(|(_, e)| e)
}

// ---------------------------------------------------------------- Genius

pub const SOURCE_GENIUS: &str = "Genius";
/// Paroles d'une page Genius dont l'utilisateur a saisi le lien.
pub const SOURCE_GENIUS_MANUAL: &str = "Genius (lien manuel)";

/// Seuils de correspondance (0..=1) pour accepter un résultat Genius.
const GENIUS_MIN_TITLE: f64 = 0.8;
const GENIUS_MIN_ARTIST: f64 = 0.6;

/// Minuscules, sans accents.
fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars().flat_map(char::to_lowercase) {
        match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => out.push('a'),
            'ç' | 'ć' | 'č' => out.push('c'),
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ę' | 'ě' => out.push('e'),
            'ì' | 'í' | 'î' | 'ï' | 'ī' | 'ı' => out.push('i'),
            'ñ' | 'ń' | 'ň' => out.push('n'),
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' => out.push('o'),
            'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' => out.push('u'),
            'ý' | 'ÿ' => out.push('y'),
            'š' | 'ś' => out.push('s'),
            'ž' | 'ź' | 'ż' => out.push('z'),
            'ł' => out.push('l'),
            'œ' => out.push_str("oe"),
            'æ' => out.push_str("ae"),
            'ß' => out.push_str("ss"),
            '\u{2019}' | '\u{2018}' => out.push('\''),
            _ => out.push(c),
        }
    }
    out
}

/// Retire les groupes `(…)`, `[…]`, `{…}` (imbriqués compris).
fn strip_brackets(s: &str) -> String {
    let mut depth = 0usize;
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

fn tokens(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect()
}

/// Mots d'un suffixe « - … » qui n'en font pas une partie du titre (« - Remastered 2011 »).
fn is_version_suffix(s: &str) -> bool {
    const KEYS: [&str; 12] = [
        "remix", "remaster", "live", "version", "edit", "mix", "acoustic", "radio", "mono", "stereo",
        "bonus", "deluxe",
    ];
    tokens(s).iter().any(|t| KEYS.iter().any(|k| t.starts_with(k)))
}

/// Titre normalisé pour la comparaison : minuscules, sans accents, sans parenthèses
/// (« (Remix) », « (feat. X) »), sans « feat. … » ni suffixe « - Remastered », ponctuation ignorée.
pub fn normalize_title(title: &str) -> String {
    let mut t = fold(&strip_brackets(title));
    if let Some(i) = t.find(" - ") {
        if is_version_suffix(&t[i + 3..]) {
            t.truncate(i);
        }
    }
    let toks = tokens(&t);
    let cut = toks
        .iter()
        .position(|w| matches!(w.as_str(), "feat" | "ft" | "featuring"))
        .filter(|i| *i > 0)
        .unwrap_or(toks.len());
    toks[..cut].join(" ")
}

/// Retire un préfixe « Artiste - » du titre (« wasting shit - tamagotchi (prod. sim01) » →
/// « tamagotchi (prod. sim01) ») quand ce préfixe est l'un des artistes. Fréquent sur les
/// titres importés d'une vidéo ; sans ça, la recherche de paroles ne retrouve rien.
pub fn strip_artist_prefix(title: &str, artists: &[String]) -> String {
    for sep in [" - ", " – ", " — ", " | "] {
        if let Some((head, rest)) = title.split_once(sep) {
            let h = normalize_artist(head);
            let rest = rest.trim();
            if !h.is_empty() && !rest.is_empty() && artists.iter().any(|a| normalize_artist(a) == h) {
                return rest.to_string();
            }
        }
    }
    title.to_string()
}

/// Mots des groupes entre parenthèses/crochets qui font partie de l'identité du titre
/// (« tamagotchi (sim01) » → `["sim01"]`), par opposition aux marqueurs de version ou
/// d'invités (« (Remix) », « (feat. X) », « [Live] »…). Sert à ne pas confondre deux
/// chansons de même nom quand l'artiste est inconnu.
pub fn distinguishing_tokens(title: &str) -> Vec<String> {
    let mut groups: Vec<String> = Vec::new();
    let mut depth = 0usize;
    let mut cur = String::new();
    for c in title.chars() {
        match c {
            '(' | '[' | '{' => {
                if depth == 0 {
                    cur.clear();
                } else {
                    cur.push(' ');
                }
                depth += 1;
            }
            ')' | ']' | '}' if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    groups.push(std::mem::take(&mut cur));
                }
            }
            _ if depth > 0 => cur.push(c),
            _ => {}
        }
    }
    groups
        .iter()
        .map(|g| tokens(&fold(g)))
        .filter(|t| !t.is_empty())
        .filter(|t| !t.iter().any(|w| matches!(w.as_str(), "feat" | "ft" | "featuring" | "with" | "prod")))
        .filter(|t| !is_version_suffix(&t.join(" ")))
        .flatten()
        .collect()
}

pub fn normalize_artist(name: &str) -> String {
    tokens(&fold(&strip_brackets(name))).join(" ")
}

/// Coefficient de Dice sur les bigrammes de caractères (1.0 = identiques).
fn dice(a: &str, b: &str) -> f64 {
    if a == b {
        return 1.0;
    }
    let bigrams = |s: &str| -> Vec<(char, char)> {
        let c: Vec<char> = s.chars().collect();
        c.windows(2).map(|w| (w[0], w[1])).collect()
    };
    let (x, mut y) = (bigrams(a), bigrams(b));
    if x.is_empty() || y.is_empty() {
        return 0.0;
    }
    let total = (x.len() + y.len()) as f64;
    let mut hits = 0;
    for g in &x {
        if let Some(p) = y.iter().position(|h| h == g) {
            y.swap_remove(p);
            hits += 1;
        }
    }
    2.0 * hits as f64 / total
}

/// Similarité des titres (normalisés ici).
pub fn title_score(want: &str, got: &str) -> f64 {
    dice(&normalize_title(want), &normalize_title(got))
}

/// Meilleure similarité entre un des artistes voulus et l'artiste du résultat
/// (l'un contenant l'autre, au mot près, compte pour 0.9).
pub fn artist_score(want: &[String], got: &str) -> f64 {
    let g = normalize_artist(got);
    if g.is_empty() {
        return 0.0;
    }
    let gp = format!(" {g} ");
    want.iter()
        .map(|w| {
            let w = normalize_artist(w);
            if w.is_empty() {
                return 0.0;
            }
            if w == g {
                return 1.0;
            }
            let wp = format!(" {w} ");
            if (g.len() >= 3 && wp.contains(&gp)) || (w.len() >= 3 && gp.contains(&wp)) {
                return 0.9;
            }
            dice(&w, &g)
        })
        .fold(0.0, f64::max)
}

/// Pages de traduction / non originales : écartées sauf si le titre voulu les mentionne.
fn looks_translated(title: &str, artist: &str) -> bool {
    const KEYS: [&str; 8] = ["traduction", "translation", "traducci", "tradu", "ubersetzung", "romaniz", "ceviri", "перевод"];
    let t = fold(title);
    let a = fold(artist);
    a.starts_with("genius ") || a.contains("translations") || KEYS.iter().any(|k| t.contains(k) || a.contains(k))
}

/// Parmi une réponse de `genius.com/api/search/multi`, l'URL de la page de paroles du
/// résultat « song » qui correspond le mieux (titre ≥ 0.8, artiste ≥ 0.6), sinon `None`.
pub fn pick_genius_hit(search: &Value, title: &str, artists: &[String]) -> Option<String> {
    let wants_translation = looks_translated(title, "");
    // Artiste inconnu : on exige aussi les mots distinctifs du titre (« sim01 »).
    let must_have: Vec<String> = if artists.is_empty() { distinguishing_tokens(title) } else { Vec::new() };
    let mut best: Option<(f64, String)> = None;
    for section in search.pointer("/response/sections")?.as_array()? {
        for hit in section.get("hits").and_then(Value::as_array).into_iter().flatten() {
            if hit.get("type").and_then(Value::as_str) != Some("song") {
                continue;
            }
            let Some(r) = hit.get("result") else { continue };
            let (Some(t), Some(url)) = (
                r.get("title").and_then(Value::as_str),
                r.get("url").and_then(Value::as_str),
            ) else {
                continue;
            };
            let artist = r
                .pointer("/primary_artist/name")
                .or_else(|| r.get("artist_names"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if !url.starts_with("https://genius.com/") || (!wants_translation && looks_translated(t, artist)) {
                continue;
            }
            let ts = title_score(title, t);
            let asc = if artists.is_empty() { 1.0 } else { artist_score(artists, artist) };
            let min_title = if artists.is_empty() { 0.9 } else { GENIUS_MIN_TITLE };
            if ts < min_title || asc < GENIUS_MIN_ARTIST {
                continue;
            }
            if !must_have.is_empty() {
                let got = tokens(&fold(t));
                if !must_have.iter().all(|w| got.contains(w)) {
                    continue;
                }
            }
            // À titre normalisé égal, la version « nue » passe avant « (… Remix) », « (Live) »…
            let variant_penalty = if strip_brackets(t).trim() != t.trim() { 0.03 } else { 0.0 };
            let score = 0.65 * ts + 0.35 * asc - variant_penalty;
            if best.as_ref().map_or(true, |(b, _)| score > *b) {
                best = Some((score, url.to_string()));
            }
        }
    }
    best.map(|(_, u)| u)
}

/// Repli : page de recherche HTML. Liens `https://genius.com/…-lyrics` dont le slug contient
/// tous les mots du titre et ceux d'un artiste ; le plus court l'emporte.
pub fn pick_genius_from_html(html: &str, title: &str, artists: &[String]) -> Option<String> {
    let title_toks = tokens(&normalize_title(title));
    if title_toks.is_empty() {
        return None;
    }
    let artist_toks: Vec<Vec<String>> = artists.iter().map(|a| tokens(&normalize_artist(a))).filter(|t| !t.is_empty()).collect();
    let must_have: Vec<String> = if artist_toks.is_empty() { distinguishing_tokens(title) } else { Vec::new() };
    let mut best: Option<(usize, String)> = None;
    let mut rest = html;
    while let Some(i) = rest.find("https://genius.com/") {
        rest = &rest[i..];
        let end = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || "-_%./:".contains(c)))
            .unwrap_or(rest.len());
        let url = &rest[..end];
        rest = &rest[end.max(1)..];
        let Some(slug) = url.strip_prefix("https://genius.com/").and_then(|s| s.strip_suffix("-lyrics")) else {
            continue;
        };
        if slug.contains('/') || looks_translated(slug, "") || slug.to_lowercase().contains("genius-") {
            continue;
        }
        let words = tokens(&fold(&slug.replace('-', " ")));
        let has = |t: &Vec<String>| t.iter().all(|w| words.contains(w));
        if !has(&title_toks) || (!artist_toks.is_empty() && !artist_toks.iter().any(has)) {
            continue;
        }
        if !must_have.iter().all(|w| words.contains(w)) {
            continue;
        }
        if best.as_ref().map_or(true, |(n, _)| words.len() < *n) {
            best = Some((words.len(), url.to_string()));
        }
    }
    best.map(|(_, u)| u)
}

/// Index (après la balise fermante) du `<div>` ouvert en `open` ; équilibre les `<div>` imbriqués.
fn div_end(html: &str, open: usize) -> usize {
    let bytes = html.as_bytes();
    let mut depth = 0usize;
    let mut i = open;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            let tail = &html[i..];
            if tail.starts_with("</div") {
                depth = depth.saturating_sub(1);
                let close = tail.find('>').map_or(tail.len(), |j| j + 1);
                i += close;
                if depth == 0 {
                    return i;
                }
                continue;
            } else if tail.starts_with("<div") && tail[4..].starts_with(|c: char| c.is_whitespace() || c == '>') {
                depth += 1;
            }
        }
        i += 1;
    }
    html.len()
}

fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let decoded = rest[1..].find(';').filter(|j| *j <= 10).and_then(|j| {
            let name = &rest[1..1 + j];
            let c = match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                "rsquo" | "lsquo" => Some('\''),
                "ldquo" | "rdquo" => Some('"'),
                "hellip" => Some('…'),
                "ndash" => Some('–'),
                "mdash" => Some('—'),
                "eacute" => Some('é'),
                "egrave" => Some('è'),
                "agrave" => Some('à'),
                "ccedil" => Some('ç'),
                "ecirc" => Some('ê'),
                "ocirc" => Some('ô'),
                "icirc" => Some('î'),
                "ucirc" => Some('û'),
                _ => name.strip_prefix('#').and_then(|n| {
                    let code = match n.strip_prefix(['x', 'X']) {
                        Some(h) => u32::from_str_radix(h, 16).ok()?,
                        None => n.parse().ok()?,
                    };
                    char::from_u32(code)
                }),
            };
            c.map(|c| (c, j + 2))
        });
        match decoded {
            Some((c, used)) => {
                out.push(c);
                rest = &rest[used..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// HTML d'un conteneur → texte : `<br>` = saut de ligne, autres balises retirées.
fn html_to_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        let Some(j) = rest[i..].find('>') else {
            rest = "";
            break;
        };
        let tag = rest[i + 1..i + j].trim_start_matches('/').trim();
        let name: String = tag.chars().take_while(|c| c.is_ascii_alphanumeric()).collect::<String>().to_lowercase();
        if name == "br" {
            out.push('\n');
        }
        rest = &rest[i + j + 1..];
    }
    out.push_str(rest);
    decode_entities(&out)
}

/// Lignes de bruit de l'interface Genius.
fn is_genius_noise(line: &str) -> bool {
    let l = line.trim();
    let digits_end = l.trim_start_matches(|c: char| c.is_ascii_digit());
    l == "You might also like"
        || l == "Vous aimerez peut-être aussi"
        || digits_end == "Embed"
        || (l.len() > digits_end.len() && digits_end.trim().to_lowercase().starts_with("contribut"))
}

/// Paroles d'une page de chanson Genius : texte des `div[data-lyrics-container="true"]`.
/// `None` si aucun conteneur ou texte vide.
pub fn extract_genius_lyrics(html: &str) -> Option<Lyrics> {
    const MARK: &str = "data-lyrics-container=\"true\"";
    let mut text = String::new();
    let mut from = 0;
    while let Some(p) = html[from..].find(MARK) {
        let at = from + p;
        let Some(open) = html[..at].rfind("<div") else {
            from = at + MARK.len();
            continue;
        };
        let end = div_end(html, open);
        // Intérieur du conteneur (après la balise ouvrante, avant le </div> final).
        let inner_start = html[open..].find('>').map_or(open, |j| open + j + 1);
        let inner_end = html[..end].rfind("</div").unwrap_or(end).max(inner_start);
        let mut inner = html[inner_start..inner_end].to_string();
        // En-tête (contributeurs, traductions…) : blocs `data-exclude-from-selection`.
        while let Some(x) = inner.find("data-exclude-from-selection=\"true\"") {
            let Some(o) = inner[..x].rfind("<div") else { break };
            let e = div_end(&inner, o);
            inner.replace_range(o..e, "");
        }
        text.push_str(&html_to_text(&inner));
        text.push('\n');
        from = end.max(at + MARK.len());
    }
    let mut lines: Vec<String> = text.lines().map(|l| l.trim().to_string()).filter_map(|l| (!is_genius_noise(&l)).then_some(l)).collect();
    // « …dernière ligne42Embed » : le compteur « Embed » colle à la dernière ligne.
    if let Some(last) = lines.last_mut() {
        if let Some(stem) = last.strip_suffix("Embed") {
            *last = stem.trim_end_matches(|c: char| c.is_ascii_digit()).trim_end().to_string();
        }
    }
    // « Titre Lyrics » éventuel en tête (hors bloc d'exclusion).
    if let Some(i) = lines.iter().take(3).position(|l| l.ends_with(" Lyrics") || l.starts_with("Paroles de ")) {
        lines.drain(..=i);
    }
    let lines = plain_lines(&lines.join("\n"));
    // Pas plus d'une ligne vide d'affilée.
    let mut out: Vec<LyricLine> = Vec::with_capacity(lines.len());
    for l in lines {
        if l.text.is_empty() && out.last().is_some_and(|p| p.text.is_empty()) {
            continue;
        }
        out.push(l);
    }
    (out.iter().any(|l| !l.text.is_empty())).then(|| Lyrics { lines: out, synced: false, source: SOURCE_GENIUS.to_string() })
}

// ---------------------------------------------------------------- ordre des sources

/// Les sources de paroles, abstraites pour tester l'ordre de priorité sans réseau.
pub trait LyricsSources {
    fn youtube(&self) -> Result<Option<Lyrics>>;
    /// LRCLIB : `(synchronisées, simples)`.
    fn lrclib(&self) -> Result<(Option<Lyrics>, Option<Lyrics>)>;
    fn genius(&self) -> Result<Option<Lyrics>>;
}

/// Ordre : (a) synchronisées YouTube Music, (b) synchronisées LRCLIB, (c) simples YouTube Music,
/// (d) simples LRCLIB, (e) Genius. Les sources de rang inférieur ne sont pas interrogées une
/// fois un résultat de rang supérieur trouvé. `Err` seulement si rien n'est trouvé et que
/// toutes les sources interrogées ont échoué (pas de mise en cache dans ce cas).
#[cfg(test)]
pub fn resolve(src: &dyn LyricsSources) -> Result<Option<Lyrics>> {
    resolve_with_status(src).map(|(l, _)| l)
}

/// Comme [`resolve_with_status`], mais le lien Genius manuel du titre (`manual`, s'il existe)
/// passe avant toutes les autres sources : c'est un choix explicite de l'utilisateur.
/// Lien sans paroles ou en échec : journalisé, puis retour à la recherche automatique.
pub fn resolve_with_manual(
    manual: Option<&dyn Fn() -> Result<Option<Lyrics>>>,
    src: &dyn LyricsSources,
) -> Result<(Option<Lyrics>, usize)> {
    if let Some(fetch) = manual {
        match fetch() {
            Ok(Some(l)) => return Ok((Some(l), 0)),
            Ok(None) => log::info!("lien Genius manuel : page sans paroles, recherche automatique"),
            Err(e) => log::warn!("lien Genius manuel en échec : {e:#}, recherche automatique"),
        }
    }
    resolve_with_status(src)
}

/// Comme [`resolve`], et renvoie aussi le nombre de sources en échec (erreur réseau/HTTP) :
/// un « rien trouvé » avec des échecs n'est pas fiable et ne doit pas être mis en cache.
pub fn resolve_with_status(src: &dyn LyricsSources) -> Result<(Option<Lyrics>, usize)> {
    let mut errors: Vec<String> = Vec::new();
    let yt = src.youtube().unwrap_or_else(|e| {
        log::warn!("paroles YouTube Music : {e:#}");
        errors.push(format!("{e:#}"));
        None
    });
    if let Some(l) = yt.as_ref().filter(|l| l.synced) {
        return Ok((Some(l.clone()), errors.len()));
    }
    let mut lrclib_plain = None;
    match src.lrclib() {
        Ok((synced, plain)) => {
            if synced.is_some() {
                return Ok((synced, errors.len()));
            }
            lrclib_plain = plain;
        }
        Err(e) => {
            log::warn!("paroles LRCLIB : {e:#}");
            errors.push(format!("{e:#}"));
        }
    }
    if let Some(l) = yt.or(lrclib_plain) {
        return Ok((Some(l), errors.len()));
    }
    match src.genius() {
        Ok(Some(l)) => return Ok((Some(l), errors.len())),
        Ok(None) => {}
        Err(e) => {
            log::warn!("paroles Genius : {e:#}");
            errors.push(format!("{e:#}"));
        }
    }
    if errors.len() >= 3 {
        anyhow::bail!("{}", errors.join(" ; "));
    }
    Ok((None, errors.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture(name: &str) -> Value {
        let p: std::path::PathBuf = [env!("CARGO_MANIFEST_DIR"), "tests", "fixtures", name].iter().collect();
        serde_json::from_str(&std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))).unwrap()
    }

    fn times(l: &[LyricLine]) -> Vec<Option<u32>> {
        l.iter().map(|x| x.start_ms).collect()
    }

    #[test]
    fn lrc_basic_and_metadata() {
        let l = parse_lrc("[ar:Daft Punk]\n[ti:Get Lucky]\n[00:12.34]Bonjour\n[01:02.5]Monde\n[00:03]Début\ntexte sans heure\n");
        assert_eq!(times(&l), [Some(3000), Some(12340), Some(62500)]);
        assert_eq!(l[0].text, "Début");
        assert_eq!(l[2].text, "Monde");
    }

    #[test]
    fn lrc_multiple_timestamps_on_one_line() {
        let l = parse_lrc("[00:30.00][01:10.50]Refrain\n[00:10.00]Couplet");
        assert_eq!(times(&l), [Some(10000), Some(30000), Some(70500)]);
        assert_eq!(l[1].text, "Refrain");
        assert_eq!(l[2].text, "Refrain");
    }

    #[test]
    fn lrc_empty_lines_and_blank_text() {
        let l = parse_lrc("\n[00:05.00]\n\n[00:08.00]  Suite \n   \n");
        assert_eq!(l.len(), 2);
        assert_eq!(l[0], LyricLine { start_ms: Some(5000), text: String::new() });
        assert_eq!(l[1].text, "Suite");
        assert!(parse_lrc("").is_empty());
        assert!(parse_lrc("juste du texte").is_empty());
    }

    #[test]
    fn lrc_offset_shifts_times() {
        // offset positif : les paroles sont avancées (temps - offset), jamais négatifs
        let l = parse_lrc("[offset:+500]\n[00:00.20]A\n[00:02.00]B");
        assert_eq!(times(&l), [Some(0), Some(1500)]);
        let l = parse_lrc("[offset:-250]\n[00:01.00]A");
        assert_eq!(times(&l), [Some(1250)]);
    }

    #[test]
    fn lrc_word_timestamps_are_stripped() {
        let l = parse_lrc("[00:01.00]<00:01.00>Up <00:01.50>all <00:02.00>night");
        assert_eq!(l[0].text, "Up all night");
    }

    #[test]
    fn current_line_lookup() {
        let l = Lyrics {
            lines: parse_lrc("[00:05.00]a\n[00:10.00]b\n[00:10.00]b2\n[00:20.00]c"),
            synced: true,
            source: "t".into(),
        };
        assert_eq!(l.current_index(0), None);
        assert_eq!(l.current_index(4999), None);
        assert_eq!(l.current_index(5000), Some(0));
        assert_eq!(l.current_index(9999), Some(0));
        assert_eq!(l.current_index(10000), Some(2));
        assert_eq!(l.current_index(19999), Some(2));
        assert_eq!(l.current_index(10_000_000), Some(3));
        let plain = Lyrics { lines: plain_lines("x\ny"), synced: false, source: "t".into() };
        assert_eq!(plain.current_index(5000), None);
    }

    #[test]
    fn youtube_plain_fixture() {
        let v = fixture("lyrics_web.json");
        assert_eq!(lyrics_browse_id(&fixture("next_lyrics_tab.json")).as_deref(), Some("MPLYt_testFixture"));
        let l = parse_youtube_lyrics(&v).expect("paroles");
        assert!(!l.synced);
        assert_eq!(l.source, SOURCE_YTMUSIC);
        assert_eq!(l.lines[0].text, "Première ligne de test");
        assert!(l.lines.iter().any(|x| x.text.is_empty()), "les couplets restent séparés");
        assert!(l.lines.iter().all(|x| x.start_ms.is_none()));
    }

    #[test]
    fn youtube_timed_fixture_with_and_without_times() {
        let l = parse_youtube_lyrics(&fixture("lyrics_timed.json")).expect("paroles");
        assert!(l.synced);
        assert_eq!(times(&l.lines), [Some(1500), Some(4000), Some(9250)]);
        // même modèle sans cueRange (cas anonyme réel) : texte seul
        let l = parse_youtube_lyrics(&fixture("lyrics_untimed.json")).expect("paroles");
        assert!(!l.synced);
        assert_eq!(l.lines.len(), 3);
        assert!(l.lines.iter().all(|x| x.start_ms.is_none()));
    }

    #[test]
    fn youtube_parser_never_panics() {
        for v in [json!(null), json!([]), json!({"contents": 3}), json!({"timedLyricsData": "x"}), json!({"musicDescriptionShelfRenderer": {}})] {
            assert!(parse_youtube_lyrics(&v).is_none());
            assert!(lyrics_browse_id(&v).is_none());
        }
    }

    #[test]
    fn lrclib_entries() {
        let results = json!([
            {"duration": 630.0, "syncedLyrics": "[00:01.00]remix"},
            {"duration": 368.0, "syncedLyrics": null, "plainLyrics": "a"},
            {"duration": 369.2, "syncedLyrics": "[00:01.00]bon"},
            {"duration": 366.0, "syncedLyrics": "[00:02.00]moins bon"},
        ]);
        let e = pick_lrclib_search(&results, Some(369)).unwrap();
        assert_eq!(e.synced.unwrap().lines[0].text, "bon");
        assert!(pick_lrclib_search(&results, Some(100)).is_none());
        let e = parse_lrclib_entry(&json!({"plainLyrics": "a\nb", "syncedLyrics": ""})).unwrap();
        assert!(e.synced.is_none() && e.plain.unwrap().lines.len() == 2);
    }

    // ------------------------------------------------------------ Genius

    fn text_fixture(name: &str) -> String {
        let p: std::path::PathBuf = [env!("CARGO_MANIFEST_DIR"), "tests", "fixtures", name].iter().collect();
        std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
    }

    #[test]
    fn genius_extraction_from_fixture() {
        let l = extract_genius_lyrics(&text_fixture("genius_song.html")).expect("paroles");
        assert!(!l.synced);
        assert_eq!(l.source, SOURCE_GENIUS);
        let texts: Vec<&str> = l.lines.iter().map(|x| x.text.as_str()).collect();
        assert_eq!(
            texts,
            [
                "[Intro]",
                "Like the legend of the phoenix",
                "All ends with beginnings",
                "",
                "[Couplet 1]",
                "We're up all night to get lucky",
                "Café <noir> été",
                "",
                "[Refrain]",
                "We're up all night for good fun",
                "(Get lucky)",
                "",
                "[Pont]",
                "She's up all night to get lucky",
                "Dernière ligne",
            ]
        );
        assert!(l.lines.iter().all(|x| x.start_ms.is_none()));
    }

    #[test]
    fn genius_extraction_rejects_pages_without_lyrics() {
        assert!(extract_genius_lyrics("<html><div>rien</div></html>").is_none());
        assert!(extract_genius_lyrics("<div data-lyrics-container=\"true\"><br/> </div>").is_none());
        assert!(extract_genius_lyrics("").is_none());
    }

    #[test]
    fn genius_header_lines_are_dropped_without_exclusion_block() {
        let html = "<div data-lyrics-container=\"true\">12 Contributors<br/>Mon Titre Lyrics<br/>[Couplet 1]<br/>Ligne un<br/>Ligne deux</div>";
        let l = extract_genius_lyrics(html).unwrap();
        assert_eq!(l.lines[0].text, "[Couplet 1]");
        assert_eq!(l.lines.len(), 3);
    }

    #[test]
    fn entities_are_decoded() {
        assert_eq!(decode_entities("a &amp; b &lt;c&gt; &#233; &#x41; &quot;x&quot; &inconnu; &"), "a & b <c> é A \"x\" &inconnu; &");
    }

    #[test]
    fn title_normalisation() {
        assert_eq!(normalize_title("Get Lucky (feat. Pharrell Williams & Nile Rodgers)"), "get lucky");
        assert_eq!(normalize_title("Get Lucky ft. Pharrell"), "get lucky");
        assert_eq!(normalize_title("Déjà Vu - Remastered 2011"), "deja vu");
        assert_eq!(normalize_title("L'été indien (Remix)"), "l ete indien");
        assert_eq!(normalize_title("Sous-titre - Intro"), "sous titre intro");
        assert_eq!(normalize_title("Ça c'est MOI [Radio Edit]"), "ca c est moi");
        assert_eq!(normalize_artist("  Beyoncé "), "beyonce");
        assert!(title_score("Get Lucky (Remix)", "Get Lucky") > 0.99);
        assert!(title_score("Éléphant", "elephant") > 0.99);
        assert!(title_score("Get Lucky", "Lucky") < GENIUS_MIN_TITLE);
        assert!(title_score("Get Lucky", "Around the World") < 0.5);
    }

    #[test]
    fn artist_matching() {
        let w = vec!["Daft Punk".to_string()];
        assert!(artist_score(&w, "Daft Punk") > 0.99);
        assert!(artist_score(&w, "Daft Punk (Ft. Nile Rodgers)") > 0.99);
        assert!(artist_score(&["Pharrell Williams".to_string(), "Daft Punk".to_string()], "Daft Punk") > 0.99);
        assert!(artist_score(&w, "Daft Punk & Friends") >= 0.9);
        assert!(artist_score(&w, "Britney Spears") < GENIUS_MIN_ARTIST);
        assert_eq!(artist_score(&w, ""), 0.0);
    }

    #[test]
    fn genius_hit_selection() {
        let search: Value = serde_json::from_str(&text_fixture("genius_search.json")).unwrap();
        let w = vec!["Daft Punk".to_string()];
        // « (Remix) » est ignoré à la normalisation : à score égal, le premier résultat gagne ;
        // la page de traduction et les homonymes sont écartés.
        let url = pick_genius_hit(&search, "Get Lucky (feat. Pharrell Williams & Nile Rodgers)", &w).unwrap();
        assert_eq!(url, "https://genius.com/Daft-punk-get-lucky-lyrics");
        // Mauvais artiste ou mauvais titre : rien plutôt que de fausses paroles.
        assert!(pick_genius_hit(&search, "Get Lucky", &["Autre Chanteur".to_string()]).is_none());
        assert!(pick_genius_hit(&search, "Tout autre titre", &w).is_none());
        assert_eq!(
            pick_genius_hit(&search, "Get Lucky", &["Autre Artiste".to_string()]).as_deref(),
            Some("https://genius.com/Autre-artiste-get-lucky-lyrics")
        );
        assert!(pick_genius_hit(&json!({}), "x", &w).is_none());
    }

    #[test]
    fn genius_html_search_fallback() {
        let html = r#"<a href="https://genius.com/Genius-traductions-francaises-daft-punk-get-lucky-traduction-francaise-lyrics">t</a>
            <a href="https://genius.com/Daft-punk-get-lucky-daft-punk-remix-lyrics">y</a>
            <a href="https://genius.com/Daft-punk-get-lucky-lyrics">x</a>
            <a href="https://genius.com/artists/Daft-punk">z</a>"#;
        let w = vec!["Daft Punk".to_string()];
        assert_eq!(
            pick_genius_from_html(html, "Get Lucky (feat. X)", &w).as_deref(),
            Some("https://genius.com/Daft-punk-get-lucky-lyrics")
        );
        assert!(pick_genius_from_html(html, "Autre", &w).is_none());
        assert!(pick_genius_from_html(html, "Get Lucky", &["Inconnu".to_string()]).is_none());
        assert!(pick_genius_from_html("", "Get Lucky", &w).is_none());
    }

    // ------------------------------------------------------------ ordre des sources

    use std::cell::RefCell;

    fn ly(source: &str, synced: bool) -> Lyrics {
        Lyrics { lines: vec![LyricLine { start_ms: synced.then_some(1000), text: "x".into() }], synced, source: source.into() }
    }

    #[derive(Default)]
    struct Mock {
        yt: Option<Lyrics>,
        lrc_synced: Option<Lyrics>,
        lrc_plain: Option<Lyrics>,
        genius: Option<Lyrics>,
        fail: [bool; 3],
        calls: RefCell<Vec<&'static str>>,
    }

    impl LyricsSources for Mock {
        fn youtube(&self) -> Result<Option<Lyrics>> {
            self.calls.borrow_mut().push("yt");
            if self.fail[0] {
                anyhow::bail!("yt hs")
            }
            Ok(self.yt.clone())
        }
        fn lrclib(&self) -> Result<(Option<Lyrics>, Option<Lyrics>)> {
            self.calls.borrow_mut().push("lrclib");
            if self.fail[1] {
                anyhow::bail!("lrclib hs")
            }
            Ok((self.lrc_synced.clone(), self.lrc_plain.clone()))
        }
        fn genius(&self) -> Result<Option<Lyrics>> {
            self.calls.borrow_mut().push("genius");
            if self.fail[2] {
                anyhow::bail!("genius hs")
            }
            Ok(self.genius.clone())
        }
    }

    #[test]
    fn manual_link_wins_over_everything() {
        let all = Mock {
            yt: Some(ly("YouTube Music", true)),
            lrc_synced: Some(ly("LRCLIB", true)),
            genius: Some(ly("Genius", false)),
            ..Default::default()
        };
        let manual = || Ok(Some(ly(SOURCE_GENIUS_MANUAL, false)));
        let (l, _) = resolve_with_manual(Some(&manual), &all).unwrap();
        assert_eq!(l.unwrap().source, SOURCE_GENIUS_MANUAL);
        assert!(all.calls.borrow().is_empty(), "aucune autre source interrogée");
    }

    #[test]
    fn manual_link_absent_or_failing_falls_back() {
        let m = Mock { lrc_synced: Some(ly("LRCLIB", true)), ..Default::default() };
        let (l, _) = resolve_with_manual(None, &m).unwrap();
        assert_eq!(l.unwrap().source, "LRCLIB");
        for manual in [
            (|| Ok(None)) as fn() -> Result<Option<Lyrics>>,
            || anyhow::bail!("réseau"),
        ] {
            let m = Mock { lrc_synced: Some(ly("LRCLIB", true)), ..Default::default() };
            let (l, _) = resolve_with_manual(Some(&manual), &m).unwrap();
            assert_eq!(l.unwrap().source, "LRCLIB");
        }
    }

    fn src_of(m: &Mock) -> Option<(String, bool)> {
        resolve(m).unwrap().map(|l| (l.source, l.synced))
    }

    #[test]
    fn priority_synced_always_wins() {
        let all = || Mock {
            yt: Some(ly("YouTube Music", true)),
            lrc_synced: Some(ly("LRCLIB", true)),
            lrc_plain: Some(ly("LRCLIB", false)),
            genius: Some(ly("Genius", false)),
            ..Default::default()
        };
        let m = all();
        assert_eq!(src_of(&m), Some(("YouTube Music".into(), true)));
        assert_eq!(*m.calls.borrow(), ["yt"]);

        // YouTube simple + LRCLIB synchronisées : LRCLIB gagne.
        let mut m = all();
        m.yt = Some(ly("YouTube Music", false));
        assert_eq!(src_of(&m), Some(("LRCLIB".into(), true)));
        assert_eq!(*m.calls.borrow(), ["yt", "lrclib"]);
    }

    #[test]
    fn priority_plain_then_genius_last() {
        // (c) simples YouTube avant (d) simples LRCLIB.
        let m = Mock {
            yt: Some(ly("YouTube Music", false)),
            lrc_plain: Some(ly("LRCLIB", false)),
            genius: Some(ly("Genius", false)),
            ..Default::default()
        };
        assert_eq!(src_of(&m), Some(("YouTube Music".into(), false)));
        assert!(!m.calls.borrow().contains(&"genius"));
        // (d) avant (e).
        let m = Mock { lrc_plain: Some(ly("LRCLIB", false)), genius: Some(ly("Genius", false)), ..Default::default() };
        assert_eq!(src_of(&m), Some(("LRCLIB".into(), false)));
        assert!(!m.calls.borrow().contains(&"genius"));
        // (e) en dernier recours seulement.
        let m = Mock { genius: Some(ly("Genius", false)), ..Default::default() };
        assert_eq!(src_of(&m), Some(("Genius".into(), false)));
        assert_eq!(*m.calls.borrow(), ["yt", "lrclib", "genius"]);
        assert_eq!(src_of(&Mock::default()), None);
    }

    #[test]
    fn failures_fall_through_and_only_total_failure_errors() {
        let m = Mock { fail: [true, true, false], genius: Some(ly("Genius", false)), ..Default::default() };
        assert_eq!(src_of(&m), Some(("Genius".into(), false)));
        let m = Mock { fail: [true, false, true], ..Default::default() };
        assert_eq!(src_of(&m), None, "un échec partiel n'est pas une erreur");
        let m = Mock { fail: [true, true, true], ..Default::default() };
        assert!(resolve(&m).is_err());
    }

    /// Réseau : un titre FR peu connu, absent de LRCLIB (vérifié : 0 résultat pour
    /// `artist_name=Mathieu Boogaerts&track_name=Ondulé`) mais présent sur Genius
    /// (« Ondule », Mathieu Boogaerts). Le `videoId` est bidon : seule la chaîne de
    /// secours est exercée.
    /// `cargo test -- --ignored lyrics_network_genius`.
    #[test]
    #[ignore]
    fn lyrics_network_genius_fallback() {
        let client = crate::api::Client::new(None).unwrap();
        let track = crate::model::Track {
            video_id: crate::model::VideoId("00000000000".into()),
            title: "Ondulé".into(),
            artists: vec![crate::model::ArtistRef { name: "Mathieu Boogaerts".into(), browse_id: None }],
            duration_secs: Some(200),
            ..Default::default()
        };
        let l = client.lyrics(&track).expect("requête").expect("paroles trouvées");
        println!("source = {}, synced = {}, lignes = {}", l.source, l.synced, l.lines.len());
        for line in l.lines.iter().take(6) {
            println!("  | {}", line.text);
        }
        assert_eq!(l.source, SOURCE_GENIUS);
        assert!(!l.synced);
        assert!(l.lines.len() > 10);
        assert!(!l.lines.iter().any(|x| x.text.contains("Contributors") || x.text.contains("<")));
    }

    /// Réseau : un titre mal orthographié par la recherche ne doit pas ramener de fausses paroles.
    #[test]
    #[ignore]
    fn lyrics_network_genius_rejects_wrong_song() {
        let client = crate::api::Client::new(None).unwrap();
        let track = crate::model::Track {
            video_id: crate::model::VideoId("00000000001".into()),
            title: "Zzzqx Inexistant Vraiment".into(),
            artists: vec![crate::model::ArtistRef { name: "Personne Quxzy".into(), browse_id: None }],
            ..Default::default()
        };
        assert!(client.lyrics(&track).expect("requête").is_none());
    }

    /// Réseau : `cargo test -- --ignored lyrics_network`.
    /// Résultat observé le 2026-11-09 : voir le commentaire de la tâche.
    #[test]
    #[ignore]
    fn lyrics_network_get_lucky() {
        let client = crate::api::Client::new(None).unwrap();
        let track = crate::model::Track {
            video_id: crate::model::VideoId("5NV6Rdv1a3I".into()),
            title: "Get Lucky (feat. Pharrell Williams & Nile Rodgers)".into(),
            artists: vec![crate::model::ArtistRef { name: "Daft Punk".into(), browse_id: None }],
            album: Some(crate::model::AlbumRef { name: "Random Access Memories".into(), browse_id: None }),
            duration_secs: Some(369),
            ..Default::default()
        };
        let l = client.lyrics(&track).expect("requête").expect("paroles trouvées");
        println!("source = {}, synced = {}, lignes = {}", l.source, l.synced, l.lines.len());
        assert!(l.synced, "paroles synchronisées attendues");
        assert!(l.lines.len() > 20);
        let mid = l.lines[l.lines.len() / 2].start_ms.unwrap();
        assert!(l.current_index(mid).is_some());
    }

    #[test]
    fn artist_prefix_is_stripped_only_when_it_is_an_artist() {
        let a = vec!["wasting shit".to_string()];
        assert_eq!(strip_artist_prefix("wasting shit - tamagotchi (prod. sim01)", &a), "tamagotchi (prod. sim01)");
        assert_eq!(strip_artist_prefix("Wasting Shit – tamagotchi", &a), "tamagotchi");
        assert_eq!(strip_artist_prefix("Song - Remastered 2011", &a), "Song - Remastered 2011");
        assert_eq!(strip_artist_prefix("wasting shit - tamagotchi", &[]), "wasting shit - tamagotchi");
        assert_eq!(strip_artist_prefix("tamagotchi", &a), "tamagotchi");
    }

    #[test]
    fn distinguishing_tokens_keep_identity_not_versions() {
        assert_eq!(distinguishing_tokens("tamagotchi (sim01)"), ["sim01"]);
        assert!(distinguishing_tokens("Get Lucky (feat. Pharrell Williams)").is_empty());
        assert!(distinguishing_tokens("Song (Remix) [Live]").is_empty());
        assert!(distinguishing_tokens("Song").is_empty());
    }

    #[test]
    fn genius_without_artist_requires_distinguishing_title_words() {
        let search = json!({"response": {"sections": [{"hits": [
            {"type": "song", "result": {"title": "Tamagotchi", "url": "https://genius.com/Autre-tamagotchi-lyrics", "primary_artist": {"name": "Autre"}}},
            {"type": "song", "result": {"title": "tamagotchi (sim01)", "url": "https://genius.com/Wasting-shit-tamagotchi-sim01-lyrics", "primary_artist": {"name": "wasting shit"}}},
        ]}]}});
        assert_eq!(
            pick_genius_hit(&search, "tamagotchi (sim01)", &[]).as_deref(),
            Some("https://genius.com/Wasting-shit-tamagotchi-sim01-lyrics")
        );
        let only_other = json!({"response": {"sections": [{"hits": [
            {"type": "song", "result": {"title": "Tamagotchi", "url": "https://genius.com/Autre-tamagotchi-lyrics", "primary_artist": {"name": "Autre"}}},
        ]}]}});
        assert_eq!(pick_genius_hit(&only_other, "tamagotchi (sim01)", &[]), None);
        // Avec l'artiste connu, le comportement d'avant est conservé.
        assert!(pick_genius_hit(&search, "tamagotchi (sim01)", &["wasting shit".to_string()]).is_some());
    }

    #[test]
    fn genius_html_without_artist_requires_distinguishing_words() {
        let html = r#"<a href="https://genius.com/Autre-tamagotchi-lyrics">x</a>"#;
        assert_eq!(pick_genius_from_html(html, "tamagotchi (sim01)", &[]), None);
        let html = r#"<a href="https://genius.com/Autre-tamagotchi-lyrics">x</a><a href="https://genius.com/Wasting-shit-tamagotchi-sim01-lyrics">y</a>"#;
        assert_eq!(
            pick_genius_from_html(html, "tamagotchi (sim01)", &[]).as_deref(),
            Some("https://genius.com/Wasting-shit-tamagotchi-sim01-lyrics")
        );
    }

    #[test]
    fn empty_result_with_failures_is_reported() {
        let m = Mock { fail: [false, false, true], ..Default::default() };
        let (l, failures) = resolve_with_status(&m).unwrap();
        assert!(l.is_none());
        assert_eq!(failures, 1, "un échec ne doit pas passer pour un vrai « introuvable »");
        let m = Mock::default();
        assert_eq!(resolve_with_status(&m).unwrap().1, 0);
    }

    /// Réseau : « tamagotchi (sim01) » de « wasting shit » (videoId Zn-Ga6N9kSY), dont les
    /// paroles existent sur https://genius.com/Wasting-shit-tamagotchi-sim01-lyrics.
    /// Métadonnées réelles récupérées via `next` (radio), puis recherche avec ces artistes
    /// et avec une liste d'artistes vide (complétée par `next`).
    /// `cargo test --release -- --ignored --nocapture lyrics_network_tamagotchi`.
    #[test]
    #[ignore]
    fn lyrics_network_tamagotchi() {
        let client = crate::api::Client::new(None).unwrap();
        let id = crate::model::VideoId("Zn-Ga6N9kSY".into());
        let real = client.track_metadata(&id).expect("next").expect("le titre est dans next");
        println!("métadonnées : titre={:?} artistes={:?} durée={:?}", real.title, real.artists.iter().map(|a| &a.name).collect::<Vec<_>>(), real.duration_secs);
        // Directement Genius, pour vérifier que c'est bien cette chanson.
        let g = client.genius_lyrics(&client.complete_track(&real)).expect("Genius").expect("paroles Genius trouvées");
        println!("Genius : {} lignes, début : {:?}", g.lines.len(), g.lines.iter().take(3).map(|l| &l.text).collect::<Vec<_>>());
        assert_eq!(g.source, SOURCE_GENIUS);
        // Chaîne complète, avec artistes vides : complétés via next.
        let bare = crate::model::Track { video_id: id.clone(), title: real.title.clone(), ..Default::default() };
        let full = client.lyrics(&bare).expect("requête").expect("paroles trouvées");
        println!("chaîne complète (artistes vides) : source={} lignes={}", full.source, full.lines.len());
        assert!(full.lines.len() > 10);
        assert_eq!(full.lines.len(), g.lines.len(), "même chanson que la page tamagotchi-sim01");
    }
}
