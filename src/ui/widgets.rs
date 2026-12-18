//! Widgets réutilisables : icônes dessinées, pochettes, cartes, lignes de titres, barre de progression.

use std::collections::HashMap;

use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Response, Sense, Stroke, Ui, Vec2,
};

use super::images::ImageStore;
use super::downloads::{local_cover_key, paint_status, status_of};
use super::util::{fmt_duration, thumb_url};
use super::Action;
use crate::model::{ArtistRef, LikeStatus, PlaylistId, Thumbnail, Track, VideoId};
use crate::offline::DownloadStatus;

pub const ACCENT: Color32 = Color32::from_rgb(255, 99, 91);
pub const ACCENT_HOVER: Color32 = Color32::from_rgb(255, 128, 120);
pub const TEXT_DIM: Color32 = Color32::from_gray(158);
/// Fond de la zone centrale.
pub const BG: Color32 = Color32::from_rgb(15, 15, 18);
/// Surfaces (boutons, cartes survolées).
/// Blanc translucide : la teinte du fond reste visible dessous, sans cassure de couleur.
pub const SURFACE: Color32 = Color32::from_rgba_premultiplied(20, 20, 20, 20);
pub const SURFACE_HI: Color32 = Color32::from_rgba_premultiplied(36, 36, 36, 36);
/// Filets de séparation.
pub const HAIRLINE: Color32 = Color32::from_rgba_premultiplied(18, 18, 18, 18);
/// Opacité de la teinte de pochette en haut de la fenêtre.
pub const AMBIENT_TOP: f32 = 0.45;
/// Marge intérieure d'une carte (fond visible au survol).
pub const CARD_PAD: f32 = 8.0;
pub const COVER_MAX_WIDTH: u32 = 226;
pub const ROW_H: f32 = 52.0;
/// Côté de la miniature d'une ligne de titre.
pub const ROW_THUMB: f32 = 40.0;
/// Largeur de vignette demandée pour les petites miniatures (lignes, file).
pub const SMALL_THUMB_WIDTH: u32 = 130;
pub const LIKE_RED: Color32 = Color32::from_rgb(235, 55, 70);
pub const CARD_W: f32 = 150.0;

/// Contexte de dessin partagé : pochettes, états « aimé » locaux, titre courant.
pub struct Env<'a> {
    pub images: &'a mut ImageStore,
    pub likes: &'a HashMap<VideoId, LikeStatus>,
    pub current: Option<&'a VideoId>,
    /// Une session Google est chargée (actions de bibliothèque disponibles).
    pub logged_in: bool,
    /// Le réseau est disponible (sinon les pochettes des titres téléchargés viennent du disque).
    pub online: bool,
}

