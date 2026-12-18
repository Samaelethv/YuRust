//! Page « Statistiques » : écoutes de cet appareil et de l'historique du compte Google
//! (calcul dans `ytm_core::stats`, hors du thread de rendu).

use eframe::egui::{self, pos2, vec2, Align2, Color32, CornerRadius, FontId, Rect, RichText, Sense, Stroke, Ui};

use super::screens::{chip, heading, section_title};
use super::widgets::{paint_cover, Env, ACCENT, ACCENT_HOVER, SURFACE, SURFACE_HI, TEXT_DIM};
use super::{Action, Page};
use crate::model::Thumbnail;
use crate::stats::{format_duration, Period, StatsReport};

/// État de la synchronisation avec l'historique du compte.
#[derive(Clone, Debug, PartialEq)]
pub enum SyncStatus {
    Idle,
    Running,
    Done(usize),
    Failed,
}

pub struct StatsState {
    pub period: Period,
    pub report: Option<StatsReport>,
    pub sync: SyncStatus,
}

impl StatsState {
    pub fn new() -> StatsState {
        StatsState { period: Period::Month, report: None, sync: SyncStatus::Idle }
    }
}

/// Décalage de l'heure locale sur UTC, en secondes (heure d'été comprise).
pub fn local_offset() -> i64 {
    #[cfg(windows)]
    {
        use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
        let mut tz = TIME_ZONE_INFORMATION::default();
        // SAFETY : `tz` est une structure valide, remplie par l'appel.
        let id = unsafe { GetTimeZoneInformation(&mut tz) };
        let mut bias = tz.Bias as i64;
        match id {
            2 => bias += tz.DaylightBias as i64, // TIME_ZONE_ID_DAYLIGHT
            1 => bias += tz.StandardBias as i64, // TIME_ZONE_ID_STANDARD
            _ => {}
        }
        -bias * 60
    }
    #[cfg(not(windows))]
    {
        0
    }
}

pub fn now_unix() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

pub fn stats_page(ui: &mut Ui, env: &mut Env, actions: &mut Vec<Action>, st: &StatsState) {
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        heading(ui, "Statistiques");
        ui.add_space(-6.0);
        ui.horizontal(|ui| {
            let (text, busy) = match (&st.sync, env.logged_in) {
                (SyncStatus::Running, _) => ("Synchronisation…".to_string(), true),
                (_, false) => ("Connecte-toi pour ajouter les écoutes de ton compte Google.".to_string(), false),
                (SyncStatus::Done(n), _) if *n > 0 => {
                    (format!("Synchronisé avec ton compte Google · {n} écoute{} ajoutée{}", plural(*n), plural(*n)), false)
                }
                (SyncStatus::Done(_), _) => ("Synchronisé avec ton compte Google".to_string(), false),
                (SyncStatus::Failed, _) => ("Compte Google injoignable : écoutes de cet appareil seulement.".to_string(), false),
                (SyncStatus::Idle, _) => ("Cet appareil et ton compte Google".to_string(), false),
            };
            if busy {
                ui.add(egui::Spinner::new().size(14.0));
            }
            ui.label(RichText::new(text).size(13.5).color(TEXT_DIM));
            if !busy && ui.small_button("Synchroniser").clicked() {
                actions.push(Action::SyncStats);
            }
        });
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            for (p, label) in [(Period::Week, "7 jours"), (Period::Month, "30 jours"), (Period::Year, "12 mois"), (Period::All, "Tout")] {
                if chip(ui, label, st.period == p).clicked() && st.period != p {
                    actions.push(Action::StatsPeriod(p));
                }
            }
        });
        ui.add_space(18.0);

        let Some(r) = &st.report else {
            ui.add(egui::Spinner::new().size(22.0));
            return;
        };
        if r.plays == 0 {
            ui.label(
                RichText::new(if r.since.is_none() {
                    "Pas encore d'écoutes. Chaque titre écouté au moins 10 secondes compte ; une fois connecté, ton historique YouTube Music s'ajoute aussi."
                } else {
                    "Aucune écoute sur cette période."
                })
                .color(TEXT_DIM),
            );
            return;
        }

        tiles(
            ui,
            &[
                (format_duration(r.total_secs), "Temps d'écoute"),
                (r.plays.to_string(), "Écoutes"),
                (r.unique_tracks.to_string(), "Titres différents"),
                (r.unique_artists.to_string(), "Artistes différents"),
            ],
        );
        ui.add_space(22.0);

        section_title(
            ui,
            if matches!(st.period, Period::Week | Period::Month) { "Temps d'écoute par jour" } else { "Temps d'écoute par mois" },
        );
        ui.add_space(10.0);
        let buckets: Vec<(String, String, u64, u32)> =
            r.timeline.iter().map(|b| (b.label.clone(), b.detail.clone(), b.secs, b.plays)).collect();
        bar_chart(ui, "timeline", &buckets, 190.0);
        if r.account_share > 0.0 {
            ui.add_space(6.0);
            ui.label(
                RichText::new(format!(
                    "{} % des écoutes viennent de l'historique de ton compte Google (autres appareils, appli officielle) : leur date est approximative et leur durée est celle du titre.",
                    (r.account_share * 100.0).round() as u32
                ))
                .size(12.5)
                .color(TEXT_DIM),
            );
        }
        ui.add_space(26.0);

        ui.columns(2, |cols| {
            section_title(&mut cols[0], "Top artistes");
            cols[0].add_space(8.0);
            for (i, a) in r.top_artists.iter().enumerate() {
                let sub = plays_label(a.plays, a.secs);
                if rank_row(&mut cols[0], env, i + 1, &a.thumbnails, true, &a.artist.name, &sub).clicked() {
                    actions.push(Action::OpenArtist(a.artist.clone()));
                }
            }
            section_title(&mut cols[1], "Top titres");
            cols[1].add_space(8.0);
            let queue: Vec<_> = r.top_tracks.iter().map(|t| t.track.clone()).collect();
            for (i, t) in r.top_tracks.iter().enumerate() {
                let sub = format!("{} · {}", t.track.artists_label(), plays_label(t.plays, t.secs));
                if rank_row(&mut cols[1], env, i + 1, &t.track.thumbnails, false, &t.track.title, &sub).clicked() {
                    actions.push(Action::PlayQueue(queue.clone(), i));
                }
            }
        });
        ui.add_space(26.0);

        let hours_known = r.by_hour.iter().any(|&s| s > 0);
        ui.columns(2, |cols| {
            if !r.top_albums.is_empty() {
                section_title(&mut cols[0], "Top albums");
                cols[0].add_space(8.0);
                for (i, a) in r.top_albums.iter().enumerate() {
                    let sub = format!("{} · {}", a.artist, plays_label(a.plays, a.secs));
                    let resp = rank_row(&mut cols[0], env, i + 1, &a.thumbnails, false, &a.album.name, &sub);
                    if resp.clicked() {
                        if let Some(id) = &a.album.browse_id {
                            actions.push(Action::Navigate(Page::Album(id.clone())));
                        }
                    }
                }
            }
            if hours_known {
                section_title(&mut cols[1], "Moments d'écoute");
                cols[1].add_space(10.0);
                let hours: Vec<(String, String, u64, u32)> = (0..24)
                    .map(|h| (format!("{h}"), format!("{h} h – {} h", (h + 1) % 24), r.by_hour[h], 0))
                    .collect();
                bar_chart(&mut cols[1], "hours", &hours, 150.0);
                cols[1].add_space(4.0);
                cols[1].label(RichText::new("Écoutes de cet appareil, selon l'heure de la journée.").size(12.5).color(TEXT_DIM));
            }
        });
        ui.add_space(24.0);
    });
}

