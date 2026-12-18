//! Éléments masqués par « Pas intéressé » : liste d'identifiants persistée dans
//! `%LOCALAPPDATA%\YuRust\hidden.json`, appliquée à l'accueil et aux suggestions.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::model::{Shelf, ShelfItem, Track};

/// Identifiant d'un élément d'étagère (video id, browse id ou playlist id).
pub fn item_id(item: &ShelfItem) -> &str {
    match item {
        ShelfItem::Track(t) => &t.video_id.0,
        ShelfItem::Album(a) => &a.id.0,
        ShelfItem::Playlist(p) => &p.id.0,
        ShelfItem::Artist(a) => &a.id.0,
    }
}

/// Jeton « Pas intéressé » fourni par YouTube pour un élément, s'il existe.
pub fn item_token(item: &ShelfItem) -> Option<&str> {
    match item {
        ShelfItem::Track(t) => t.not_interested.as_deref(),
        ShelfItem::Album(a) => a.not_interested.as_deref(),
        ShelfItem::Playlist(p) => p.not_interested.as_deref(),
        ShelfItem::Artist(a) => a.not_interested.as_deref(),
    }
}

#[derive(Debug, Default)]
pub struct Hidden {
    path: Option<PathBuf>,
    ids: BTreeSet<String>,
}

impl Hidden {
    /// Fichier par défaut : `%LOCALAPPDATA%\YuRust\hidden.json`.
    pub fn default_path() -> Option<PathBuf> {
        dirs::data_local_dir().map(|d| d.join("YuRust").join("hidden.json"))
    }

    /// Charge la liste (fichier absent ou illisible = liste vide).
    pub fn load(path: Option<PathBuf>) -> Hidden {
        let ids = path
            .as_deref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
            .map(|v| v.into_iter().collect())
            .unwrap_or_default();
        Hidden { path, ids }
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn contains(&self, id: &str) -> bool {
        self.ids.contains(id)
    }

    /// Ajoute un identifiant et enregistre. `true` s'il était nouveau.
    pub fn add(&mut self, id: &str) -> bool {
        if id.is_empty() {
            return false;
        }
        let new = self.ids.insert(id.to_string());
        if new {
            self.save();
        }
        new
    }

    /// Vide la liste (et le fichier).
    pub fn clear(&mut self) {
        self.ids.clear();
        self.save();
    }

    fn save(&self) {
        let Some(path) = &self.path else { return };
        if let Err(e) = write_atomic(path, &self.ids) {
            log::warn!("hidden.json : écriture impossible : {e}");
        }
    }

    /// Retire des étagères les éléments masqués (et les étagères devenues vides).
    pub fn filter_shelves(&self, shelves: &mut Vec<Shelf>) {
        if self.ids.is_empty() {
            return;
        }
        for sh in shelves.iter_mut() {
            sh.items.retain(|i| !self.contains(item_id(i)));
        }
        shelves.retain(|s| !s.items.is_empty());
    }

    /// Retire des titres suggérés ceux qui sont masqués.
    pub fn filter_tracks(&self, tracks: &mut Vec<Track>) {
        if !self.ids.is_empty() {
            tracks.retain(|t| !self.contains(&t.video_id.0));
        }
    }
}

fn write_atomic(path: &Path, ids: &BTreeSet<String>) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let json = serde_json::to_string_pretty(&ids.iter().collect::<Vec<_>>())
        .map_err(std::io::Error::other)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;

    fn tmp_file(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ytmn-hidden-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d.join("hidden.json")
    }

    fn shelves() -> Vec<Shelf> {
        let track = |id: &str| {
            ShelfItem::Track(Track { video_id: VideoId(id.into()), title: id.into(), ..Default::default() })
        };
        vec![
            Shelf {
                title: "A".into(),
                items: vec![
                    track("v1"),
                    ShelfItem::Album(AlbumSummary { id: BrowseId("MPRE1".into()), title: "al".into(), ..Default::default() }),
                    ShelfItem::Artist(ArtistSummary { id: BrowseId("UC1".into()), name: "ar".into(), ..Default::default() }),
                ],
            },
            Shelf {
                title: "B".into(),
                items: vec![ShelfItem::Playlist(PlaylistSummary {
                    id: PlaylistId("PL1".into()),
                    title: "pl".into(),
                    ..Default::default()
                })],
            },
        ]
    }

    #[test]
    fn add_filter_and_persist() {
        let path = tmp_file("persist");
        let mut h = Hidden::load(Some(path.clone()));
        assert_eq!(h.len(), 0);
        assert!(h.add("v1"));
        assert!(!h.add("v1"), "doublon ignoré");
        assert!(!h.add(""), "id vide ignoré");
        assert!(h.add("PL1"));
        assert!(path.exists());

        let mut s = shelves();
        h.filter_shelves(&mut s);
        assert_eq!(s.len(), 1, "l'étagère B est vide donc retirée");
        let ids: Vec<&str> = s[0].items.iter().map(item_id).collect();
        assert_eq!(ids, ["MPRE1", "UC1"]);

        let mut tracks = vec![
            Track { video_id: VideoId("v1".into()), ..Default::default() },
            Track { video_id: VideoId("v2".into()), ..Default::default() },
        ];
        h.filter_tracks(&mut tracks);
        assert_eq!(tracks.len(), 1);

        // Rechargement depuis le disque.
        let h2 = Hidden::load(Some(path.clone()));
        assert!(h2.contains("v1") && h2.contains("PL1") && !h2.contains("v2"));

        // Réinitialisation persistée.
        let mut h3 = h2;
        h3.clear();
        assert_eq!(Hidden::load(Some(path.clone())).len(), 0);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn corrupt_or_missing_file_is_empty() {
        let path = tmp_file("corrupt");
        assert_eq!(Hidden::load(Some(path.clone())).len(), 0);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "pas du json").unwrap();
        assert_eq!(Hidden::load(Some(path.clone())).len(), 0);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
