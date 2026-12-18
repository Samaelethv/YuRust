//! Écrans : accueil, recherche, bibliothèque, listes de titres, artiste, file d'attente, barre de lecture.

use eframe::egui::{self, pos2, vec2, Color32, FontId, Rect, RichText, Sense, Ui};

use super::util::{fmt_duration, fmt_position};
use crate::hidden;
use super::widgets::*;
use super::{Action, Load, MoreTarget, Page, SearchState, SearchTab};
use crate::model::*;
use crate::player::{PlayerState, RepeatMode};

// ---------------------------------------------------------------- états de chargement

/// Affiche chargement / erreur (avec « Réessayer ») ou le contenu.
pub fn load_view<T>(
    ui: &mut Ui,
    load: &Load<T>,
    retry: Action,
    actions: &mut Vec<Action>,
    content: impl FnOnce(&mut Ui, &T, &mut Vec<Action>),
) {
    match load {
        Load::Idle | Load::Loading => {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                ui.spinner();
                ui.label(RichText::new("Chargement…").color(TEXT_DIM));
            });
        }
        Load::Failed(e) => {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("Impossible de charger cette page").size(17.0));
                ui.label(RichText::new(e).color(Color32::from_rgb(240, 120, 110)));
                ui.add_space(8.0);
                if ui.button("Réessayer").clicked() {
                    actions.push(retry);
                }
            });
        }
        Load::Ready(v) => content(ui, v, actions),
    }
}

pub(crate) fn heading(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(clean(ui, text)).size(28.0).strong().color(Color32::WHITE));
    ui.add_space(12.0);
}

/// Titre d'une étagère ou d'une section.
pub(crate) fn section_title(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(clean(ui, text)).size(19.0).strong().color(Color32::WHITE));
}

/// Rangée horizontale défilante de cartes.
fn card_row(ui: &mut Ui, salt: impl std::hash::Hash + std::fmt::Debug, content: impl FnOnce(&mut Ui)) {
    egui::ScrollArea::horizontal().id_salt(salt).auto_shrink([false, true]).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.add_space(-CARD_PAD);
            content(ui);
        });
    });
}

// ---------------------------------------------------------------- accueil

pub fn home(ui: &mut Ui, env: &mut Env, actions: &mut Vec<Action>, shelves: &Load<Vec<Shelf>>) {
    heading(ui, "Accueil");
    load_view(ui, shelves, Action::Retry(Page::Home), actions, |ui, shelves, actions| {
        if shelves.is_empty() {
            ui.label(RichText::new("Rien à afficher pour le moment.").color(TEXT_DIM));
        }
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for (si, shelf) in shelves.iter().enumerate() {
                if si > 0 {
                    ui.add_space(14.0);
                }
                section_title(ui, &shelf.title);
                let tracks: Vec<Track> = shelf
                    .items
                    .iter()
                    .filter_map(|i| if let ShelfItem::Track(t) = i { Some(t.clone()) } else { None })
                    .collect();
                card_row(ui, ("shelf", si), |ui| {
                    let mut ti = 0;
                    for item in &shelf.items {
                        item_card(ui, env, actions, item, &tracks, &mut ti);
                    }
                });
            }
        });
    });
}

/// Carte d'un élément d'étagère ou de résultat. `ti` : index courant parmi `tracks`.
fn item_card(ui: &mut Ui, env: &mut Env, actions: &mut Vec<Action>, item: &ShelfItem, tracks: &[Track], ti: &mut usize) {
    match item {
        ShelfItem::Track(t) => {
            let idx = *ti;
            *ti += 1;
            let r = card_with(ui, env, &t.thumbnails, &t.title, CardSub::Artists(&t.artists, "", actions), false);
            let more = more_button(ui, &r);
            if r.clicked() {
                actions.push(Action::PlayQueue(tracks.to_vec(), idx));
            }
            card_menus(&r, &more, Some(t), item, actions, env.logged_in);
        }
        ShelfItem::Album(a) => {
            let r = album_card(ui, env, actions, a);
            let more = more_button(ui, &r);
            if r.clicked() {
                actions.push(Action::Navigate(Page::Album(a.id.clone())));
            }
            card_menus(&r, &more, None, item, actions, env.logged_in);
        }
        ShelfItem::Playlist(p) => {
            let r = playlist_card(ui, env, p);
            let more = more_button(ui, &r);
            if r.clicked() {
                actions.push(Action::Navigate(Page::Playlist(p.id.clone())));
            }
            card_menus(&r, &more, None, item, actions, env.logged_in);
        }
        ShelfItem::Artist(a) => {
            let r = artist_card(ui, env, a);
            let more = more_button(ui, &r);
            if r.clicked() {
                actions.push(Action::Navigate(Page::Artist(a.id.clone())));
            }
            card_menus(&r, &more, None, item, actions, env.logged_in);
        }
    }
}