impl Env<'_> {
    pub fn like_of(&self, t: &Track) -> LikeStatus {
        self.likes.get(&t.video_id).copied().unwrap_or(t.like_status)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Icon {
    Play,
    Pause,
    Next,
    Prev,
}

/// Bouton rond avec une icône dessinée au painter (pas de dépendance aux polices).
pub fn icon_button(ui: &mut Ui, icon: Icon, size: f32, filled: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    let hovered = resp.hovered();
    let p = ui.painter();
    let c = rect.center();
    let fg;
    if filled {
        let bg = if hovered { Color32::WHITE } else { Color32::from_gray(225) };
        p.circle_filled(c, size / 2.0, bg);
        fg = Color32::BLACK;
    } else {
        fg = if hovered { Color32::WHITE } else { Color32::from_gray(190) };
    }
    let u = size * if filled { 0.17 } else { 0.22 };
    let tri = |p: &egui::Painter, x: f32, dir: f32| {
        p.add(egui::Shape::convex_polygon(
            vec![
                pos2(x - dir * u, c.y - u * 1.3),
                pos2(x - dir * u, c.y + u * 1.3),
                pos2(x + dir * u * 1.1, c.y),
            ],
            fg,
            Stroke::NONE,
        ));
    };
    match icon {
        Icon::Play => tri(p, c.x + u * 0.2, 1.0),
        Icon::Pause => {
            for dx in [-u * 0.65, u * 0.65] {
                p.rect_filled(
                    Rect::from_center_size(pos2(c.x + dx, c.y), vec2(u * 0.8, u * 2.6)),
                    1.0,
                    fg,
                );
            }
        }
        Icon::Next => {
            tri(p, c.x - u * 0.4, 1.0);
            p.rect_filled(
                Rect::from_center_size(pos2(c.x + u * 1.2, c.y), vec2(u * 0.5, u * 2.6)),
                1.0,
                fg,
            );
        }
        Icon::Prev => {
            tri(p, c.x + u * 0.4, -1.0);
            p.rect_filled(
                Rect::from_center_size(pos2(c.x - u * 1.2, c.y), vec2(u * 0.5, u * 2.6)),
                1.0,
                fg,
            );
        }
    }
    resp
}

/// Bouton de mode du lecteur (aléatoire, répétition), dessiné au painter. `active` : en
/// couleur d'accent avec un point dessous ; `one` : « 1 » au centre (répéter un titre).
pub fn mode_button(ui: &mut Ui, shuffle: bool, active: bool, one: bool, size: f32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    let p = ui.painter();
    let c = rect.center() - vec2(0.0, 2.0);
    let fg = if active {
        ACCENT
    } else if resp.hovered() {
        Color32::WHITE
    } else {
        Color32::from_gray(150)
    };
    let s = Stroke::new(1.8, fg);
    let u = size * 0.24;
    let head = |p: &egui::Painter, tip: Pos2, dir: Vec2| {
        let n = vec2(-dir.y, dir.x);
        let a = u * 0.55;
        p.add(egui::Shape::convex_polygon(vec![tip, tip - dir * a + n * a * 0.7, tip - dir * a - n * a * 0.7], fg, Stroke::NONE));
    };
    if shuffle {
        let (l, r, t, b) = (c.x - u * 1.3, c.x + u * 1.3, c.y - u * 0.8, c.y + u * 0.8);
        p.line_segment([pos2(l, b), pos2(r - u * 0.3, t)], s);
        p.line_segment([pos2(l, t), pos2(r - u * 0.3, b)], s);
        head(p, pos2(r + u * 0.1, t), vec2(1.0, 0.0));
        head(p, pos2(r + u * 0.1, b), vec2(1.0, 0.0));
    } else {
        let r = Rect::from_center_size(c, vec2(u * 2.6, u * 1.7));
        p.line_segment([pos2(r.left() + u * 0.3, r.top()), pos2(r.right() - u * 0.5, r.top())], s);
        p.line_segment([pos2(r.right(), r.top() + u * 0.3), pos2(r.right(), r.bottom())], s);
        p.line_segment([pos2(r.right(), r.bottom()), pos2(r.left() + u * 0.5, r.bottom())], s);
        p.line_segment([pos2(r.left(), r.bottom() - u * 0.3), pos2(r.left(), r.top())], s);
        p.line_segment([pos2(r.left(), r.top()), pos2(r.left() + u * 0.3, r.top())], s);
        head(p, pos2(r.right() - u * 0.05, r.top()), vec2(1.0, 0.0));
        head(p, pos2(r.left() + u * 0.05, r.bottom()), vec2(-1.0, 0.0));
        if one {
            p.text(c, Align2::CENTER_CENTER, "1", FontId::proportional(size * 0.3), fg);
        }
    }
    if active {
        p.circle_filled(pos2(rect.center().x, rect.bottom() - 3.0), 1.8, fg);
    }
    resp
}

/// Icônes de la barre latérale et des boutons, dessinées au painter.
#[derive(Clone, Copy, PartialEq)]
pub enum NavIcon {
    Home,
    Search,
    Library,
    Heart,
    History,
    Stats,
    Download,
    Settings,
    Account,
    Queue,
    Lyrics,
}

/// Dessine `icon` centrée sur `c` dans une boîte d'environ 18 px.
pub fn paint_nav_icon(p: &egui::Painter, c: Pos2, icon: NavIcon, color: Color32, filled: bool) {
    let s = Stroke::new(1.7, color);
    let pt = |x: f32, y: f32| pos2(c.x + x, c.y + y);
    match icon {
        NavIcon::Home => {
            p.add(egui::Shape::line(vec![pt(-8.0, -0.5), pt(0.0, -7.5), pt(8.0, -0.5)], s));
            if filled {
                p.rect_filled(Rect::from_min_max(pt(-5.8, -2.0), pt(5.8, 7.0)), 1.5, color);
            } else {
                p.add(egui::Shape::line(vec![pt(-5.8, -2.0), pt(-5.8, 7.0), pt(5.8, 7.0), pt(5.8, -2.0)], s));
            }
        }
        NavIcon::Search => {
            p.circle_stroke(pt(-1.8, -1.8), 5.4, Stroke::new(if filled { 2.3 } else { 1.7 }, color));
            p.line_segment([pt(2.2, 2.2), pt(7.0, 7.0)], Stroke::new(2.2, color));
        }
        NavIcon::Library => {
            let w = if filled { 2.4 } else { 1.7 };
            p.line_segment([pt(-6.5, -7.0), pt(-6.5, 7.0)], Stroke::new(w, color));
            p.line_segment([pt(-2.0, -7.0), pt(-2.0, 7.0)], Stroke::new(w, color));
            p.line_segment([pt(2.0, -6.0), pt(7.0, 7.0)], Stroke::new(w, color));
        }
        NavIcon::Heart => paint_heart(p, pt(0.0, 0.5), 15.0, color, filled),
        NavIcon::History => {
            p.circle_stroke(c, 7.5, Stroke::new(if filled { 2.2 } else { 1.7 }, color));
            p.line_segment([c, pt(0.0, -4.6)], s);
            p.line_segment([c, pt(3.4, 2.2)], s);
        }
        NavIcon::Stats => {
            let w = if filled { 2.6 } else { 1.9 };
            for (x, h) in [(-5.5, 6.0), (0.0, 12.0), (5.5, 9.0)] {
                p.line_segment([pt(x, 7.0), pt(x, 7.0 - h)], Stroke::new(w, color));
            }
        }
        NavIcon::Download => {
            let s = Stroke::new(if filled { 2.3 } else { 1.7 }, color);
            p.line_segment([pt(0.0, -7.5), pt(0.0, 3.0)], s);
            p.add(egui::Shape::line(vec![pt(-4.5, -1.5), pt(0.0, 3.0), pt(4.5, -1.5)], s));
            p.line_segment([pt(-7.0, 7.0), pt(7.0, 7.0)], s);
        }
        NavIcon::Settings => {
            let w = if filled { 2.2 } else { 1.7 };
            p.circle_stroke(c, 2.8, Stroke::new(w, color));
            p.circle_stroke(c, 6.2, Stroke::new(w, color));
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::TAU / 8.0;
                let d = vec2(a.cos(), a.sin());
                p.line_segment([c + d * 6.2, c + d * 8.6], Stroke::new(2.4, color));
            }
        }
        NavIcon::Account => {
            p.circle_stroke(pt(0.0, -3.0), 3.6, s);
            let arc: Vec<Pos2> = (0..=12)
                .map(|i| {
                    let a = std::f32::consts::PI + i as f32 / 12.0 * std::f32::consts::PI;
                    pt(a.cos() * 6.5, 8.0 + a.sin() * 5.5)
                })
                .collect();
            p.add(egui::Shape::line(arc, s));
        }
        NavIcon::Queue => {
            p.add(egui::Shape::convex_polygon(vec![pt(-8.0, -7.5), pt(-8.0, -1.5), pt(-3.5, -4.5)], color, Stroke::NONE));
            p.line_segment([pt(0.0, -4.5), pt(8.0, -4.5)], s);
            p.line_segment([pt(-8.0, 1.5), pt(8.0, 1.5)], s);
            p.line_segment([pt(-8.0, 6.5), pt(8.0, 6.5)], s);
        }
        NavIcon::Lyrics => {
            // Micro : capsule, arceau, pied.
            let cap = Rect::from_center_size(pt(0.0, -3.5), vec2(7.0, 11.0));
            if filled {
                p.rect_filled(cap, 3.5, color);
            } else {
                p.rect_stroke(cap, 3.5, s, egui::StrokeKind::Middle);
            }
            let arc: Vec<Pos2> = (0..=12)
                .map(|i| {
                    let a = i as f32 / 12.0 * std::f32::consts::PI;
                    pt(a.cos() * 6.0, -2.0 + a.sin() * 6.0)
                })
                .collect();
            p.add(egui::Shape::line(arc, s));
            p.line_segment([pt(0.0, 4.0), pt(0.0, 8.0)], s);
            p.line_segment([pt(-3.5, 8.0), pt(3.5, 8.0)], s);
        }
    }
}

