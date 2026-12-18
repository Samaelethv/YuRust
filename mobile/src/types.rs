//! Types exposés à Kotlin : miroir de `ytm_core::model` (et des types de `ytm_core::api`)
//! en Records / Enums uniffi, avec les conversions dans les deux sens.
//!
//! Choix pour Kotlin : identifiants en `String` (sans les types « newtype » du cœur),
//! entiers signés (`Int` / `Long` côté Kotlin) plutôt que non signés ; les valeurs hors
//! bornes sont saturées.

use ytm_core::api;
use ytm_core::model as m;

fn to_i32(v: u32) -> i32 {
    i32::try_from(v).unwrap_or(i32::MAX)
}

fn to_i64(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

fn to_u32(v: i32) -> u32 {
    u32::try_from(v).unwrap_or(0)
}

fn opt_browse(id: Option<m::BrowseId>) -> Option<String> {
    id.map(|b| b.0)
}

// ------------------------------------------------------------------ vignettes, références

/// Vignette d'image (pochette, avatar) à une résolution donnée.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct Thumbnail {
    pub url: String,
    pub width: i32,
    pub height: i32,
}

impl From<m::Thumbnail> for Thumbnail {
    fn from(t: m::Thumbnail) -> Self {
        Thumbnail { url: t.url, width: to_i32(t.width), height: to_i32(t.height) }
    }
}

impl From<Thumbnail> for m::Thumbnail {
    fn from(t: Thumbnail) -> Self {
        m::Thumbnail { url: t.url, width: to_u32(t.width), height: to_u32(t.height) }
    }
}

fn thumbs(v: Vec<m::Thumbnail>) -> Vec<Thumbnail> {
    v.into_iter().map(Into::into).collect()
}

/// Appréciation d'un titre par l'utilisateur.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum LikeStatus {
    Like,
    Dislike,
    /// Ni aimé ni rejeté (ou inconnu).
    Indifferent,
}

impl From<m::LikeStatus> for LikeStatus {
    fn from(l: m::LikeStatus) -> Self {
        match l {
            m::LikeStatus::Like => LikeStatus::Like,
            m::LikeStatus::Dislike => LikeStatus::Dislike,
            m::LikeStatus::Indifferent => LikeStatus::Indifferent,
        }
    }
}

impl From<LikeStatus> for m::LikeStatus {
    fn from(l: LikeStatus) -> Self {
        match l {
            LikeStatus::Like => m::LikeStatus::Like,
            LikeStatus::Dislike => m::LikeStatus::Dislike,
            LikeStatus::Indifferent => m::LikeStatus::Indifferent,
        }
    }
}

/// Référence légère à un artiste (`browse_id` : `UC…`).
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct ArtistRef {
    pub name: String,
    pub browse_id: Option<String>,
}

impl From<m::ArtistRef> for ArtistRef {
    fn from(a: m::ArtistRef) -> Self {
        ArtistRef { name: a.name, browse_id: opt_browse(a.browse_id) }
    }
}

impl From<ArtistRef> for m::ArtistRef {
    fn from(a: ArtistRef) -> Self {
        m::ArtistRef { name: a.name, browse_id: a.browse_id.map(m::BrowseId) }
    }
}

/// Référence légère à un album depuis un titre (`browse_id` : `MPRE…`).
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct AlbumRef {
    pub name: String,
    pub browse_id: Option<String>,
}

impl From<m::AlbumRef> for AlbumRef {
    fn from(a: m::AlbumRef) -> Self {
        AlbumRef { name: a.name, browse_id: opt_browse(a.browse_id) }
    }
}

impl From<AlbumRef> for m::AlbumRef {
    fn from(a: AlbumRef) -> Self {
        m::AlbumRef { name: a.name, browse_id: a.browse_id.map(m::BrowseId) }
    }
}

// ------------------------------------------------------------------ titres, albums, playlists

/// Un titre jouable.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct Track {
    /// Identifiant YouTube (11 caractères).
    pub video_id: String,
    pub title: String,
    pub artists: Vec<ArtistRef>,
    pub album: Option<AlbumRef>,
    pub duration_secs: Option<i32>,
    pub thumbnails: Vec<Thumbnail>,
    pub like_status: LikeStatus,
    /// Jeton « Pas intéressé » (accueil), à passer à `YtmCore.notInterested`.
    pub not_interested: Option<String>,
}