/// Menus d'une carte d'accueil : clic droit sur la carte et bouton « ⋮ ».
/// Les deux proposent « Pas intéressé » (et les actions de titre pour un titre).
fn card_menus(
    card: &egui::Response,
    more: &egui::Response,
    track: Option<&Track>,
    item: &ShelfItem,
    actions: &mut Vec<Action>,
    logged_in: bool,
) {
    let mut hide = false;
    let mut entries = |ui: &mut Ui| {
        if let Some(t) = track {
            track_menu(ui, t, actions, logged_in);
            ui.separator();
        }
        if not_interested_entry(ui) {
            hide = true;
        }
    };
    card.context_menu(&mut entries);
    egui::Popup::menu(more).show(&mut entries);
    if hide {
        actions.push(Action::NotInterested {
            id: hidden::item_id(item).to_string(),
            token: hidden::item_token(item).map(str::to_string),
        });
    }
}

fn album_card(ui: &mut Ui, env: &mut Env, actions: &mut Vec<Action>, a: &AlbumSummary) -> egui::Response {
    let suffix = match &a.year {
        Some(y) if !a.artists.is_empty() => format!(" · {y}"),
        Some(y) => y.clone(),
        None => String::new(),
    };
    card_with(ui, env, &a.thumbnails, &a.title, CardSub::Artists(&a.artists, &suffix, actions), false)
}

fn playlist_card(ui: &mut Ui, env: &mut Env, p: &PlaylistSummary) -> egui::Response {
    let sub = p.author.clone().or_else(|| p.track_count.clone()).unwrap_or_default();
    card(ui, env, &p.thumbnails, &p.title, &sub, false)
}

fn artist_card(ui: &mut Ui, env: &mut Env, a: &ArtistSummary) -> egui::Response {
    card(ui, env, &a.thumbnails, &a.name, a.subscribers.as_deref().unwrap_or("Artiste"), true)
}

// ---------------------------------------------------------------- recherche

pub fn search(ui: &mut Ui, env: &mut Env, actions: &mut Vec<Action>, st: &mut SearchState) {
    heading(ui, "Rechercher");
    ui.horizontal(|ui| {
        let edit = egui::TextEdit::singleline(&mut st.text)
            .hint_text("Titres, albums, artistes, playlists…")
            .desired_width((ui.available_width() - 110.0).clamp(160.0, 520.0))
            .margin(vec2(14.0, 10.0));
        let resp = ui.add(edit);
        if st.focus {
            resp.request_focus();
            st.focus = false;
        }
        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let click = pill_button(ui, "Rechercher", true, false, true).clicked();
        if (enter || click) && !st.text.trim().is_empty() {
            actions.push(Action::Search(st.text.trim().to_string()));
        }
    });
    ui.add_space(8.0);
    if matches!(st.results, Load::Idle) {
        ui.label(RichText::new("Tapez une recherche puis appuyez sur Entrée.").color(TEXT_DIM));
        return;
    }
    let tab = &mut st.tab;
    let retry = Action::Search(st.text.trim().to_string());
    load_view(ui, &st.results, retry, actions, |ui, res, actions| {
        ui.horizontal(|ui| {
            for (t, label, n) in [
                (SearchTab::Tracks, "Titres", res.tracks.len()),
                (SearchTab::Albums, "Albums", res.albums.len()),
                (SearchTab::Artists, "Artistes", res.artists.len()),
                (SearchTab::Playlists, "Playlists", res.playlists.len()),
            ] {
                if chip(ui, &format!("{label}  {n}"), *tab == t).clicked() {
                    *tab = t;
                }
            }
        });
        ui.add_space(6.0);
        match *tab {
            SearchTab::Tracks => {
                if res.tracks.is_empty() {
                    ui.label(RichText::new("Aucun titre.").color(TEXT_DIM));
                }
                track_list(ui, env, actions, &res.tracks, None);
            }
            SearchTab::Albums => grid(ui, res.albums.len(), |ui, i| {
                let a = &res.albums[i];
                if album_card(ui, env, actions, a).clicked() {
                    actions.push(Action::Navigate(Page::Album(a.id.clone())));
                }
            }),
            SearchTab::Artists => grid(ui, res.artists.len(), |ui, i| {
                let a = &res.artists[i];
                if artist_card(ui, env, a).clicked() {
                    actions.push(Action::Navigate(Page::Artist(a.id.clone())));
                }
            }),
            SearchTab::Playlists => grid(ui, res.playlists.len(), |ui, i| {
                let p = &res.playlists[i];
                if playlist_card(ui, env, p).clicked() {
                    actions.push(Action::Navigate(Page::Playlist(p.id.clone())));
                }
            }),
        }
    });
}

