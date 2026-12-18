//! Cœur partagé du client YouTube Music : API InnerTube ([`api`]), types de domaine
//! ([`model`]), session et en-têtes d'authentification ([`session`]), liens Genius
//! manuels ([`genius_links`]).
//!
//! Utilisé par l'application de bureau (`yurust`) et par la bibliothèque Android
//! (`ytm-mobile`). Aucune dépendance d'interface, d'audio ni de système : le dossier de
//! données est passé par l'appelant ([`api::Client::with_data_dir`]), sauf sur le bureau
//! où [`api::Client::new`] utilise [`default_data_dir`].

pub mod api;
pub mod genius_links;
pub mod model;
pub mod session;
pub mod stats;

#[cfg(test)]
mod testutil;

/// Dossier de données par défaut du bureau : `%LOCALAPPDATA%\YuRust`.
#[cfg(not(target_os = "android"))]
pub fn default_data_dir() -> Option<std::path::PathBuf> {
    dirs::data_local_dir().map(|d| d.join("YuRust"))
}

/// Sur Android il n'y a pas de dossier par défaut : l'application passe le sien
/// ([`api::Client::with_data_dir`]).
#[cfg(target_os = "android")]
pub fn default_data_dir() -> Option<std::path::PathBuf> {
    None
}