impl From<m::Track> for Track {
    fn from(t: m::Track) -> Self {
        Track {
            video_id: t.video_id.0,
            title: t.title,
            artists: t.artists.into_iter().map(Into::into).collect(),
            album: t.album.map(Into::into),
            duration_secs: t.duration_secs.map(to_i32),
            thumbnails: thumbs(t.thumbnails),
            like_status: t.like_status.into(),
            not_interested: t.not_interested,
        }
    }
}

impl From<Track> for m::Track {
    fn from(t: Track) -> Self {
        m::Track {
            video_id: m::VideoId(t.video_id),
            title: t.title,
            artists: t.artists.into_iter().map(Into::into).collect(),
            album: t.album.map(Into::into),
            duration_secs: t.duration_secs.and_then(|d| u32::try_from(d).ok()),
            thumbnails: t.thumbnails.into_iter().map(Into::into).collect(),
            like_status: t.like_status.into(),
            not_interested: t.not_interested,
        }
    }
}

pub(crate) fn tracks(v: Vec<m::Track>) -> Vec<Track> {
    v.into_iter().map(Into::into).collect()
}

/// Album complet (page album).
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct Album {
    /// `browseId` de l'album (`MPRE…`).
    pub id: String,
    pub title: String,
    pub artists: Vec<ArtistRef>,
    pub year: Option<String>,
    pub tracks: Vec<Track>,
    pub thumbnails: Vec<Thumbnail>,
}

impl From<m::Album> for Album {
    fn from(a: m::Album) -> Self {
        Album {
            id: a.id.0,
            title: a.title,
            artists: a.artists.into_iter().map(Into::into).collect(),
            year: a.year,
            tracks: tracks(a.tracks),
            thumbnails: thumbs(a.thumbnails),
        }
    }
}

/// Résumé d'album (étagère, recherche, page artiste).
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct AlbumSummary {
    /// `browseId` de l'album (`MPRE…`).
    pub id: String,
    pub title: String,
    pub artists: Vec<ArtistRef>,
    pub year: Option<String>,
    pub thumbnails: Vec<Thumbnail>,
    /// Jeton « Pas intéressé » (accueil).
    pub not_interested: Option<String>,
}

impl From<m::AlbumSummary> for AlbumSummary {
    fn from(a: m::AlbumSummary) -> Self {
        AlbumSummary {
            id: a.id.0,
            title: a.title,
            artists: a.artists.into_iter().map(Into::into).collect(),
            year: a.year,
            thumbnails: thumbs(a.thumbnails),
            not_interested: a.not_interested,
        }
    }
}

/// Résumé de playlist (bibliothèque, étagère, recherche).
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct PlaylistSummary {
    /// Identifiant sans préfixe `VL` (`PL…`, `RDCLAK…`, `LM`).
    pub id: String,
    pub title: String,
    pub author: Option<String>,
    /// Texte brut du nombre de titres si connu (« 42 titres »).
    pub track_count: Option<String>,
    pub thumbnails: Vec<Thumbnail>,
    /// Jeton « Pas intéressé » (accueil).
    pub not_interested: Option<String>,
}

impl From<m::PlaylistSummary> for PlaylistSummary {
    fn from(p: m::PlaylistSummary) -> Self {
        PlaylistSummary {
            id: p.id.0,
            title: p.title,
            author: p.author,
            track_count: p.track_count,
            thumbnails: thumbs(p.thumbnails),
            not_interested: p.not_interested,
        }
    }
}

pub(crate) fn playlist_summaries(v: Vec<m::PlaylistSummary>) -> Vec<PlaylistSummary> {
    v.into_iter().map(Into::into).collect()
}

/// Playlist avec ses titres. `continuation` : jeton à passer à
/// `YtmCore.playlistContinuation` pour la suite, `null` si fini.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct Playlist {
    pub id: String,
    pub title: String,
    pub author: Option<String>,
    pub tracks: Vec<Track>,
    pub continuation: Option<String>,
    /// Image de la playlist (en-tête ; vide pour une continuation).
    pub thumbnails: Vec<Thumbnail>,
    /// Pour chaque titre (même ordre que `tracks`) : identifiant à passer à
    /// `YtmCore.removeFromPlaylist`, `null` si la playlist n'est pas modifiable.
    pub remove_ids: Vec<Option<String>>,
    /// Playlist de la personne : nom et photo modifiables (`renamePlaylist`, `setPlaylistCover`).
    pub editable: bool,
}