/// Puce de filtre (onglets de recherche) : pleine quand elle est choisie.
pub(crate) fn chip(ui: &mut Ui, label: &str, selected: bool) -> egui::Response {
    let font = FontId::proportional(13.5);
    // PLACEHOLDER : la couleur passée à `galley` s'applique (sinon le texte reste blanc,
    // illisible sur la pastille claire sélectionnée).
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, Color32::PLACEHOLDER);
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 28.0, 32.0), Sense::click());
    let (bg, fg) = if selected {
        (Color32::from_gray(235), Color32::from_gray(15))
    } else if resp.hovered() {
        (SURFACE_HI, Color32::WHITE)
    } else {
        (SURFACE, Color32::from_gray(220))
    };
    ui.painter().rect_filled(rect, 16.0, bg);
    ui.painter().galley(pos2(rect.min.x + 14.0, rect.center().y - galley.size().y / 2.0), galley, fg);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Grille de cartes qui passe à la ligne, défilante.
fn grid(ui: &mut Ui, n: usize, mut cell: impl FnMut(&mut Ui, usize)) {
    if n == 0 {
        ui.label(RichText::new("Aucun résultat.").color(TEXT_DIM));
        return;
    }
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            for i in 0..n {
                cell(ui, i);
            }
        });
    });
}

// ---------------------------------------------------------------- bibliothèque

pub fn library(ui: &mut Ui, env: &mut Env, actions: &mut Vec<Action>, pl: &Load<Vec<PlaylistSummary>>, hidden_count: usize) {
    heading(ui, "Bibliothèque");
    ui.horizontal(|ui| {
        let label = if hidden_count > 0 {
            format!("Réinitialiser les éléments masqués ({hidden_count})")
        } else {
            "Réinitialiser les éléments masqués".to_string()
        };
        if hidden_count > 0 && ui.button(label).clicked() {
            actions.push(Action::ResetHidden);
        }
    });
    ui.add_space(6.0);
    load_view(ui, pl, Action::Retry(Page::Library), actions, |ui, list, actions| {
        if list.is_empty() {
            ui.label(RichText::new("Aucune playlist dans votre bibliothèque.").color(TEXT_DIM));
        }
        grid(ui, list.len(), |ui, i| {
            let p = &list[i];
            if playlist_card(ui, env, p).clicked() {
                actions.push(Action::Navigate(Page::Playlist(p.id.clone())));
            }
        });
    });
}

// ---------------------------------------------------------------- liste de titres (playlist / album / aimés)

pub struct Header<'a> {
    pub title: &'a str,
    /// Artistes cliquables, affichés avant `subtitle`.
    pub artists: &'a [ArtistRef],
    pub subtitle: String,
    pub thumbs: &'a [Thumbnail],
    /// Playlist de la personne : bouton « Modifier » (nom et photo).
    pub editable: bool,
}