/// Entrée de la barre latérale : icône + libellé ; sélectionnée = fond clair et barre d'accent.
pub fn nav_item(ui: &mut Ui, icon: NavIcon, label: &str, selected: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
    let p = ui.painter();
    let hovered = resp.hovered();
    if selected {
        p.rect_filled(rect, 10.0, SURFACE_HI);
        let bar = Rect::from_center_size(pos2(rect.min.x + 1.5, rect.center().y), vec2(3.0, 18.0));
        p.rect_filled(bar, 1.5, ACCENT);
    } else if hovered {
        p.rect_filled(rect, 10.0, SURFACE);
    }
    let col = if selected || hovered { Color32::WHITE } else { Color32::from_gray(170) };
    let icon_col = if selected { ACCENT } else { col };
    paint_nav_icon(p, pos2(rect.min.x + 24.0, rect.center().y), icon, icon_col, selected);
    let font = FontId::proportional(14.5);
    p.text(pos2(rect.min.x + 46.0, rect.center().y), Align2::LEFT_CENTER, label, font, col);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// En-tête de la barre latérale : pastille rouge avec un triangle de lecture et le nom.
pub fn brand(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
    let id = egui::Id::new("brand-logo");
    let tex = ui.ctx().data(|d| d.get_temp::<egui::TextureHandle>(id)).unwrap_or_else(|| {
        let px = 64;
        let image = egui::ColorImage::from_rgba_unmultiplied([px, px], &crate::controls::logo_rgba(px as u32));
        let t = ui.ctx().load_texture("brand-logo", image, egui::TextureOptions::LINEAR);
        ui.ctx().data_mut(|d| d.insert_temp(id, t.clone()));
        t
    });
    let logo = Rect::from_center_size(pos2(rect.min.x + 22.0, rect.center().y), vec2(30.0, 30.0));
    ui.painter().image(tex.id(), logo, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    ui.painter().text(pos2(rect.min.x + 46.0, rect.center().y), Align2::LEFT_CENTER, "YuRust", FontId::proportional(19.0), Color32::WHITE);
}

/// Bouton arrondi en pilule. `primary` : fond d'accent ; `play` : triangle avant le libellé.
pub fn pill_button(ui: &mut Ui, label: &str, primary: bool, play: bool, enabled: bool) -> Response {
    let font = FontId::proportional(14.0);
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, Color32::WHITE);
    let icon_w = if play { 18.0 } else { 0.0 };
    let size = vec2(galley.size().x + icon_w + 36.0, 38.0);
    let (rect, resp) = ui.allocate_exact_size(size, if enabled { Sense::click() } else { Sense::hover() });
    let hovered = enabled && resp.hovered();
    let (bg, fg) = match (primary, hovered) {
        (true, false) => (ACCENT, Color32::from_rgb(24, 12, 12)),
        (true, true) => (ACCENT_HOVER, Color32::from_rgb(24, 12, 12)),
        (false, false) => (SURFACE, Color32::from_gray(235)),
        (false, true) => (SURFACE_HI, Color32::WHITE),
    };
    let alpha = if enabled { 1.0 } else { 0.4 };
    let p = ui.painter();
    p.rect_filled(rect, 19.0, bg.gamma_multiply(alpha));
    let mut x = rect.min.x + 18.0;
    if play {
        let cy = rect.center().y;
        p.add(egui::Shape::convex_polygon(
            vec![pos2(x, cy - 6.0), pos2(x, cy + 6.0), pos2(x + 10.0, cy)],
            fg.gamma_multiply(alpha),
            Stroke::NONE,
        ));
        x += icon_w;
    }
    p.galley(pos2(x, rect.center().y - galley.size().y / 2.0), galley, fg.gamma_multiply(alpha));
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

/// Petit bouton « Retour » avec un chevron.
pub fn back_button(ui: &mut Ui) -> Response {
    let font = FontId::proportional(13.5);
    let galley = ui.painter().layout_no_wrap("Retour".to_string(), font, Color32::WHITE);
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 40.0, 30.0), Sense::click());
    let hovered = resp.hovered();
    let p = ui.painter();
    p.rect_filled(rect, 15.0, if hovered { SURFACE_HI } else { SURFACE });
    let fg = if hovered { Color32::WHITE } else { Color32::from_gray(215) };
    let c = pos2(rect.min.x + 16.0, rect.center().y);
    p.add(egui::Shape::line(vec![c + vec2(3.0, -5.0), c + vec2(-2.0, 0.0), c + vec2(3.0, 5.0)], Stroke::new(1.8, fg)));
    p.galley(pos2(rect.min.x + 26.0, rect.center().y - galley.size().y / 2.0), galley, fg);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Bouton carré à icône (file, paroles) ; `open` = panneau correspondant ouvert.
pub fn icon_toggle(ui: &mut Ui, icon: NavIcon, open: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::click());
    let hovered = resp.hovered();
    let p = ui.painter();
    if open || hovered {
        p.rect_filled(rect, 10.0, if open { SURFACE_HI } else { SURFACE });
    }
    let col = if open {
        ACCENT
    } else if hovered {
        Color32::WHITE
    } else {
        Color32::from_gray(185)
    };
    paint_nav_icon(p, rect.center(), icon, col, false);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Dégradé vertical adouci (courbe en S) de `top` (en haut) à `bottom` (en bas) dans `rect` :
/// pas de cassure visible au début ni à la fin du fondu.
pub fn vertical_gradient(p: &egui::Painter, rect: Rect, top: Color32, bottom: Color32) {
    const STEPS: u32 = 16;
    let mut mesh = egui::Mesh::default();
    for i in 0..=STEPS {
        let x = i as f32 / STEPS as f32;
        let t = x * x * (3.0 - 2.0 * x);
        let c = top.lerp_to_gamma(bottom, t);
        let y = rect.min.y + rect.height() * x;
        mesh.colored_vertex(pos2(rect.min.x, y), c);
        mesh.colored_vertex(pos2(rect.max.x, y), c);
        if i > 0 {
            let k = 2 * i;
            mesh.add_triangle(k - 2, k - 1, k);
            mesh.add_triangle(k - 1, k, k + 1);
        }
    }
    p.add(egui::Shape::mesh(mesh));
}

/// Couleur d'ambiance d'une liste de vignettes (si la pochette est chargée).
pub fn ambient_of(env: &mut Env, thumbs: &[Thumbnail]) -> Option<Color32> {
    thumb_url(thumbs, COVER_MAX_WIDTH).and_then(|u| env.images.color(u))
}

/// Signale la couleur de pochette de la page courante (pages de détail) : le fond de toute la
/// fenêtre en prend la teinte à l'image suivante (voir `App::draw`).
pub fn page_ambient(ui: &Ui, color: Option<Color32>) {
    if let Some(c) = color {
        super::titlebar::note_ambient(ui.ctx(), c);
    }
}

/// Fond de toute la fenêtre : couleur de base puis teinte `ambient` en fondu depuis le haut.
/// Un seul dégradé pour toutes les zones : aucune cassure entre barre latérale, page et panneaux.
pub fn paint_window_background(p: &egui::Painter, screen: Rect, ambient: Option<Color32>) {
    p.rect_filled(screen, 0.0, BG);
    if let Some(c) = ambient {
        let a = |k: f32| Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (255.0 * k) as u8);
        let fade = Rect::from_min_size(screen.min, vec2(screen.width(), screen.height() * 0.7));
        vertical_gradient(p, fade, a(AMBIENT_TOP), a(0.0));
    }
}