impl From<m::Playlist> for Playlist {
    fn from(p: m::Playlist) -> Self {
        Playlist {
            id: p.id.0,
            title: p.title,
            author: p.author,
            tracks: tracks(p.tracks),
            continuation: p.continuation,
            thumbnails: thumbs(p.thumbnails),
            remove_ids: p.remove_ids,
            editable: p.editable,
        }
    }
}

// ------------------------------------------------------------------ artistes

/// Résumé d'artiste (recherche, étagère, artistes similaires).
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct ArtistSummary {
    /// `browseId` de l'artiste (`UC…`).
    pub id: String,
    pub name: String,
    pub subscribers: Option<String>,
    pub thumbnails: Vec<Thumbnail>,
    /// Jeton « Pas intéressé » (accueil).
    pub not_interested: Option<String>,
}

impl From<m::ArtistSummary> for ArtistSummary {
    fn from(a: m::ArtistSummary) -> Self {
        ArtistSummary {
            id: a.id.0,
            name: a.name,
            subscribers: a.subscribers,
            thumbnails: thumbs(a.thumbnails),
            not_interested: a.not_interested,
        }
    }
}

/// Page artiste.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct ArtistPage {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub thumbnails: Vec<Thumbnail>,
    /// Titres populaires.
    pub top_tracks: Vec<Track>,
    pub albums: Vec<AlbumSummary>,
    pub singles: Vec<AlbumSummary>,
    pub related: Vec<ArtistSummary>,
}

impl From<m::ArtistPage> for ArtistPage {
    fn from(a: m::ArtistPage) -> Self {
        ArtistPage {
            id: a.id.0,
            name: a.name,
            description: a.description,
            thumbnails: thumbs(a.thumbnails),
            top_tracks: tracks(a.top_tracks),
            albums: a.albums.into_iter().map(Into::into).collect(),
            singles: a.singles.into_iter().map(Into::into).collect(),
            related: a.related.into_iter().map(Into::into).collect(),
        }
    }
}

// ------------------------------------------------------------------ accueil, recherche

/// Élément d'une étagère. Les variantes portent le suffixe `Item` pour ne pas masquer,
/// dans la classe scellée Kotlin, les types `Track`, `AlbumSummary`…
#[derive(Clone, Debug, PartialEq, uniffi::Enum)]
pub enum ShelfItem {
    TrackItem { track: Track },
    AlbumItem { album: AlbumSummary },
    PlaylistItem { playlist: PlaylistSummary },
    ArtistItem { artist: ArtistSummary },
}

impl From<m::ShelfItem> for ShelfItem {
    fn from(i: m::ShelfItem) -> Self {
        match i {
            m::ShelfItem::Track(t) => ShelfItem::TrackItem { track: t.into() },
            m::ShelfItem::Album(a) => ShelfItem::AlbumItem { album: a.into() },
            m::ShelfItem::Playlist(p) => ShelfItem::PlaylistItem { playlist: p.into() },
            m::ShelfItem::Artist(a) => ShelfItem::ArtistItem { artist: a.into() },
        }
    }
}

/// Étagère de la page d'accueil (« Écouter à nouveau », « Mix… »).
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct Shelf {
    pub title: String,
    pub items: Vec<ShelfItem>,
}

impl From<m::Shelf> for Shelf {
    fn from(s: m::Shelf) -> Self {
        Shelf { title: s.title, items: s.items.into_iter().map(Into::into).collect() }
    }
}

/// Résultats de recherche, regroupés par type.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct SearchResults {
    pub tracks: Vec<Track>,
    pub albums: Vec<AlbumSummary>,
    pub artists: Vec<ArtistSummary>,
    pub playlists: Vec<PlaylistSummary>,
}

impl From<m::SearchResults> for SearchResults {
    fn from(r: m::SearchResults) -> Self {
        SearchResults {
            tracks: tracks(r.tracks),
            albums: r.albums.into_iter().map(Into::into).collect(),
            artists: r.artists.into_iter().map(Into::into).collect(),
            playlists: playlist_summaries(r.playlists),
        }
    }
}

