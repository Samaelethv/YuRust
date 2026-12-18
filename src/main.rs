//! Client YouTube Music natif (egui). Voir `README.md` pour l'architecture.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// Les interfaces de la fondation ne sont pas encore toutes consommées (les modules
// sont remplis en parallèle) : on ne veut pas de bruit de compilation d'ici là.
#![allow(dead_code)]

mod account;
mod auth;
mod controls;
mod hidden;
mod instance;
mod integrations;
mod offline;
mod player;
mod settings;
mod ui;
mod update;

// Cœur partagé avec l'application Android (crate `ytm-core`) : importé à la racine pour
// que les chemins `crate::api`, `crate::model` et `crate::genius_links` restent valables.
use ytm_core::{api, default_data_dir, genius_links, model, stats};

use std::fs::File;
use std::sync::Arc;

use simplelog::{ConfigBuilder, LevelFilter, WriteLogger};

use crate::model::VideoId;

/// Dossier de données de l'application : `%LOCALAPPDATA%\YuRust`.
fn data_dir() -> std::path::PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("YuRust")
}

/// Journal dans `<data_dir>\log.txt` (échec silencieux : on peut vivre sans log).
fn init_logging() {
    let dir = data_dir();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(file) = File::create(dir.join("log.txt")) {
        let _ = WriteLogger::init(LevelFilter::Info, ConfigBuilder::new().build(), file);
    }
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();

    // Processus enfant du moteur JavaScript (déchiffrement des flux) : sans
    // journal (ne pas recréer log.txt), dialogue sur stdin/stdout.
    if args.iter().any(|a| a == api::jsengine::CHILD_ARG) {
        std::process::exit(api::jsengine::serve_stdio());
    }

    init_logging();

    // Processus enfant de connexion : écrit la session puis quitte.
    if args.iter().any(|a| a == "--login") {
        std::process::exit(account::run_login_mode());
    }

    // Test de bout en bout sans fenêtre : `--smoke <requête>` (voir README).
    if let Some(i) = args.iter().position(|a| a == "--smoke") {
        let q = args.get(i + 1).cloned().unwrap_or_else(|| "daft punk".into());
        std::process::exit(match smoke(&q) {
            Ok(()) => 0,
            Err(e) => {
                log::error!("smoke : {e:#}");
                1
            }
        });
    }

    // Vérification des paroles sans fenêtre : .
    if let Some(i) = args.iter().position(|a| a == "--smoke-lyrics") {
        let q = args.get(i + 1).cloned().unwrap_or_else(|| "daft punk get lucky".into());
        std::process::exit(match smoke_lyrics(&q) {
            Ok(()) => 0,
            Err(e) => {
                log::error!("smoke-lyrics : {e:#}");
                eprintln!("smoke-lyrics : {e:#}");
                1
            }
        });
    }

    // Instance unique : une 2e instance remet la première au premier plan.
    // `--restart` (relance après connexion) attend que l'ancienne instance ait quitté.
    let _guard = if args.iter().any(|a| a == "--restart") {
        instance::acquire_wait(15)
    } else {
        instance::acquire()
    };
    if _guard.is_none() {
        log::info!("déjà lancée : remise au premier plan");
        instance::focus_existing();
        return Ok(());
    }

    // Session sauvegardée, sinon mode anonyme (recherche et lecture fonctionnent ;
    // le bouton « Se connecter » de l'UI lance la connexion en sous-processus).
    let session = match auth::load() {
        Ok(s) => s,
        Err(e) => {
            log::warn!("session illisible, mode anonyme : {e:#}");
            None
        }
    };
    let logged_in = session.is_some();

    let api = Arc::new(api::Client::new(session)?);
    let resolver_api = Arc::clone(&api);
    // Moteur hors ligne : titres téléchargés lus depuis le disque, file de téléchargement.
    let offline_api = Arc::clone(&api);
    let lyrics_api = Arc::clone(&api);
    if let Err(e) = offline::init(
        &data_dir(),
        Arc::new(move |id: &VideoId| offline_api.stream_info(id)),
        Arc::new(move |t: &model::Track| lyrics_api.lyrics_strict(t)),
    ) {
        log::warn!("moteur hors ligne indisponible : {e:#}");
    }
    // Démarrage rapide : flux sans JavaScript servi tout de suite, flux de secours préparé ensuite.
    let player = Arc::new(player::Player::new(Arc::new(move |id: &VideoId| {
        resolver_api.stream_info_fast(id)
    }))?);

    // Le tray doit vivre aussi longtemps que la fenêtre.
    let (_controls, events_from_controls) = controls::Controls::new()?;

    let icon = eframe::egui::IconData {
        rgba: controls::logo_rgba(64),
        width: 64,
        height: 64,
    };
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("YuRust")
            .with_inner_size([1100.0, 720.0])
            .with_icon(Arc::new(icon)),
        ..Default::default()
    };

    let app_ctx = ui::AppContext {
        api,
        player,
        events_from_controls,
        logged_in,
    };
    eframe::run_native(
        "YuRust",
        options,
        Box::new(move |cc| Ok(Box::new(ui::App::new(cc, app_ctx)))),
    )
    .map_err(|e| anyhow::anyhow!("eframe : {e}"))
}