pub fn track_page(
    ui: &mut Ui,
    env: &mut Env,
    actions: &mut Vec<Action>,
    header: Header,
    tracks: &[Track],
    more: Option<(MoreTarget, bool)>,
    remove: Option<(&PlaylistId, &[Option<String>])>,
) {
    let ambient = ambient_of(env, header.thumbs);
    page_ambient(ui, ambient);
    ui.horizontal(|ui| {
        let sense = if header.editable { Sense::click() } else { Sense::hover() };
        let (rect, cover_resp) = ui.allocate_exact_size(vec2(176.0, 176.0), sense);
        let shadow = egui::epaint::Shadow { offset: [0, 8], blur: 28, spread: 0, color: Color32::from_black_alpha(140) };
        ui.painter().add(shadow.as_shape(rect, egui::CornerRadius::same(10)));
        paint_cover(ui, env, header.thumbs, rect, 10);
        if header.editable {
            // Survol de la pochette : invitation à changer la photo.
            if cover_resp.hovered() {
                ui.painter().rect_filled(rect, 10.0, Color32::from_black_alpha(120));
                ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "Modifier", FontId::proportional(15.0), Color32::WHITE);
            }
            if cover_resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                actions.push(Action::OpenPlaylistEditor);
            }
        }
        ui.add_space(10.0);
        ui.vertical(|ui| {
            ui.add_space(34.0);
            ui.label(RichText::new(clean(ui, header.title)).size(32.0).strong().color(Color32::WHITE));
            ui.add_space(2.0);
            if header.artists.is_empty() {
                ui.label(RichText::new(clean(ui, &header.subtitle)).color(TEXT_DIM));
            } else {
                let font = FontId::proportional(14.0);
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width().max(60.0), 20.0), Sense::hover());
                let used = artist_links(ui, ui.make_persistent_id("header_artists"), actions, rect.min, header.artists, font.clone(), TEXT_DIM, rect.width());
                if !header.subtitle.is_empty() {
                    paint_text(ui, rect.min + vec2(used, 0.0), &header.subtitle, font, TEXT_DIM, rect.width() - used);
                }
            }
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let enabled = !tracks.is_empty();
                if pill_button(ui, "Tout lire", true, true, enabled).clicked() {
                    actions.push(Action::PlayQueue(tracks.to_vec(), 0));
                }
                if pill_button(ui, "Aléatoire", false, false, enabled).clicked() {
                    actions.push(Action::Shuffle(tracks.to_vec()));
                }
                if header.editable
                    && pill_button(ui, "Modifier", false, false, true).on_hover_text("Changer le nom ou la photo").clicked()
                {
                    actions.push(Action::OpenPlaylistEditor);
                }
                if crate::offline::downloader().is_some() {
                    let statuses: Vec<_> = tracks.iter().map(|t| super::downloads::status_of(&t.video_id)).collect();
                    let state = super::downloads::all_state(&statuses);
                    let enabled = state.clickable();
                    if pill_button(ui, &state.label(), false, false, enabled).clicked() {
                        actions.push(Action::DownloadMany(tracks.to_vec()));
                    }
                }
            });
        });
    });
    ui.add_space(18.0);
    if tracks.is_empty() {
        ui.label(RichText::new("Aucun titre.").color(TEXT_DIM));
        return;
    }
    track_list_header(ui, true);
    let last = track_list(ui, env, actions, tracks, remove);
    if let Some((target, loading)) = more {
        if last && !loading {
            actions.push(Action::LoadMore(target));
        }
    }
}

// ---------------------------------------------------------------- artiste

pub fn artist_page(ui: &mut Ui, env: &mut Env, actions: &mut Vec<Action>, a: &ArtistPage) {
    let ambient = ambient_of(env, &a.thumbnails);
    page_ambient(ui, ambient);
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(160.0, 160.0), Sense::hover());
            let shadow = egui::epaint::Shadow { offset: [0, 8], blur: 28, spread: 0, color: Color32::from_black_alpha(140) };
            ui.painter().add(shadow.as_shape(rect, egui::CornerRadius::same(80)));
            paint_cover(ui, env, &a.thumbnails, rect, 80);
            ui.add_space(10.0);
            ui.vertical(|ui| {
                ui.add_space(24.0);
                ui.label(RichText::new(clean(ui, &a.name)).size(34.0).strong().color(Color32::WHITE));
                if let Some(d) = &a.description {
                    let short: String = d.chars().take(220).collect();
                    ui.label(RichText::new(short).color(TEXT_DIM));
                }
                ui.add_space(12.0);
                let en = !a.top_tracks.is_empty();
                if pill_button(ui, "Tout lire", true, true, en).clicked() {
                    actions.push(Action::PlayQueue(a.top_tracks.clone(), 0));
                }
            });
        });
        if !a.top_tracks.is_empty() {
            ui.add_space(22.0);
            section_title(ui, "Titres populaires");
            ui.add_space(4.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            for i in 0..a.top_tracks.len() {
                track_row(ui, env, actions, &a.top_tracks, i, true, None);
            }
            ui.spacing_mut().item_spacing.y = 6.0;
        }
        for (label, list) in [("Albums", &a.albums), ("Singles et EP", &a.singles)] {
            if list.is_empty() {
                continue;
            }
            ui.add_space(18.0);
            section_title(ui, label);
            card_row(ui, label, |ui| {
                for al in list {
                    if album_card(ui, env, actions, al).clicked() {
                        actions.push(Action::Navigate(Page::Album(al.id.clone())));
                    }
                }
            });
        }
        if !a.related.is_empty() {
            ui.add_space(18.0);
            section_title(ui, "Artistes similaires");
            card_row(ui, "related", |ui| {
                for ar in &a.related {
                    if artist_card(ui, env, ar).clicked() {
                        actions.push(Action::Navigate(Page::Artist(ar.id.clone())));
                    }
                }
            });
        }
    });
}

