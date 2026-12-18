//! Parseurs des réponses InnerTube vers les types de `model.rs`.
//!
//! Règles : aucun `unwrap`/indexation directe sur du JSON ; tout passe par
//! `Option` (pointeurs JSON, `get`, `as_str`…). Un élément inattendu est
//! simplement ignoré. Les structures sont reconnues par leurs **identifiants**
//! (`videoId`, `browseId` : `MPRE…`, `UC…`, `VL…`) et par la forme des
//! renderers, jamais par des libellés localisés (sauf en dernier recours pour
//! départager « Singles » des « Albums » sur une page artiste).
//!
//! Structure inspirée des parseurs « navigation » de ytmusicapi (idée de
//! chemins de navigation dans l'arbre JSON), réécrite de façon indépendante.

use serde_json::Value;

use crate::model::*;

// ---------------------------------------------------------------------------
// Helpers génériques sur serde_json::Value
// ---------------------------------------------------------------------------

/// Première valeur associée à `key`, en profondeur d'abord.
pub(crate) fn find<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    match v {
        Value::Object(m) => {
            if let Some(x) = m.get(key) {
                return Some(x);
            }
            m.values().find_map(|c| find(c, key))
        }
        Value::Array(a) => a.iter().find_map(|c| find(c, key)),
        _ => None,
    }
}

/// Toutes les valeurs associées à `key` (sans descendre dans une valeur trouvée).
pub(crate) fn find_all<'a>(v: &'a Value, key: &str, out: &mut Vec<&'a Value>) {
    match v {
        Value::Object(m) => {
            for (k, c) in m {
                if k == key {
                    out.push(c);
                } else {
                    find_all(c, key, out);
                }
            }
        }
        Value::Array(a) => a.iter().for_each(|c| find_all(c, key, out)),
        _ => {}
    }
}

fn runs(v: &Value) -> &[Value] {
    v.get("runs")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

/// Texte d'un objet `{runs:[{text}]}` ou `{simpleText}`.
pub(crate) fn text_of(v: &Value) -> String {
    if let Some(s) = v.get("simpleText").and_then(Value::as_str) {
        return s.to_string();
    }
    runs(v)
        .iter()
        .filter_map(|r| r.get("text").and_then(Value::as_str))
        .collect()
}

fn ptr_str<'a>(v: &'a Value, ptr: &str) -> Option<&'a str> {
    v.pointer(ptr).and_then(Value::as_str)
}

fn run_text(run: &Value) -> &str {
    run.get("text").and_then(Value::as_str).unwrap_or("")
}

fn run_browse_id(run: &Value) -> Option<&str> {
    ptr_str(run, "/navigationEndpoint/browseEndpoint/browseId")
}

fn run_page_type(run: &Value) -> Option<&str> {
    ptr_str(
        run,
        "/navigationEndpoint/browseEndpoint/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType",
    )
}

fn is_sep(run: &Value) -> bool {
    run_text(run).trim() == "\u{2022}"
}

/// « 3:26 » → 206 ; « 1:02:03 » → 3723.
pub fn parse_duration(s: &str) -> Option<u32> {
    let parts: Vec<&str> = s.trim().split(':').collect();
    if parts.len() < 2 || parts.len() > 3 {
        return None;
    }
    let mut total: u32 = 0;
    for (i, p) in parts.iter().enumerate() {
        if p.is_empty() || (i > 0 && p.len() != 2) || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        total = total.checked_mul(60)?.checked_add(p.parse::<u32>().ok()?)?;
    }
    Some(total)
}

fn is_year(s: &str) -> bool {
    let s = s.trim();
    s.len() == 4 && s.bytes().all(|b| b.is_ascii_digit())
}