/// Filtre de recherche.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum SearchFilter {
    Songs,
    Albums,
    Artists,
    Playlists,
    Videos,
}

impl From<SearchFilter> for api::SearchFilter {
    fn from(f: SearchFilter) -> Self {
        match f {
            SearchFilter::Songs => api::SearchFilter::Songs,
            SearchFilter::Albums => api::SearchFilter::Albums,
            SearchFilter::Artists => api::SearchFilter::Artists,
            SearchFilter::Playlists => api::SearchFilter::Playlists,
            SearchFilter::Videos => api::SearchFilter::Videos,
        }
    }
}

// ------------------------------------------------------------------ paroles, flux

/// Une ligne de paroles ; `start_ms` absent si les paroles ne sont pas synchronisées.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct LyricLine {
    pub start_ms: Option<i64>,
    pub text: String,
}

/// Paroles d'un titre. `synced` : toutes les lignes ont un `start_ms`, triées.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct Lyrics {
    pub lines: Vec<LyricLine>,
    pub synced: bool,
    /// Origine à afficher (« YouTube Music », « LRCLIB », « Genius »,
    /// « Genius (lien manuel) » : voir `geniusManualSource()`).
    pub source: String,
}

impl From<m::Lyrics> for Lyrics {
    fn from(l: m::Lyrics) -> Self {
        Lyrics {
            lines: l
                .lines
                .into_iter()
                .map(|x| LyricLine { start_ms: x.start_ms.map(i64::from), text: x.text })
                .collect(),
            synced: l.synced,
            source: l.source,
        }
    }
}

impl From<Lyrics> for m::Lyrics {
    fn from(l: Lyrics) -> Self {
        m::Lyrics {
            lines: l
                .lines
                .into_iter()
                .map(|x| m::LyricLine {
                    start_ms: x.start_ms.map(|v| u32::try_from(v.max(0)).unwrap_or(u32::MAX)),
                    text: x.text,
                })
                .collect(),
            synced: l.synced,
            source: l.source,
        }
    }
}

/// Flux audio directement lisible (URL signée, à durée de vie limitée).
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct StreamInfo {
    pub url: String,
    /// Type MIME, ex. `audio/mp4; codecs="mp4a.40.2"`.
    pub mime: String,
    /// Débit en bits/s.
    pub bitrate: i64,
    /// Taille totale en octets.
    pub content_length: i64,
    /// Expiration de l'URL, secondes depuis l'epoch Unix.
    pub expires_at: i64,
}

impl From<m::StreamInfo> for StreamInfo {
    fn from(s: m::StreamInfo) -> Self {
        StreamInfo {
            url: s.url,
            mime: s.mime,
            bitrate: i64::from(s.bitrate),
            content_length: to_i64(s.content_length),
            expires_at: to_i64(s.expires_at),
        }
    }
}

// ------------------------------------------------------------------ compte

/// Une section de l'historique du compte (« Aujourd'hui », « Hier »…).
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct HistorySection {
    pub title: String,
    pub tracks: Vec<Track>,
}

impl From<api::HistorySection> for HistorySection {
    fn from(h: api::HistorySection) -> Self {
        HistorySection { title: h.title, tracks: tracks(h.tracks) }
    }
}

/// Écoute en cours de signalement à l'historique YouTube (voir
/// `YtmCore.reportListenStart` / `reportWatchtime`). Contient des adresses de suivi de
/// lecture, pas de cookie.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct ListenReport {
    pub video_id: String,
    /// Identifiant de lecture client (`cpn`) de cette écoute.
    pub cpn: String,
    /// Durée du titre en secondes, si connue.
    pub length_secs: Option<f64>,
    /// Adresse de base des pings de temps d'écoute (`videostatsWatchtimeUrl`).
    pub watchtime_url: String,
}

/// Compte connecté.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct AccountInfo {
    /// Nom affiché.
    pub name: String,
    /// Identifiant de la chaîne (`@…`), si le compte en a un.
    pub handle: Option<String>,
    /// Photo du compte.
    pub thumbnails: Vec<Thumbnail>,
}

impl From<m::AccountInfo> for AccountInfo {
    fn from(a: m::AccountInfo) -> Self {
        AccountInfo { name: a.name, handle: a.handle, thumbnails: thumbs(a.thumbnails) }
    }
}