// ---------------------------------------------------------------- file d'attente

/// Hauteur d'une ligne de la file d'attente.
const QUEUE_ROW_H: f32 = 44.0;

/// Décalage de défilement qui montre le titre `index` avec `before` lignes au-dessus.
pub fn queue_scroll_offset(index: usize, before: usize) -> f32 {
    index.saturating_sub(before) as f32 * QUEUE_ROW_H
}

/// Index cible (au sens de `Queue::move_track`) pour placer `from` juste après le titre en cours.
pub fn queue_play_next_target(from: usize, current: usize) -> usize {
    if from > current { current + 1 } else { current }
}

/// Petit bouton flèche (triangle dessiné : pas de dépendance aux glyphes de la police).
fn arrow_button(ui: &mut Ui, id: egui::Id, center: egui::Pos2, up: bool, enabled: bool, hint: &str) -> bool {
    let r = Rect::from_center_size(center, vec2(22.0, 22.0));
    let resp = ui.interact(r, id, if enabled { Sense::click() } else { Sense::hover() });
    if enabled && resp.hovered() {
        ui.painter().rect_filled(r, 11.0, Color32::from_gray(60));
    }
    let col = if !enabled {
        Color32::from_gray(70)
    } else if resp.hovered() {
        Color32::WHITE
    } else {
        TEXT_DIM
    };
    let c = r.center();
    let pts = if up {
        vec![c + vec2(0.0, -4.0), c + vec2(5.0, 3.0), c + vec2(-5.0, 3.0)]
    } else {
        vec![c + vec2(0.0, 4.0), c + vec2(-5.0, -3.0), c + vec2(5.0, -3.0)]
    };
    ui.painter().add(egui::Shape::convex_polygon(pts, col, egui::Stroke::NONE));
    let clicked = enabled && resp.clicked();
    if enabled {
        resp.on_hover_text(hint);
    }
    clicked
}

