//! Mise à jour de l'application : au lancement, la dernière release GitHub est comparée
//! à la version courante ; si elle est plus récente, l'interface affiche une bannière.
//! Un clic télécharge l'installateur (`YuRust-Setup-x.y.z.exe`) puis le lance en mode
//! silencieux : il ferme l'app, la remplace et la relance. Les données
//! (`%LOCALAPPDATA%\YuRust`) ne sont pas touchées : la connexion est conservée.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use serde_json::Value;

/// Dernière release publiée du dépôt public.
const LATEST_URL: &str = "https://api.github.com/repos/Samaelethv/YuRust/releases/latest";
/// Seuls les fichiers servis par GitHub sont téléchargés.
const ALLOWED_DOWNLOAD_PREFIX: &str = "https://github.com/Samaelethv/YuRust/releases/download/";

/// Version courante de l'application.
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// Nouvelle version disponible.
#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    /// Version, sans le « v » (ex. `0.9.4`).
    pub version: String,
    /// URL de l'installateur.
    pub url: String,
    /// Taille de l'installateur en octets.
    pub size: u64,
}

/// `"v1.2.3"` / `"1.2.3"` → `[1, 2, 3]` (parties manquantes = 0, suffixe ignoré).
pub fn parse_version(s: &str) -> Option<[u64; 3]> {
    let s = s.trim().trim_start_matches(['v', 'V']);
    let core = s.split(['-', '+']).next()?;
    let mut out = [0u64; 3];
    let mut parts = core.split('.');
    for slot in out.iter_mut() {
        match parts.next() {
            Some(p) => *slot = p.parse().ok()?,
            None => break,
        }
    }
    if parts.next().is_some() {
        return None;
    }
    Some(out)
}

/// `true` si `candidate` est strictement plus récente que `current`.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse_version(candidate), parse_version(current)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

/// Lit la réponse `releases/latest` : la release si elle est plus récente que `current`
/// et qu'elle contient un installateur Windows servi par le dépôt (pur, testable).
pub fn pick_release(v: &Value, current: &str) -> Option<Release> {
    if v.get("draft").and_then(Value::as_bool) == Some(true) || v.get("prerelease").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let tag = v.get("tag_name")?.as_str()?;
    if !is_newer(tag, current) {
        return None;
    }
    let asset = v.get("assets")?.as_array()?.iter().find(|a| {
        a.get("name")
            .and_then(Value::as_str)
            .is_some_and(|n| n.starts_with("YuRust-Setup-") && n.to_ascii_lowercase().ends_with(".exe"))
    })?;
    let url = asset.get("browser_download_url")?.as_str()?;
    if !url.starts_with(ALLOWED_DOWNLOAD_PREFIX) {
        return None;
    }
    Some(Release {
        version: tag.trim_start_matches(['v', 'V']).to_string(),
        url: url.to_string(),
        size: asset.get("size").and_then(Value::as_u64).unwrap_or(0),
    })
}

