//! Types de domaine partagés entre `api`, `player`, `ui` et `controls`.
//!
//! Ces types sont le contrat entre les modules : l'API les produit, le lecteur
//! et l'UI les consomment. Tous les champs optionnels le sont parce que
//! YouTube Music ne les renvoie pas toujours ; les parseurs ne doivent jamais
//! paniquer sur une réponse incomplète.

use serde::{Deserialize, Serialize};

/// Identifiant de vidéo/titre YouTube (11 caractères, ex. `dQw4w9WgXcQ`).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct VideoId(pub String);

/// Identifiant de playlist, sans le préfixe `VL` (ex. `PLxxxx`, `RDCLAK…`, `LM`).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct PlaylistId(pub String);

/// Identifiant « browse » InnerTube : artiste (`UC…`), album (`MPRE…`), etc.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct BrowseId(pub String);

/// Vignette d'image (pochette, avatar) à une résolution donnée.
#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Thumbnail {
    pub url: String,
    pub width: u32,
    pub height: u32,
}

/// Choisit la plus petite vignette dont la largeur est ≥ `min_width`,
/// sinon la plus grande disponible.
pub fn best_thumbnail(thumbs: &[Thumbnail], min_width: u32) -> Option<&Thumbnail> {
    thumbs
        .iter()
        .filter(|t| t.width >= min_width)
        .min_by_key(|t| t.width)
        .or_else(|| thumbs.iter().max_by_key(|t| t.width))
}

/// Appréciation d'un titre par l'utilisateur.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum LikeStatus {
    Like,
    Dislike,
    /// Ni aimé ni rejeté (ou inconnu).
    #[default]
    Indifferent,
}

/// Référence légère à un artiste.
#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ArtistRef {
    pub name: String,
    pub browse_id: Option<BrowseId>,
}

/// Référence légère à un album (depuis un titre).
#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AlbumRef {
    pub name: String,
    pub browse_id: Option<BrowseId>,
}

/// Un titre jouable.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct Track {
    pub video_id: VideoId,
    pub title: String,
    pub artists: Vec<ArtistRef>,
    pub album: Option<AlbumRef>,
    pub duration_secs: Option<u32>,
    pub thumbnails: Vec<Thumbnail>,
    pub like_status: LikeStatus,
    /// Jeton « Pas intéressé » (accueil), si la réponse en fournit un.
    #[serde(default)]
    pub not_interested: Option<String>,
}

impl Track {
    /// Noms des artistes joints par « , » (affichage).
    pub fn artists_label(&self) -> String {
        self.artists
            .iter()
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// Album complet (page album).
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct Album {
    pub id: BrowseId,
    pub title: String,
    pub artists: Vec<ArtistRef>,
    pub year: Option<String>,
    pub tracks: Vec<Track>,
    pub thumbnails: Vec<Thumbnail>,
}

/// Résumé d'album, tel qu'on le voit dans une étagère, une recherche ou une page artiste.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct AlbumSummary {
    pub id: BrowseId,
    pub title: String,
    pub artists: Vec<ArtistRef>,
    pub year: Option<String>,
    pub thumbnails: Vec<Thumbnail>,
    /// Jeton « Pas intéressé » (accueil), si la réponse en fournit un.
    #[serde(default)]
    pub not_interested: Option<String>,
}

/// Résumé de playlist (bibliothèque, étagère, recherche).
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct PlaylistSummary {
    pub id: PlaylistId,
    pub title: String,
    pub author: Option<String>,
    /// Texte brut du nombre de titres si connu (« 42 titres »).
    pub track_count: Option<String>,
    pub thumbnails: Vec<Thumbnail>,
    /// Jeton « Pas intéressé » (accueil), si la réponse en fournit un.
    #[serde(default)]
    pub not_interested: Option<String>,
}

/// Playlist avec ses titres. `continuation` : jeton à passer à
/// `Client::playlist_continuation` pour obtenir la suite, `None` si fini.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct Playlist {
    pub id: PlaylistId,
    pub title: String,
    pub author: Option<String>,
    pub tracks: Vec<Track>,
    pub continuation: Option<String>,
    /// Image de la playlist (en-tête).
    #[serde(default)]
    pub thumbnails: Vec<Thumbnail>,
    /// Pour chaque titre de `tracks` (même ordre) : identifiant d'entrée (`setVideoId`)
    /// permettant de le retirer, `None` si la playlist n'est pas modifiable par la personne.
    #[serde(default)]
    pub remove_ids: Vec<Option<String>>,
    /// La playlist appartient à la personne connectée : nom et photo modifiables.
    #[serde(default)]
    pub editable: bool,
}