pub fn queue_panel(ui: &mut Ui, env: &mut Env, actions: &mut Vec<Action>, st: &PlayerState) {
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new("File d'attente").size(18.0).strong().color(Color32::WHITE));
        let upcoming = st.index.map_or(0, |i| st.queue.len().saturating_sub(i + 1));
        if upcoming > 0 {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("Vider la suite").on_hover_text("Retire tous les titres après le titre en cours").clicked() {
                    actions.push(Action::ClearUpcoming);
                }
            });
        }
    });
    ui.add_space(4.0);
    if st.queue.is_empty() {
        ui.label(RichText::new("La file est vide.").color(TEXT_DIM));
        return;
    }

    // Défilement automatique sur le titre en cours : à l'ouverture du panneau (il n'a pas
    // été dessiné à l'image précédente) et quand le titre en cours change.
    let mem_id = egui::Id::new("queue_follow");
    let frame = ui.ctx().cumulative_frame_nr();
    let last: Option<(Option<usize>, u64)> = ui.data(|d| d.get_temp(mem_id));
    let reopened = last.map_or(true, |(_, f)| frame > f + 1);
    let index_changed = last.map_or(true, |(i, _)| i != st.index);
    ui.data_mut(|d| d.insert_temp(mem_id, (st.index, frame)));
    let mut area = egui::ScrollArea::vertical().auto_shrink([false, false]);
    if reopened || index_changed {
        if let Some(i) = st.index {
            area = area.vertical_scroll_offset(queue_scroll_offset(i, 2));
        }
    }

    // Glisser-déposer : index du titre saisi, mémorisé pendant le glissement.
    let drag_id = egui::Id::new("queue_drag");
    let mut dragging: Option<usize> = ui.data(|d| d.get_temp(drag_id));
    let released = ui.input(|i| i.pointer.any_released());
    let pointer = ui.input(|i| i.pointer.interact_pos());
    let len = st.queue.len();

    area.show_rows(ui, QUEUE_ROW_H, len, |ui, range| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut drop_target: Option<usize> = None;
        for i in range {
            let t = &st.queue[i];
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), QUEUE_ROW_H), Sense::click_and_drag());
            let playing = st.index == Some(i);
            let row_hovered = ui.rect_contains_pointer(rect);
            if resp.drag_started() {
                dragging = Some(i);
            }
            if dragging == Some(i) {
                ui.painter().rect_filled(rect, 8.0, SURFACE_HI);
            } else if row_hovered {
                ui.painter().rect_filled(rect, 8.0, SURFACE);
            } else if playing {
                ui.painter().rect_filled(rect, 8.0, Color32::from_rgba_unmultiplied(255, 99, 91, 16));
            }
            if let (Some(from), Some(p)) = (dragging, pointer) {
                if from != i && rect.y_range().contains(p.y) {
                    drop_target = Some(i);
                    // Ligne d'insertion : au-dessus si on monte, en dessous si on descend.
                    let y = if i < from { rect.min.y + 1.0 } else { rect.max.y - 1.0 };
                    ui.painter().line_segment([pos2(rect.min.x, y), pos2(rect.max.x, y)], egui::Stroke::new(2.0, ACCENT));
                }
            }
            let cover = Rect::from_min_size(rect.min + vec2(4.0, 4.0), vec2(36.0, 36.0));
            paint_cover_w(ui, env, &t.thumbnails, cover, 4, SMALL_THUMB_WIDTH);
            let tx = cover.max.x + 8.0;
            // Boutons au survol, de droite à gauche : « × » (pas sur le titre en cours, pour
            // ne pas couper le son par erreur), flèche bas, flèche haut.
            let mut right = rect.max.x - 4.0;
            let mut slot = || {
                right -= 26.0;
                right + 13.0
            };
            let x_center = if !playing { Some(slot()) } else { None };
            let down_center = slot();
            let up_center = slot();
            let w = if row_hovered { right - tx - 2.0 } else { rect.max.x - tx - 4.0 };
            let show_buttons = row_hovered && dragging.is_none();
            if show_buttons {
                let cy = rect.center().y;
                if arrow_button(ui, resp.id.with("up"), pos2(up_center, cy), true, i > 0, "Monter") {
                    actions.push(Action::MoveInQueue(i, i - 1));
                }
                if arrow_button(ui, resp.id.with("down"), pos2(down_center, cy), false, i + 1 < len, "Descendre") {
                    actions.push(Action::MoveInQueue(i, i + 1));
                }
            }
            if let Some(xc) = x_center {
                let xr = Rect::from_center_size(pos2(xc, rect.center().y), vec2(24.0, 24.0));
                let xresp = ui.interact(xr, resp.id.with("remove"), Sense::click());
                if show_buttons {
                    if xresp.hovered() {
                        ui.painter().rect_filled(xr, 12.0, Color32::from_gray(60));
                    }
                    let c = xr.center();
                    let col = if xresp.hovered() { Color32::WHITE } else { TEXT_DIM };
                    let s = egui::Stroke::new(1.6, col);
                    ui.painter().line_segment([c + vec2(-4.0, -4.0), c + vec2(4.0, 4.0)], s);
                    ui.painter().line_segment([c + vec2(-4.0, 4.0), c + vec2(4.0, -4.0)], s);
                    xresp.clone().on_hover_text("Retirer de la file");
                }
                if xresp.clicked() {
                    actions.push(Action::RemoveFromQueue(i));
                    continue;
                }
            }
            let color = if playing { ACCENT } else { Color32::WHITE };
            paint_text(ui, pos2(tx, rect.min.y + 6.0), &t.title, FontId::proportional(13.5), color, w);
            artist_links(ui, resp.id.with("artists"), actions, pos2(tx, rect.min.y + 24.0), &t.artists, FontId::proportional(12.0), TEXT_DIM, w);
            if resp.double_clicked() {
                actions.push(Action::PlayQueue(st.queue.clone(), i));
            }
            let logged_in = env.logged_in;
            resp.context_menu(|ui| {
                if i > 0 && ui.button("Monter").clicked() {
                    actions.push(Action::MoveInQueue(i, i - 1));
                    ui.close();
                }
                if i + 1 < len && ui.button("Descendre").clicked() {
                    actions.push(Action::MoveInQueue(i, i + 1));
                    ui.close();
                }
                if let Some(cur) = st.index {
                    let to = queue_play_next_target(i, cur);
                    if !playing && to != i && ui.button("Placer juste après le titre en cours").clicked() {
                        actions.push(Action::MoveInQueue(i, to));
                        ui.close();
                    }
                }
                if !playing && ui.button("Retirer de la file").clicked() {
                    actions.push(Action::RemoveFromQueue(i));
                    ui.close();
                }
                ui.separator();
                track_menu(ui, t, actions, logged_in)
            });
        }
        if released {
            if let (Some(from), Some(to)) = (dragging, drop_target) {
                actions.push(Action::MoveInQueue(from, to));
            }
        }
    });
    if released {
        dragging = None;
    }
    ui.data_mut(|d| match dragging {
        Some(i) => {
            d.insert_temp(drag_id, i);
        }
        None => {
            d.remove::<usize>(drag_id);
        }
    });
}

