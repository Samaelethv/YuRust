//! Édition de playlists (connecté) : choix d'une playlist où ajouter un titre,
//! ajout, création. Parseurs purs (testés sur fixtures anonymisées) ; les appels
//! réseau sont dans `Client` (voir `mod.rs`).

use anyhow::{bail, Result};
use serde_json::Value;

use super::parse::{find, find_all, item_thumbs, text_of};
use crate::model::*;

/// Visibilité d'une nouvelle playlist.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Privacy {
    Private,
    Unlisted,
    Public,
}

impl Privacy {
    pub fn api_value(self) -> &'static str {
        match self {
            Privacy::Private => "PRIVATE",
            Privacy::Unlisted => "UNLISTED",
            Privacy::Public => "PUBLIC",
        }
    }
}

/// Résultat d'un ajout (`browse/edit_playlist`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddOutcome {
    Added,
    /// Le titre figure déjà dans la playlist (aucun ajout).
    Duplicate,
}

/// Playlists modifiables proposées par `playlist/get_add_to_playlist`.
///
/// « Titres aimés » (`LM`) est exclue : on y ajoute par un « j'aime », pas par une édition.
/// La réponse WEB_REMIX n'indique pas si le titre est déjà présent (aucun champ ne diffère
/// d'un titre à l'autre) : le doublon est détecté à l'ajout, voir [`parse_edit_result`].
pub(crate) fn parse_add_options(v: &Value) -> Vec<PlaylistSummary> {
    let mut rs = Vec::new();
    find_all(v, "playlistAddToOptionRenderer", &mut rs);
    let mut out: Vec<PlaylistSummary> = Vec::new();
    for r in rs {
        let Some(id) = r.get("playlistId").and_then(Value::as_str) else { continue };
        if id.is_empty() || id == "LM" || out.iter().any(|p| p.id.0 == id) {
            continue;
        }
        let count = r
            .get("shortBylineText")
            .map(text_of)
            .map(|s| s.replace('\u{a0}', " "))
            .filter(|s| !s.is_empty());
        out.push(PlaylistSummary {
            id: PlaylistId(id.to_string()),
            title: r.get("title").map(text_of).unwrap_or_default(),
            author: None,
            track_count: count,
            thumbnails: item_thumbs(r),
            not_interested: None,
        });
    }
    out
}

/// Réponse de `browse/edit_playlist` pour un ajout avec `DEDUPE_OPTION_CHECK` :
/// * `STATUS_SUCCEEDED` + résultat d'ajout → [`AddOutcome::Added`] ;
/// * `STATUS_FAILED` avec une proposition « Ajouter quand même » (`DEDUPE_OPTION_SKIP`)
///   → [`AddOutcome::Duplicate`] (indépendant de la langue) ;
/// * tout le reste → erreur.
pub(crate) fn parse_edit_result(v: &Value) -> Result<AddOutcome> {
    let status = v.get("status").and_then(Value::as_str).unwrap_or("");
    match status {
        "STATUS_SUCCEEDED" => {
            if find(v, "playlistEditVideoAddedResultData").is_some() {
                Ok(AddOutcome::Added)
            } else {
                bail!("l'ajout n'a renvoyé aucun résultat")
            }
        }
        "STATUS_FAILED" if has_dedupe_skip(v) => Ok(AddOutcome::Duplicate),
        "" => bail!("réponse d'édition sans statut"),
        other => bail!("l'édition de la playlist a échoué ({other})"),
    }
}

fn has_dedupe_skip(v: &Value) -> bool {
    match v {
        Value::Object(m) => m
            .iter()
            .any(|(k, x)| (k == "dedupeOption" && x.as_str() == Some("DEDUPE_OPTION_SKIP")) || has_dedupe_skip(x)),
        Value::Array(a) => a.iter().any(has_dedupe_skip),
        _ => false,
    }
}

/// Identifiant de la playlist créée (`playlist/create`).
pub(crate) fn parse_created_id(v: &Value) -> Option<PlaylistId> {
    v.get("playlistId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(|s| PlaylistId(s.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn fixture(name: &str) -> Value {
        let p: PathBuf = [env!("CARGO_MANIFEST_DIR"), "tests", "fixtures", name].iter().collect();
        serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap()
    }

    #[test]
    fn add_options_skip_liked_songs_and_read_titles() {
        let o = parse_add_options(&fixture("add_to_playlist.json"));
        assert_eq!(o.len(), 3, "« Titres aimés » exclue : {o:?}");
        assert_eq!(o[0].id.0, "PLanon0001");
        assert_eq!(o[0].track_count.as_deref(), Some("1 titre"));
        assert_eq!(o[0].title, "Playlist B");
        assert_eq!(o[1].title, "Playlist C");
        assert_eq!(o[1].track_count.as_deref(), Some("452 titres"));
        assert_eq!(o[2].title, "Playlist test");
        assert!(o.iter().all(|p| !p.thumbnails.is_empty() && p.thumbnails[0].url.starts_with("https://")));
    }

    #[test]
    fn edit_added_and_duplicate() {
        assert_eq!(parse_edit_result(&fixture("edit_playlist_added.json")).unwrap(), AddOutcome::Added);
        assert_eq!(parse_edit_result(&fixture("edit_playlist_duplicate.json")).unwrap(), AddOutcome::Duplicate);
    }

    #[test]
    fn edit_other_failures_are_errors() {
        assert!(parse_edit_result(&serde_json::json!({"status": "STATUS_FAILED"})).is_err());
        assert!(parse_edit_result(&serde_json::json!({"status": "STATUS_SUCCEEDED"})).is_err());
        assert!(parse_edit_result(&Value::Null).is_err());
    }

    #[test]
    fn created_id() {
        let v = serde_json::json!({"playlistId": "PLanon0009"});
        assert_eq!(parse_created_id(&v).unwrap().0, "PLanon0009");
    }

    #[test]
    fn parsers_never_panic_on_unexpected_json() {
        for v in [
            Value::Null,
            serde_json::json!([]),
            serde_json::json!({"playlistAddToOptionRenderer": 3}),
            serde_json::json!({"playlistAddToOptionRenderer": {"playlistId": 5, "title": []}}),
        ] {
            assert!(parse_add_options(&v).is_empty());
            let _ = parse_edit_result(&v);
            assert!(parse_created_id(&v).is_none());
        }
    }
}
