//! Outils des tests réseau connectés : lecture de la session enregistrée par l'application
//! de bureau (`%LOCALAPPDATA%\YuRust\session.bin`, chiffrée DPAPI).
//!
//! Lecture seule, rien n'est affiché ni écrit. Hors Windows : aucune session.

use crate::session::Session;

/// Session enregistrée par l'application de bureau, `Ok(None)` s'il n'y en a pas.
#[cfg(windows)]
pub fn saved_session() -> anyhow::Result<Option<Session>> {
    let Some(path) = crate::default_data_dir().map(|d| d.join("session.bin")) else {
        return Ok(None);
    };
    let enc = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    Ok(Some(serde_json::from_slice(&dpapi_unprotect(&enc)?)?))
}

#[cfg(not(windows))]
pub fn saved_session() -> anyhow::Result<Option<Session>> {
    Ok(None)
}

#[cfg(windows)]
fn dpapi_unprotect(data: &[u8]) -> anyhow::Result<Vec<u8>> {
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{CryptUnprotectData, CRYPT_INTEGER_BLOB};

    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let mut out = CRYPT_INTEGER_BLOB::default();
    // SAFETY: `input` pointe vers un tampon valide pendant l'appel ; DPAPI alloue `out`
    // (`cbData` octets à `pbData`), libéré avec LocalFree après copie.
    unsafe {
        CryptUnprotectData(&input, None, None, None, None, 0, &mut out)
            .map_err(|e| anyhow::anyhow!("CryptUnprotectData a échoué : {e}"))?;
        if out.pbData.is_null() {
            return Ok(Vec::new());
        }
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData as *mut _)));
        Ok(v)
    }
}