#[cfg(test)]
mod queue_tests {
    use super::*;

    #[test]
    fn scroll_offset_shows_rows_above() {
        assert_eq!(queue_scroll_offset(0, 2), 0.0);
        assert_eq!(queue_scroll_offset(1, 2), 0.0);
        assert_eq!(queue_scroll_offset(10, 2), 8.0 * QUEUE_ROW_H);
    }

    #[test]
    fn play_next_target_lands_after_current() {
        // Simule Queue::move_track (retrait puis insertion) et vérifie la position finale.
        let place = |from: usize, cur: usize| {
            let mut v: Vec<usize> = (0..6).collect();
            let to = queue_play_next_target(from, cur);
            let x = v.remove(from);
            v.insert(to, x);
            let cur_pos = v.iter().position(|&e| e == cur).unwrap();
            v[cur_pos + 1] == from
        };
        assert!(place(5, 2));
        assert!(place(0, 2));
        assert!(place(4, 3));
    }
}

// ---------------------------------------------------------------- barre de lecture

/// Hauteur du panneau du bas (voir `ui/mod.rs`).
pub const PLAYER_BAR_H: f32 = 92.0;

pub fn player_bar(
    ui: &mut Ui,
    env: &mut Env,
    actions: &mut Vec<Action>,
    st: &PlayerState,
    drag: &mut Option<f64>,
    queue_open: bool,
    lyrics_open: bool,
) {
    // Hauteur utile du panneau : chaque colonne est centrée verticalement dedans.
    let h = ui.available_height();
    let pad = |content: f32| ((h - content) / 2.0).max(6.0);
    // Filet en haut et halo de la pochette en cours, à gauche.
    // Léger assombrissement en fondu vers le bas : la barre se détache sans bord net.
    let full = ui.clip_rect();
    vertical_gradient(ui.painter(), full, Color32::TRANSPARENT, Color32::from_black_alpha(110));
    ui.columns(3, |cols| {
        // Gauche : pochette + titre + cœur.
        cols[0].vertical(|ui| {
            ui.add_space(pad(60.0));
            ui.horizontal(|ui| {
                let (rect, cover_resp) = ui.allocate_exact_size(vec2(60.0, 60.0), Sense::click());
                match &st.current {
                    Some(t) => {
                        let shadow = egui::epaint::Shadow { offset: [0, 3], blur: 10, spread: 0, color: Color32::from_black_alpha(120) };
                        ui.painter().add(shadow.as_shape(rect, egui::CornerRadius::same(8)));
                        paint_cover_w(ui, env, &t.thumbnails, rect, 8, COVER_MAX_WIDTH);
                        let logged_in = env.logged_in;
                        cover_resp.context_menu(|ui| track_menu(ui, t, actions, logged_in));
                        ui.add_space(4.0);
                        ui.vertical(|ui| {
                            ui.add_space(11.0);
                            let w = (ui.available_width() - 36.0).max(40.0);
                            let (r, title_resp) = ui.allocate_exact_size(vec2(w, 40.0), Sense::click());
                            title_resp.context_menu(|ui| track_menu(ui, t, actions, logged_in));
                            paint_text(ui, r.min, &t.title, FontId::proportional(15.0), Color32::WHITE, w);
                            artist_links(ui, ui.make_persistent_id("bar_artists"), actions, r.min + vec2(0.0, 21.0), &t.artists, FontId::proportional(12.5), TEXT_DIM, w);
                            // Cœur à droite du texte.
                            // Cœur juste après le texte le plus long (titre ou artistes), pas en bout de colonne.
                            let text_w = |s: &str, size: f32| {
                                ui.painter().layout_no_wrap(clean(ui, s).into_owned(), FontId::proportional(size), Color32::WHITE).size().x
                            };
                            let used = text_w(&t.title, 15.0).max(text_w(&t.artists_label(), 12.5)).min(w);
                            let heart = Rect::from_center_size(pos2(r.min.x + used + 20.0, r.min.y + 18.0), vec2(28.0, 28.0));
                            let hresp = ui.interact(heart, ui.make_persistent_id("bar_like"), Sense::click());
                            let liked = env.like_of(t) == LikeStatus::Like;
                            let col = if liked {
                                LIKE_RED
                            } else if hresp.hovered() {
                                Color32::WHITE
                            } else {
                                Color32::from_gray(150)
                            };
                            paint_heart(ui.painter(), heart.center(), 17.0, col, liked);
                            let hresp = hresp.on_hover_text(if liked { "Retirer des titres aimés" } else { "Aimer" });
                            if hresp.clicked() && env.logged_in {
                                actions.push(Action::ToggleLike(t.clone()));
                            }
                        });
                    }
                    None => {
                        paint_cover(ui, env, &[], rect, 8);
                        ui.add_space(6.0);
                        ui.label(RichText::new("Rien en lecture").color(TEXT_DIM));
                    }
                }
            });
        });

        // Centre : commandes + progression, centrées dans la hauteur du panneau.
        cols[1].vertical(|ui| {
            ui.add_space(pad(40.0 + 6.0 + 16.0));
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                let total = 2.0 * 30.0 + 2.0 * 32.0 + 40.0 + 4.0 * ui.spacing().item_spacing.x;
                ui.add_space(((ui.available_width() - total) / 2.0).max(0.0));
                let tip = if st.shuffle { "Lecture aléatoire : activée" } else { "Lecture aléatoire" };
                if mode_button(ui, true, st.shuffle, false, 30.0).on_hover_text(tip).clicked() {
                    actions.push(Action::SetShuffle(!st.shuffle));
                }
                if icon_button(ui, Icon::Prev, 32.0, false).on_hover_text("Précédent").clicked() {
                    actions.push(Action::Previous);
                }
                let icon = if st.playing { Icon::Pause } else { Icon::Play };
                let tip = if st.playing { "Pause" } else { "Lecture" };
                if icon_button(ui, icon, 40.0, true).on_hover_text(tip).clicked() {
                    actions.push(Action::PlayPause);
                }
                if icon_button(ui, Icon::Next, 32.0, false).on_hover_text("Suivant").clicked() {
                    actions.push(Action::Next);
                }
                let tip = match st.repeat {
                    RepeatMode::Off => "Répéter : désactivé",
                    RepeatMode::All => "Répéter : toute la file",
                    RepeatMode::One => "Répéter : ce titre",
                };
                let active = st.repeat != RepeatMode::Off;
                if mode_button(ui, false, active, st.repeat == RepeatMode::One, 30.0).on_hover_text(tip).clicked() {
                    actions.push(Action::SetRepeat(st.repeat.cycle()));
                }
            });
            ui.horizontal(|ui| {
                let pos = drag.unwrap_or(st.position_secs);
                ui.label(RichText::new(fmt_position(pos)).monospace().size(12.0).color(TEXT_DIM));
                let right = st
                    .duration_secs
                    .map(|d| fmt_position(d))
                    .unwrap_or_else(|| "--:--".to_string());
                let rw = 52.0;
                let bar_w = (ui.available_width() - rw).max(40.0);
                ui.allocate_ui(vec2(bar_w, 16.0), |ui| {
                    if let Some(t) = seek_bar(ui, st.position_secs, st.duration_secs, drag) {
                        actions.push(Action::Seek(t));
                    }
                });
                ui.label(RichText::new(right).monospace().size(12.0).color(TEXT_DIM));
            });
        });

        // Droite : volume (curseur + pourcentage) + file, centrés verticalement.
        let w = cols[2].available_width();
        cols[2].allocate_ui_with_layout(vec2(w, h), egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let tip = if queue_open { "Masquer la file d'attente" } else { "Afficher la file d'attente" };
            if icon_toggle(ui, NavIcon::Queue, queue_open).on_hover_text(tip).clicked() {
                actions.push(Action::ToggleQueue);
            }
            let tip = if lyrics_open { "Masquer les paroles" } else { "Afficher les paroles" };
            if icon_toggle(ui, NavIcon::Lyrics, lyrics_open).on_hover_text(tip).clicked() {
                actions.push(Action::ToggleLyrics);
            }
            ui.add_space(10.0);
            // Le volume se dessine de gauche à droite (haut-parleur puis rail).
            ui.allocate_ui_with_layout(vec2(130.0, h), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if let Some(v) = volume_control(ui, st.volume, 96.0) {
                    actions.push(Action::Volume(v));
                }
            });
        });
    });
}

/// Durée totale lisible d'une liste (ex. « 12 titres · 45:10 »).
pub fn tracks_summary(tracks: &[Track]) -> String {
    let total: u64 = tracks.iter().filter_map(|t| t.duration_secs).map(u64::from).sum();
    if total > 0 {
        format!("{} titres · {}", tracks.len(), fmt_duration(total))
    } else {
        format!("{} titres", tracks.len())
    }
}
