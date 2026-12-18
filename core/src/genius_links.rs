//! Liens Genius saisis à la main : `videoId` → URL de la page de paroles, persistés dans
//! `<données>/genius_links.json` (écriture atomique ; bureau :
//! `%LOCALAPPDATA%\YuRust\genius_links.json`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Valide et normalise une URL de chanson Genius saisie par l'utilisateur.
///
/// Accepte `http://` ou `https://`, avec ou sans `www.`, retire `?query` et `#fragment`,
/// exige un chemin `/…-lyrics`. Résultat : `https://genius.com/<chemin>-lyrics`.
/// Aucune requête n'est faite ici.
pub fn normalize_genius_url(input: &str) -> Result<String, String> {
    let s = input.trim();
    if s.is_empty() {
        return Err("Colle d'abord l'adresse de la page Genius.".into());
    }
    let lower = s.to_ascii_lowercase();
    let rest = if lower.starts_with("https://") {
        &s[8..]
    } else if lower.starts_with("http://") {
        &s[7..]
    } else {
        return Err("Le lien doit commencer par https://genius.com/".into());
    };
    let rest_lower = rest.to_ascii_lowercase();
    let rest = rest_lower
        .starts_with("www.")
        .then(|| &rest[4..])
        .unwrap_or(rest);
    let host_ok = rest.len() >= 10 && rest[..10].eq_ignore_ascii_case("genius.com");
    if !host_ok || rest.as_bytes().get(10) != Some(&b'/') {
        return Err("Le lien doit commencer par https://genius.com/".into());
    }
    let path = &rest[10..];
    let path = path.split(['?', '#']).next().unwrap_or("");
    let path = path.trim_end_matches('/');
    let slug = path.trim_start_matches('/');
    if slug.contains('/') || !slug.ends_with("-lyrics") || slug.len() <= "-lyrics".len() {
        return Err("Ce n'est pas une page de paroles Genius (l'adresse doit finir par « -lyrics »).".into());
    }
    if slug.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("Le lien contient des caractères invalides.".into());
    }
    Ok(format!("https://genius.com/{slug}"))
}

#[derive(Debug, Default)]
pub struct GeniusLinks {
    path: Option<PathBuf>,
    links: BTreeMap<String, String>,
}

impl GeniusLinks {
    /// Fichier par défaut : `<données>/genius_links.json` (voir [`crate::default_data_dir`]).
    pub fn default_path() -> Option<PathBuf> {
        crate::default_data_dir().map(|d| d.join("genius_links.json"))
    }

    /// Charge les liens (fichier absent ou illisible = aucun lien).
    pub fn load(path: Option<PathBuf>) -> GeniusLinks {
        let links = path
            .as_deref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str::<BTreeMap<String, String>>(&s).ok())
            .unwrap_or_default();
        GeniusLinks { path, links }
    }

    pub fn len(&self) -> usize {
        self.links.len()
    }

    pub fn get(&self, video_id: &str) -> Option<&str> {
        self.links.get(video_id).map(String::as_str)
    }

    /// Retient `url` (déjà normalisée) pour ce titre et enregistre. `false` si id/URL vide.
    pub fn set(&mut self, video_id: &str, url: &str) -> bool {
        if video_id.is_empty() || url.is_empty() {
            return false;
        }
        self.links.insert(video_id.to_string(), url.to_string());
        self.save();
        true
    }

    /// Oublie le lien d'un titre. `true` s'il y en avait un.
    pub fn remove(&mut self, video_id: &str) -> bool {
        let had = self.links.remove(video_id).is_some();
        if had {
            self.save();
        }
        had
    }

    fn save(&self) {
        let Some(path) = &self.path else { return };
        if let Err(e) = write_atomic(path, &self.links) {
            log::warn!("genius_links.json : écriture impossible : {e}");
        }
    }
}

fn write_atomic(path: &Path, links: &BTreeMap<String, String>) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let json = serde_json::to_string_pretty(links).map_err(std::io::Error::other)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_file(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ytmn-genius-links-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d.join("genius_links.json")
    }

    #[test]
    fn normalizes_valid_urls() {
        let want = "https://genius.com/Artist-song-lyrics";
        for u in [
            "https://genius.com/Artist-song-lyrics",
            "  http://genius.com/Artist-song-lyrics ",
            "https://www.genius.com/Artist-song-lyrics",
            "http://www.genius.com/Artist-song-lyrics?utm=1&x=2",
            "https://genius.com/Artist-song-lyrics#note-123",
            "HTTPS://Genius.com/Artist-song-lyrics/",
            "https://genius.com/Artist-song-lyrics?a=b#c",
        ] {
            assert_eq!(normalize_genius_url(u).as_deref(), Ok(want), "{u}");
        }
    }

    #[test]
    fn rejects_invalid_urls() {
        for u in [
            "",
            "   ",
            "genius.com/Artist-song-lyrics",
            "ftp://genius.com/Artist-song-lyrics",
            "https://example.com/Artist-song-lyrics",
            "https://genius.com.evil.com/Artist-song-lyrics",
            "https://notgenius.com/Artist-song-lyrics",
            "https://genius.com/",
            "https://genius.com/Artist-song",
            "https://genius.com/albums/Artist/Album",
            "https://genius.com/-lyrics",
            "https://genius.com/a/b-lyrics",
            "https://genius.com/Artist-song-lyrics-extra",
            "https://genius.com/?x=-lyrics",
        ] {
            assert!(normalize_genius_url(u).is_err(), "{u} devrait être refusée");
        }
    }

    #[test]
    fn set_get_remove_and_persist() {
        let path = tmp_file("persist");
        let mut g = GeniusLinks::load(Some(path.clone()));
        assert_eq!(g.len(), 0);
        assert!(g.set("v1", "https://genius.com/A-b-lyrics"));
        assert!(!g.set("", "https://genius.com/A-b-lyrics"));
        assert!(!g.set("v2", ""));
        assert!(g.set("v1", "https://genius.com/C-d-lyrics"), "remplacement");
        assert!(path.exists());
        assert!(!path.with_extension("json.tmp").exists());

        let g2 = GeniusLinks::load(Some(path.clone()));
        assert_eq!(g2.get("v1"), Some("https://genius.com/C-d-lyrics"));
        assert_eq!(g2.get("v2"), None);

        let mut g3 = g2;
        assert!(g3.remove("v1"));
        assert!(!g3.remove("v1"));
        assert_eq!(GeniusLinks::load(Some(path.clone())).len(), 0);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn corrupt_or_missing_file_is_empty() {
        let path = tmp_file("corrupt");
        assert_eq!(GeniusLinks::load(Some(path.clone())).len(), 0);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "pas du json").unwrap();
        assert_eq!(GeniusLinks::load(Some(path.clone())).len(), 0);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
