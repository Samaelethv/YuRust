//! Connexion / déconnexion. La fenêtre de connexion (tao + wry) tourne dans un
//! processus enfant `--login` : ainsi aucun WebView2 ne reste vivant dans le
//! processus principal, et il n'y a qu'une boucle d'événements par processus.

use std::process::Command;

/// Mode `--login` : ouvre la fenêtre de connexion, enregistre la session, quitte.
pub fn run_login_mode() -> i32 {
    match crate::auth::login_interactive().and_then(|s| crate::auth::save(&s)) {
        Ok(()) => 0,
        Err(e) => {
            log::error!("connexion échouée : {e:#}");
            1
        }
    }
}

/// Connecte (sous-processus, bloquant) ou déconnecte, puis relance l'application
/// (`--restart`) pour recharger la session. L'appelant doit ensuite fermer la fenêtre.
pub fn toggle_and_restart(logged_in: bool) -> anyhow::Result<()> {
    let exe = std::env::current_exe()?;
    if logged_in {
        crate::auth::logout()?;
    } else {
        let status = Command::new(&exe).arg("--login").status()?;
        if !status.success() {
            anyhow::bail!("connexion annulée ou échouée");
        }
    }
    Command::new(&exe).arg("--restart").spawn()?;
    Ok(())
}