/// Texte tronqué (« … ») sur une seule ligne, dessiné à `pos` (coin haut-gauche).
pub fn paint_text(ui: &Ui, pos: egui::Pos2, text: &str, font: FontId, color: Color32, max_w: f32) {
    if max_w < 4.0 {
        return;
    }
    let text = clean(ui, text);
    let mut job = egui::text::LayoutJob::simple_singleline(text.into_owned(), font, color);
    job.wrap = egui::text::TextWrapping { max_width: max_w, max_rows: 1, break_anywhere: true, ..Default::default() };
    let galley = ui.painter().layout_job(job);
    ui.painter().galley(pos, galley, color);
}

/// Texte sans les caractères que les polices embarquées ne savent pas dessiner
/// (emoji, symboles) : évite les carrés « tofu » et les avertissements « No font has ».
pub fn clean<'a>(ui: &Ui, s: &'a str) -> std::borrow::Cow<'a, str> {
    let _ = ui;
    if s.chars().all(drawable) {
        return std::borrow::Cow::Borrowed(s);
    }
    let out: String = s.chars().filter(|c| drawable(*c)).collect();
    std::borrow::Cow::Owned(out.trim().to_string())
}

/// Caractères couverts par les polices par défaut d'egui (latin, grec, cyrillique,
/// ponctuation courante). Tester `has_glyph` journaliserait « No font has » lui-même.
fn drawable(c: char) -> bool {
    let u = c as u32;
    u < 0x250
        || (0x370..=0x52F).contains(&u)
        || (0x1E00..=0x1EFF).contains(&u)
        || (0x2010..=0x2027).contains(&u)
        || (0x2030..=0x205E).contains(&u)
        || u == 0x20AC
        || u == 0x2122
}

/// Zone UV qui recadre l'image au centre pour remplir `dst` sans la déformer
/// (équivalent CSS `object-fit: cover`) — ex. vignette vidéo 16:9 dans une carte carrée.
pub fn cover_uv(src: egui::Vec2, dst: egui::Vec2) -> Rect {
    let full = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    if src.x <= 0.0 || src.y <= 0.0 || dst.x <= 0.0 || dst.y <= 0.0 {
        return full;
    }
    let (sa, da) = (src.x / src.y, dst.x / dst.y);
    if sa > da {
        // Image plus large : on coupe à gauche et à droite.
        let w = da / sa;
        Rect::from_min_max(pos2((1.0 - w) / 2.0, 0.0), pos2((1.0 + w) / 2.0, 1.0))
    } else {
        let h = sa / da;
        Rect::from_min_max(pos2(0.0, (1.0 - h) / 2.0), pos2(1.0, (1.0 + h) / 2.0))
    }
}

/// Dessine une pochette (ou un placeholder) dans `rect`.
pub fn paint_cover(ui: &Ui, env: &mut Env, thumbs: &[Thumbnail], rect: Rect, radius: u8) {
    paint_cover_w(ui, env, thumbs, rect, radius, COVER_MAX_WIDTH);
}

/// Comme [`paint_cover`], avec la largeur de vignette maximale à télécharger.
pub fn paint_cover_w(ui: &Ui, env: &mut Env, thumbs: &[Thumbnail], rect: Rect, radius: u8, max_w: u32) {
    paint_cover_key(ui, env, thumb_url(thumbs, max_w), rect, radius);
}

/// Dessine la pochette désignée par une clé d'image (URL ou `local:<fichier>`), ou un placeholder.
pub fn paint_cover_key(ui: &Ui, env: &mut Env, key: Option<&str>, rect: Rect, radius: u8) {
    let rounding = CornerRadius::same(radius);
    match key.and_then(|u| env.images.get(u)) {
        Some(tex) => {
            egui::Image::new((tex.id(), rect.size()))
                .uv(cover_uv(tex.size_vec2(), rect.size()))
                .corner_radius(rounding)
                .paint_at(ui, rect);
        }
        None => {
            ui.painter().rect_filled(rect, rounding, Color32::from_gray(38));
            let c = rect.center();
            let u = (rect.height() * 0.12).max(2.0);
            let col = Color32::from_gray(80);
            ui.painter().circle_filled(pos2(c.x - u, c.y + u * 1.6), u * 1.2, col);
            ui.painter().rect_filled(
                Rect::from_min_max(pos2(c.x - u + u * 0.9, c.y - u * 2.2), pos2(c.x - u + u * 1.5, c.y + u * 1.6)),
                0.0,
                col,
            );
        }
    }
}

