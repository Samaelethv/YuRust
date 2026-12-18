//! Authentification Google : fenêtre de connexion unique, session chiffrée (DPAPI),
//! en-têtes `Cookie` / `Authorization` (SAPISIDHASH).
//!
//! **Contrat figé** : les signatures publiques ci-dessous ne changent pas.

mod dpapi;
pub(crate) mod login;

use anyhow::anyhow;
use std::path::{Path, PathBuf};

/// Session utilisateur : définie dans le cœur partagé (`ytm_core::session`).
pub use ytm_core::session::Session;

/// Dossier de données de l'application : `%LOCALAPPDATA%\YuRust`.
fn app_dir() -> anyhow::Result<PathBuf> {
    Ok(dirs::data_local_dir()
        .ok_or_else(|| anyhow!("dossier LOCALAPPDATA introuvable"))?
        .join("YuRust"))
}

fn session_path() -> anyhow::Result<PathBuf> {
    Ok(app_dir()?.join("session.bin"))
}

/// Sauvegarde chiffrée (DPAPI) dans `path`.
pub fn save_to(path: &Path, session: &Session) -> anyhow::Result<()> {
    let enc = dpapi::protect(&serde_json::to_vec(session)?)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, enc)?;
    Ok(())
}

/// Charge une session depuis `path`. `Ok(None)` si le fichier n'existe pas.
pub fn load_from(path: &Path) -> anyhow::Result<Option<Session>> {
    let enc = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let plain = dpapi::unprotect(&enc)?;
    Ok(Some(serde_json::from_slice(&plain)?))
}

/// Charge la session sauvegardée. `Ok(None)` s'il n'y en a pas.
pub fn load() -> anyhow::Result<Option<Session>> {
    load_from(&session_path()?)
}

/// Sauvegarde (chiffrée) la session sur disque.
pub fn save(session: &Session) -> anyhow::Result<()> {
    save_to(&session_path()?, session)
}

/// Ouvre la fenêtre de connexion Google (tao + wry), attend la connexion et
/// renvoie la session. Doit être appelée sur le thread principal, avant eframe.
pub fn login_interactive() -> anyhow::Result<Session> {
    login::run(&app_dir()?.join("login"))
}

/// Supprime la session sauvegardée et le profil de connexion.
pub fn logout() -> anyhow::Result<()> {
    let dir = app_dir()?;
    match std::fs::remove_file(dir.join("session.bin")) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    match std::fs::remove_dir_all(dir.join("login")) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn dpapi_roundtrip() {
        let dir = std::env::temp_dir().join(format!("ytm-auth-test-{}", std::process::id()));
        let path = dir.join("sub").join("session.bin");
        assert_eq!(load_from(&path).unwrap(), None);
        let s = sample();
        save_to(&path, &s).unwrap();
        let raw = std::fs::read(&path).unwrap();
        assert!(!String::from_utf8_lossy(&raw).contains("abc123"), "fichier non chiffré");
        assert_eq!(load_from(&path).unwrap(), Some(s));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