fn plural(n: usize) -> &'static str {
    if n > 1 { "s" } else { "" }
}

fn plays_label(plays: u32, secs: u64) -> String {
    format!("{plays} écoute{} · {}", if plays > 1 { "s" } else { "" }, format_duration(secs))
}

/// Rangée de tuiles « chiffre clé ».
fn tiles(ui: &mut Ui, items: &[(String, &str)]) {
    let gap = 12.0;
    let n = items.len() as f32;
    let w = ((ui.available_width() - gap * (n - 1.0)) / n).max(120.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for (value, label) in items {
            let (rect, _) = ui.allocate_exact_size(vec2(w, 86.0), Sense::hover());
            let p = ui.painter();
            p.rect_filled(rect, 12.0, SURFACE);
            p.text(pos2(rect.min.x + 18.0, rect.min.y + 34.0), Align2::LEFT_CENTER, value, FontId::proportional(26.0), Color32::WHITE);
            p.text(pos2(rect.min.x + 18.0, rect.min.y + 64.0), Align2::LEFT_CENTER, *label, FontId::proportional(13.0), TEXT_DIM);
        }
    });
}

/// Pas « rond » pour l'axe des durées (secondes).
fn nice_step(max_secs: u64) -> u64 {
    const STEPS: [u64; 12] = [60, 120, 300, 600, 900, 1800, 3600, 7200, 10_800, 18_000, 36_000, 72_000];
    let target = max_secs / 3;
    *STEPS.iter().find(|&&s| s >= target).unwrap_or(&((target / 72_000 + 1) * 72_000))
}

