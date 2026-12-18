//! Interface egui.
//!
//! **Contrat figé** : `App`, `App::new` et `AppContext` ne changent pas de
//! signature. Règles : aucun appel réseau dans `ui()` (threads + channel +
//! `ctx.request_repaint()`), aucun repaint continu à l'arrêt (~4 Hz seulement
//! pendant la lecture).

mod downloads;
mod history;
mod images;
mod lyrics;
mod picker;
mod screens;
mod settings;
mod stats;
pub(crate) mod util;
mod titlebar;
mod playlist_edit;
mod widgets;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};
use eframe::egui::{self, Color32, RichText};

use crate::api::{self, AddOutcome, Privacy};
use crate::controls::ControlEvent;
use crate::hidden::Hidden;
use crate::integrations::{IntegrationHub, SharedSettings};
use crate::model::*;
use crate::player::{Player, PlayerEvent, PlayerState};
use images::ImageStore;
use screens::Header;
use widgets::{Env, ACCENT};

/// Tout ce dont l'UI a besoin, construit par `main`.
pub struct AppContext {
    /// Client API (bloquant : l'appeler hors du thread de rendu).
    pub api: Arc<api::Client>,
    /// Lecteur audio.
    pub player: Arc<Player>,
    /// Actions venant du tray, des touches média et de SMTC.
    pub events_from_controls: Receiver<ControlEvent>,
    /// Une session Google est chargée (sinon mode anonyme).
    pub logged_in: bool,
}

// ---------------------------------------------------------------- types internes

pub(crate) enum Load<T> {
    Idle,
    Loading,
    Ready(T),
    Failed(String),
}

impl<T> Load<T> {
    fn from_result(r: Result<T, String>) -> Load<T> {
        match r {
            Ok(v) => Load::Ready(v),
            Err(e) => Load::Failed(e),
        }
    }
}

