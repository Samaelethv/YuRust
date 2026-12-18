//! Contrôles système : icône de zone de notification (tray), touches multimédia
//! globales et (à l'intégration) SMTC Windows.
//!
//! Les actions de l'utilisateur sont converties en [`ControlEvent`] envoyés sur un
//! channel ; l'UI les lit via `AppContext::events_from_controls`.

use crossbeam_channel::{Receiver, Sender};
use global_hotkey::{
    hotkey::{Code, HotKey},
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
};
use tray_icon::{
    menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem},
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
};

#[cfg(windows)]
mod smtc;

use crate::model::Track;

/// Action demandée par le tray, une touche média ou SMTC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlEvent {
    PlayPause,
    Next,
    Previous,
    /// Afficher/masquer la fenêtre.
    ToggleWindow,
    Quit,
}

const ID_TOGGLE: &str = "ymn.toggle";
const ID_PLAY_PAUSE: &str = "ymn.play_pause";
const ID_NEXT: &str = "ymn.next";
const ID_PREVIOUS: &str = "ymn.previous";
const ID_QUIT: &str = "ymn.quit";

/// Touches multimédia gérées et événement associé.
const MEDIA_KEYS: [(Code, ControlEvent); 4] = [
    (Code::MediaPlayPause, ControlEvent::PlayPause),
    (Code::MediaStop, ControlEvent::PlayPause),
    (Code::MediaTrackNext, ControlEvent::Next),
    (Code::MediaTrackPrevious, ControlEvent::Previous),
];

/// Correspondance id d'entrée de menu → événement.
pub fn menu_id_to_event(id: &str) -> Option<ControlEvent> {
    match id {
        ID_TOGGLE => Some(ControlEvent::ToggleWindow),
        ID_PLAY_PAUSE => Some(ControlEvent::PlayPause),
        ID_NEXT => Some(ControlEvent::Next),
        ID_PREVIOUS => Some(ControlEvent::Previous),
        ID_QUIT => Some(ControlEvent::Quit),
        _ => None,
    }
}

/// Correspondance id de raccourci global → événement.
pub fn hotkey_id_to_event(id: u32) -> Option<ControlEvent> {
    MEDIA_KEYS
        .iter()
        .find(|(code, _)| HotKey::new(None, *code).id() == id)
        .map(|(_, ev)| *ev)
}

/// Logo YouTube Music, PNG embarqué.
pub const LOGO_PNG: &[u8] = include_bytes!("../../assets/icon/yurust.png");

/// Logo redimensionné en `size`×`size` RGBA.
pub fn logo_rgba(size: u32) -> Vec<u8> {
    image::load_from_memory_with_format(LOGO_PNG, image::ImageFormat::Png)
        .map(|img| {
            img.resize_exact(size, size, image::imageops::FilterType::Lanczos3)
                .to_rgba8()
                .into_raw()
        })
        .unwrap_or_else(|_| vec![0; (size * size * 4) as usize])
}

/// Tray + touches média. Garder en vie tant que l'app tourne.
pub struct Controls {
    _tray: TrayIcon,
    _hotkeys: GlobalHotKeyManager,
}

impl Controls {
    /// Crée le tray et enregistre les touches média. Les événements arrivent sur
    /// le `Receiver` renvoyé. À appeler sur le thread principal (celui qui pompe
    /// les messages Windows, ici la boucle eframe).
    pub fn new() -> anyhow::Result<(Controls, Receiver<ControlEvent>)> {
        let (tx, rx) = crossbeam_channel::unbounded::<ControlEvent>();

        let menu = Menu::new();
        let toggle = MenuItem::with_id(ID_TOGGLE, "Afficher/Masquer", true, None);
        let play = MenuItem::with_id(ID_PLAY_PAUSE, "Lecture/Pause", true, None);
        let next = MenuItem::with_id(ID_NEXT, "Suivant", true, None);
        let prev = MenuItem::with_id(ID_PREVIOUS, "Précédent", true, None);
        let quit = MenuItem::with_id(ID_QUIT, "Quitter", true, None);
        menu.append_items(&[
            &toggle,
            &play,
            &next,
            &prev,
            &PredefinedMenuItem::separator(),
            &quit,
        ])?;

        let icon = Icon::from_rgba(logo_rgba(32), 32, 32)?;
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_tooltip("YuRust")
            .with_icon(icon)
            .build()?;

        let t: Sender<ControlEvent> = tx.clone();
        MenuEvent::set_event_handler(Some(move |e: MenuEvent| {
            if let Some(ev) = menu_id_to_event(&e.id.0) {
                let _ = t.send(ev);
            }
        }));
        let t = tx.clone();
        TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = e
            {
                let _ = t.send(ControlEvent::ToggleWindow);
            }
        }));
        let tx_smtc = tx.clone();
        let t = tx;
        GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
            if e.state == HotKeyState::Pressed {
                if let Some(ev) = hotkey_id_to_event(e.id) {
                    let _ = t.send(ev);
                }
            }
        }));

        #[cfg(windows)]
        smtc::init(tx_smtc);

        // Une touche déjà prise ailleurs n'est pas fatale.
        let manager = GlobalHotKeyManager::new()?;
        for (code, _) in MEDIA_KEYS {
            if let Err(err) = manager.register(HotKey::new(None, code)) {
                log::warn!("touche multimédia {code:?} non enregistrée : {err}");
            }
        }

        Ok((
            Controls {
                _tray: tray,
                _hotkeys: manager,
            },
            rx,
        ))
    }
}

/// Met à jour les contrôles média système (SMTC) : titre, artiste, pochette, état.
pub fn update_now_playing(track: &Track, playing: bool) {
    #[cfg(windows)]
    smtc::update_now_playing(track, playing);
    #[cfg(not(windows))]
    let _ = (track, playing);
}

/// Plus aucun titre en cours : SMTC passe en « arrêté ».
pub fn clear_now_playing() {
    #[cfg(windows)]
    smtc::clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_vers_evenement() {
        assert_eq!(menu_id_to_event(ID_TOGGLE), Some(ControlEvent::ToggleWindow));
        assert_eq!(menu_id_to_event(ID_PLAY_PAUSE), Some(ControlEvent::PlayPause));
        assert_eq!(menu_id_to_event(ID_NEXT), Some(ControlEvent::Next));
        assert_eq!(menu_id_to_event(ID_PREVIOUS), Some(ControlEvent::Previous));
        assert_eq!(menu_id_to_event(ID_QUIT), Some(ControlEvent::Quit));
        assert_eq!(menu_id_to_event("inconnu"), None);
    }

    #[test]
    fn touches_vers_evenement() {
        let id = |c| HotKey::new(None, c).id();
        assert_eq!(hotkey_id_to_event(id(Code::MediaPlayPause)), Some(ControlEvent::PlayPause));
        assert_eq!(hotkey_id_to_event(id(Code::MediaStop)), Some(ControlEvent::PlayPause));
        assert_eq!(hotkey_id_to_event(id(Code::MediaTrackNext)), Some(ControlEvent::Next));
        assert_eq!(hotkey_id_to_event(id(Code::MediaTrackPrevious)), Some(ControlEvent::Previous));
        assert_eq!(hotkey_id_to_event(id(Code::KeyA)), None);
    }

    #[test]
    fn logo_32x32() {
        assert_eq!(logo_rgba(32).len(), 32 * 32 * 4);
        assert!(logo_rgba(32).iter().any(|&b| b != 0));
    }
}