/// Noms d'artistes cliquables à `pos` (coin haut-gauche), séparés par « , ». Chaque nom est un
/// lien : survol = souligné + curseur main, clic = `Action::OpenArtist`. Le texte est tronqué
/// à `max_w`. Renvoie la largeur occupée. `id` distingue les liens de plusieurs lignes.
#[allow(clippy::too_many_arguments)]
pub fn artist_links(
    ui: &mut Ui,
    id: egui::Id,
    actions: &mut Vec<Action>,
    pos: egui::Pos2,
    artists: &[ArtistRef],
    font: FontId,
    color: Color32,
    max_w: f32,
) -> f32 {
    let mut x = 0.0f32;
    for (i, a) in artists.iter().enumerate() {
        let name = clean(ui, &a.name).into_owned();
        if name.is_empty() {
            continue;
        }
        if i > 0 {
            let sep = ui.painter().layout_no_wrap(", ".to_string(), font.clone(), color);
            if x + sep.size().x >= max_w {
                break;
            }
            ui.painter().galley(pos2(pos.x + x, pos.y), sep.clone(), color);
            x += sep.size().x;
        }
        let room = max_w - x;
        if room < 8.0 {
            break;
        }
        let mut job = egui::text::LayoutJob::simple_singleline(name, font.clone(), color);
        job.wrap = egui::text::TextWrapping { max_width: room, max_rows: 1, break_anywhere: true, ..Default::default() };
        let galley = ui.painter().layout_job(job);
        let rect = Rect::from_min_size(pos2(pos.x + x, pos.y), galley.size());
        let resp = ui.interact(rect, id.with(("artist", i)), Sense::click());
        let hovered = resp.hovered();
        let col = if hovered { Color32::WHITE } else { color };
        let w = galley.size().x;
        ui.painter().galley(rect.min, galley, col);
        if hovered {
            let y = rect.max.y - 1.0;
            ui.painter().line_segment([pos2(rect.min.x, y), pos2(rect.max.x, y)], Stroke::new(1.0, col));
        }
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            actions.push(Action::OpenArtist(a.clone()));
        }
        x += w;
        if x >= max_w - 1.0 {
            break;
        }
    }
    x
}

/// Sous-titre d'une carte.
pub enum CardSub<'a> {
    Text(&'a str),
    /// Artistes cliquables suivis d'un suffixe (« · 2019 »).
    Artists(&'a [ArtistRef], &'a str, &'a mut Vec<Action>),
}

/// Carte (pochette + titre + sous-titre). `round` : pochette circulaire (artistes).
pub fn card(
    ui: &mut Ui,
    env: &mut Env,
    thumbs: &[Thumbnail],
    title: &str,
    subtitle: &str,
    round: bool,
) -> Response {
    card_with(ui, env, thumbs, title, CardSub::Text(subtitle), round)
}

/// Comme [`card`], avec un sous-titre qui peut contenir des liens d'artistes.
/// Zone de la pochette dans le rectangle d'une carte.
pub fn card_cover(rect: Rect) -> Rect {
    Rect::from_min_size(rect.min + vec2(CARD_PAD, CARD_PAD), vec2(CARD_W, CARD_W))
}

pub fn card_with(ui: &mut Ui, env: &mut Env, thumbs: &[Thumbnail], title: &str, sub: CardSub, round: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(CARD_W + 2.0 * CARD_PAD, CARD_W + 2.0 * CARD_PAD + 46.0), Sense::click());
    let cover = card_cover(rect);
    let radius = if round { (CARD_W / 2.0) as u8 } else { 8 };
    let hovered = resp.contains_pointer();
    if hovered {
        ui.painter().rect_filled(rect, 12.0, SURFACE);
    }
    if !round {
        let shadow = egui::epaint::Shadow { offset: [0, 4], blur: 14, spread: 0, color: Color32::from_black_alpha(90) };
        ui.painter().add(shadow.as_shape(cover, CornerRadius::same(radius)));
    }
    paint_cover(ui, env, thumbs, cover, radius);
    if hovered && !round {
        // Bouton de lecture décoratif (le clic sur la carte lit ou ouvre déjà l'élément).
        let c = pos2(cover.max.x - 26.0, cover.max.y - 26.0);
        ui.painter().circle_filled(c + vec2(0.0, 2.0), 19.0, Color32::from_black_alpha(110));
        ui.painter().circle_filled(c, 18.0, if resp.hovered() { ACCENT_HOVER } else { ACCENT });
        ui.painter().add(egui::Shape::convex_polygon(
            vec![pos2(c.x - 4.5, c.y - 7.0), pos2(c.x - 4.5, c.y + 7.0), pos2(c.x + 7.5, c.y)],
            Color32::from_rgb(24, 12, 12),
            Stroke::NONE,
        ));
    }
    let x = cover.min.x;
    paint_text(ui, pos2(x, cover.max.y + 9.0), title, FontId::proportional(14.0), Color32::WHITE, CARD_W);
    let sub_pos = pos2(x, cover.max.y + 28.0);
    match sub {
        CardSub::Text(t) => paint_text(ui, sub_pos, t, FontId::proportional(12.0), TEXT_DIM, CARD_W),
        CardSub::Artists(artists, suffix, actions) => {
            let font = FontId::proportional(12.0);
            let used = artist_links(ui, resp.id.with("sub"), actions, sub_pos, artists, font.clone(), TEXT_DIM, CARD_W);
            if !suffix.is_empty() {
                paint_text(ui, sub_pos + vec2(used, 0.0), suffix, font, TEXT_DIM, CARD_W - used);
            }
        }
    }
    let tip = clean(ui, title).into_owned();
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip)
}