/// Délai avant de préparer le flux du titre suivant (secondes).
const PREPARE_DELAY_SECS: u64 = 12;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Page {
    Home,
    Search,
    Library,
    Liked,
    History,
    Stats,
    Downloads,
    Settings,
    Playlist(PlaylistId),
    Album(BrowseId),
    Artist(BrowseId),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SearchTab {
    Tracks,
    Albums,
    Artists,
    Playlists,
}

pub(crate) struct SearchState {
    pub text: String,
    pub tab: SearchTab,
    pub results: Load<SearchResults>,
    pub seq: u64,
    pub focus: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MoreTarget {
    Liked,
    Detail,
}

enum Detail {
    None,
    Playlist(PlaylistId, Load<Playlist>),
    Album(BrowseId, Load<Album>),
    Artist(BrowseId, Load<ArtistPage>),
}

/// Pourquoi une radio est demandée.
enum RadioKind {
    /// « Lancer la radio » : remplace la file par le titre + sa radio.
    Start(Track),
    /// Fin de file : prolonge la file.
    Continue,
}

/// Intentions produites par le dessin, appliquées après la frame.
pub(crate) enum Action {
    Navigate(Page),
    /// Ouvre la fenêtre « Modifier la playlist » pour la playlist affichée.
    OpenPlaylistEditor,
    ClosePlaylistEditor,
    /// Choisir un fichier image pour la photo de la playlist.
    PickPlaylistCover,
    /// Envoie le nouveau nom / la nouvelle photo à YouTube.
    SavePlaylistEdit,
    /// Clic sur un nom d'artiste : page de l'artiste (recherche par nom si `browse_id` absent).
    OpenArtist(ArtistRef),
    Back,
    Retry(Page),
    Search(String),
    PlayQueue(Vec<Track>, usize),
    PlayNext(Track),
    Enqueue(Track),
    /// Retire le titre d'index donné de la file (jamais le titre en cours depuis l'UI).
    RemoveFromQueue(usize),
    /// Déplace un titre de la file : (depuis, vers), index après retrait.
    MoveInQueue(usize, usize),
    /// Retire tous les titres après le titre en cours.
    ClearUpcoming,
    Radio(Track),
    ToggleLike(Track),
    /// Télécharge un titre (hors ligne).
    Download(Track),
    /// Télécharge une liste de titres (les titres déjà présents sont ignorés).
    DownloadMany(Vec<Track>),
    /// Annule un téléchargement en file/en cours (ou efface un échec).
    CancelDownload(VideoId),
    CancelAllDownloads,
    /// Supprime un titre téléchargé.
    RemoveDownload(VideoId),
    /// Ouvre « Enregistrer dans une playlist » pour ce titre (connecté).
    OpenPlaylistPicker(Track),
    ClosePicker,
    PickPlaylist(PlaylistSummary),
    CreatePlaylist { title: String, privacy: Privacy },
    /// Retirer un titre d'une playlist de la personne (identifiant d'entrée `setVideoId`).
    RemoveFromPlaylist(PlaylistId, Track, String),
    Shuffle(Vec<Track>),
    LoadMore(MoreTarget),
    PlayPause,
    Next,
    Previous,
    Seek(f64),
    Volume(f32),
    SetShuffle(bool),
    SetRepeat(crate::player::RepeatMode),
    ToggleQueue,
    ToggleLyrics,
    RetryLyrics,
    /// Plein écran des paroles / retour au panneau.
    ToggleLyricsFull,
    /// Lien Genius saisi pour le titre courant (non validé).
    SetGeniusLink(String),
    ForgetGeniusLink,
    ClearNotice,
    /// Télécharge puis installe la nouvelle version.
    InstallUpdate,
    /// Masque la bannière de mise à jour jusqu'au prochain lancement.
    DismissUpdate,
    ToggleAccount,
    /// Pas intéressé : masque l'élément (par id) et prévient YouTube si un jeton existe.
    NotInterested { id: String, token: Option<String> },
    ResetHidden,
    /// Recharge l'historique (compte + local).
    RefreshHistory,
    StatsPeriod(crate::stats::Period),
    SyncStats,
    ClearLocalHistory,
}

type R<T> = Result<T, String>;

/// Messages renvoyés par les threads (API, lecteur, contrôles) vers l'UI.
/// État de la bannière de mise à jour.
enum UpdateBanner {
    Hidden,
    Available(crate::update::Release),
    Downloading { release: crate::update::Release, received: Arc<std::sync::atomic::AtomicU64> },
    Failed(crate::update::Release, String),
}

enum Msg {
    /// Nouvelle version publiée (vérifiée au lancement).
    UpdateFound(crate::update::Release),
    /// Installateur téléchargé (ou erreur).
    UpdateDownloaded(Result<std::path::PathBuf, String>),
    Player(PlayerEvent),
    Control(ControlEvent),
    Home(R<Vec<Shelf>>),
    Search(u64, R<SearchResults>),
    Library(R<Vec<PlaylistSummary>>),
    Liked(R<Playlist>),
    /// Historique du compte YouTube Music.
    AccountHistory(R<Vec<api::HistorySection>>),
    /// Historique local (lu hors du thread de rendu).
    LocalHistory(Vec<Track>),
    /// Statistiques calculées pour une période.
    Stats(crate::stats::Period, crate::stats::StatsReport),
    /// Fin de la synchronisation avec l'historique du compte (écoutes ajoutées).
    StatsSynced(Option<usize>),
    Playlist(PlaylistId, R<Playlist>),
    Album(BrowseId, R<Album>),
    Artist(BrowseId, R<ArtistPage>),
    /// Résultat de la recherche d'un artiste par son nom (clic sur un nom sans `browse_id`).
    ArtistLookup(String, R<Option<BrowseId>>),
    More(MoreTarget, R<Playlist>),
    Radio(RadioKind, R<Vec<Track>>),
    Lyrics(VideoId, R<Option<Lyrics>>),
    /// Résultat du téléchargement d'un lien Genius manuel.
    GeniusLink(VideoId, R<Lyrics>),
    /// Lien manuel oublié : relance la recherche automatique.
    GeniusForgotten(VideoId),
    Rate(VideoId, LikeStatus, R<()>),
    /// Fin de connexion/déconnexion : Ok = relance faite, fermer cette instance.
    Account(R<()>),
    /// Réponse de YouTube à un retour « Pas intéressé » (échec = simple journal).
    Feedback(R<()>),
    /// Playlists proposées pour ce titre.
    PickerList(VideoId, R<Vec<PlaylistSummary>>),
    /// Résultat d'un ajout (playlist ciblée, titre).
    PickerAdd(PlaylistSummary, VideoId, R<AddOutcome>),
    /// Résultat d'une création (nom, titre ajouté).
    PickerCreate(String, VideoId, R<PlaylistId>),
    /// Résultat d'un retrait de playlist (playlist, titre, identifiant d'entrée).
    Removed(PlaylistId, String, String, R<()>),
    /// Résultat du test de connectivité.
    Network(bool),
    /// Fichier choisi pour la photo d'une playlist (`None` : sélecteur fermé sans choix).
    CoverPicked(Option<Result<(Vec<u8>, egui::ColorImage), String>>),
    /// Fin de l'enregistrement de la fenêtre « Modifier la playlist ».
    PlaylistEdited(PlaylistId, R<()>),
}

fn err_string(e: anyhow::Error) -> String {
    format!("{e:#}")
}

const NOTICE_TTL: Duration = Duration::from_secs(8);

/// Application eframe.
pub struct App {
    api: Arc<api::Client>,
    player: Arc<Player>,
    egui_ctx: egui::Context,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    images: ImageStore,
    hidden: Hidden,
    /// Réglages persistants (partagés avec les intégrations).
    settings: SharedSettings,
    /// Dérive les événements de lecture et les envoie au thread des intégrations.
    hub: IntegrationHub,

    page: Page,
    history: Vec<Page>,
    home: Load<Vec<Shelf>>,
    library: Load<Vec<PlaylistSummary>>,
    liked: Load<Playlist>,
    history_view: history::HistoryState,
    stats_view: stats::StatsState,
    search: SearchState,
    detail: Detail,
    more_loading: bool,

    likes: HashMap<VideoId, LikeStatus>,
    seek_drag: Option<f64>,
    show_queue: bool,
    show_lyrics: bool,
    lyrics: lyrics::LyricsView,
    window_visible: bool,
    notice: Option<(String, Instant)>,
    update: UpdateBanner,
    radio_pending: bool,
    logged_in: bool,
    account_busy: bool,
    picker: Option<picker::Picker>,
    /// Fenêtre « Modifier la playlist » ouverte.
    editor: Option<playlist_edit::PlaylistEditor>,
    /// Le réseau est joignable (faux dès qu'un test de connectivité échoue).
    online: bool,
    /// Un test de connectivité est en cours.
    net_checking: bool,
    /// Prochain test automatique tant qu'on est hors ligne.
    next_net_check: Option<Instant>,
    downloads: downloads::DownloadsView,
    /// Couleur appliquée à la barre de titre Windows (évite de la réappliquer à chaque image).
    caption_color: Option<egui::Color32>,
    /// Couleur du haut du fond à cette image (appliquée à la barre de titre après le dessin).
    caption_wanted: egui::Color32,
}

/// Intervalle entre deux tests de connectivité tant que l'application est hors ligne.
const NET_RECHECK: Duration = Duration::from_secs(10);

impl App {
    /// Crée l'application (thème sombre).
    pub fn new(cc: &eframe::CreationContext<'_>, ctx: AppContext) -> App {
        let egui_ctx = cc.egui_ctx.clone();
        apply_style(&egui_ctx);

        let (tx, rx) = crossbeam_channel::unbounded::<Msg>();
        // Relais : les événements du lecteur et des contrôles réveillent l'UI.
        forward(ctx.player.events(), tx.clone(), egui_ctx.clone(), Msg::Player, "ui-player-events");
        forward(ctx.events_from_controls, tx.clone(), egui_ctx.clone(), Msg::Control, "ui-control-events");

        let shared: SharedSettings = Arc::new(parking_lot::Mutex::new(crate::settings::Settings::load(
            crate::settings::Settings::default_path(),
        )));
        let mut app = App {
            api: ctx.api,
            player: ctx.player,
            images: ImageStore::new(&egui_ctx),
            hidden: Hidden::load(Hidden::default_path()),
            hub: IntegrationHub::new(shared.clone()),
            settings: shared,
            egui_ctx,
            tx,
            rx,
            page: Page::Home,
            history: Vec::new(),
            home: Load::Idle,
            library: Load::Idle,
            liked: Load::Idle,
            history_view: history::HistoryState::new(),
            stats_view: stats::StatsState::new(),
            search: SearchState {
                text: String::new(),
                tab: SearchTab::Tracks,
                results: Load::Idle,
                seq: 0,
                focus: false,
            },
            detail: Detail::None,
            more_loading: false,
            likes: HashMap::new(),
            seek_drag: None,
            show_queue: false,
            show_lyrics: false,
            lyrics: lyrics::LyricsView::new(),
            window_visible: true,
            notice: None,
            update: UpdateBanner::Hidden,
            radio_pending: false,
            logged_in: ctx.logged_in,
            account_busy: false,
            picker: None,
            editor: None,
            online: true,
            net_checking: false,
            next_net_check: None,
            downloads: downloads::DownloadsView::new(),
            caption_color: None,
            caption_wanted: widgets::BG,
        };
        app.ensure_loaded();
        // Aperçu de développement : `YTM_PREVIEW=liked|library|search|stats|queue` ouvre une page au lancement.
        match std::env::var("YTM_PREVIEW").as_deref() {
            Ok("liked") => app.navigate(Page::Liked),
            Ok("library") => app.navigate(Page::Library),
            Ok("search") => app.navigate(Page::Search),
            Ok("stats") => app.navigate(Page::Stats),
            Ok("queue") => {
                app.navigate(Page::Liked);
                app.show_queue = true;
            }
            _ => {}
        }
        app.check_network();
        app.check_update();
        app
    }

    /// Cherche une nouvelle version en arrière-plan (bannière si elle existe).
    fn check_update(&self) {
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        let _ = std::thread::Builder::new().name("update-check".into()).spawn(move || {
            match crate::update::check() {
                Ok(Some(r)) => {
                    log::info!("mise à jour : version {} disponible", r.version);
                    let _ = tx.send(Msg::UpdateFound(r));
                    ctx.request_repaint();
                }
                Ok(None) => {}
                Err(e) => log::info!("mise à jour : vérification impossible : {e:#}"),
            }
        });
    }

    fn install_update(&mut self) {
        let release = match &self.update {
            UpdateBanner::Available(r) | UpdateBanner::Failed(r, _) => r.clone(),
            _ => return,
        };
        let received = Arc::new(std::sync::atomic::AtomicU64::new(0));
        self.update = UpdateBanner::Downloading { release: release.clone(), received: Arc::clone(&received) };
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        let _ = std::thread::Builder::new().name("update-download".into()).spawn(move || {
            let r = crate::update::download(&release, &received).map_err(|e| format!("{e:#}"));
            let _ = tx.send(Msg::UpdateDownloaded(r));
            ctx.request_repaint();
        });
    }

    /// Bannière de mise à jour en haut de la page.
    fn update_banner(update: &UpdateBanner, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let (text, button) = match update {
            UpdateBanner::Hidden => return,
            UpdateBanner::Available(r) => (format!("YuRust {} est disponible.", r.version), Some("Installer la mise à jour")),
            UpdateBanner::Downloading { release, received } => {
                let got = received.load(std::sync::atomic::Ordering::Relaxed);
                ui.ctx().request_repaint_after(Duration::from_millis(200));
                let pct = if release.size > 0 { (got * 100 / release.size).min(100) } else { 0 };
                (format!("Téléchargement de YuRust {}… {pct} %", release.version), None)
            }
            UpdateBanner::Failed(r, e) => (format!("La mise à jour vers {} a échoué : {e}", r.version), Some("Réessayer")),
        };
        egui::Frame::new()
            .fill(widgets::ACCENT.gamma_multiply(0.22))
            .stroke(egui::Stroke::new(1.0, widgets::ACCENT.gamma_multiply(0.6)))
            .corner_radius(8.0)
            .inner_margin(egui::Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(text).strong());
                    if let Some(b) = button {
                        let btn = egui::Button::new(RichText::new(b).color(Color32::WHITE).strong()).fill(widgets::ACCENT);
                        if ui.add(btn).clicked() {
                            actions.push(Action::InstallUpdate);
                        }
                        if ui.small_button("Plus tard").clicked() {
                            actions.push(Action::DismissUpdate);
                        }
                    }
                });
            });
        ui.add_space(8.0);
    }

    // ------------------------------------------------------------ threads

    /// Exécute `f` sur un thread ; son résultat revient à l'UI par channel.
    fn spawn(&self, f: impl FnOnce(&api::Client) -> Msg + Send + 'static) {
        let api = Arc::clone(&self.api);
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        let spawned = std::thread::Builder::new().name("api-call".into()).spawn(move || {
            let _ = tx.send(f(&api));
            ctx.request_repaint();
        });
        if let Err(e) = spawned {
            log::error!("thread API impossible : {e}");
        }
    }

    /// Teste le réseau sur un thread (une seule vérification à la fois).
    fn check_network(&mut self) {
        if self.net_checking {
            return;
        }
        self.net_checking = true;
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        let spawned = std::thread::Builder::new().name("net-check".into()).spawn(move || {
            let _ = tx.send(Msg::Network(downloads::network_available()));
            ctx.request_repaint();
        });
        if let Err(e) = spawned {
            self.net_checking = false;
            log::error!("thread réseau impossible : {e}");
        }
    }

    fn on_network(&mut self, online: bool) {
        self.net_checking = false;
        let was_online = self.online;
        self.online = online;
        self.next_net_check = (!online).then(|| Instant::now() + NET_RECHECK);
        if !online && was_online {
            log::info!("réseau indisponible : mode hors ligne");
            // Au démarrage (rien d'ouvert), on ouvre directement les téléchargements.
            if self.page == Page::Home && self.history.is_empty() {
                self.navigate(Page::Downloads);
            }
        } else if online && !was_online {
            log::info!("réseau rétabli");
            if matches!(self.home, Load::Failed(_)) {
                self.home = Load::Idle;
                self.ensure_loaded();
            }
        }
    }

    fn notify(&mut self, text: impl Into<String>) {
        self.notice = Some((text.into(), Instant::now()));
        self.egui_ctx.request_repaint();
    }

    // ------------------------------------------------------------ navigation / chargement

    fn navigate(&mut self, page: Page) {
        if page == self.page {
            return;
        }
        let old = std::mem::replace(&mut self.page, page);
        self.history.push(old);
        if self.history.len() > 50 {
            self.history.remove(0);
        }
        self.enter_page();
    }

    /// Ouvre la page d'un artiste : directement si le `browse_id` est connu, sinon recherche du
    /// nom (filtre artistes) et ouverture du premier résultat au même nom (casse ignorée).
    fn open_artist(&mut self, artist: ArtistRef) {
        match artist.browse_id.filter(|id| !id.0.is_empty()) {
            Some(id) => {
                log::info!("ouverture de l'artiste « {} » : {}", artist.name, id.0);
                self.navigate(Page::Artist(id));
            }
            None => {
                log::info!("artiste « {} » sans identifiant : recherche par nom", artist.name);
                let name = artist.name;
                self.spawn(move |api| {
                    let r = api
                        .search_filtered(&name, api::SearchFilter::Artists)
                        .map(|res| util::pick_artist(&res, &name))
                        .map_err(err_string);
                    Msg::ArtistLookup(name, r)
                });
            }
        }
    }

    fn back(&mut self) {
        if let Some(p) = self.history.pop() {
            self.page = p;
            self.enter_page();
        }
    }

    fn enter_page(&mut self) {
        if self.page == Page::Search {
            self.search.focus = true;
        }
        self.ensure_loaded();
    }

    /// Lance le chargement de la page courante si ce n'est pas déjà fait.
    fn ensure_loaded(&mut self) {
        match self.page.clone() {
            Page::Home if matches!(self.home, Load::Idle) => {
                self.home = Load::Loading;
                self.spawn(|api| Msg::Home(api.home().map_err(err_string)));
            }
            Page::Library if matches!(self.library, Load::Idle) => {
                self.library = Load::Loading;
                self.spawn(|api| Msg::Library(api.library_playlists().map_err(err_string)));
            }
            Page::Liked if matches!(self.liked, Load::Idle) => {
                self.liked = Load::Loading;
                self.spawn(|api| Msg::Liked(api.liked_songs().map_err(err_string)));
            }
            Page::Downloads => self.downloads.refresh(),
            Page::Stats => {
                self.compute_stats();
                if !matches!(self.stats_view.sync, stats::SyncStatus::Running | stats::SyncStatus::Done(_)) {
                    self.sync_stats();
                }
            }
            Page::History if matches!(self.history_view.account, Load::Idle) => self.load_history(),
            Page::Playlist(id) => {
                self.detail = Detail::Playlist(id.clone(), Load::Loading);
                self.more_loading = false;
                self.spawn(move |api| {
                    let r = api.playlist(&id).map_err(err_string);
                    Msg::Playlist(id, r)
                });
            }
            Page::Album(id) => {
                self.detail = Detail::Album(id.clone(), Load::Loading);
                self.spawn(move |api| {
                    let r = api.album(&id).map_err(err_string);
                    Msg::Album(id, r)
                });
            }
            Page::Artist(id) => {
                self.detail = Detail::Artist(id.clone(), Load::Loading);
                self.spawn(move |api| {
                    let r = api.artist(&id).map_err(err_string);
                    Msg::Artist(id, r)
                });
            }
            _ => {}
        }
    }

    /// Calcule les statistiques de la période choisie (hors du thread de rendu).
    fn compute_stats(&mut self) {
        let period = self.stats_view.period;
        self.spawn(move |_| {
            let report = {
                let store = crate::integrations::history::lock_stats();
                crate::stats::compute(store.events(), period, stats::now_unix(), stats::local_offset())
            };
            Msg::Stats(period, report)
        });
    }

    /// Ajoute au journal les écoutes de l'historique du compte (autres appareils), puis recalcule.
    fn sync_stats(&mut self) {
        self.stats_view.sync = stats::SyncStatus::Running;
        let logged_in = self.logged_in;
        self.spawn(move |api| {
            let account = if logged_in { api.account_history().ok() } else { None };
            let added = account.and_then(|sections| {
                let mut store = crate::integrations::history::lock_stats();
                match store.import_account(&sections, stats::now_unix(), stats::local_offset()) {
                    Ok(n) => Some(n),
                    Err(e) => {
                        log::warn!("statistiques : import du compte impossible : {e}");
                        None
                    }
                }
            });
            Msg::StatsSynced(added)
        });
    }

    /// (Re)charge l'historique : local toujours, compte si connecté.
    fn load_history(&mut self) {
        self.spawn(|_| Msg::LocalHistory(crate::integrations::history::local_tracks()));
        if self.logged_in {
            self.history_view.account = Load::Loading;
            self.spawn(|api| Msg::AccountHistory(api.account_history().map_err(err_string)));
        } else {
            self.history_view.account = Load::Ready(Vec::new());
        }
    }

    fn retry(&mut self, page: Page) {
        // Le réseau est peut-être revenu : on le revérifie en même temps.
        if !self.online {
            self.check_network();
        }
        match page {
            Page::Home => self.home = Load::Idle,
            Page::Library => self.library = Load::Idle,
            Page::Liked => self.liked = Load::Idle,
            _ => {}
        }
        if self.page == page {
            self.ensure_loaded();
        }
    }

    fn start_search(&mut self, q: String) {
        self.search.seq += 1;
        let seq = self.search.seq;
        self.search.results = Load::Loading;
        self.spawn(move |api| Msg::Search(seq, api.search(&q).map_err(err_string)));
    }

    fn load_more(&mut self, target: MoreTarget) {
        if self.more_loading {
            return;
        }
        let token = match (target, &self.liked, &self.detail) {
            (MoreTarget::Liked, Load::Ready(p), _) => p.continuation.clone(),
            (MoreTarget::Detail, _, Detail::Playlist(_, Load::Ready(p))) => p.continuation.clone(),
            _ => None,
        };
        if let Some(token) = token {
            self.more_loading = true;
            self.spawn(move |api| Msg::More(target, api.playlist_continuation(&token).map_err(err_string)));
        }
    }

    /// Panneau ouvert : (re)charge les paroles du titre courant s'il a changé (thread).
    fn ensure_lyrics(&mut self, current: Option<&Track>) {
        let Some(track) = current else { return };
        if self.lyrics.begin_load(&track.video_id) {
            let track = track.clone();
            self.spawn(move |api| {
                let r = match api.lyrics(&track) {
                    // Titre téléchargé : la copie locale suit la dernière version trouvée.
                    Ok(Some(l)) => {
                        crate::offline::update_lyrics(&track.video_id, &l);
                        Ok(Some(l))
                    }
                    // Hors ligne ou rien trouvé : paroles enregistrées avec le téléchargement.
                    Ok(None) => Ok(crate::offline::local_lyrics(&track.video_id)),
                    Err(e) => match crate::offline::local_lyrics(&track.video_id) {
                        Some(l) => Ok(Some(l)),
                        None => Err(err_string(e)),
                    },
                };
                Msg::Lyrics(track.video_id, r)
            });
        }
    }

    /// Valide le lien saisi (sans requête s'il est invalide) puis le télécharge en arrière-plan.
    fn set_genius_link(&mut self, raw: &str) {
        let Some(id) = self.lyrics.video.clone() else { return };
        match crate::genius_links::normalize_genius_url(raw) {
            Err(e) => self.lyrics.link.error = Some(e),
            Ok(url) => {
                self.lyrics.link.error = None;
                self.lyrics.link.busy = true;
                self.spawn(move |api| {
                    let r = api.set_genius_link(&id, &url).map_err(err_string);
                    Msg::GeniusLink(id, r)
                });
            }
        }
    }

    /// Bascule le plein écran des paroles ; `os` : avec la fenêtre (F11).
    fn toggle_lyrics_full(&mut self, os: bool) {
        if let Some(on) = self.lyrics.toggle_full(os) {
            self.egui_ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(on));
        }
    }

    fn leave_lyrics_full(&mut self) {
        if self.lyrics.leave_full() {
            self.egui_ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
        }
    }

    fn start_radio(&mut self, seed: Track, kind: RadioKind) {
        let id = seed.video_id.clone();
        self.spawn(move |api| Msg::Radio(kind, api.radio(&id).map_err(err_string)));
    }

    // ------------------------------------------------------------ messages

    fn drain_messages(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.rx.try_recv() {
            // Un chargement réseau qui échoue : on vérifie si c'est le réseau qui est tombé.
            let load_failed = matches!(
                &msg,
                Msg::Home(Err(_))
                    | Msg::Library(Err(_))
                    | Msg::Liked(Err(_))
                    | Msg::Search(_, Err(_))
                    | Msg::Playlist(_, Err(_))
                    | Msg::Album(_, Err(_))
                    | Msg::Artist(_, Err(_))
            );
            if load_failed && self.online {
                self.check_network();
            }
            match msg {
                Msg::Network(online) => self.on_network(online),
                Msg::Player(ev) => self.on_player_event(ev),
                Msg::Control(c) => self.on_control(ctx, c),
                Msg::Home(r) => {
                    let hidden = &self.hidden;
                    self.home = Load::from_result(r.map(|mut shelves| {
                        hidden.filter_shelves(&mut shelves);
                        shelves
                    }));
                }
                Msg::Library(r) => self.library = Load::from_result(r),
                Msg::Liked(r) => self.liked = Load::from_result(r),
                Msg::AccountHistory(r) => self.history_view.account = Load::from_result(r),
                Msg::LocalHistory(v) => self.history_view.local = v,
                Msg::Stats(period, report) => {
                    if period == self.stats_view.period {
                        self.stats_view.report = Some(report);
                    }
                }
                Msg::UpdateFound(r) => {
                    if matches!(self.update, UpdateBanner::Hidden) {
                        self.update = UpdateBanner::Available(r);
                    }
                }
                Msg::UpdateDownloaded(res) => {
                    let release = match &self.update {
                        UpdateBanner::Downloading { release, .. } => release.clone(),
                        _ => continue,
                    };
                    match res.and_then(|path| crate::update::launch_installer(&path).map_err(|e| format!("{e:#}"))) {
                        Ok(()) => {
                            log::info!("mise à jour : installateur de {} lancé, fermeture", release.version);
                            // L'installateur remplace l'exe puis relance l'app.
                            std::process::exit(0);
                        }
                        Err(e) => {
                            log::warn!("mise à jour : {e}");
                            self.update = UpdateBanner::Failed(release, e);
                        }
                    }
                }
                Msg::StatsSynced(added) => {
                    self.stats_view.sync = match added {
                        Some(n) => stats::SyncStatus::Done(n),
                        None => stats::SyncStatus::Failed,
                    };
                    self.compute_stats();
                }
                Msg::Search(seq, r) => {
                    if seq == self.search.seq {
                        self.search.results = Load::from_result(r);
                    }
                }
                Msg::Removed(_pl, title, set_id, r) => match r {
                    Ok(()) => {
                        if let Detail::Playlist(_, Load::Ready(p)) = &mut self.detail {
                            if let Some(i) = p.remove_ids.iter().position(|x| x.as_deref() == Some(set_id.as_str())) {
                                p.remove_ids.remove(i);
                                if i < p.tracks.len() {
                                    p.tracks.remove(i);
                                }
                            }
                        }
                        self.invalidate_library();
                        self.notify(format!("Retiré de la playlist : {}", widgets_label(&title)));
                    }
                    Err(e) => self.notify(format!("Retrait impossible : {e}")),
                },
                Msg::CoverPicked(r) => {
                    if let Some(e) = &mut self.editor {
                        e.picking = false;
                        match r {
                            Some(Ok((bytes, preview))) => e.set_image(&self.egui_ctx, bytes, preview),
                            Some(Err(err)) => e.error = Some(err),
                            None => {}
                        }
                    }
                }
                Msg::PlaylistEdited(id, r) => match r {
                    Ok(()) => {
                        self.editor = None;
                        self.invalidate_library();
                        // Recharge la page pour afficher le nouveau nom et la nouvelle photo.
                        if self.page == Page::Playlist(id) {
                            self.ensure_loaded();
                        }
                        self.notify("Playlist modifiée");
                    }
                    Err(err) => {
                        if let Some(e) = &mut self.editor {
                            e.busy = false;
                            e.error = Some(err);
                        } else {
                            self.notify(format!("Modification impossible : {err}"));
                        }
                    }
                },
                Msg::Playlist(id, r) => {
                    if matches!(&self.detail, Detail::Playlist(cur, _) if *cur == id) {
                        self.detail = Detail::Playlist(id, Load::from_result(r));
                    }
                }
                Msg::Album(id, r) => {
                    if matches!(&self.detail, Detail::Album(cur, _) if *cur == id) {
                        self.detail = Detail::Album(id, Load::from_result(r));
                    }
                }
                Msg::Artist(id, r) => {
                    if matches!(&self.detail, Detail::Artist(cur, _) if *cur == id) {
                        self.detail = Detail::Artist(id, Load::from_result(r));
                    }
                }
                Msg::ArtistLookup(name, r) => match r {
                    Ok(Some(id)) => {
                        log::info!("artiste « {name} » trouvé par recherche : {}", id.0);
                        self.navigate(Page::Artist(id));
                    }
                    Ok(None) => {
                        log::info!("artiste « {name} » introuvable");
                        self.notify("Artiste introuvable");
                    }
                    Err(e) => {
                        log::warn!("recherche de l'artiste « {name} » : {e}");
                        self.notify("Artiste introuvable");
                    }
                },
                Msg::More(target, r) => {
                    self.more_loading = false;
                    match r {
                        Ok(next) => {
                            let slot = match (target, &mut self.liked, &mut self.detail) {
                                (MoreTarget::Liked, Load::Ready(p), _) => Some(p),
                                (MoreTarget::Detail, _, Detail::Playlist(_, Load::Ready(p))) => Some(p),
                                _ => None,
                            };
                            if let Some(p) = slot {
                                // Identifiants de retrait gardés alignés sur les titres.
                                p.remove_ids.resize(p.tracks.len(), None);
                                let mut ids = next.remove_ids;
                                ids.resize(next.tracks.len(), None);
                                p.remove_ids.extend(ids);
                                p.tracks.extend(next.tracks);
                                p.continuation = next.continuation;
                            }
                        }
                        Err(e) => {
                            // On coupe la pagination pour ne pas reboucler sur l'erreur.
                            match (target, &mut self.liked, &mut self.detail) {
                                (MoreTarget::Liked, Load::Ready(p), _) => p.continuation = None,
                                (MoreTarget::Detail, _, Detail::Playlist(_, Load::Ready(p))) => p.continuation = None,
                                _ => {}
                            }
                            self.notify(format!("Suite de la liste indisponible : {e}"));
                        }
                    }
                }
                Msg::Account(r) => match r {
                    Ok(()) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                    Err(e) => {
                        self.account_busy = false;
                        self.notify(format!("Compte : {e}"));
                    }
                },
                Msg::Radio(kind, r) => {
                    let r = r.map(|mut tracks| {
                        self.hidden.filter_tracks(&mut tracks);
                        tracks
                    });
                    self.on_radio(kind, r)
                }
                Msg::Lyrics(id, r) => {
                    // Réponse d'un titre déjà quitté : ignorée.
                    if self.lyrics.video.as_ref() == Some(&id) {
                        match &r {
                            Ok(Some(l)) => log::info!(
                                "paroles chargées ({}) : {} lignes, synchronisées = {}",
                                l.source,
                                l.lines.len(),
                                l.synced
                            ),
                            Ok(None) => log::info!("paroles indisponibles pour {}", id.0),
                            Err(e) => log::warn!("paroles : {e}"),
                        }
                        self.lyrics.data = Load::from_result(r);
                    }
                }
                Msg::GeniusForgotten(id) => {
                    if self.lyrics.video.as_ref() == Some(&id) {
                        self.lyrics.reset();
                    }
                }
                Msg::GeniusLink(id, r) => {
                    if self.lyrics.video.as_ref() == Some(&id) {
                        self.lyrics.link.busy = false;
                        match r {
                            Ok(l) => {
                                log::info!("lien Genius manuel : {} lignes", l.lines.len());
                                crate::offline::update_lyrics(&id, &l);
                                self.lyrics.link = lyrics::LinkState::default();
                                self.lyrics.data = Load::Ready(Some(l));
                            }
                            Err(e) => self.lyrics.link.error = Some(e),
                        }
                    }
                }
                Msg::Feedback(r) => match r {
                    Ok(()) => log::info!("Pas intéressé transmis à YouTube"),
                    Err(e) => log::warn!("Pas intéressé : envoi à YouTube impossible : {e}"),
                },
                Msg::PickerList(id, r) => {
                    if let Some(p) = self.picker.as_mut().filter(|p| p.track.video_id == id) {
                        p.list = Load::from_result(r);
                    }
                }
                Msg::PickerAdd(pl, id, r) => self.on_picker_add(pl, id, r),
                Msg::PickerCreate(name, id, r) => self.on_picker_create(name, id, r),
                Msg::Rate(id, previous, r) => {
                    if let Err(e) = r {
                        self.likes.insert(id, previous);
                        self.notify(format!("Impossible de modifier le « j'aime » : {e}"));
                    }
                }
            }
        }
    }

    fn on_player_event(&mut self, ev: PlayerEvent) {
        match ev {
            PlayerEvent::Error(e) => self.notify(format!("Lecture : {e}")),
            PlayerEvent::Ended => {
                // Hors ligne : pas de radio automatique (elle échouerait avec un message d'erreur).
                if self.radio_pending || !self.online {
                    return;
                }
                let st = self.player.state();
                let last = st.queue.last().cloned().or(st.current);
                if let Some(t) = last {
                    self.radio_pending = true;
                    self.start_radio(t, RadioKind::Continue);
                }
            }
            PlayerEvent::TrackChanged(t) => {
                let playing = self.player.state().playing;
                crate::controls::update_now_playing(&t, playing);
                self.upgrade_current_stream(&t);
                self.prepare_next_stream(&t);
            }
            PlayerEvent::StateChanged => {
                let st = self.player.state();
                match &st.current {
                    Some(t) => crate::controls::update_now_playing(t, st.playing),
                    None => crate::controls::clear_now_playing(),
                }
            }
        }
    }

    /// Prépare tout de suite le flux de secours du titre courant : si YouTube coupe le flux
    /// rapide (souvent au-delà de 1 à 2 Mo), le lecteur bascule dessus sans coupure.
    fn upgrade_current_stream(&self, current: &Track) {
        if !self.online || crate::offline::is_downloaded(&current.video_id) {
            return;
        }
        let api = Arc::clone(&self.api);
        let id = current.video_id.clone();
        let _ = std::thread::Builder::new().name("stream-upgrade".into()).spawn(move || api.upgrade_stream(&id));
    }

    /// Prépare en arrière-plan le flux du titre suivant, une fois le titre courant lancé :
    /// au changement de titre, la lecture démarre sans attendre YouTube.
    fn prepare_next_stream(&self, current: &Track) {
        if !self.online {
            return;
        }
        let api = Arc::clone(&self.api);
        let player = Arc::clone(&self.player);
        let current = current.video_id.clone();
        let _ = std::thread::Builder::new().name("stream-prepare".into()).spawn(move || {
            // Laisse d'abord le titre courant obtenir son propre flux.
            std::thread::sleep(std::time::Duration::from_secs(PREPARE_DELAY_SECS));
            let st = player.state();
            if st.current.as_ref().map(|t| &t.video_id) != Some(&current) {
                return; // déjà passé à un autre titre
            }
            let Some(next) = st.index.and_then(|i| st.queue.get(i + 1)) else { return };
            if crate::offline::is_downloaded(&next.video_id) {
                return;
            }
            api.prepare_stream(&next.video_id);
        });
    }

    fn on_radio(&mut self, kind: RadioKind, r: R<Vec<Track>>) {
        match kind {
            RadioKind::Start(seed) => match r {
                Ok(tracks) => {
                    let mut q = vec![seed.clone()];
                    q.extend(tracks.into_iter().filter(|t| t.video_id != seed.video_id));
                    if q.len() == 1 {
                        self.notify("La radio n'a renvoyé aucun titre.");
                    }
                    self.player.play_queue(q, 0);
                }
                Err(e) => self.notify(format!("Radio indisponible : {e}")),
            },
            RadioKind::Continue => {
                self.radio_pending = false;
                match r {
                    Ok(tracks) => {
                        let st = self.player.state();
                        let fresh: Vec<Track> = tracks
                            .into_iter()
                            .filter(|t| !st.queue.iter().any(|q| q.video_id == t.video_id))
                            .collect();
                        if fresh.is_empty() {
                            return;
                        }
                        let at_end = !st.playing && st.index.map_or(true, |i| i + 1 >= st.queue.len());
                        if at_end {
                            let start = st.queue.len();
                            let mut q = st.queue;
                            q.extend(fresh);
                            self.player.play_queue(q, start);
                        } else {
                            for t in fresh {
                                self.player.enqueue(t);
                            }
                        }
                    }
                    Err(e) => self.notify(format!("Radio automatique indisponible : {e}")),
                }
            }
        }
    }

    fn on_control(&mut self, ctx: &egui::Context, c: ControlEvent) {
        match c {
            ControlEvent::PlayPause => self.player.play_pause(),
            ControlEvent::Next => self.player.next(),
            ControlEvent::Previous => self.player.previous(),
            ControlEvent::ToggleWindow => {
                self.window_visible = !self.window_visible;
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(self.window_visible));
                if self.window_visible {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
            }
            ControlEvent::Quit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
        }
    }

    // ------------------------------------------------------------ actions

    fn toggle_account(&mut self) {
        if self.account_busy {
            return;
        }
        self.account_busy = true;
        let logged_in = self.logged_in;
        let tx = self.tx.clone();
        let ctx = self.egui_ctx.clone();
        let spawned = std::thread::Builder::new().name("account".into()).spawn(move || {
            let r = crate::account::toggle_and_restart(logged_in).map_err(err_string);
            let _ = tx.send(Msg::Account(r));
            ctx.request_repaint();
        });
        if let Err(e) = spawned {
            self.account_busy = false;
            log::error!("thread compte impossible : {e}");
        }
    }

    fn apply(&mut self, actions: Vec<Action>) {
        for a in actions {
            match a {
                Action::Navigate(p) => self.navigate(p),
                Action::OpenArtist(a) => self.open_artist(a),
                Action::Back => self.back(),
                Action::Retry(p) => self.retry(p),
                Action::RefreshHistory => self.load_history(),
                Action::StatsPeriod(p) => {
                    self.stats_view.period = p;
                    self.compute_stats();
                }
                Action::SyncStats => self.sync_stats(),
                Action::ClearLocalHistory => {
                    self.history_view.local.clear();
                    self.spawn(|_| {
                        crate::integrations::history::clear_local();
                        Msg::LocalHistory(Vec::new())
                    });
                }
                Action::Search(q) => self.start_search(q),
                Action::PlayQueue(v, i) => {
                    if !v.is_empty() {
                        self.player.play_queue(v, i);
                    }
                }
                Action::PlayNext(t) => self.play_next(t),
                Action::Enqueue(t) => {
                    self.player.enqueue(t);
                    self.notify("Ajouté à la file d'attente");
                }
                Action::RemoveFromQueue(i) => self.player.remove_from_queue(i),
                Action::MoveInQueue(from, to) => self.player.move_in_queue(from, to),
                Action::ClearUpcoming => self.player.clear_upcoming(),
                Action::Radio(t) => {
                    self.start_radio(t.clone(), RadioKind::Start(t));
                }
                Action::ToggleLike(t) => {
                    let cur = self.likes.get(&t.video_id).copied().unwrap_or(t.like_status);
                    let new = if cur == LikeStatus::Like { LikeStatus::Indifferent } else { LikeStatus::Like };
                    self.likes.insert(t.video_id.clone(), new);
                    let id = t.video_id;
                    self.spawn(move |api| Msg::Rate(id.clone(), cur, api.rate(&id, new).map_err(err_string)));
                }
                Action::Download(t) => {
                    if let Some(d) = crate::offline::downloader() {
                        d.enqueue(t);
                    }
                }
                Action::DownloadMany(v) => {
                    if let Some(d) = crate::offline::downloader() {
                        let n = v.len();
                        d.enqueue_many(v);
                        self.notify(format!("Téléchargement de {n} titre{} lancé", if n > 1 { "s" } else { "" }));
                    }
                }
                Action::CancelDownload(id) => {
                    if let Some(d) = crate::offline::downloader() {
                        d.cancel(&id);
                    }
                }
                Action::CancelAllDownloads => {
                    if let Some(d) = crate::offline::downloader() {
                        for (t, _) in d.active() {
                            d.cancel(&t.video_id);
                        }
                    }
                }
                Action::RemoveDownload(id) => {
                    if let Some(s) = crate::offline::store() {
                        s.remove(&id);
                    }
                }
                Action::OpenPlaylistPicker(t) => self.open_picker(t),
                Action::ClosePicker => self.picker = None,
                Action::OpenPlaylistEditor => {
                    if let Detail::Playlist(id, Load::Ready(p)) = &self.detail {
                        if p.editable {
                            self.editor = Some(playlist_edit::PlaylistEditor::new(id.clone(), &p.title, &p.thumbnails));
                        }
                    }
                }
                Action::ClosePlaylistEditor => self.editor = None,
                Action::PickPlaylistCover => {
                    if let Some(e) = &mut self.editor {
                        e.picking = true;
                        let tx = self.tx.clone();
                        let ctx = self.egui_ctx.clone();
                        let _ = std::thread::Builder::new().name("cover-pick".into()).spawn(move || {
                            let file = rfd::FileDialog::new()
                                .set_title("Photo de la playlist")
                                .add_filter("Images", &["png", "jpg", "jpeg"])
                                .pick_file();
                            let r = file.map(|p| playlist_edit::load_cover_file(&p));
                            let _ = tx.send(Msg::CoverPicked(r));
                            ctx.request_repaint();
                        });
                    }
                }
                Action::SavePlaylistEdit => {
                    if let Some(e) = &mut self.editor {
                        if e.busy || !e.has_changes() {
                            continue;
                        }
                        e.busy = true;
                        e.error = None;
                        let (id, name, image, reset) = (e.id.clone(), e.new_name(), e.image.clone(), e.reset);
                        self.spawn(move |api| {
                            let r = (|| {
                                if let Some(n) = &name {
                                    api.rename_playlist(&id, n)?;
                                }
                                if let Some(img) = &image {
                                    api.set_playlist_cover(&id, img)?;
                                } else if reset {
                                    api.reset_playlist_cover(&id)?;
                                }
                                anyhow::Ok(())
                            })()
                            .map_err(err_string);
                            Msg::PlaylistEdited(id, r)
                        });
                    }
                }
                Action::PickPlaylist(pl) => self.pick_playlist(pl),
                Action::CreatePlaylist { title, privacy } => self.create_playlist(title, privacy),
                Action::RemoveFromPlaylist(pl, track, set_id) => {
                    let title = track.title.clone();
                    self.spawn(move |api| {
                        let r = api.remove_from_playlist(&pl, &track.video_id, &set_id).map_err(err_string);
                        Msg::Removed(pl, title, set_id, r)
                    });
                }
                Action::Shuffle(v) => {
                    if !v.is_empty() {
                        self.player.play_queue(util::shuffled(v), 0);
                    }
                }
                Action::LoadMore(t) => self.load_more(t),
                Action::PlayPause => self.player.play_pause(),
                Action::Next => self.player.next(),
                Action::Previous => self.player.previous(),
                Action::Seek(s) => self.player.seek(s),
                Action::Volume(v) => self.player.set_volume(v),
                Action::SetShuffle(on) => self.player.set_shuffle(on),
                Action::SetRepeat(mode) => self.player.set_repeat(mode),
                Action::ToggleQueue => {
                    self.show_queue = !self.show_queue;
                    if self.show_queue {
                        self.show_lyrics = false;
                        self.leave_lyrics_full();
                    }
                }
                Action::ToggleLyrics => {
                    self.show_lyrics = !self.show_lyrics;
                    if self.show_lyrics {
                        self.show_queue = false;
                    } else {
                        self.leave_lyrics_full();
                    }
                }
                Action::RetryLyrics => self.lyrics.reset(),
                Action::ToggleLyricsFull => self.toggle_lyrics_full(false),
                Action::SetGeniusLink(raw) => self.set_genius_link(&raw),
                Action::ForgetGeniusLink => {
                    if let Some(id) = self.lyrics.video.clone() {
                        self.spawn(move |api| {
                            api.forget_genius_link(&id);
                            Msg::GeniusForgotten(id)
                        });
                    }
                }
                Action::ClearNotice => self.notice = None,
                Action::InstallUpdate => self.install_update(),
                Action::DismissUpdate => self.update = UpdateBanner::Hidden,
                Action::ToggleAccount => self.toggle_account(),
                Action::NotInterested { id, token } => self.not_interested(id, token),
                Action::ResetHidden => {
                    self.hidden.clear();
                    // Recharge l'accueil pour que les éléments masqués réapparaissent.
                    self.home = Load::Idle;
                    self.ensure_loaded();
                    self.notify("Éléments masqués réinitialisés");
                }
            }
        }
    }

    /// Masque un élément de l'accueil : disparition immédiate, liste persistée,
    /// et retour à YouTube si la réponse fournissait un jeton.
    fn not_interested(&mut self, id: String, token: Option<String>) {
        self.hidden.add(&id);
        if let Load::Ready(shelves) = &mut self.home {
            self.hidden.filter_shelves(shelves);
        }
        if let (Some(tok), true) = (token, self.logged_in) {
            self.spawn(move |api| Msg::Feedback(api.feedback(&[tok]).map_err(err_string)));
        }
    }

    // ------------------------------------------------------------ « Ajouter à une playlist »

    fn open_picker(&mut self, track: Track) {
        if !self.logged_in {
            self.notify("Connexion requise");
            return;
        }
        let id = track.video_id.clone();
        self.picker = Some(picker::Picker::new(track));
        self.spawn(move |api| Msg::PickerList(id.clone(), api.playlists_for_add(&id).map_err(err_string)));
    }

    fn pick_playlist(&mut self, pl: PlaylistSummary) {
        let Some(p) = self.picker.as_mut().filter(|p| p.busy.is_none() && !p.creating) else { return };
        p.busy = Some(pl.id.clone());
        let id = p.track.video_id.clone();
        self.spawn(move |api| {
            let r = api.add_to_playlist(&pl.id, &id).map_err(err_string);
            Msg::PickerAdd(pl, id, r)
        });
    }

    fn create_playlist(&mut self, title: String, privacy: Privacy) {
        let Some(p) = self.picker.as_mut().filter(|p| p.busy.is_none() && !p.creating) else { return };
        p.creating = true;
        let id = p.track.video_id.clone();
        self.spawn(move |api| {
            let r = api.create_playlist(&title, privacy, std::slice::from_ref(&id)).map_err(err_string);
            Msg::PickerCreate(title, id, r)
        });
    }

    fn on_picker_add(&mut self, pl: PlaylistSummary, video: VideoId, r: R<AddOutcome>) {
        let name = widgets_label(&pl.title);
        if let Some(p) = self.picker.as_mut().filter(|p| p.track.video_id == video) {
            p.busy = None;
        }
        match r {
            Ok(outcome) => {
                let msg = match outcome {
                    AddOutcome::Added => {
                        self.invalidate_playlist(&pl.id);
                        format!("Ajouté à {name}")
                    }
                    AddOutcome::Duplicate => format!("Déjà dans {name}"),
                };
                self.picker = None;
                self.notify(msg);
            }
            Err(e) => self.notify(format!("Ajout à « {name} » impossible : {e}")),
        }
    }

    fn on_picker_create(&mut self, name: String, video: VideoId, r: R<PlaylistId>) {
        if let Some(p) = self.picker.as_mut().filter(|p| p.track.video_id == video) {
            p.creating = false;
        }
        match r {
            Ok(_) => {
                self.picker = None;
                self.invalidate_library();
                self.notify(format!("Playlist « {} » créée", widgets_label(&name)));
            }
            Err(e) => self.notify(format!("Création de la playlist impossible : {e}")),
        }
    }

    /// Une playlist vient de changer : la bibliothèque (nombre de titres) et la page de
    /// cette playlist, si elle est affichée, sont rechargées.
    fn invalidate_playlist(&mut self, id: &PlaylistId) {
        self.invalidate_library();
        let shown = matches!(&self.page, Page::Playlist(cur) if cur.0 == id.0 || cur.0 == format!("VL{}", id.0));
        if shown {
            self.ensure_loaded();
        }
    }

    fn invalidate_library(&mut self) {
        self.library = Load::Idle;
        if self.page == Page::Library {
            self.ensure_loaded();
        }
    }

    /// « Lire ensuite » : insertion juste après le titre courant, côté lecteur, sans
    /// recréer la session audio (aucune coupure).
    fn play_next(&mut self, track: Track) {
        self.player.play_next(track);
        self.notify("Sera lu ensuite");
    }

    // ------------------------------------------------------------ dessin

    fn draw(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let st: PlayerState = self.player.state();
        self.hub.update(&st);
        // Rafraîchissement ~4 fois/s pendant la lecture, ~10 fois/s avec les paroles ouvertes.
        if st.playing {
            let every = if self.show_lyrics { 100 } else { 250 };
            ctx.request_repaint_after(Duration::from_millis(every));
        }
        if self.show_lyrics {
            self.ensure_lyrics(st.current.as_ref());
        }
        if let Some((_, at)) = &self.notice {
            let left = NOTICE_TTL.saturating_sub(at.elapsed());
            if left.is_zero() {
                self.notice = None;
            } else {
                ctx.request_repaint_after(left);
            }
        }

        // Téléchargements : repaint tant que quelque chose progresse ; relecture si le moteur a changé.
        if crate::offline::downloader().is_some_and(|d| d.pending() > 0) {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
        if self.page == Page::Downloads {
            self.downloads.refresh();
        }
        if let Some(at) = self.next_net_check {
            if Instant::now() >= at {
                self.next_net_check = None;
                self.check_network();
            } else {
                ctx.request_repaint_after(at.saturating_duration_since(Instant::now()));
            }
        }

        let mut actions: Vec<Action> = Vec::new();
        if self.show_lyrics {
            let (esc, f11) = ctx.input(|i| (i.key_pressed(egui::Key::Escape), i.key_pressed(egui::Key::F11)));
            if f11 {
                self.toggle_lyrics_full(true);
            } else if esc && self.lyrics.full {
                self.leave_lyrics_full();
            }
        }
        let full = self.show_lyrics && self.lyrics.full;
        // Fond unique de la fenêtre : teinte de la page (playlist, album, artiste) sinon du titre en cours.
        let ambient = titlebar::recent(&ctx).or_else(|| {
            let url = st.current.as_ref().and_then(|t| util::thumb_url(&t.thumbnails, widgets::COVER_MAX_WIDTH))?;
            self.images.color(url)
        });
        widgets::paint_window_background(ui.painter(), ui.max_rect(), ambient);
        self.caption_wanted = titlebar::caption_for(ambient);
        let current = st.current.as_ref().map(|t| &t.video_id);
        let mut env = Env { images: &mut self.images, likes: &self.likes, current, logged_in: self.logged_in, online: self.online };

        egui::Panel::bottom("player_bar")
            .exact_size(screens::PLAYER_BAR_H)
            .show_separator_line(false)
            .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(16, 0)))
            .show(ui, |ui| {
                screens::player_bar(ui, &mut env, &mut actions, &st, &mut self.seek_drag, self.show_queue, self.show_lyrics);
            });

        if !full {
        let nav_frame = egui::Frame::new().inner_margin(egui::Margin { left: 12, right: 12, top: 14, bottom: 12 });
        egui::Panel::left("nav").exact_size(220.0).resizable(false).show_separator_line(false).frame(nav_frame).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            widgets::brand(ui);
            ui.add_space(18.0);
            use widgets::NavIcon;
            for (page, icon, label) in [
                (Page::Home, NavIcon::Home, "Accueil"),
                (Page::Search, NavIcon::Search, "Rechercher"),
            ] {
                if widgets::nav_item(ui, icon, label, self.page == page).clicked() {
                    actions.push(Action::Navigate(page));
                }
            }
            ui.add_space(14.0);
            ui.label(RichText::new("   MA MUSIQUE").size(11.0).color(Color32::from_gray(110)));
            ui.add_space(4.0);
            for (page, icon, label) in [
                (Page::Library, NavIcon::Library, "Bibliothèque"),
                (Page::Liked, NavIcon::Heart, "Titres aimés"),
                (Page::History, NavIcon::History, "Historique"),
                (Page::Stats, NavIcon::Stats, "Statistiques"),
                (Page::Downloads, NavIcon::Download, "Téléchargements"),
            ] {
                if widgets::nav_item(ui, icon, label, self.page == page).clicked() {
                    actions.push(Action::Navigate(page));
                }
            }
            ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                let label = if self.account_busy {
                    "Veuillez patienter…"
                } else if self.logged_in {
                    "Se déconnecter"
                } else {
                    "Se connecter"
                };
                let r = widgets::nav_item(ui, NavIcon::Account, label, false);
                let r = if self.logged_in { r } else { r.on_hover_text("Mode anonyme : connecte-toi pour ta bibliothèque") };
                if r.clicked() && !self.account_busy {
                    actions.push(Action::ToggleAccount);
                }
                // Filet entre la navigation et le compte.
                let (line, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 9.0), egui::Sense::hover());
                ui.painter().line_segment(
                    [egui::pos2(line.min.x + 8.0, line.center().y), egui::pos2(line.max.x - 8.0, line.center().y)],
                    egui::Stroke::new(1.0, widgets::HAIRLINE),
                );
                if widgets::nav_item(ui, NavIcon::Settings, "Paramètres", self.page == Page::Settings).clicked() {
                    actions.push(Action::Navigate(Page::Settings));
                }
            });
        });

        }

        if self.show_queue && !full {
            let frame = egui::Frame::new().inner_margin(egui::Margin::symmetric(12, 10));
            egui::Panel::right("queue").exact_size(320.0).resizable(false).show_separator_line(false).frame(frame).show(ui, |ui| {
                screens::queue_panel(ui, &mut env, &mut actions, &st);
            });
        }

        if self.show_lyrics && !full {
            let (min_w, max_w) = lyrics::panel_width_bounds(ui.available_width());
            egui::Panel::right("lyrics")
                .default_size(lyrics::PANEL_DEFAULT_W)
                .size_range(min_w..=max_w)
                .resizable(true)
                .show_separator_line(false)
                .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(14, 10)))
                .show(ui, |ui| {
                    lyrics::lyrics_panel(ui, &mut env, &mut actions, &mut self.lyrics, &st);
                });
        }

        let margin = if full { egui::Margin::symmetric(24, 14) } else { egui::Margin { left: 28, right: 20, top: 22, bottom: 8 } };
        egui::CentralPanel::default().frame(egui::Frame::new().inner_margin(margin)).show(ui, |ui| {
            if full {
                lyrics::lyrics_panel(ui, &mut env, &mut actions, &mut self.lyrics, &st);
                return;
            }
            Self::update_banner(&self.update, ui, &mut actions);
            if let Some((msg, _)) = &self.notice {
                egui::Frame::new()
                    .fill(Color32::from_rgb(60, 30, 30))
                    .corner_radius(6.0)
                    .inner_margin(egui::Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(widgets::clean(ui, msg)).color(Color32::from_rgb(255, 170, 160)));
                            if ui.small_button("x").clicked() {
                                actions.push(Action::ClearNotice);
                            }
                        });
                    });
                ui.add_space(6.0);
            }
            if !self.online {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Hors ligne").small().color(Color32::from_rgb(230, 190, 90)))
                        .on_hover_text("Seuls les titres téléchargés sont disponibles");
                });
                ui.add_space(4.0);
            }
            let is_detail = matches!(self.page, Page::Playlist(_) | Page::Album(_) | Page::Artist(_));
            if is_detail && !self.history.is_empty() {
                if widgets::back_button(ui).clicked() {
                    actions.push(Action::Back);
                }
                ui.add_space(10.0);
            }
            match &self.page {
                Page::Home => screens::home(ui, &mut env, &mut actions, &self.home),
                Page::Library => screens::library(ui, &mut env, &mut actions, &self.library, self.hidden.len()),
                Page::Downloads => downloads::page(ui, &mut env, &mut actions, &mut self.downloads),
                Page::History => history::history_page(ui, &mut env, &mut actions, &self.history_view),
                Page::Stats => stats::stats_page(ui, &mut env, &mut actions, &self.stats_view),
                Page::Settings => {
                    let mut guard = self.settings.lock();
                    if settings::settings_page(ui, &mut guard) {
                        guard.save();
                        drop(guard);
                        self.hub.reload_settings();
                    }
                }
                Page::Search => screens::search(ui, &mut env, &mut actions, &mut self.search),
                Page::Liked => {
                    let loading = self.more_loading;
                    screens::load_view(ui, &self.liked, Action::Retry(Page::Liked), &mut actions, |ui, p, actions| {
                        let thumbs: &[Thumbnail] = if !p.thumbnails.is_empty() {
                            &p.thumbnails
                        } else {
                            p.tracks.first().map(|t| t.thumbnails.as_slice()).unwrap_or(&[])
                        };
                        let header = Header { title: "Titres aimés", artists: &[], subtitle: screens::tracks_summary(&p.tracks), thumbs, editable: false };
                        let more = p.continuation.as_ref().map(|_| (MoreTarget::Liked, loading));
                        screens::track_page(ui, &mut env, actions, header, &p.tracks, more, None);
                    });
                }
                Page::Playlist(id) => {
                    let loading = self.more_loading;
                    let retry = Action::Retry(Page::Playlist(id.clone()));
                    if let Detail::Playlist(_, load) = &self.detail {
                        screens::load_view(ui, load, retry, &mut actions, |ui, p, actions| {
                            let sub = match &p.author {
                                Some(a) => format!("{a} · {}", screens::tracks_summary(&p.tracks)),
                                None => screens::tracks_summary(&p.tracks),
                            };
                            let thumbs: &[Thumbnail] = if !p.thumbnails.is_empty() {
                                &p.thumbnails
                            } else {
                                p.tracks.first().map(|t| t.thumbnails.as_slice()).unwrap_or(&[])
                            };
                            let header = Header { title: &p.title, artists: &[], subtitle: sub, thumbs, editable: p.editable };
                            let more = p.continuation.as_ref().map(|_| (MoreTarget::Detail, loading));
                            let remove = p.remove_ids.iter().any(Option::is_some).then(|| (&p.id, p.remove_ids.as_slice()));
                            screens::track_page(ui, &mut env, actions, header, &p.tracks, more, remove);
                        });
                    }
                }
                Page::Album(id) => {
                    let retry = Action::Retry(Page::Album(id.clone()));
                    if let Detail::Album(_, load) = &self.detail {
                        screens::load_view(ui, load, retry, &mut actions, |ui, a, actions| {
                            let mut sub = String::new();
                            if let Some(y) = &a.year {
                                sub.push_str(y);
                                sub.push_str(" · ");
                            }
                            sub.push_str(&screens::tracks_summary(&a.tracks));
                            if !a.artists.is_empty() {
                                sub.insert_str(0, " · ");
                            }
                            let header = Header { title: &a.title, artists: &a.artists, subtitle: sub, thumbs: &a.thumbnails, editable: false };
                            screens::track_page(ui, &mut env, actions, header, &a.tracks, None, None);
                        });
                    }
                }
                Page::Artist(id) => {
                    let retry = Action::Retry(Page::Artist(id.clone()));
                    if let Detail::Artist(_, load) = &self.detail {
                        screens::load_view(ui, load, retry, &mut actions, |ui, a, actions| {
                            screens::artist_page(ui, &mut env, actions, a);
                        });
                    }
                }
            }
        });

        if let Some(p) = &mut self.picker {
            picker::show(&ctx, &mut env, &mut actions, p);
        }
        if let Some(e) = &mut self.editor {
            playlist_edit::show(&ctx, &mut env, &mut actions, e);
        }

        drop(env);
        self.apply(actions);
    }
}