/// Histogramme à une série (couleur d'accent), grille discrète et infobulle au survol.
/// `buckets` : (étiquette courte, étiquette complète, secondes, écoutes).
fn bar_chart(ui: &mut Ui, id: &str, buckets: &[(String, String, u64, u32)], height: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let p = ui.painter().clone();
    let axis_w = 46.0;
    let label_h = 20.0;
    let plot = Rect::from_min_max(pos2(rect.min.x + axis_w, rect.min.y + 6.0), pos2(rect.max.x, rect.max.y - label_h));
    let max = buckets.iter().map(|b| b.2).max().unwrap_or(0).max(60);
    let step = nice_step(max);
    let top = max.div_ceil(step) * step;
    let y_of = |secs: u64| plot.max.y - plot.height() * (secs as f32 / top as f32);

    // Grille et axe (discrets).
    let grid = Color32::from_rgba_premultiplied(14, 14, 14, 14);
    let mut v = 0;
    while v <= top {
        let y = y_of(v);
        p.line_segment([pos2(plot.min.x, y), pos2(plot.max.x, y)], Stroke::new(1.0, grid));
        let label = if v == 0 { "0".to_string() } else { format_duration(v).replace(" 00", "") };
        p.text(pos2(plot.min.x - 8.0, y), Align2::RIGHT_CENTER, label, FontId::proportional(11.0), TEXT_DIM);
        v += step;
    }

    let n = buckets.len().max(1) as f32;
    let slot = plot.width() / n;
    let bar_w = (slot - 2.0).clamp(2.0, 30.0).min(slot * 0.72).max((slot - 2.0).min(4.0));
    let every = ((n * 34.0) / plot.width()).ceil().max(1.0) as usize;
    let pointer = ui.ctx().pointer_hover_pos();
    let mut hovered: Option<(usize, Rect)> = None;
    for (i, (label, _, secs, _)) in buckets.iter().enumerate() {
        let cx = plot.min.x + slot * (i as f32 + 0.5);
        let column = Rect::from_min_max(pos2(cx - slot / 2.0, plot.min.y), pos2(cx + slot / 2.0, plot.max.y + label_h));
        let is_hover = pointer.is_some_and(|q| column.contains(q)) && ui.rect_contains_pointer(rect);
        if *secs > 0 {
            let y = y_of(*secs).min(plot.max.y - 2.0);
            let bar = Rect::from_min_max(pos2(cx - bar_w / 2.0, y), pos2(cx + bar_w / 2.0, plot.max.y));
            let r = (bar_w / 2.0).min(4.0) as u8;
            let radius = CornerRadius { nw: r, ne: r, sw: 0, se: 0 };
            p.rect_filled(bar, radius, if is_hover { ACCENT_HOVER } else { ACCENT });
        }
        if is_hover {
            hovered = Some((i, column));
        }
        if i % every == 0 || is_hover {
            p.text(
                pos2(cx, plot.max.y + 11.0),
                Align2::CENTER_CENTER,
                label,
                FontId::proportional(11.0),
                if is_hover { Color32::WHITE } else { TEXT_DIM },
            );
        }
    }

    if let Some((i, column)) = hovered {
        let (_, detail, secs, plays) = &buckets[i];
        let mut text = format!("{detail}\n{}", format_duration(*secs));
        if *plays > 0 {
            text.push_str(&format!(" · {plays} écoute{}", if *plays > 1 { "s" } else { "" }));
        }
        let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::new(("stats-tip", id)));
        let tp = ui.ctx().layer_painter(layer);
        let galley = tp.layout(text, FontId::proportional(12.5), Color32::WHITE, 220.0);
        let size = galley.size() + vec2(20.0, 14.0);
        let mut x = column.center().x - size.x / 2.0;
        x = x.clamp(rect.min.x, rect.max.x - size.x);
        let y = (y_of(*secs) - size.y - 8.0).max(rect.min.y - size.y);
        let bg = Rect::from_min_size(pos2(x, y), size);
        tp.rect_filled(bg, 8.0, Color32::from_rgb(34, 34, 38));
        tp.rect_stroke(bg, 8.0, Stroke::new(1.0, Color32::from_gray(60)), egui::StrokeKind::Inside);
        tp.galley(bg.min + vec2(10.0, 7.0), galley, Color32::WHITE);
        // Repère vertical discret sous l'infobulle.
        p.line_segment(
            [pos2(column.center().x, plot.min.y), pos2(column.center().x, plot.max.y)],
            Stroke::new(1.0, Color32::from_rgba_premultiplied(30, 30, 30, 30)),
        );
    }
}

/// Ligne de classement : rang, pochette (ronde pour un artiste), titre et sous-titre.
fn rank_row(ui: &mut Ui, env: &mut Env, rank: usize, thumbs: &[Thumbnail], round: bool, title: &str, sub: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, 8.0, SURFACE_HI);
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let p = ui.painter().clone();
    p.text(pos2(rect.min.x + 16.0, rect.center().y), Align2::CENTER_CENTER, rank.to_string(), FontId::proportional(14.0), TEXT_DIM);
    let cover = Rect::from_min_size(pos2(rect.min.x + 34.0, rect.center().y - 20.0), vec2(40.0, 40.0));
    paint_cover(ui, env, thumbs, cover, if round { 20 } else { 6 });
    let text_x = cover.max.x + 12.0;
    let clip = Rect::from_min_max(pos2(text_x, rect.min.y), pos2(rect.max.x - 8.0, rect.max.y));
    let t = p.layout_no_wrap(title.to_string(), FontId::proportional(14.5), Color32::WHITE);
    let s = p.layout_no_wrap(sub.to_string(), FontId::proportional(12.5), TEXT_DIM);
    p.with_clip_rect(clip).galley(pos2(text_x, rect.center().y - 18.0), t, Color32::WHITE);
    p.with_clip_rect(clip).galley(pos2(text_x, rect.center().y + 2.0), s, TEXT_DIM);
    resp
}