/// Lit réellement le premier résultat et suit les paroles (même logique que le panneau :
/// Lyrics::current_index sur position_secs). Résultat dans la sortie standard.
fn smoke_lyrics(query: &str) -> anyhow::Result<()> {
    use std::time::Duration;
    let session = auth::load().ok().flatten();
    println!("session = {}", session.is_some());
    let api = Arc::new(api::Client::new(session)?);
    let r = Arc::clone(&api);
    let player = player::Player::new(Arc::new(move |id: &VideoId| r.stream_info(id)))?;
    let track = api.search_filtered(query, api::SearchFilter::Songs)?.tracks.into_iter().next().ok_or_else(|| anyhow::anyhow!("aucun titre"))?;
    println!("titre = {} — {} ({:?} s)", track.title, track.artists_label(), track.duration_secs);
    player.play_queue(vec![track.clone()], 0);
    let t0 = std::time::Instant::now();
    let lyrics = api.lyrics(&track)?.ok_or_else(|| anyhow::anyhow!("paroles indisponibles"))?;
    println!("paroles : source={} synced={} lignes={} (en {:.1}s)", lyrics.source, lyrics.synced, lyrics.lines.len(), t0.elapsed().as_secs_f32());
    player.seek(30.0);
    let mut last = None;
    for _ in 0..40 {
        std::thread::sleep(Duration::from_millis(500));
        let st = player.state();
        let ms = (st.position_secs * 1000.0) as u32;
        let cur = lyrics.current_index(ms);
        if cur != last {
            last = cur;
            let text = cur.map(|i| lyrics.lines[i].text.as_str()).unwrap_or("-");
            println!("pos={:6.1}s playing={} ligne={:?} {:?}", st.position_secs, st.playing, cur, text);
        }
    }
    anyhow::ensure!(lyrics.synced, "paroles non synchronisées");
    anyhow::ensure!(last.is_some(), "aucune ligne courante");
    Ok(())
}

/// Recherche réelle → lecture réelle (audio) → suivant → seek, journalisé.
fn smoke(query: &str) -> anyhow::Result<()> {
    use std::time::Duration;
    let api = Arc::new(api::Client::new(auth::load().ok().flatten())?);
    let r = Arc::clone(&api);
    let player = player::Player::new(Arc::new(move |id: &VideoId| r.stream_info(id)))?;
    let tracks = api.search(query)?.tracks;
    anyhow::ensure!(tracks.len() >= 2, "moins de 2 titres trouvés");
    log::info!("smoke: {} titres, premier = {} — {}", tracks.len(), tracks[0].title, tracks[0].artists_label());
    player.play_queue(tracks.into_iter().take(5).collect(), 0);
    let snap = |label: &str| {
        let st = player.state();
        log::info!(
            "smoke[{label}] playing={} pos={:.1}s dur={:?} titre={:?}",
            st.playing, st.position_secs, st.duration_secs, st.current.as_ref().map(|t| t.title.clone())
        );
        st
    };
    std::thread::sleep(Duration::from_secs(5));
    snap("5s");
    std::thread::sleep(Duration::from_secs(25));
    let before = snap("30s");
    player.next();
    std::thread::sleep(Duration::from_secs(6));
    let after = snap("next");
    anyhow::ensure!(before.current != after.current, "next n'a pas changé de titre");
    player.seek(40.0);
    std::thread::sleep(Duration::from_secs(4));
    let st = snap("seek40");
    anyhow::ensure!(st.position_secs >= 40.0, "seek sans effet");
    player.play_pause();
    std::thread::sleep(Duration::from_millis(500));
    anyhow::ensure!(!snap("pause").playing, "pause sans effet");

    // Au-delà de la limite historique de 1 Mio (~65 s) : reprise, saut à 85 s,
    // puis la lecture doit dépasser 90 s sur le même titre, sans passer au suivant.
    player.play_pause();
    player.seek(85.0);
    std::thread::sleep(Duration::from_secs(12));
    let late = snap("seek85+12s");
    anyhow::ensure!(late.playing, "lecture arrêtée après 85 s");
    anyhow::ensure!(late.current == st.current, "le titre a changé pendant la lecture après 85 s");
    anyhow::ensure!(late.position_secs > 90.0, "position {:.1}s : pas de lecture au-delà de 90 s", late.position_secs);
    Ok(())
}
