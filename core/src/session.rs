//! Session utilisateur (cookies YouTube) et en-têtes d'authentification dérivés :
//! `Cookie` et `Authorization` (SAPISIDHASH).
//!
//! La persistance de la session (chiffrement DPAPI, fenêtre de connexion) est propre à
//! chaque plateforme et reste hors du cœur. **Aucune valeur de session ne doit être
//! journalisée ni écrite par ce crate.**

use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};

/// Session utilisateur : cookies YouTube + identifiants utiles à l'API.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Session {
    /// Cookies `.youtube.com` / `.google.com` sous forme (nom, valeur).
    pub cookies: Vec<(String, String)>,
    /// `VISITOR_DATA` de ytcfg, envoyé en `X-Goog-Visitor-Id` si présent.
    pub visitor_data: Option<String>,
    /// `DATASYNC_ID` (comptes de marque), si présent.
    pub datasync_id: Option<String>,
}

/// `Debug` sans les valeurs : seuls les noms de cookies apparaissent.
impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<&str> = self.cookies.iter().map(|(k, _)| k.as_str()).collect();
        f.debug_struct("Session")
            .field("cookies", &names)
            .field("visitor_data", &self.visitor_data.as_ref().map(|_| "…"))
            .field("datasync_id", &self.datasync_id.as_ref().map(|_| "…"))
            .finish()
    }
}

impl Session {
    /// En-tête `Cookie` : `k=v; k2=v2`. Chaîne vide s'il n'y a aucun cookie.
    pub fn cookie_header(&self) -> String {
        self.cookies
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("; ")
    }

    /// Valeur d'un cookie par nom.
    fn cookie(&self, name: &str) -> Option<&str> {
        self.cookies
            .iter()
            .find(|(k, v)| k == name && !v.is_empty())
            .map(|(_, v)| v.as_str())
    }

    /// En-tête `Authorization` (`SAPISIDHASH …`) pour l'origine donnée
    /// (ex. `https://music.youtube.com`). `None` si les cookies SAPISID sont absents.
    pub fn authorization(&self, origin: &str) -> Option<String> {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_secs();
        self.authorization_at(origin, ts)
    }

    /// Comme [`Session::authorization`] avec un horodatage (secondes) imposé.
    pub fn authorization_at(&self, origin: &str, ts: u64) -> Option<String> {
        let hash = |sapisid: &str| {
            let digest = Sha1::digest(format!("{ts} {sapisid} {origin}").as_bytes());
            let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
            format!("{ts}_{hex}")
        };
        // Cookie principal : SAPISID, à défaut __Secure-3PAPISID (même valeur côté Google).
        let main = self.cookie("SAPISID").or_else(|| self.cookie("__Secure-3PAPISID"))?;
        let mut parts = vec![format!("SAPISIDHASH {}", hash(main))];
        if let Some(v) = self.cookie("__Secure-1PAPISID") {
            parts.push(format!("SAPISID1PHASH {}", hash(v)));
        }
        if let Some(v) = self.cookie("__Secure-3PAPISID") {
            parts.push(format!("SAPISID3PHASH {}", hash(v)));
        }
        Some(parts.join(" "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookie_header_format() {
        let s = Session {
            cookies: vec![("a".into(), "1".into()), ("b".into(), "2".into())],
            ..Default::default()
        };
        assert_eq!(s.cookie_header(), "a=1; b=2");
        assert_eq!(Session::default().cookie_header(), "");
    }

    fn sample() -> Session {
        Session {
            cookies: vec![
                ("SAPISID".into(), "abc123".into()),
                ("__Secure-1PAPISID".into(), "one".into()),
                ("__Secure-3PAPISID".into(), "three".into()),
                ("SID".into(), "é;sid".into()),
            ],
            visitor_data: Some("visitor".into()),
            datasync_id: Some("42||".into()),
        }
    }

    fn sha1_hex(s: &str) -> String {
        Sha1::digest(s.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn sapisidhash_known_value() {
        // Vecteur calculé indépendamment : sha1("1700000000 abc123 https://music.youtube.com")
        let origin = "https://music.youtube.com";
        let h = sha1_hex("1700000000 abc123 https://music.youtube.com");
        assert_eq!(h, "597a8411c1c01f9c14cea84b6ec377b76d93be6e");
        let got = sample().authorization_at(origin, 1_700_000_000).unwrap();
        let h1 = sha1_hex("1700000000 one https://music.youtube.com");
        let h3 = sha1_hex("1700000000 three https://music.youtube.com");
        assert_eq!(
            got,
            format!(
                "SAPISIDHASH 1700000000_{h} SAPISID1PHASH 1700000000_{h1} SAPISID3PHASH 1700000000_{h3}"
            )
        );
    }

    #[test]
    fn sapisidhash_sha1_vector() {
        // SHA-1 de "abc" = a9993e36... (vecteur standard) : valide le calcul de hex.
        assert_eq!(sha1_hex("abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
    }

    #[test]
    fn authorization_absent_without_sapisid() {
        assert_eq!(Session::default().authorization_at("https://x", 1), None);
    }

    #[test]
    fn debug_hides_values() {
        let d = format!("{:?}", sample());
        assert!(d.contains("SAPISID"));
        for secret in ["abc123", "\"one\"", "three", "\"visitor\"", "42||", "sid\""] {
            assert!(!d.contains(secret), "{secret} visible dans Debug : {d}");
        }
    }
}