pub(crate) fn thumbs_from_array(arr: &Value) -> Vec<Thumbnail> {
    arr.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|t| {
                    let url = t.get("url")?.as_str()?;
                    let url = if let Some(rest) = url.strip_prefix("//") {
                        format!("https://{rest}")
                    } else {
                        url.to_string()
                    };
                    Some(Thumbnail {
                        url,
                        width: t.get("width").and_then(Value::as_u64).unwrap_or(0) as u32,
                        height: t.get("height").and_then(Value::as_u64).unwrap_or(0) as u32,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Vignettes d'un renderer d'élément (formes connues de `thumbnail*`).
pub(crate) fn item_thumbs(item: &Value) -> Vec<Thumbnail> {
    const PATHS: [&str; 5] = [
        "/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails",
        "/thumbnailRenderer/musicThumbnailRenderer/thumbnail/thumbnails",
        "/thumbnail/croppedSquareThumbnailRenderer/thumbnail/thumbnails",
        "/thumbnailRenderer/croppedSquareThumbnailRenderer/thumbnail/thumbnails",
        "/thumbnail/thumbnails",
    ];
    PATHS
        .iter()
        .find_map(|p| item.pointer(p))
        .map(thumbs_from_array)
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Sous-titres : « Type • Artiste • Album • Année • Durée »
// ---------------------------------------------------------------------------

#[derive(Default, Debug)]
struct Meta {
    artists: Vec<ArtistRef>,
    album: Option<AlbumRef>,
    duration: Option<u32>,
    year: Option<String>,
    /// Segments « sans lien » (hors durée/année/libellé de type), dans l'ordre.
    plain: Vec<String>,
}

/// Libellés de type connus (fr/en) qui ouvrent un sous-titre.
fn is_type_label(s: &str) -> bool {
    const LABELS: [&str; 24] = [
        "album", "single", "ep", "playlist", "titre", "vidéo", "video", "artiste", "artist",
        "song", "profil", "profile", "podcast", "épisode", "episode", "émission", "show",
        "clip", "titres", "songs", "livre audio", "audiobook", "mix", "station",
    ];
    LABELS.contains(&s.trim().to_lowercase().as_str())
}

fn parse_meta(rs: &[Value], skip_first_segment: bool) -> Meta {
    let mut m = Meta::default();
    let mut segments: Vec<Vec<&Value>> = vec![Vec::new()];
    for r in rs {
        if is_sep(r) {
            segments.push(Vec::new());
        } else if let Some(last) = segments.last_mut() {
            last.push(r);
        }
    }
    for (i, seg) in segments.iter().enumerate() {
        let linked = seg.iter().any(|r| run_browse_id(r).is_some());
        for r in seg {
            let name = run_text(r);
            match (run_browse_id(r), run_page_type(r)) {
                (Some(id), _) if id.starts_with("MPRE") => {
                    if m.album.is_none() {
                        m.album = Some(AlbumRef {
                            name: name.to_string(),
                            browse_id: Some(BrowseId(id.to_string())),
                        });
                    }
                }
                (Some(id), _) if id.starts_with("UC") => m.artists.push(ArtistRef {
                    name: name.to_string(),
                    browse_id: Some(BrowseId(id.to_string())),
                }),
                (_, Some("MUSIC_PAGE_TYPE_ARTIST")) | (_, Some("MUSIC_PAGE_TYPE_LIBRARY_ARTIST")) => {
                    m.artists.push(ArtistRef {
                        name: name.to_string(),
                        browse_id: run_browse_id(r).map(|s| BrowseId(s.to_string())),
                    })
                }
                _ => {}
            }
        }
        if linked {
            continue;
        }
        let text: String = seg.iter().map(|r| run_text(r)).collect();
        let text = text.trim().to_string();
        if text.is_empty() {
            continue;
        }
        if let Some(d) = parse_duration(&text) {
            m.duration = Some(d);
        } else if is_year(&text) {
            m.year = Some(text);
        } else if (i == 0 && skip_first_segment) || is_type_label(&text) {
            // libellé de type : ignoré
        } else {
            m.plain.push(text);
        }
    }
    // Artistes sans lien (« Various Artists ») : premier segment simple qui n'est
    // pas une statistique.
    if m.artists.is_empty() {
        if let Some(name) = m.plain.iter().find(|p| !looks_like_stat(p)) {
            m.artists.push(ArtistRef { name: name.clone(), browse_id: None });
        }
    }
    m
}

fn looks_like_stat(s: &str) -> bool {
    const KEYWORDS: [&str; 16] = [
        "vues", "lectures", "titres", "auditeurs", "abonnés", "views", "plays", "songs",
        "listeners", "subscribers", "minutes", "heures", "hours", "morceaux", "tracks", "écoutes",
    ];
    let l = s.to_lowercase();
    l.chars().any(|c| c.is_ascii_digit()) && KEYWORDS.iter().any(|k| l.contains(k))
}

// ---------------------------------------------------------------------------
// Éléments (titres, albums, artistes, playlists)
// ---------------------------------------------------------------------------

fn strip_vl(id: &str) -> &str {
    id.strip_prefix("VL").unwrap_or(id)
}

/// Identifiant de vidéo d'un endpoint `watchEndpoint`.
fn watch_video_id(nav: &Value) -> Option<&str> {
    ptr_str(nav, "/watchEndpoint/videoId")
}

fn like_status_of(item: &Value) -> LikeStatus {
    match item
        .pointer("/menu/menuRenderer/topLevelButtons/0/likeButtonRenderer/likeStatus")
        .and_then(Value::as_str)
    {
        Some("LIKE") => LikeStatus::Like,
        Some("DISLIKE") => LikeStatus::Dislike,
        _ => LikeStatus::Indifferent,
    }
}

/// Jeton `feedbackToken` de l'entrée « Pas intéressé » du menu d'un élément
/// (`menuServiceItemRenderer` d'icône `NOT_INTERESTED`, à défaut un retrait de l'accueil).
pub(crate) fn not_interested_token(item: &Value) -> Option<String> {
    let items = item.pointer("/menu/menuRenderer/items")?.as_array()?;
    let tok = |it: &Value| -> Option<String> {
        it.pointer("/menuServiceItemRenderer/serviceEndpoint/feedbackEndpoint/feedbackToken")
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    items
        .iter()
        .find(|it| ptr_str(it, "/menuServiceItemRenderer/icon/iconType") == Some("NOT_INTERESTED"))
        .and_then(tok)
}

/// Construit un `ShelfItem` à partir du titre, de l'endpoint de navigation et
/// du sous-titre déjà analysé.
fn entity_from(title: String, nav: &Value, meta: Meta, thumbnails: Vec<Thumbnail>, not_interested: Option<String>) -> Option<ShelfItem> {
    if title.trim().is_empty() {
        return None;
    }
    if let Some(vid) = watch_video_id(nav) {
        return Some(ShelfItem::Track(Track {
            video_id: VideoId(vid.to_string()),
            title,
            artists: meta.artists,
            album: meta.album,
            duration_secs: meta.duration,
            thumbnails,
            like_status: LikeStatus::Indifferent,
            not_interested,
        }));
    }
    if let Some(id) = ptr_str(nav, "/browseEndpoint/browseId") {
        let page_type = ptr_str(
            nav,
            "/browseEndpoint/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType",
        )
        .unwrap_or("");
        if id.starts_with("MPRE") || page_type == "MUSIC_PAGE_TYPE_ALBUM" || page_type == "MUSIC_PAGE_TYPE_AUDIOBOOK" {
            return Some(ShelfItem::Album(AlbumSummary {
                id: BrowseId(id.to_string()),
                title,
                artists: meta.artists,
                year: meta.year,
                thumbnails,
                not_interested,
            }));
        }
        if id.starts_with("UC") || page_type == "MUSIC_PAGE_TYPE_ARTIST" {
            let subscribers = meta
                .plain
                .iter()
                .find(|p| looks_like_stat(p))
                .or_else(|| meta.plain.last())
                .cloned();
            return Some(ShelfItem::Artist(ArtistSummary {
                id: BrowseId(id.to_string()),
                name: title,
                subscribers,
                thumbnails,
                not_interested,
            }));
        }
        if id.starts_with("VL") || page_type == "MUSIC_PAGE_TYPE_PLAYLIST" {
            let author = meta
                .artists
                .first()
                .map(|a| a.name.clone())
                .or_else(|| meta.plain.iter().find(|p| !looks_like_stat(p)).cloned());
            let track_count = meta
                .plain
                .iter()
                .find(|p| looks_like_stat(p) && !p.to_lowercase().contains("vues") && !p.to_lowercase().contains("views"))
                .cloned();
            return Some(ShelfItem::Playlist(PlaylistSummary {
                id: PlaylistId(strip_vl(id).to_string()),
                title,
                author,
                track_count,
                thumbnails,
                not_interested,
            }));
        }
        return None;
    }
    if let Some(pid) = ptr_str(nav, "/watchPlaylistEndpoint/playlistId") {
        return Some(ShelfItem::Playlist(PlaylistSummary {
            id: PlaylistId(pid.to_string()),
            title,
            author: meta.artists.first().map(|a| a.name.clone()),
            track_count: None,
            thumbnails,
            not_interested,
        }));
    }
    None
}

/// `musicTwoRowItemRenderer` (étagères d'accueil, grilles, pages artiste).
pub(crate) fn item_from_two_row(r: &Value) -> Option<ShelfItem> {
    let title = r.get("title").map(text_of).unwrap_or_default();
    let meta = parse_meta(r.get("subtitle").map(runs).unwrap_or(&[]), false);
    let nav = r.get("navigationEndpoint")?;
    entity_from(title, nav, meta, item_thumbs(r), not_interested_token(r))
}

fn flex_runs(r: &Value, i: usize) -> &[Value] {
    r.pointer(&format!(
        "/flexColumns/{i}/musicResponsiveListItemFlexColumnRenderer/text"
    ))
    .map(runs)
    .unwrap_or(&[])
}

fn responsive_video_id(r: &Value) -> Option<&str> {
    ptr_str(r, "/playlistItemData/videoId")
        .or_else(|| {
            ptr_str(
                r,
                "/overlay/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint/watchEndpoint/videoId",
            )
        })
        .or_else(|| {
            flex_runs(r, 0)
                .iter()
                .find_map(|run| run.pointer("/navigationEndpoint/watchEndpoint/videoId")?.as_str())
        })
}

/// Ligne `musicResponsiveListItemRenderer` d'une playlist/album/recherche en `Track`.
/// `skip_label` : le premier segment du sous-titre est un libellé de type (recherche).
pub(crate) fn track_from_responsive(r: &Value, skip_label: bool) -> Option<Track> {
    let video_id = responsive_video_id(r)?;
    let title = r
        .pointer("/flexColumns/0/musicResponsiveListItemFlexColumnRenderer/text")
        .map(text_of)
        .unwrap_or_default();
    if title.trim().is_empty() {
        return None;
    }
    let meta = parse_meta(flex_runs(r, 1), skip_label);
    let meta_album = parse_meta(flex_runs(r, 2), false);
    let fixed = r
        .pointer("/fixedColumns/0/musicResponsiveListItemFixedColumnRenderer/text")
        .map(text_of)
        .and_then(|t| parse_duration(&t));
    Some(Track {
        video_id: VideoId(video_id.to_string()),
        title,
        artists: meta.artists,
        album: meta.album.or(meta_album.album),
        duration_secs: fixed.or(meta.duration),
        thumbnails: item_thumbs(r),
        like_status: like_status_of(r),
        not_interested: None,
    })
}

/// Ligne `musicResponsiveListItemRenderer` en élément générique (titre ou lien).
pub(crate) fn item_from_responsive(r: &Value, skip_label: bool) -> Option<ShelfItem> {
    if let Some(t) = track_from_responsive(r, skip_label) {
        return Some(ShelfItem::Track(t));
    }
    let title = r
        .pointer("/flexColumns/0/musicResponsiveListItemFlexColumnRenderer/text")
        .map(text_of)
        .unwrap_or_default();
    let meta = parse_meta(flex_runs(r, 1), skip_label);
    let nav = r.get("navigationEndpoint")?;
    entity_from(title, nav, meta, item_thumbs(r), not_interested_token(r))
}

/// Élément `{musicTwoRowItemRenderer | musicResponsiveListItemRenderer}` d'une liste.
pub(crate) fn item_from_wrapper(w: &Value, skip_label: bool) -> Option<ShelfItem> {
    if let Some(r) = w.get("musicTwoRowItemRenderer") {
        return item_from_two_row(r);
    }
    if let Some(r) = w.get("musicResponsiveListItemRenderer") {
        return item_from_responsive(r, skip_label);
    }
    None
}

// ---------------------------------------------------------------------------
// Accueil et bibliothèque
// ---------------------------------------------------------------------------

/// Étagères (`musicCarouselShelfRenderer`) d'une réponse d'accueil ou de sa continuation.
pub fn parse_shelves(v: &Value) -> Vec<Shelf> {
    let mut found = Vec::new();
    find_all(v, "musicCarouselShelfRenderer", &mut found);
    found
        .into_iter()
        .filter_map(|sh| {
            let title = sh
                .pointer("/header/musicCarouselShelfBasicHeaderRenderer/title")
                .map(text_of)
                .unwrap_or_default();
            let items: Vec<ShelfItem> = sh
                .get("contents")?
                .as_array()?
                .iter()
                .filter_map(|w| item_from_wrapper(w, false))
                .collect();
            if items.is_empty() {
                None
            } else {
                Some(Shelf { title, items })
            }
        })
        .collect()
}

/// Jeton de continuation (ancien `nextContinuationData` ou nouveau `continuationCommand`).
pub fn continuation_token(v: &Value) -> Option<String> {
    if let Some(t) = find(v, "nextContinuationData")
        .and_then(|n| n.get("continuation"))
        .and_then(Value::as_str)
    {
        return Some(t.to_string());
    }
    find(v, "continuationCommand")
        .and_then(|n| n.get("token"))
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// Playlists d'une page de bibliothèque (grille ou liste).
pub fn parse_library_playlists(v: &Value) -> Vec<PlaylistSummary> {
    let mut out = Vec::new();
    let mut two = Vec::new();
    find_all(v, "musicTwoRowItemRenderer", &mut two);
    for r in two {
        if let Some(ShelfItem::Playlist(p)) = item_from_two_row(r) {
            out.push(p);
        }
    }
    let mut resp = Vec::new();
    find_all(v, "musicResponsiveListItemRenderer", &mut resp);
    for r in resp {
        if let Some(ShelfItem::Playlist(p)) = item_from_responsive(r, false) {
            out.push(p);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Recherche
// ---------------------------------------------------------------------------

pub fn parse_search(v: &Value) -> SearchResults {
    let mut items: Vec<ShelfItem> = Vec::new();
    let sections = find(v, "sectionListRenderer")
        .and_then(|s| s.get("contents"))
        .and_then(Value::as_array);
    for c in sections.map(Vec::as_slice).unwrap_or(&[]) {
        if let Some(card) = c.get("musicCardShelfRenderer") {
            parse_top_result(card, &mut items);
        } else if let Some(sec) = c.get("itemSectionRenderer") {
            for w in sec.get("contents").and_then(Value::as_array).into_iter().flatten() {
                items.extend(item_from_wrapper(w, true));
            }
        } else if let Some(shelf) = c.get("musicShelfRenderer") {
            for w in shelf.get("contents").and_then(Value::as_array).into_iter().flatten() {
                items.extend(item_from_wrapper(w, true));
            }
        }
    }
    let mut out = SearchResults::default();
    for it in items {
        match it {
            ShelfItem::Track(t) => {
                if !out.tracks.iter().any(|x| x.video_id == t.video_id) {
                    out.tracks.push(t)
                }
            }
            ShelfItem::Album(a) => {
                if !out.albums.iter().any(|x| x.id == a.id) {
                    out.albums.push(a)
                }
            }
            ShelfItem::Artist(a) => {
                if !out.artists.iter().any(|x| x.id == a.id) {
                    out.artists.push(a)
                }
            }
            ShelfItem::Playlist(p) => {
                if !out.playlists.iter().any(|x| x.id == p.id) {
                    out.playlists.push(p)
                }
            }
        }
    }
    out
}

/// « Meilleur résultat » (`musicCardShelfRenderer`) : l'élément principal puis
/// ses titres associés.
fn parse_top_result(card: &Value, items: &mut Vec<ShelfItem>) {
    let title_v = card.get("title");
    let title = title_v.map(text_of).unwrap_or_default();
    let nav = title_v
        .and_then(|t| runs(t).first())
        .and_then(|r| r.get("navigationEndpoint"))
        .or_else(|| card.get("onTap"));
    let meta = parse_meta(card.get("subtitle").map(runs).unwrap_or(&[]), true);
    let top = nav.and_then(|n| entity_from(title, n, meta, item_thumbs(card), None));
    let top_artist = match &top {
        Some(ShelfItem::Artist(a)) => Some(ArtistRef {
            name: a.name.clone(),
            browse_id: Some(a.id.clone()),
        }),
        _ => None,
    };
    items.extend(top);
    for w in card.get("contents").and_then(Value::as_array).into_iter().flatten() {
        if let Some(mut it) = item_from_wrapper(w, true) {
            if let (ShelfItem::Track(t), Some(a)) = (&mut it, &top_artist) {
                if t.artists.is_empty() {
                    t.artists.push(a.clone());
                }
            }
            items.push(it);
        }
    }
}

// ---------------------------------------------------------------------------
// Playlists
// ---------------------------------------------------------------------------

fn header_renderer(v: &Value) -> Option<&Value> {
    find(v, "musicResponsiveHeaderRenderer")
        .or_else(|| find(v, "musicDetailHeaderRenderer"))
        .or_else(|| find(v, "musicEditablePlaylistDetailHeaderRenderer"))
}

fn header_thumbs(h: &Value) -> Vec<Thumbnail> {
    let t = item_thumbs(h);
    if !t.is_empty() {
        return t;
    }
    // musicEditablePlaylistDetailHeaderRenderer → header → musicDetailHeaderRenderer
    find(h, "thumbnails").map(thumbs_from_array).unwrap_or_default()
}

fn tracks_of(items: &[Value], like: Option<LikeStatus>) -> Vec<Track> {
    items
        .iter()
        .filter_map(|w| w.get("musicResponsiveListItemRenderer"))
        .filter_map(|r| track_from_responsive(r, false))
        .map(|mut t| {
            if let Some(l) = like {
                t.like_status = l;
            }
            t
        })
        .collect()
}

/// Titres d'une playlist et, pour chacun, l'identifiant d'entrée (`setVideoId`) de l'action
/// « Retirer de la playlist » de son menu. YouTube ne propose cette action que dans les
/// playlists que la personne peut modifier : `None` partout ailleurs.
fn playlist_tracks(items: &[Value], like: Option<LikeStatus>) -> (Vec<Track>, Vec<Option<String>>) {
    let mut tracks = Vec::new();
    let mut ids = Vec::new();
    for r in items.iter().filter_map(|w| w.get("musicResponsiveListItemRenderer")) {
        let Some(mut t) = track_from_responsive(r, false) else { continue };
        if let Some(l) = like {
            t.like_status = l;
        }
        tracks.push(t);
        ids.push(r.get("menu").and_then(remove_set_video_id));
    }
    (tracks, ids)
}

/// `setVideoId` d'une action `ACTION_REMOVE_VIDEO` trouvée dans `v` (menu d'un titre).
pub(crate) fn remove_set_video_id(v: &Value) -> Option<String> {
    match v {
        Value::Object(m) => {
            if m.get("action").and_then(Value::as_str) == Some("ACTION_REMOVE_VIDEO") {
                if let Some(id) = m.get("setVideoId").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    return Some(id.to_string());
                }
            }
            m.values().find_map(remove_set_video_id)
        }
        Value::Array(a) => a.iter().find_map(remove_set_video_id),
        _ => None,
    }
}

fn items_token(items: &[Value]) -> Option<String> {
    items.iter().find_map(|i| {
        i.pointer("/continuationItemRenderer/continuationEndpoint/continuationCommand/token")
            .and_then(Value::as_str)
            .map(str::to_string)
    })
}

pub fn parse_playlist(v: &Value, id: &PlaylistId, like: Option<LikeStatus>) -> Playlist {
    let shelf = find(v, "musicPlaylistShelfRenderer").or_else(|| find(v, "musicShelfRenderer"));
    let header = header_renderer(v);
    let title = header
        .and_then(|h| h.get("title"))
        .map(text_of)
        .filter(|t| !t.is_empty())
        .or_else(|| find(v, "microformatDataRenderer").and_then(|m| ptr_str(m, "/title")).map(str::to_string))
        .unwrap_or_default();
    let author = header.and_then(|h| {
        h.pointer("/facepile/avatarStackViewModel/text/content")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| h.get("straplineTextOne").map(text_of).filter(|t| !t.is_empty()))
            .or_else(|| {
                parse_meta(h.get("subtitle").map(runs).unwrap_or(&[]), false)
                    .artists
                    .first()
                    .map(|a| a.name.clone())
            })
    });
    let items: &[Value] = shelf
        .and_then(|s| s.get("contents"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let continuation = items_token(items).or_else(|| {
        shelf
            .and_then(|s| s.get("continuations"))
            .and_then(continuation_token)
    });
    let real_id = shelf
        .and_then(|s| ptr_str(s, "/playlistId"))
        .map(|s| PlaylistId(s.to_string()))
        .unwrap_or_else(|| id.clone());
    let (tracks, remove_ids) = playlist_tracks(items, like);
    // En-tête « modifiable » (ou titres retirables) : la playlist appartient à la personne.
    // « Titres aimés » (LM) est automatique : ni nom ni photo modifiables.
    let liked = matches!(strip_vl(&real_id.0), "LM" | "VLLM");
    let editable = !liked && (find(v, "musicEditablePlaylistDetailHeaderRenderer").is_some() || remove_ids.iter().any(Option::is_some));
    Playlist {
        id: real_id,
        title,
        author,
        tracks,
        continuation,
        thumbnails: header.map(header_thumbs).unwrap_or_default(),
        remove_ids,
        editable,
    }
}

/// Réponse à une requête `continuation` de playlist.
pub fn parse_playlist_continuation(v: &Value, id: &PlaylistId, like: Option<LikeStatus>) -> Playlist {
    let shelf = find(v, "musicPlaylistShelfContinuation").or_else(|| find(v, "musicShelfContinuation"));
    let items: &[Value] = find(v, "continuationItems")
        .or_else(|| shelf.and_then(|s| s.get("contents")))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let continuation = items_token(items).or_else(|| {
        shelf
            .and_then(|s| s.get("continuations"))
            .and_then(continuation_token)
    });
    let target = find(v, "targetId").and_then(Value::as_str);
    let (tracks, remove_ids) = playlist_tracks(items, like);
    Playlist {
        id: target.map(|t| PlaylistId(strip_vl(t).to_string())).unwrap_or_else(|| id.clone()),
        title: String::new(),
        author: None,
        tracks,
        continuation,
        thumbnails: Vec::new(),
        remove_ids,
        editable: false,
    }
}

// ---------------------------------------------------------------------------
// Album
// ---------------------------------------------------------------------------

pub fn parse_album(v: &Value, id: &BrowseId) -> Album {
    let header = header_renderer(v);
    let title = header.and_then(|h| h.get("title")).map(text_of).unwrap_or_default();
    let sub = header.and_then(|h| h.get("subtitle")).map(runs).unwrap_or(&[]);
    let sub_meta = parse_meta(sub, false);
    let mut artists = header
        .and_then(|h| h.get("straplineTextOne"))
        .map(|s| parse_meta(runs(s), false).artists)
        .unwrap_or_default();
    if artists.is_empty() {
        artists = sub_meta.artists.clone();
    }
    let thumbnails = header.map(header_thumbs).unwrap_or_default();
    let shelf_items: &[Value] = find(v, "musicShelfRenderer")
        .and_then(|s| s.get("contents"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let album_ref = AlbumRef { name: title.clone(), browse_id: Some(id.clone()) };
    let tracks = tracks_of(shelf_items, None)
        .into_iter()
        .map(|mut t| {
            // Les lignes d'un album n'ont ni artiste ni pochette : héritage de l'en-tête.
            if t.artists.is_empty() {
                t.artists = artists.clone();
            }
            if t.thumbnails.is_empty() {
                t.thumbnails = thumbnails.clone();
            }
            if t.album.is_none() {
                t.album = Some(album_ref.clone());
            }
            t
        })
        .collect();
    Album {
        id: id.clone(),
        title,
        artists,
        year: sub_meta.year,
        tracks,
        thumbnails,
    }
}

// ---------------------------------------------------------------------------
// Artiste
// ---------------------------------------------------------------------------

pub fn parse_artist(v: &Value, id: &BrowseId) -> ArtistPage {
    let header = v
        .pointer("/header")
        .and_then(|h| {
            find(h, "musicImmersiveHeaderRenderer")
                .or_else(|| find(h, "musicVisualHeaderRenderer"))
                .or_else(|| find(h, "musicHeaderRenderer"))
        });
    let name = header.and_then(|h| h.get("title")).map(text_of).unwrap_or_default();
    let description = header
        .and_then(|h| h.get("description"))
        .map(text_of)
        .filter(|d| !d.is_empty())
        .or_else(|| {
            find(v, "musicDescriptionShelfRenderer")
                .and_then(|d| d.get("description"))
                .map(text_of)
                .filter(|d| !d.is_empty())
        });
    let thumbnails = header.map(header_thumbs).unwrap_or_default();

    let mut page = ArtistPage {
        id: id.clone(),
        name,
        description,
        thumbnails,
        ..Default::default()
    };

    let contents = find(v, "sectionListRenderer")
        .and_then(|s| s.get("contents"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    for c in contents {
        if let Some(shelf) = c.get("musicShelfRenderer") {
            // Titres populaires
            if page.top_tracks.is_empty() {
                let items = shelf.get("contents").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
                page.top_tracks = tracks_of(items, None);
            }
        } else if let Some(car) = c.get("musicCarouselShelfRenderer") {
            let title = car
                .pointer("/header/musicCarouselShelfBasicHeaderRenderer/title")
                .map(text_of)
                .unwrap_or_default()
                .to_lowercase();
            let items: Vec<ShelfItem> = car
                .get("contents")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|w| item_from_wrapper(w, false))
                .collect();
            let albums: Vec<AlbumSummary> = items
                .iter()
                .filter_map(|i| if let ShelfItem::Album(a) = i { Some(a.clone()) } else { None })
                .collect();
            let artists: Vec<ArtistSummary> = items
                .iter()
                .filter_map(|i| if let ShelfItem::Artist(a) = i { Some(a.clone()) } else { None })
                .collect();
            if !items.is_empty() && artists.len() == items.len() {
                page.related.extend(artists);
            } else if !albums.is_empty() && albums.len() == items.len() {
                // Les « Singles et EP » se distinguent par leur titre d'étagère
                // (fr « Singles et EP », en « Singles & EPs »).
                if title.contains("single") || title.split_whitespace().any(|w| w == "ep" || w == "eps") {
                    page.singles.extend(albums);
                } else if page.albums.is_empty() {
                    page.albums.extend(albums);
                }
            }
        }
    }
    page
}

// ---------------------------------------------------------------------------
// Radio (`next`)
// ---------------------------------------------------------------------------

pub fn parse_radio(v: &Value) -> Vec<Track> {
    let panel = match find(v, "playlistPanelRenderer") {
        Some(p) => p,
        None => return Vec::new(),
    };
    let mut found = Vec::new();
    if let Some(c) = panel.get("contents") {
        find_all(c, "playlistPanelVideoRenderer", &mut found);
    }
    found
        .into_iter()
        .filter_map(|r| {
            let video_id = ptr_str(r, "/videoId")?;
            let title = r.get("title").map(text_of).unwrap_or_default();
            if title.is_empty() {
                return None;
            }
            let byline = r
                .get("longBylineText")
                .map(runs)
                .filter(|x| !x.is_empty())
                .or_else(|| r.get("shortBylineText").map(runs))
                .unwrap_or(&[]);
            let meta = parse_meta(byline, false);
            Some(Track {
                video_id: VideoId(video_id.to_string()),
                title,
                artists: meta.artists,
                album: meta.album,
                duration_secs: r
                    .get("lengthText")
                    .map(text_of)
                    .and_then(|t| parse_duration(&t)),
                thumbnails: item_thumbs(r),
                like_status: LikeStatus::Indifferent,
                not_interested: None,
            })
        })
        .collect()
}
