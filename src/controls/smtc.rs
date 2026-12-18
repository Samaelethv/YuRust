//! SMTC Windows (System Media Transport Controls) via un `MediaPlayer` WinRT sans
//! lecture réelle : il ne sert qu'à exposer titre/pochette/état et à recevoir les
//! boutons (écran de verrouillage, volet média, casque Bluetooth…).

use std::sync::OnceLock;

use crossbeam_channel::Sender;
use windows::core::HSTRING;
use windows::Foundation::{TypedEventHandler, Uri};
use windows::Media::Playback::MediaPlayer;
use windows::Media::{
    MediaPlaybackStatus, MediaPlaybackType, SystemMediaTransportControls,
    SystemMediaTransportControlsButton, SystemMediaTransportControlsButtonPressedEventArgs,
};
use windows::Storage::Streams::RandomAccessStreamReference;

use super::ControlEvent;
use crate::model::Track;

struct Smtc {
    // Le MediaPlayer doit rester vivant : il possède le SMTC.
    _player: MediaPlayer,
    smtc: SystemMediaTransportControls,
}

// Objets WinRT agiles (MTA) : utilisables depuis n'importe quel thread.
unsafe impl Send for Smtc {}
unsafe impl Sync for Smtc {}

static LAST_ID: parking_lot::Mutex<Option<String>> = parking_lot::Mutex::new(None);
static SMTC: OnceLock<Option<Smtc>> = OnceLock::new();

/// Correspondance bouton SMTC → événement.
pub fn button_to_event(b: SystemMediaTransportControlsButton) -> Option<ControlEvent> {
    match b {
        SystemMediaTransportControlsButton::Play
        | SystemMediaTransportControlsButton::Pause
        | SystemMediaTransportControlsButton::Stop => Some(ControlEvent::PlayPause),
        SystemMediaTransportControlsButton::Next => Some(ControlEvent::Next),
        SystemMediaTransportControlsButton::Previous => Some(ControlEvent::Previous),
        _ => None,
    }
}

fn create(tx: Sender<ControlEvent>) -> windows::core::Result<Smtc> {
    let player = MediaPlayer::new()?;
    // Sans ça, le MediaPlayer écraserait lui-même l'état du SMTC.
    player.CommandManager()?.SetIsEnabled(false)?;
    let smtc = player.SystemMediaTransportControls()?;
    smtc.SetIsEnabled(true)?;
    smtc.SetIsPlayEnabled(true)?;
    smtc.SetIsPauseEnabled(true)?;
    smtc.SetIsNextEnabled(true)?;
    smtc.SetIsPreviousEnabled(true)?;
    smtc.SetPlaybackStatus(MediaPlaybackStatus::Closed)?;
    smtc.ButtonPressed(&TypedEventHandler::new(
        move |_, args: windows::core::Ref<SystemMediaTransportControlsButtonPressedEventArgs>| {
            if let Some(args) = args.as_ref() {
                if let Some(ev) = args.Button().ok().and_then(button_to_event) {
                    let _ = tx.send(ev);
                }
            }
            Ok(())
        },
    ))?;
    Ok(Smtc { _player: player, smtc })
}

/// Initialise le SMTC (une seule fois). Un échec est journalisé, non fatal.
pub fn init(tx: Sender<ControlEvent>) {
    SMTC.get_or_init(|| match create(tx) {
        Ok(s) => Some(s),
        Err(e) => {
            log::warn!("SMTC indisponible : {e}");
            None
        }
    });
}

fn update(s: &Smtc, track: &Track, playing: bool, thumb: Option<&str>) -> windows::core::Result<()> {
    let up = s.smtc.DisplayUpdater()?;
    up.SetType(MediaPlaybackType::Music)?;
    let music = up.MusicProperties()?;
    music.SetTitle(&HSTRING::from(track.title.as_str()))?;
    music.SetArtist(&HSTRING::from(track.artists_label()))?;
    if let Some(album) = &track.album {
        music.SetAlbumTitle(&HSTRING::from(album.name.as_str()))?;
    }
    if let Some(url) = thumb {
        match Uri::CreateUri(&HSTRING::from(url)).and_then(|u| RandomAccessStreamReference::CreateFromUri(&u)) {
            Ok(r) => up.SetThumbnail(&r)?,
            Err(e) => log::warn!("pochette SMTC : {e}"),
        }
    }
    up.Update()?;
    s.smtc.SetPlaybackStatus(if playing {
        MediaPlaybackStatus::Playing
    } else {
        MediaPlaybackStatus::Paused
    })?;
    Ok(())
}

pub fn update_now_playing(track: &Track, playing: bool) {
    let Some(Some(s)) = SMTC.get() else { return };
    let status = if playing { MediaPlaybackStatus::Playing } else { MediaPlaybackStatus::Paused };
    {
        let mut last = LAST_ID.lock();
        if last.as_deref() == Some(track.video_id.0.as_str()) {
            // Même titre : seul l'état change (évite de recharger la pochette).
            let _ = s.smtc.SetPlaybackStatus(status);
            return;
        }
        *last = Some(track.video_id.0.clone());
    }
    // Pochette ~544 px max (la plus grande ne dépassant pas), sinon la plus petite.
    let thumb = track
        .thumbnails
        .iter()
        .filter(|t| !t.url.is_empty() && t.width <= 544)
        .max_by_key(|t| t.width)
        .or_else(|| track.thumbnails.iter().find(|t| !t.url.is_empty()))
        .map(|t| t.url.as_str());
    if let Err(e) = update(s, track, playing, thumb) {
        log::warn!("mise à jour SMTC : {e}");
    }
}

/// Plus rien en lecture.
pub fn clear() {
    let Some(Some(s)) = SMTC.get() else { return };
    *LAST_ID.lock() = None;
    let _ = s.smtc.SetPlaybackStatus(MediaPlaybackStatus::Stopped);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boutons() {
        assert_eq!(button_to_event(SystemMediaTransportControlsButton::Play), Some(ControlEvent::PlayPause));
        assert_eq!(button_to_event(SystemMediaTransportControlsButton::Next), Some(ControlEvent::Next));
        assert_eq!(button_to_event(SystemMediaTransportControlsButton::Previous), Some(ControlEvent::Previous));
        assert_eq!(button_to_event(SystemMediaTransportControlsButton::FastForward), None);
    }
}
