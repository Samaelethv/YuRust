//! Réglages persistants : `%LOCALAPPDATA%\YuRust\settings.json` (écriture atomique).
//!
//! Les secrets (`lastfm.api_secret`, `lastfm.session_key`) sont chiffrés avec DPAPI sur disque
//! (préfixe `dpapi:` + hexadécimal) et en clair uniquement en mémoire. Ils ne sont jamais journalisés
//! (`Debug` les masque). Les champs inconnus ou manquants sont tolérés (`#[serde(default)]`).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

// Réutilise le chiffrement DPAPI de la connexion (module privé de `auth`).
#[path = "auth/dpapi.rs"]
mod dpapi;

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct DiscordSettings {
    pub enabled: bool,
    pub client_id: String,
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct LastfmSettings {
    pub enabled: bool,
    pub api_key: String,
    #[serde(with = "secret_string")]
    pub api_secret: String,
    #[serde(with = "secret_opt")]
    pub session_key: Option<String>,
    pub username: Option<String>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct HistorySettings {
    /// Signale les écoutes à l'historique YouTube.
    pub report_to_youtube: bool,
}

impl Default for HistorySettings {
    fn default() -> Self {
        HistorySettings { report_to_youtube: true }
    }
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub discord: DiscordSettings,
    pub lastfm: LastfmSettings,
    pub history: HistorySettings,
    /// Fichier d'origine (absent = mémoire seule).
    #[serde(skip)]
    path: Option<PathBuf>,
}

impl std::fmt::Debug for LastfmSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LastfmSettings")
            .field("enabled", &self.enabled)
            .field("api_key", &self.api_key)
            .field("api_secret", &"***")
            .field("session_key", &self.session_key.as_ref().map(|_| "***"))
            .field("username", &self.username)
            .finish()
    }
}

impl std::fmt::Debug for DiscordSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DiscordSettings").field("enabled", &self.enabled).field("client_id", &self.client_id).finish()
    }
}

impl std::fmt::Debug for HistorySettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HistorySettings").field("report_to_youtube", &self.report_to_youtube).finish()
    }
}

impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Settings")
            .field("discord", &self.discord)
            .field("lastfm", &self.lastfm)
            .field("history", &self.history)
            .finish()
    }
}

impl Settings {
    /// Fichier par défaut : `%LOCALAPPDATA%\YuRust\settings.json`.
    pub fn default_path() -> Option<PathBuf> {
        dirs::data_local_dir().map(|d| d.join("YuRust").join("settings.json"))
    }

    /// Charge les réglages (fichier absent ou illisible = valeurs par défaut sûres).
    pub fn load(path: Option<PathBuf>) -> Settings {
        let mut s = path
            .as_deref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|txt| match serde_json::from_str::<Settings>(&txt) {
                Ok(s) => Some(s),
                Err(e) => {
                    log::warn!("settings.json illisible, valeurs par défaut : {e}");
                    None
                }
            })
            .unwrap_or_default();
        s.path = path;
        s
    }

    /// Enregistre (atomique). Échec = simple journal.
    pub fn save(&self) {
        let Some(path) = &self.path else { return };
        if let Err(e) = write_atomic(path, self) {
            log::warn!("settings.json : écriture impossible : {e}");
        }
    }
}

fn write_atomic(path: &Path, s: &Settings) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let json = serde_json::to_string_pretty(s).map_err(std::io::Error::other)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, path)
}

const PREFIX: &str = "dpapi:";

fn encrypt(plain: &str) -> Result<String, String> {
    if plain.is_empty() {
        return Ok(String::new());
    }
    let enc = dpapi::protect(plain.as_bytes()).map_err(|e| e.to_string())?;
    let mut out = String::with_capacity(PREFIX.len() + enc.len() * 2);
    out.push_str(PREFIX);
    for b in enc {
        out.push_str(&format!("{b:02x}"));
    }
    Ok(out)
}

/// Déchiffre ; une valeur sans préfixe ou illisible donne « vide » (jamais d'erreur fatale).
fn decrypt(stored: &str) -> String {
    let Some(hex) = stored.strip_prefix(PREFIX) else { return String::new() };
    if hex.len() % 2 != 0 || !hex.is_ascii() {
        return String::new();
    }
    let bytes: Option<Vec<u8>> =
        (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok()).collect();
    bytes
        .and_then(|b| dpapi::unprotect(&b).ok())
        .and_then(|p| String::from_utf8(p).ok())
        .unwrap_or_default()
}

mod secret_string {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &String, s: S) -> Result<S::Ok, S::Error> {
        match super::encrypt(v) {
            Ok(e) => s.serialize_str(&e),
            Err(_) => {
                // Ne jamais écrire un secret en clair : on l'abandonne.
                log::warn!("chiffrement DPAPI impossible : secret non enregistré");
                s.serialize_str("")
            }
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
        Ok(super::decrypt(&String::deserialize(d)?))
    }
}

mod secret_opt {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &Option<String>, s: S) -> Result<S::Ok, S::Error> {
        match v.as_deref().map(super::encrypt) {
            Some(Ok(e)) if !e.is_empty() => s.serialize_some(&e),
            Some(Err(_)) => {
                log::warn!("chiffrement DPAPI impossible : secret non enregistré");
                s.serialize_none()
            }
            _ => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
        let v = Option::<String>::deserialize(d)?;
        Ok(v.map(|s| super::decrypt(&s)).filter(|s| !s.is_empty()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_file(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ytmn-settings-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d.join("settings.json")
    }

    #[test]
    fn defaults_are_safe() {
        let s = Settings::load(None);
        assert!(!s.discord.enabled && s.discord.client_id.is_empty());
        assert!(!s.lastfm.enabled && s.lastfm.session_key.is_none() && s.lastfm.username.is_none());
        assert!(s.history.report_to_youtube);
        let missing = Settings::load(Some(tmp_file("missing")));
        assert_eq!(missing, Settings { path: missing.path.clone(), ..Settings::default() });
    }

    #[test]
    fn roundtrip_and_secrets_encrypted() {
        let p = tmp_file("rt");
        let mut s = Settings::load(Some(p.clone()));
        s.discord.enabled = true;
        s.discord.client_id = "123".into();
        s.lastfm.api_key = "key".into();
        s.lastfm.api_secret = "TOPSECRET".into();
        s.lastfm.session_key = Some("SESSIONKEY".into());
        s.lastfm.username = Some("bob".into());
        s.history.report_to_youtube = false;
        s.save();

        let raw = std::fs::read_to_string(&p).unwrap();
        assert!(!raw.contains("TOPSECRET") && !raw.contains("SESSIONKEY"));
        assert!(raw.contains("dpapi:"));
        assert!(!format!("{s:?}").contains("TOPSECRET"));

        let back = Settings::load(Some(p.clone()));
        assert_eq!(back, s);
        let _ = std::fs::remove_dir_all(p.parent().unwrap());
    }

    #[test]
    fn tolerates_unknown_and_missing_fields() {
        let p = tmp_file("tol");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, r#"{"discord":{"enabled":true,"futur":1},"nouveau":{}}"#).unwrap();
        let s = Settings::load(Some(p.clone()));
        assert!(s.discord.enabled);
        assert!(s.history.report_to_youtube);
        std::fs::write(&p, "pas du json").unwrap();
        let bad = Settings::load(Some(p.clone()));
        assert!(!bad.discord.enabled && bad.history.report_to_youtube);
        let _ = std::fs::remove_dir_all(p.parent().unwrap());
    }
}