fn http() -> Result<reqwest::blocking::Client> {
    reqwest::blocking::Client::builder()
        .user_agent(concat!("yurust/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .build()
        .context("client HTTP")
}

/// Interroge GitHub : `Ok(None)` si l'app est à jour.
pub fn check() -> Result<Option<Release>> {
    let resp = http()?
        .get(LATEST_URL)
        .header("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(15))
        .send()
        .context("recherche de mise à jour")?;
    if resp.status().as_u16() == 404 {
        return Ok(None); // aucune release publiée
    }
    if !resp.status().is_success() {
        bail!("recherche de mise à jour : HTTP {}", resp.status().as_u16());
    }
    let v: Value = resp.json().context("réponse de GitHub illisible")?;
    Ok(pick_release(&v, CURRENT))
}

/// Télécharge l'installateur dans le dossier temporaire ; `progress` reçoit les octets reçus.
pub fn download(release: &Release, progress: &AtomicU64) -> Result<PathBuf> {
    if !release.url.starts_with(ALLOWED_DOWNLOAD_PREFIX) {
        bail!("adresse de téléchargement inattendue");
    }
    let dir = std::env::temp_dir().join("YuRust-update");
    std::fs::create_dir_all(&dir).context("dossier temporaire")?;
    let dest = dir.join(format!("YuRust-Setup-{}.exe", release.version));
    let part = dest.with_extension("part");
    let mut resp = http()?
        .get(&release.url)
        .timeout(Duration::from_secs(600))
        .send()
        .context("téléchargement de la mise à jour")?;
    if !resp.status().is_success() {
        bail!("téléchargement : HTTP {}", resp.status().as_u16());
    }
    let mut file = std::fs::File::create(&part).context("écriture de l'installateur")?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = resp.read(&mut buf).context("téléchargement interrompu")?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).context("écriture de l'installateur")?;
        total += n as u64;
        progress.store(total, Ordering::Relaxed);
    }
    file.flush().ok();
    drop(file);
    if release.size > 0 && total != release.size {
        let _ = std::fs::remove_file(&part);
        bail!("téléchargement incomplet ({total} octets sur {})", release.size);
    }
    std::fs::rename(&part, &dest).context("finalisation de l'installateur")?;
    Ok(dest)
}

/// Lance l'installateur en mode silencieux (il ferme l'app, la met à jour et la relance).
/// L'appelant doit quitter l'application juste après.
pub fn launch_installer(path: &Path) -> Result<()> {
    std::process::Command::new(path)
        .args(["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/CLOSEAPPLICATIONS"])
        .spawn()
        .map(|_| ())
        .map_err(|e| anyhow!("lancement de l'installateur : {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Parcours réel (manuel) : télécharge l'installateur de la dernière release comme si
    /// l'app était en 0.0.1, puis le lance en silencieux. Installe vraiment YuRust !
    /// `cargo test update::tests::network_full_update -- --ignored --nocapture`
    #[test]
    #[ignore = "réseau + installe l'app"]
    fn network_full_update() {
        let v: Value = http().unwrap().get(LATEST_URL).header("Accept", "application/vnd.github+json").send().unwrap().json().unwrap();
        let r = pick_release(&v, "0.0.1").expect("release avec installateur");
        let progress = AtomicU64::new(0);
        let path = download(&r, &progress).unwrap();
        eprintln!("téléchargé : {} ({} octets)", path.display(), progress.load(Ordering::Relaxed));
        launch_installer(&path).unwrap();
    }

    #[test]
    fn versions_are_compared_numerically() {
        assert_eq!(parse_version("v0.9.10"), Some([0, 9, 10]));
        assert_eq!(parse_version("1.2"), Some([1, 2, 0]));
        assert_eq!(parse_version("1.2.3-beta"), Some([1, 2, 3]));
        assert_eq!(parse_version("abc"), None);
        assert_eq!(parse_version("1.2.3.4"), None);
        assert!(is_newer("v0.9.10", "0.9.9"));
        assert!(is_newer("1.0.0", "0.9.4"));
        assert!(!is_newer("v0.9.4", "0.9.4"));
        assert!(!is_newer("v0.9.3", "0.9.4"));
        assert!(!is_newer("n'importe quoi", "0.9.4"));
    }

    fn release(tag: &str, name: &str, url: &str) -> Value {
        json!({
            "tag_name": tag, "draft": false, "prerelease": false,
            "assets": [
                {"name": "yurust.apk", "browser_download_url": "https://github.com/Samaelethv/YuRust/releases/download/x/yurust.apk", "size": 5},
                {"name": name, "browser_download_url": url, "size": 1234}
            ]
        })
    }

    #[test]
    fn newer_release_with_installer_is_picked() {
        let url = "https://github.com/Samaelethv/YuRust/releases/download/v0.9.5/YuRust-Setup-0.9.5.exe";
        let r = pick_release(&release("v0.9.5", "YuRust-Setup-0.9.5.exe", url), "0.9.4").unwrap();
        assert_eq!(r, Release { version: "0.9.5".into(), url: url.into(), size: 1234 });
    }

    #[test]
    fn same_version_foreign_url_or_missing_installer_is_ignored() {
        let url = "https://github.com/Samaelethv/YuRust/releases/download/v0.9.5/YuRust-Setup-0.9.5.exe";
        assert!(pick_release(&release("v0.9.4", "YuRust-Setup-0.9.4.exe", url), "0.9.4").is_none());
        assert!(pick_release(&release("v0.9.5", "YuRust-Setup-0.9.5.exe", "https://exemple.com/x.exe"), "0.9.4").is_none());
        assert!(pick_release(&release("v0.9.5", "autre.zip", url), "0.9.4").is_none());
        let mut pre = release("v0.9.5", "YuRust-Setup-0.9.5.exe", url);
        pre["prerelease"] = json!(true);
        assert!(pick_release(&pre, "0.9.4").is_none());
    }
}
