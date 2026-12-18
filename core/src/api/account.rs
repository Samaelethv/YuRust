//! Informations du compte connecté (nom, identifiant @ de la chaîne, photo) : endpoint
//! `account/account_menu`, en-tête `activeAccountHeaderRenderer` du menu du compte.
//!
//! Lecture seule ; rien n'est journalisé.

use anyhow::{bail, Result};
use serde_json::{json, Value};

use super::{parse, Client};
use crate::model::AccountInfo;

/// En-tête du compte actif d'une réponse `account/account_menu` (`None` si absent).
pub(crate) fn parse_account_info(v: &Value) -> Option<AccountInfo> {
    let h = parse::find(v, "activeAccountHeaderRenderer")?;
    let name = h.get("accountName").map(parse::text_of).unwrap_or_default();
    if name.is_empty() {
        return None;
    }
    let handle = h.get("channelHandle").map(parse::text_of).filter(|s| !s.is_empty());
    let thumbnails = h.pointer("/accountPhoto/thumbnails").map(parse::thumbs_from_array).unwrap_or_default();
    Some(AccountInfo { name, handle, thumbnails })
}

impl Client {
    /// Compte connecté : nom affiché, identifiant de chaîne (`@…`) et photo.
    pub fn account_info(&self) -> Result<AccountInfo> {
        if !self.is_logged_in() {
            bail!("connexion requise pour lire les informations du compte");
        }
        let v = self.post("account/account_menu", json!({}))?;
        match parse_account_info(&v) {
            Some(a) => Ok(a),
            None => bail!("réponse du menu du compte non reconnue"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Forme de la réponse `account/account_menu` (chemin `actions[0].openPopupAction.popup.
    /// multiPageMenuRenderer.header.activeAccountHeaderRenderer`), valeurs fictives.
    fn sample() -> Value {
        json!({"actions": [{"openPopupAction": {"popup": {"multiPageMenuRenderer": {
            "header": {"activeAccountHeaderRenderer": {
                "accountName": {"runs": [{"text": "Prénom Nom"}]},
                "channelHandle": {"runs": [{"text": "@exemple"}]},
                "accountPhoto": {"thumbnails": [
                    {"url": "https://yt3.ggpht.com/a=s88", "width": 88, "height": 88},
                    {"url": "//yt3.ggpht.com/a=s176", "width": 176, "height": 176}
                ]}
            }},
            "sections": []
        }}}}]})
    }

    #[test]
    fn account_header_is_parsed() {
        let a = parse_account_info(&sample()).unwrap();
        assert_eq!(a.name, "Prénom Nom");
        assert_eq!(a.handle.as_deref(), Some("@exemple"));
        assert_eq!(a.thumbnails.len(), 2);
        assert_eq!(a.thumbnails[1].url, "https://yt3.ggpht.com/a=s176");
        assert_eq!(a.thumbnails[1].width, 176);
    }

    #[test]
    fn account_header_absent_or_odd() {
        assert!(parse_account_info(&Value::Null).is_none());
        assert!(parse_account_info(&json!({"actions": []})).is_none());
        assert!(parse_account_info(&json!({"activeAccountHeaderRenderer": {"accountName": 3}})).is_none());
        let no_handle = json!({"activeAccountHeaderRenderer": {"accountName": {"simpleText": "A"}}});
        let a = parse_account_info(&no_handle).unwrap();
        assert_eq!((a.name.as_str(), a.handle, a.thumbnails.len()), ("A", None, 0));
    }

    #[test]
    fn account_info_requires_login() {
        let c = Client::with_data_dir(None, None).unwrap();
        assert!(c.account_info().unwrap_err().to_string().contains("connexion"));
    }

    /// Réseau + session enregistrée (lecture seule ; n'affiche aucune donnée du compte).
    /// `cargo test -p ytm-core network_account_info -- --ignored`
    #[test]
    #[ignore = "réseau + session connectée"]
    fn network_account_info() {
        let Some(session) = crate::testutil::saved_session().unwrap() else {
            eprintln!("pas de session enregistrée : test non exécuté");
            return;
        };
        let c = Client::with_data_dir(Some(session), None).unwrap();
        let a = c.account_info().unwrap();
        assert!(!a.name.is_empty());
        eprintln!(
            "compte : nom présent, identifiant {}, {} vignette(s)",
            if a.handle.is_some() { "présent" } else { "absent" },
            a.thumbnails.len()
        );
    }
}
