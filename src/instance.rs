//! Instance unique (mutex nommé) et remise au premier plan de la fenêtre existante.

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW,
};

const MUTEX_NAME: PCWSTR = w!("YuRust.SingleInstance");
const WINDOW_TITLE: PCWSTR = w!("YuRust");

/// Détient le mutex tant que l'objet vit.
pub struct Guard(#[allow(dead_code)] HANDLE);

/// `Some(guard)` si on est la première instance, `None` si une autre tourne déjà.
pub fn acquire() -> Option<Guard> {
    unsafe {
        let h = CreateMutexW(None, true, MUTEX_NAME).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return None;
        }
        Some(Guard(h))
    }
}

/// Comme [`acquire`], en réessayant jusqu'à `secs` secondes (relance après connexion).
pub fn acquire_wait(secs: u64) -> Option<Guard> {
    for _ in 0..secs * 10 {
        if let Some(g) = acquire() {
            return Some(g);
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    None
}

/// Affiche et met au premier plan la fenêtre de l'instance déjà lancée.
pub fn focus_existing() {
    unsafe {
        if let Ok(hwnd) = FindWindowW(PCWSTR::null(), WINDOW_TITLE) {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
        }
    }
}