/// Bouton « ⋮ » dessiné (3 points) en haut à droite de la pochette d'une carte,
/// visible seulement quand la carte est survolée (ou son menu ouvert).
pub fn more_button(ui: &mut Ui, card: &Response) -> Response {
    let cover = card_cover(card.rect);
    let btn = Rect::from_center_size(pos2(cover.max.x - 18.0, cover.min.y + 18.0), vec2(26.0, 26.0));
    let resp = ui.interact(btn, card.id.with("more"), Sense::click());
    let visible = card.contains_pointer() || resp.hovered() || egui::Popup::is_id_open(ui.ctx(), resp.id.with("popup"));
    if visible {
        let p = ui.painter();
        p.circle_filled(btn.center(), 13.0, Color32::from_black_alpha(if resp.hovered() { 215 } else { 160 }));
        let col = if resp.hovered() { Color32::WHITE } else { Color32::from_gray(210) };
        for dy in [-5.0, 0.0, 5.0] {
            p.circle_filled(pos2(btn.center().x, btn.center().y + dy), 1.8, col);
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Entrée « Pas intéressé » d'un menu ; `true` si elle vient d'être choisie.
pub fn not_interested_entry(ui: &mut Ui) -> bool {
    if ui.button("Pas intéressé").clicked() {
        ui.close();
        return true;
    }
    false
}

/// Cœur dessiné au painter : contour (non aimé) ou plein (aimé). `size` = hauteur approximative.
pub fn paint_heart(p: &egui::Painter, c: egui::Pos2, size: f32, color: Color32, filled: bool) {
    let n = 48;
    let k = size / 34.0;
    let pts: Vec<egui::Pos2> = (0..n)
        .map(|i| {
            let t = i as f32 / n as f32 * std::f32::consts::TAU;
            let x = 16.0 * t.sin().powi(3);
            let y = 13.0 * t.cos() - 5.0 * (2.0 * t).cos() - 2.0 * (3.0 * t).cos() - (4.0 * t).cos();
            // y vers le haut dans la formule ; léger recentrage vertical.
            pos2(c.x + x * k, c.y - (y - 2.5) * k)
        })
        .collect();
    if filled {
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(c, color);
        for q in &pts {
            mesh.colored_vertex(*q, color);
        }
        for i in 0..n as u32 {
            mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n as u32);
        }
        p.add(egui::Shape::mesh(mesh));
    }
    p.add(egui::Shape::closed_line(pts, Stroke::new(if filled { 1.0 } else { 1.8 }, color)));
}

/// Menu contextuel commun aux titres.
pub fn track_menu(ui: &mut Ui, track: &Track, actions: &mut Vec<Action>, logged_in: bool) {
    if ui.button("Lire ensuite").clicked() {
        actions.push(Action::PlayNext(track.clone()));
        ui.close();
    }
    if ui.button("Ajouter à la file").clicked() {
        actions.push(Action::Enqueue(track.clone()));
        ui.close();
    }
    if ui.button("Lancer la radio").clicked() {
        actions.push(Action::Radio(track.clone()));
        ui.close();
    }
    let add = ui.add_enabled(logged_in, egui::Button::new("Ajouter à une playlist"));
    let add = if logged_in { add } else { add.on_disabled_hover_text("Connexion requise") };
    if add.clicked() {
        actions.push(Action::OpenPlaylistPicker(track.clone()));
        ui.close();
    }
    if crate::offline::downloader().is_some() {
        ui.separator();
        match status_of(&track.video_id) {
            None | Some(DownloadStatus::Échec(_)) => {
                if ui.button("Télécharger").clicked() {
                    actions.push(Action::Download(track.clone()));
                    ui.close();
                }
            }
            Some(DownloadStatus::EnFile | DownloadStatus::EnCours { .. }) => {
                if ui.button("Annuler le téléchargement").clicked() {
                    actions.push(Action::CancelDownload(track.video_id.clone()));
                    ui.close();
                }
            }
            Some(DownloadStatus::Terminé) => {
                if ui.button("Supprimer le téléchargement").clicked() {
                    actions.push(Action::RemoveDownload(track.video_id.clone()));
                    ui.close();
                }
            }
        }
    }
}

/// Coche dessinée au painter, centrée sur `c` (largeur ≈ `size`).
pub fn paint_check(p: &egui::Painter, c: egui::Pos2, size: f32, color: Color32) {
    let k = size / 14.0;
    let pts = vec![pos2(c.x - 6.0 * k, c.y), pos2(c.x - 2.0 * k, c.y + 4.5 * k), pos2(c.x + 6.5 * k, c.y - 5.0 * k)];
    p.add(egui::Shape::line(pts, Stroke::new(2.0, color)));
}

/// Signe « + » dessiné au painter, centré sur `c`.
pub fn paint_plus(p: &egui::Painter, c: egui::Pos2, size: f32, color: Color32) {
    let h = size / 2.0;
    let s = Stroke::new(2.0, color);
    p.line_segment([pos2(c.x - h, c.y), pos2(c.x + h, c.y)], s);
    p.line_segment([pos2(c.x, c.y - h), pos2(c.x, c.y + h)], s);
}

/// Une ligne de titre : n°, titre, artiste, durée, bouton like.
/// Double-clic : lit `list` à partir de `idx`.
pub fn track_row(
    ui: &mut Ui,
    env: &mut Env,
    actions: &mut Vec<Action>,
    list: &[Track],
    idx: usize,
    show_index: bool,
    remove: Option<(&PlaylistId, &str)>,
) {
    let track = &list[idx];
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
    let playing = env.current == Some(&track.video_id);
    if resp.hovered() {
        ui.painter().rect_filled(rect, 8.0, SURFACE);
    } else if playing {
        ui.painter().rect_filled(rect, 8.0, Color32::from_rgba_unmultiplied(255, 99, 91, 14));
    }
    let RowCols { x0, idx_w, thumb_w, title_w, artist_w } = RowCols::new(rect, show_index);
    let cy = rect.center().y;

    if show_index {
        if playing {
            // Petit égaliseur : trois barres d'accent.
            let c = pos2(x0 + 10.0, cy);
            for (dx, h) in [(-5.0, 8.0), (0.0, 14.0), (5.0, 10.0)] {
                let r = Rect::from_min_max(pos2(c.x + dx - 1.5, c.y + 7.0 - h), pos2(c.x + dx + 1.5, c.y + 7.0));
                ui.painter().rect_filled(r, 1.0, ACCENT);
            }
        } else {
            ui.painter().text(
                pos2(x0 + 10.0, cy),
                Align2::CENTER_CENTER,
                (idx + 1).to_string(),
                FontId::proportional(13.0),
                TEXT_DIM,
            );
        }
    }
    let cover = Rect::from_center_size(pos2(x0 + idx_w + ROW_THUMB / 2.0, cy), vec2(ROW_THUMB, ROW_THUMB));
    let status = status_of(&track.video_id);
    let local = if env.online { None } else { local_cover_key(&track.video_id) };
    match local {
        Some(key) => paint_cover_key(ui, env, Some(&key), cover, 4),
        None => paint_cover_w(ui, env, &track.thumbnails, cover, 4, SMALL_THUMB_WIDTH),
    }
    let tx = x0 + idx_w + thumb_w;
    let title_color = if playing { ACCENT } else { Color32::WHITE };
    paint_text(ui, pos2(tx, cy - 8.5), &track.title, FontId::proportional(14.5), title_color, title_w);
    artist_links(
        ui,
        resp.id.with("artists"),
        actions,
        pos2(tx + title_w + 12.0, cy - 8.0),
        &track.artists,
        FontId::proportional(13.5),
        TEXT_DIM,
        artist_w,
    );
    if let Some(d) = track.duration_secs {
        ui.painter().text(
            pos2(rect.max.x - 12.0, cy),
            Align2::RIGHT_CENTER,
            fmt_duration(d as u64),
            FontId::monospace(12.5),
            TEXT_DIM,
        );
    }
    if let Some(s) = &status {
        paint_status(ui, pos2(rect.max.x - 66.0, cy), s);
    }
    // Bouton like.
    let heart = Rect::from_center_size(pos2(rect.max.x - 92.0, cy), vec2(28.0, 28.0));
    let hresp = ui.interact(heart, resp.id.with("like"), Sense::click());
    let liked = env.like_of(track) == LikeStatus::Like;
    let hcolor = if liked {
        LIKE_RED
    } else if hresp.hovered() {
        Color32::WHITE
    } else if resp.hovered() {
        Color32::from_gray(120)
    } else {
        Color32::from_gray(70)
    };
    paint_heart(ui.painter(), heart.center(), 17.0, hcolor, liked);
    hresp.clone().on_hover_text(if liked { "Retirer des titres aimés" } else { "Aimer" });

    if hresp.clicked() {
        actions.push(Action::ToggleLike(track.clone()));
    } else if resp.double_clicked() {
        actions.push(Action::PlayQueue(list.to_vec(), idx));
    }
    let logged_in = env.logged_in;
    resp.context_menu(|ui| {
        if let Some((playlist, set_id)) = remove {
            if ui.button("Retirer de la playlist").clicked() {
                actions.push(Action::RemoveFromPlaylist(playlist.clone(), track.clone(), set_id.to_string()));
                ui.close();
            }
            ui.separator();
        }
        track_menu(ui, track, actions, logged_in)
    });
}

/// Colonnes d'une ligne de titre (partagées avec l'en-tête de liste).
pub struct RowCols {
    pub x0: f32,
    pub idx_w: f32,
    pub thumb_w: f32,
    pub title_w: f32,
    pub artist_w: f32,
}

impl RowCols {
    pub fn new(rect: Rect, show_index: bool) -> RowCols {
        let idx_w = if show_index { 40.0 } else { 0.0 };
        let thumb_w = ROW_THUMB + 12.0;
        let body = (rect.width() - 16.0 - idx_w - thumb_w - 116.0).max(40.0);
        RowCols { x0: rect.min.x + 8.0, idx_w, thumb_w, title_w: body * 0.55, artist_w: body * 0.45 - 12.0 }
    }
}

/// En-tête des colonnes d'une liste de titres (« # · Titre · Artiste · Durée »).
pub fn track_list_header(ui: &mut Ui, show_index: bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
    let RowCols { x0, idx_w, thumb_w, title_w, .. } = RowCols::new(rect, show_index);
    let p = ui.painter();
    let font = FontId::proportional(12.0);
    let col = Color32::from_gray(130);
    let cy = rect.center().y;
    if show_index {
        p.text(pos2(x0 + 10.0, cy), Align2::CENTER_CENTER, "#", font.clone(), col);
    }
    let tx = x0 + idx_w + thumb_w;
    p.text(pos2(tx, cy), Align2::LEFT_CENTER, "TITRE", font.clone(), col);
    p.text(pos2(tx + title_w + 12.0, cy), Align2::LEFT_CENTER, "ARTISTE", font.clone(), col);
    p.text(pos2(rect.max.x - 12.0, cy), Align2::RIGHT_CENTER, "DURÉE", font, col);
    p.line_segment([pos2(rect.min.x, rect.max.y - 0.5), pos2(rect.max.x, rect.max.y - 0.5)], Stroke::new(1.0, HAIRLINE));
    ui.add_space(4.0);
}

/// Liste virtualisée de titres. Renvoie `true` si la dernière ligne est visible.
///
/// `remove` : playlist modifiable et identifiants de retrait alignés sur `tracks`
/// (entrée « Retirer de la playlist » du menu).
pub fn track_list(
    ui: &mut Ui,
    env: &mut Env,
    actions: &mut Vec<Action>,
    tracks: &[Track],
    remove: Option<(&PlaylistId, &[Option<String>])>,
) -> bool {
    let mut last_visible = false;
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show_rows(ui, ROW_H, tracks.len(), |ui, range| {
            last_visible = range.end >= tracks.len();
            ui.spacing_mut().item_spacing.y = 0.0;
            for i in range {
                let rm = remove.and_then(|(p, ids)| ids.get(i).and_then(|x| x.as_deref()).map(|id| (p, id)));
                track_row(ui, env, actions, tracks, i, true, rm);
            }
        });
    last_visible
}

/// Barre de progression cliquable/déplaçable. Renvoie la position à atteindre
/// (secondes) quand l'utilisateur relâche ou clique.
pub fn seek_bar(
    ui: &mut Ui,
    position: f64,
    duration: Option<f64>,
    dragging: &mut Option<f64>,
) -> Option<f64> {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 16.0), Sense::click_and_drag());
    let dur = duration.filter(|d| *d > 0.0);
    let mut seek_to = None;
    let shown = match (dur, resp.interact_pointer_pos()) {
        (Some(d), Some(p)) if resp.dragged() || resp.clicked() => {
            let f = ((p.x - rect.min.x) / rect.width()).clamp(0.0, 1.0) as f64;
            *dragging = Some(f * d);
            f * d
        }
        _ => dragging.unwrap_or(position),
    };
    if let Some(d) = dur {
        if resp.drag_stopped() || resp.clicked() {
            if let Some(t) = dragging.take() {
                seek_to = Some(t.min(d));
            }
        }
    } else {
        *dragging = None;
    }
    let frac = dur.map(|d| (shown / d).clamp(0.0, 1.0) as f32).unwrap_or(0.0);
    let active = resp.hovered() || resp.dragged();
    paint_bar(ui.painter(), rect, frac, active, dur.is_some());
    if dur.is_some() {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    seek_to
}

/// Rail de progression : fond discret, partie remplie blanche (accent au survol), bouton rond au survol.
fn paint_bar(p: &egui::Painter, rect: Rect, frac: f32, active: bool, knob: bool) {
    let h = if active { 5.0 } else { 4.0 };
    let track = Rect::from_center_size(rect.center(), vec2(rect.width(), h));
    p.rect_filled(track, h / 2.0, Color32::from_gray(58));
    let filled = Rect::from_min_max(track.min, pos2(track.min.x + track.width() * frac, track.max.y));
    p.rect_filled(filled, h / 2.0, if active { ACCENT } else { Color32::from_gray(225) });
    if active && knob {
        let c = pos2(filled.max.x, track.center().y);
        p.circle_filled(c + vec2(0.0, 1.0), 7.0, Color32::from_black_alpha(90));
        p.circle_filled(c, 6.5, Color32::WHITE);
    }
}

/// Haut-parleur dessiné ; `level` (0..1) choisit le nombre d'ondes, 0 = barré.
pub fn paint_speaker(p: &egui::Painter, c: Pos2, level: f32, color: Color32) {
    let body = vec![
        pos2(c.x - 8.0, c.y - 3.0),
        pos2(c.x - 4.5, c.y - 3.0),
        pos2(c.x + 0.5, c.y - 7.5),
        pos2(c.x + 0.5, c.y + 7.5),
        pos2(c.x - 4.5, c.y + 3.0),
        pos2(c.x - 8.0, c.y + 3.0),
    ];
    p.add(egui::Shape::convex_polygon(body, color, Stroke::NONE));
    let s = Stroke::new(1.6, color);
    if level <= 0.0 {
        p.line_segment([pos2(c.x + 3.5, c.y - 3.5), pos2(c.x + 9.5, c.y + 3.5)], s);
        p.line_segment([pos2(c.x + 3.5, c.y + 3.5), pos2(c.x + 9.5, c.y - 3.5)], s);
        return;
    }
    let waves = if level < 0.34 { 1 } else if level < 0.67 { 2 } else { 3 };
    for k in 0..waves {
        let r = 4.5 + k as f32 * 3.2;
        let pts: Vec<Pos2> = (0..=10)
            .map(|i| {
                let a = -0.9 + i as f32 / 10.0 * 1.8;
                pos2(c.x + 0.5 + a.cos() * r, c.y + a.sin() * r)
            })
            .collect();
        p.add(egui::Shape::line(pts, s));
    }
}

/// Volume : haut-parleur (clic = couper / rétablir) et rail déplaçable. Renvoie le nouveau
/// volume s'il a changé.
pub fn volume_control(ui: &mut Ui, volume: f32, width: f32) -> Option<f32> {
    let vol = volume.clamp(0.0, 1.0);
    let mut out = None;
    let (icon_rect, icon_resp) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
    let mem = ui.make_persistent_id("volume_before_mute");
    if icon_resp.clicked() {
        if vol > 0.0 {
            ui.data_mut(|d| d.insert_temp(mem, vol));
            out = Some(0.0);
        } else {
            out = Some(ui.data(|d| d.get_temp::<f32>(mem)).unwrap_or(0.6).max(0.05));
        }
    }
    let shown = out.unwrap_or(vol);
    let col = if icon_resp.hovered() { Color32::WHITE } else { Color32::from_gray(190) };
    paint_speaker(ui.painter(), icon_rect.center(), shown, col);
    let pct = (shown * 100.0).round() as u32;
    let icon_resp = icon_resp
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(if shown > 0.0 { format!("Volume {pct} % (clic : couper)") } else { "Son coupé (clic : rétablir)".to_string() });
    let _ = icon_resp;
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 18.0), Sense::click_and_drag());
    if let Some(p) = resp.interact_pointer_pos() {
        if resp.dragged() || resp.clicked() {
            let f = ((p.x - rect.min.x) / rect.width()).clamp(0.0, 1.0);
            if (f - vol).abs() > f32::EPSILON {
                out = Some(f);
            }
        }
    }
    let active = resp.hovered() || resp.dragged();
    paint_bar(ui.painter(), rect, out.unwrap_or(vol), active, true);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(format!("Volume {} %", (out.unwrap_or(vol) * 100.0).round() as u32));
    out
}

#[cfg(test)]
mod tests {
    use super::drawable;

    #[test]
    fn emoji_and_symbols_are_not_drawable() {
        for c in ['🎧', '♥', '▸', '✕', '←', '⋮', '日'] {
            assert!(!drawable(c), "{c}");
        }
        for c in ['a', 'é', 'ç', '—', '…', '’', '«', 'ж', 'ö', '€'] {
            assert!(drawable(c), "{c}");
        }
    }
}

#[cfg(test)]
mod cover_tests {
    use super::cover_uv;
    use eframe::egui::vec2;

    #[test]
    fn video_16_9_in_square_is_cropped_on_sides() {
        let uv = cover_uv(vec2(1600.0, 900.0), vec2(150.0, 150.0));
        assert!((uv.width() - 0.5625).abs() < 1e-4);
        assert!((uv.center().x - 0.5).abs() < 1e-4);
        assert_eq!(uv.height(), 1.0);
    }

    #[test]
    fn square_in_square_is_untouched() {
        let uv = cover_uv(vec2(226.0, 226.0), vec2(40.0, 40.0));
        assert_eq!((uv.width(), uv.height()), (1.0, 1.0));
    }
}