fn apply_style(ctx: &egui::Context) {
    use egui::{CornerRadius, Shadow, Stroke};
    let mut v = egui::Visuals::dark();
    v.panel_fill = widgets::BG;
    v.window_fill = Color32::from_rgb(26, 26, 31);
    v.window_stroke = Stroke::new(1.0, widgets::HAIRLINE);
    v.window_corner_radius = CornerRadius::same(12);
    v.menu_corner_radius = CornerRadius::same(10);
    v.window_shadow = Shadow { offset: [0, 10], blur: 32, spread: 0, color: Color32::from_black_alpha(150) };
    v.popup_shadow = Shadow { offset: [0, 6], blur: 20, spread: 0, color: Color32::from_black_alpha(140) };
    v.extreme_bg_color = Color32::from_rgb(25, 25, 30);
    v.faint_bg_color = Color32::from_rgb(22, 22, 26);
    v.selection.bg_fill = Color32::from_rgba_unmultiplied(255, 99, 91, 90);
    v.selection.stroke.color = Color32::WHITE;
    v.hyperlink_color = ACCENT;
    v.slider_trailing_fill = true;
    let r = CornerRadius::same(8);
    let w = &mut v.widgets;
    w.noninteractive.corner_radius = r;
    w.noninteractive.bg_stroke = Stroke::new(1.0, widgets::HAIRLINE);
    w.noninteractive.fg_stroke = Stroke::new(1.0, Color32::from_gray(205));
    for (wv, fill, fg) in [
        (&mut w.inactive, widgets::SURFACE, 225),
        (&mut w.hovered, widgets::SURFACE_HI, 255),
        (&mut w.active, Color32::from_rgb(56, 56, 64), 255),
        (&mut w.open, widgets::SURFACE_HI, 255),
    ] {
        wv.corner_radius = r;
        wv.weak_bg_fill = fill;
        wv.bg_fill = fill;
        wv.bg_stroke = Stroke::NONE;
        wv.fg_stroke = Stroke::new(1.5, Color32::from_gray(fg));
        wv.expansion = 0.0;
    }
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
        s.spacing.button_padding = egui::vec2(12.0, 6.0);
        s.spacing.menu_margin = egui::Margin::same(6);
        // Barres de défilement fines qui n'apparaissent qu'au survol.
        s.spacing.scroll = egui::style::ScrollStyle::floating();
        // Pas de fondu aux bords des zones défilantes : il reprend une couleur unie qui
        // fait une bande sombre sur le fond teinté.
        s.spacing.scroll.fade.strength = 0.0;
        use egui::{FontId, TextStyle};
        s.text_styles.insert(TextStyle::Body, FontId::proportional(14.5));
        s.text_styles.insert(TextStyle::Button, FontId::proportional(14.0));
        s.text_styles.insert(TextStyle::Heading, FontId::proportional(22.0));
    });
}

/// Relaie un channel externe vers le channel de l'UI en réveillant egui.
fn forward<T: Send + 'static>(
    from: Receiver<T>,
    to: Sender<Msg>,
    ctx: egui::Context,
    wrap: fn(T) -> Msg,
    name: &str,
) {
    let _ = std::thread::Builder::new().name(name.into()).spawn(move || {
        while let Ok(ev) = from.recv() {
            if to.send(wrap(ev)).is_err() {
                break;
            }
            ctx.request_repaint();
        }
    });
}

impl eframe::App for App {
    // eframe 0.37 : `logic` (état, avant le rendu) et `ui` (dessin, `Ui` racine).
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_messages(ctx);
        self.images.poll();
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.draw(ui);
        let caption = self.caption_wanted;
        if self.caption_color != Some(caption) {
            self.caption_color = Some(caption);
            titlebar::apply(frame, caption);
        }
    }
}

/// Nom de playlist sans les caractères que les polices embarquées ne savent pas dessiner.
fn widgets_label(s: &str) -> String {
    s.chars().filter(|c| (*c as u32) < 0x250 || (0x370..=0x52F).contains(&(*c as u32))).collect::<String>().trim().to_string()
}
