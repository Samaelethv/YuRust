//! Barre de titre Windows aux couleurs de l'app (attributs DWM, Windows 11).

use eframe::egui::{self, Color32};

use super::widgets::BG;

const AMBIENT_ID: &str = "page_ambient";

/// Mémorise la couleur d'ambiance de la page dessinée à cette image.
pub fn note_ambient(ctx: &egui::Context, color: Color32) {
    let frame = ctx.cumulative_frame_nr();
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(AMBIENT_ID), (color, frame)));
}

/// Couleur de pochette signalée par la page à l'image précédente (ou à celle-ci).
pub fn recent(ctx: &egui::Context) -> Option<Color32> {
    let frame = ctx.cumulative_frame_nr();
    match ctx.data(|d| d.get_temp::<(Color32, u64)>(egui::Id::new(AMBIENT_ID))) {
        Some((c, f)) if f + 1 >= frame => Some(c),
        _ => None,
    }
}

/// Couleur de la barre de titre : celle du haut du fond de la fenêtre.
pub fn caption_for(ambient: Option<Color32>) -> Color32 {
    ambient.map_or(BG, |c| blend(BG, c, super::widgets::AMBIENT_TOP))
}

/// `a` mélangé à `b` (proportion `t` de `b`).
pub fn blend(a: Color32, b: Color32, t: f32) -> Color32 {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

/// Applique `color` au fond de la barre de titre et à la bordure (texte clair, mode sombre).
#[cfg(windows)]
pub fn apply(frame: &eframe::Frame, color: Color32) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
    };
    let Ok(handle) = frame.window_handle() else { return };
    let RawWindowHandle::Win32(w) = handle.as_raw() else { return };
    let hwnd = HWND(w.hwnd.get() as *mut core::ffi::c_void);
    // COLORREF : 0x00BBGGRR.
    let rgb = |c: Color32| c.r() as u32 | (c.g() as u32) << 8 | (c.b() as u32) << 16;
    let dark: i32 = 1;
    let caption = rgb(color);
    let text = rgb(Color32::from_gray(225));
    unsafe {
        let set = |attr, v: *const core::ffi::c_void| {
            let _ = DwmSetWindowAttribute(hwnd, attr, v, 4);
        };
        set(DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const i32 as _);
        set(DWMWA_CAPTION_COLOR, &caption as *const u32 as _);
        set(DWMWA_BORDER_COLOR, &caption as *const u32 as _);
        set(DWMWA_TEXT_COLOR, &text as *const u32 as _);
    }
}

#[cfg(not(windows))]
pub fn apply(_frame: &eframe::Frame, _color: Color32) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blend_is_halfway() {
        let c = blend(Color32::from_rgb(0, 0, 0), Color32::from_rgb(200, 100, 50), 0.5);
        assert_eq!(c, Color32::from_rgb(100, 50, 25));
    }
}