/// Visibilité d'une nouvelle playlist.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum Privacy {
    Private,
    Unlisted,
    Public,
}

impl From<Privacy> for api::Privacy {
    fn from(p: Privacy) -> Self {
        match p {
            Privacy::Private => api::Privacy::Private,
            Privacy::Unlisted => api::Privacy::Unlisted,
            Privacy::Public => api::Privacy::Public,
        }
    }
}

/// Résultat d'un ajout à une playlist.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum AddOutcome {
    Added,
    /// Le titre figurait déjà dans la playlist (aucun ajout).
    Duplicate,
}

impl From<api::AddOutcome> for AddOutcome {
    fn from(a: api::AddOutcome) -> Self {
        match a {
            api::AddOutcome::Added => AddOutcome::Added,
            api::AddOutcome::Duplicate => AddOutcome::Duplicate,
        }
    }
}

/// Cookie de session `(nom, valeur)`, tel que lu dans le WebView de connexion.
/// Volontairement sans `Debug` : une valeur de cookie ne doit jamais être journalisée.
#[derive(Clone, uniffi::Record)]
pub struct Cookie {
    pub name: String,
    pub value: String,
}

// ------------------------------------------------------------------ statistiques d'écoute

/// Période des statistiques.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum StatsPeriod {
    Week,
    Month,
    Year,
    All,
}

impl From<StatsPeriod> for ytm_core::stats::Period {
    fn from(p: StatsPeriod) -> Self {
        use ytm_core::stats::Period;
        match p {
            StatsPeriod::Week => Period::Week,
            StatsPeriod::Month => Period::Month,
            StatsPeriod::Year => Period::Year,
            StatsPeriod::All => Period::All,
        }
    }
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct TopTrack {
    pub track: Track,
    pub plays: u32,
    pub secs: u64,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct TopArtist {
    pub artist: ArtistRef,
    pub plays: u32,
    pub secs: u64,
    pub thumbnails: Vec<Thumbnail>,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct TopAlbum {
    pub album: AlbumRef,
    pub artist: String,
    pub plays: u32,
    pub secs: u64,
    pub thumbnails: Vec<Thumbnail>,
}

/// Une barre de la frise (`label` : sous la barre ; `detail` : infobulle).
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct StatsBucket {
    pub label: String,
    pub detail: String,
    pub secs: u64,
    pub plays: u32,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct StatsReport {
    pub total_secs: u64,
    pub plays: u32,
    pub unique_tracks: u32,
    pub unique_artists: u32,
    pub top_tracks: Vec<TopTrack>,
    pub top_artists: Vec<TopArtist>,
    pub top_albums: Vec<TopAlbum>,
    pub timeline: Vec<StatsBucket>,
    /// 24 valeurs : secondes écoutées par heure (écoutes de cet appareil).
    pub by_hour: Vec<u64>,
    pub account_share: f32,
    /// Le journal contient au moins une écoute (toutes périodes).
    pub has_history: bool,
}

impl From<ytm_core::stats::StatsReport> for StatsReport {
    fn from(r: ytm_core::stats::StatsReport) -> Self {
        StatsReport {
            total_secs: r.total_secs,
            plays: r.plays,
            unique_tracks: r.unique_tracks,
            unique_artists: r.unique_artists,
            top_tracks: r.top_tracks.into_iter().map(|t| TopTrack { track: t.track.into(), plays: t.plays, secs: t.secs }).collect(),
            top_artists: r
                .top_artists
                .into_iter()
                .map(|a| TopArtist { artist: a.artist.into(), plays: a.plays, secs: a.secs, thumbnails: thumbs(a.thumbnails) })
                .collect(),
            top_albums: r
                .top_albums
                .into_iter()
                .map(|a| TopAlbum { album: a.album.into(), artist: a.artist, plays: a.plays, secs: a.secs, thumbnails: thumbs(a.thumbnails) })
                .collect(),
            timeline: r
                .timeline
                .into_iter()
                .map(|b| StatsBucket { label: b.label, detail: b.detail, secs: b.secs, plays: b.plays })
                .collect(),
            by_hour: r.by_hour.to_vec(),
            account_share: r.account_share,
            has_history: r.since.is_some(),
        }
    }
}