/// Résumé d'artiste (recherche, étagère).
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct ArtistSummary {
    pub id: BrowseId,
    pub name: String,
    pub subscribers: Option<String>,
    pub thumbnails: Vec<Thumbnail>,
    /// Jeton « Pas intéressé » (accueil), si la réponse en fournit un.
    #[serde(default)]
    pub not_interested: Option<String>,
}

/// Page artiste.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct ArtistPage {
    pub id: BrowseId,
    pub name: String,
    pub description: Option<String>,
    pub thumbnails: Vec<Thumbnail>,
    /// Titres populaires.
    pub top_tracks: Vec<Track>,
    pub albums: Vec<AlbumSummary>,
    pub singles: Vec<AlbumSummary>,
    pub related: Vec<ArtistSummary>,
}

/// Élément d'une étagère.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ShelfItem {
    Track(Track),
    Album(AlbumSummary),
    Playlist(PlaylistSummary),
    Artist(ArtistSummary),
}

/// Étagère de la page d'accueil (« Écouter à nouveau », « Mix… »).
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct Shelf {
    pub title: String,
    pub items: Vec<ShelfItem>,
}

/// Résultats de recherche, regroupés par type.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct SearchResults {
    pub tracks: Vec<Track>,
    pub albums: Vec<AlbumSummary>,
    pub artists: Vec<ArtistSummary>,
    pub playlists: Vec<PlaylistSummary>,
}

/// Une ligne de paroles ; `start_ms` est absent si les paroles ne sont pas synchronisées.
#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LyricLine {
    pub start_ms: Option<u32>,
    pub text: String,
}

/// Paroles d'un titre. `synced` : toutes les lignes ont un `start_ms`, triées.
#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Lyrics {
    pub lines: Vec<LyricLine>,
    pub synced: bool,
    /// Origine affichée en bas du panneau (« YouTube Music », « LRCLIB »).
    pub source: String,
}

impl Lyrics {
    /// Index de la ligne en cours à `position_ms` (dernière ligne démarrée),
    /// `None` si non synchronisées ou si la première ligne n'a pas commencé.
    pub fn current_index(&self, position_ms: u32) -> Option<usize> {
        if !self.synced {
            return None;
        }
        let n = self
            .lines
            .partition_point(|l| l.start_ms.is_some_and(|s| s <= position_ms));
        n.checked_sub(1)
    }
}

/// Compte connecté (menu du compte).
#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AccountInfo {
    /// Nom affiché du compte.
    pub name: String,
    /// Identifiant de la chaîne (`@…`), si le compte en a un.
    pub handle: Option<String>,
    /// Photo du compte.
    pub thumbnails: Vec<Thumbnail>,
}

/// Flux audio directement lisible (URL signée, à durée de vie limitée).
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct StreamInfo {
    pub url: String,
    /// Type MIME, ex. `audio/mp4; codecs="mp4a.40.2"`.
    pub mime: String,
    /// Débit en bits/s.
    pub bitrate: u32,
    /// Taille totale en octets (nécessaire aux requêtes Range).
    pub content_length: u64,
    /// Expiration de l'URL, secondes depuis l'epoch Unix.
    pub expires_at: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thumb(w: u32) -> Thumbnail {
        Thumbnail { url: format!("u{w}"), width: w, height: w }
    }

    #[test]
    fn best_thumbnail_prefers_smallest_big_enough() {
        let t = [thumb(60), thumb(120), thumb(226), thumb(544)];
        assert_eq!(best_thumbnail(&t, 100).unwrap().width, 120);
        assert_eq!(best_thumbnail(&t, 1000).unwrap().width, 544);
        assert!(best_thumbnail(&[], 100).is_none());
    }

    #[test]
    fn track_roundtrips_through_json() {
        let t = Track {
            video_id: VideoId("abc".into()),
            title: "Titre".into(),
            artists: vec![
                ArtistRef { name: "A".into(), browse_id: None },
                ArtistRef { name: "B".into(), browse_id: None },
            ],
            ..Default::default()
        };
        let back: Track = serde_json::from_str(&serde_json::to_string(&t).unwrap()).unwrap();
        assert_eq!(back, t);
        assert_eq!(back.artists_label(), "A, B");
    }
}
