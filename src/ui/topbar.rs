// Desktop top bar: brand, centred nav pills, settings.

use crate::app::{Page, PixelPlayer};
use crate::covers::paint_cover;
use crate::icons::Icon;
use crate::theme::{mix, BLACK, WHITE};
use crate::widgets::*;
use eframe::egui::{pos2, vec2, Align2, Color32, Rect, Sense, Ui};

/// Fill the nav shape takes while it stretches toward a hovered tab: the active pill colour
/// lifted one step toward its on-colour (the Material hover/state layer), so the stretch reads
/// as a lighter, still palette-native version of the pill instead of a foreign grey. Follows
/// the cover palette like everything else.
pub fn hover_fill(primary_c: Color32, on_primary_c: Color32) -> Color32 {
    mix(primary_c, on_primary_c, 0.17)
}

/// Animated single "shape" behind the nav tabs. Position, colour and opacity are all interpolated
/// toward their per-frame targets: the active pill at rest, the stretched span (active..hovered)
/// in `NAV_HOVER` while another tab is hovered, and the clicked tab once it becomes active.
#[derive(Clone, Copy)]
pub struct NavAnim {
    init: bool,
    left: f32,
    right: f32,
    r: f32,
    g: f32,
    b: f32,
    alpha: f32,
    /// 0 = resting active pill, 1 = stretched hover tint (also drives active label tint).
    stretch: f32,
}

impl Default for NavAnim {
    fn default() -> Self {
        Self {
            init: false,
            left: 0.0,
            right: 0.0,
            r: 0.0,
            g: 0.0,
            b: 0.0,
            alpha: 0.0,
            stretch: 0.0,
        }
    }
}

impl NavAnim {
    fn color(&self) -> Color32 {
        Color32::from_rgba_unmultiplied(
            self.r.round().clamp(0.0, 255.0) as u8,
            self.g.round().clamp(0.0, 255.0) as u8,
            self.b.round().clamp(0.0, 255.0) as u8,
            (self.alpha.clamp(0.0, 1.0) * 255.0).round() as u8,
        )
    }

    /// Ease position, colour, opacity and stretch toward `tgt` for `dt` seconds.
    /// First call snaps. Returns true once everything has converged (no repaint needed).
    fn approach(&mut self, tgt: &NavTarget, dt: f32) -> bool {
        if !self.init {
            self.init = true;
            self.left = tgt.left;
            self.right = tgt.right;
            self.r = tgt.rgb.0;
            self.g = tgt.rgb.1;
            self.b = tgt.rgb.2;
            self.alpha = tgt.alpha;
            self.stretch = tgt.stretch;
            return true;
        }
        // ~67 ms time constant for geometry: snappy, settles in about a quarter second.
        let k = 1.0 - (-dt * 15.0).exp();
        self.left += (tgt.left - self.left) * k;
        self.right += (tgt.right - self.right) * k;
        let kc = 1.0 - (-dt * 18.0).exp();
        self.r += (tgt.rgb.0 - self.r) * kc;
        self.g += (tgt.rgb.1 - self.g) * kc;
        self.b += (tgt.rgb.2 - self.b) * kc;
        self.alpha += (tgt.alpha - self.alpha) * kc;
        self.stretch += (tgt.stretch - self.stretch) * kc;
        let settled = (tgt.left - self.left).abs() < 0.08
            && (tgt.right - self.right).abs() < 0.08
            && (tgt.rgb.0 - self.r).abs() < 0.4
            && (tgt.rgb.1 - self.g).abs() < 0.4
            && (tgt.rgb.2 - self.b).abs() < 0.4
            && (tgt.alpha - self.alpha).abs() < 0.004
            && (tgt.stretch - self.stretch).abs() < 0.004;
        if settled {
            self.left = tgt.left;
            self.right = tgt.right;
            self.r = tgt.rgb.0;
            self.g = tgt.rgb.1;
            self.b = tgt.rgb.2;
            self.alpha = tgt.alpha;
            self.stretch = tgt.stretch;
        }
        settled
    }
}

/// Where the nav shape wants to be this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NavTarget {
    pub left: f32,
    pub right: f32,
    pub rgb: (f32, f32, f32),
    pub alpha: f32,
    pub stretch: f32,
}

/// Rest: the active tab in the active pill colour. Hovering a different tab: the span that covers
/// both the active and the hovered tab, in `hover_fill`. No active tab (Now Playing / Lyrics):
/// the hovered tab alone, or fade out in place.
pub fn nav_target(
    active: Option<usize>,
    hover_other: Option<usize>,
    rects: &[Rect; 3],
    primary_c: Color32,
    on_primary_c: Color32,
    cur: &NavAnim,
) -> NavTarget {
    let hf = hover_fill(primary_c, on_primary_c);
    let hover_rgb = (hf.r() as f32, hf.g() as f32, hf.b() as f32);
    let active_rgb = (primary_c.r() as f32, primary_c.g() as f32, primary_c.b() as f32);
    let hover_other = hover_other.filter(|&h| Some(h) != active);
    if let Some(h) = hover_other {
        let (l, r) = match active {
            Some(a) => (
                rects[a].left().min(rects[h].left()),
                rects[a].right().max(rects[h].right()),
            ),
            None => (rects[h].left(), rects[h].right()),
        };
        NavTarget { left: l, right: r, rgb: hover_rgb, alpha: 1.0, stretch: 1.0 }
    } else if let Some(a) = active {
        NavTarget { left: rects[a].left(), right: rects[a].right(), rgb: active_rgb, alpha: 1.0, stretch: 0.0 }
    } else {
        NavTarget { left: cur.left, right: cur.right, rgb: (cur.r, cur.g, cur.b), alpha: 0.0, stretch: 0.0 }
    }
}

pub fn draw(app: &mut PixelPlayer, ui: &mut Ui, rect: Rect) {
    let s = app.scheme;
    // brand
    let logo_rect = Rect::from_center_size(pos2(rect.left() + 20.0, rect.center().y), vec2(40.0, 40.0));
    if let Some(logo) = &app.logo {
        paint_cover(ui.painter(), logo, logo_rect, 12.0, WHITE);
    }
    text(
        ui.painter(),
        pos2(rect.left() + 54.0, rect.center().y),
        Align2::LEFT_CENTER,
        "PixelPlayer",
        font_bold(21.0),
        s.text,
    );

    // centre nav: with SoundCloud linked the third tab is the SoundCloud Saves page (icon kept)
    let lib_label = if app.accounts.is_connected(crate::accounts::Provider::SoundCloud) {
        "Saves"
    } else {
        "Library"
    };
    let tabs = [
        (Page::Home, "Home", Icon::Home),
        (Page::Search, "Search", Icon::Search),
        (Page::Library, lib_label, Icon::Library),
    ];
    let tab_w = 132.0;
    let gap = 6.0;
    let total = tab_w * 3.0 + gap * 2.0 + 12.0;
    let nav_rect = Rect::from_center_size(pos2(rect.center().x, rect.center().y), vec2(total, 56.0));
    soft_shadow(ui.painter(), nav_rect, 28.0, 18.0, 0.25, 6.0);
    ui.painter().rect_filled(nav_rect, 28.0, s.card);

    let tab_rects: Vec<Rect> = (0..tabs.len())
        .map(|i| {
            Rect::from_min_size(
                nav_rect.min + vec2(6.0 + i as f32 * (tab_w + gap), 6.0),
                vec2(tab_w, 44.0),
            )
        })
        .collect();
    let resps: Vec<_> = tab_rects
        .iter()
        .enumerate()
        .map(|(i, r)| ui.interact(*r, ui.id().with(("nav", i)), Sense::click()))
        .collect();

    // Where the pointer is and which tab the page currently is (clicks handled after targets are read,
    // so the frame that registers a click already retargets the shape to the newly active tab).
    let hover_idx = resps.iter().position(|r| r.hovered());
    for (i, resp) in resps.iter().enumerate() {
        if resp.clicked() {
            let page = tabs[i].0;
            if app.page == Page::Library && page == Page::Library {
                app.album_open = None;
                app.artist_open = None;
                // Clicking the active Library / Saves tab returns to its root view.
                app.open_cloud_playlist = None;
                app.open_cloud_rx = None;
                app.cloud_autoplay = false;
            }
            app.page = page;
            app.menu = None;
            app.sort_menu = false;
        }
    }
    let active = tabs.iter().position(|(p, ..)| app.page == *p);
    let hover_other = hover_idx.filter(|&h| Some(h) != active);

    // ── targets ──
    // Rest: the active tab. Hovering another tab: the span from the active tab to the hovered one in
    // the lighter hover tint. No tab active (Now Playing / Lyrics): the hovered tab alone, or fade out.
    let rects3 = [tab_rects[0], tab_rects[1], tab_rects[2]];
    let tgt = nav_target(active, hover_other, &rects3, s.primary_c, s.on_primary_c, &app.nav_anim);

    // ── animate ──
    let dt = ui.input(|i| i.stable_dt).clamp(0.001, 0.05);
    if !app.nav_anim.approach(&tgt, dt) {
        ui.ctx().request_repaint();
    }
    let nav = &app.nav_anim;
    let shape_color = nav.color();
    let stretch = nav.stretch.clamp(0.0, 1.0);

    // ── the one animated shape ──
    let painter = ui.painter().clone();
    if shape_color.a() > 0 && nav.right > nav.left + 1.0 {
        let shape_rect = Rect::from_min_max(pos2(nav.left, nav_rect.top() + 6.0), pos2(nav.right, nav_rect.bottom() - 6.0));
        painter.rect_filled(shape_rect, 22.0, shape_color);
    }

    // ── labels and icons on top ──
    for (i, (_, label, icon)) in tabs.iter().enumerate() {
        let r = tab_rects[i];
        let is_active = active == Some(i);
        let is_hover_other = hover_other == Some(i);
        let t = hover_t(ui, &resps[i]);
        let fg = if is_active {
            // Active label rides the shape: light on the pill, nudged toward plain text while the
            // shape has stretched out in the lighter hover tint.
            mix(s.on_primary_c, s.text, stretch * 0.65)
        } else if is_hover_other {
            mix(s.text_dim, s.text, t.max(0.85))
        } else {
            mix(s.text_dim, s.text, t)
        };
        let icon_side = 20.0;
        let g = painter.layout_no_wrap((*label).to_owned(), font_semi(15.0), fg);
        let total = g.size().x + icon_side + 9.0;
        let sx = r.center().x - total / 2.0;
        let irect = Rect::from_center_size(pos2(sx + icon_side / 2.0, r.center().y), vec2(icon_side, icon_side));
        let filled_icon = match *icon {
            Icon::Home => Icon::HomeFilled,
            Icon::Search => Icon::SearchFilled,
            Icon::Library => Icon::LibraryFilled,
            other => other,
        };
        // Filled when the tab is active OR another tab is being hovered (the pill is stretching).
        let want_filled = is_active || is_hover_other;
        let fill_t = ui.ctx().animate_bool_with_time(
            resps[i].id.with("nav-icon-fill"),
            want_filled,
            0.16,
        );
        // Cutout matches the colour of the animated pill directly under the icon.
        let pill_a = (shape_color.a() as f32 / 255.0).clamp(0.0, 1.0);
        let bg_under_icon = mix(s.card, shape_color, if is_active || is_hover_other { pill_a } else { 0.0 });
        // Scale-pop without translucent double cutout: switch glyph at the midpoint.
        let scale = if fill_t < 0.5 {
            1.0 - 0.12 * fill_t
        } else {
            0.88 + 0.12 * fill_t
        };
        let morph_rect = Rect::from_center_size(irect.center(), vec2(icon_side * scale, icon_side * scale));
        let draw_icon = if fill_t >= 0.5 { filled_icon } else { *icon };
        crate::icons::draw_nav(&painter, draw_icon, morph_rect, fg, bg_under_icon);
        painter.galley(pos2(sx + icon_side + 9.0, r.center().y - g.size().y / 2.0), g, Color32::PLACEHOLDER);
        if resps[i].hovered() {
            ui.ctx().set_cursor_icon(eframe::egui::CursorIcon::PointingHand);
        }
    }

    // right: scan status + settings
    let gear_rect = Rect::from_center_size(pos2(rect.right() - 24.0, rect.center().y), vec2(48.0, 48.0));
    if app.scanning {
        let label = format!("Scanning… {}", app.scan_found);
        let g = ui.fonts(|f| f.layout_no_wrap(label.clone(), font_semi(13.0), s.primary));
        let pill = Rect::from_min_size(
            pos2(gear_rect.left() - 14.0 - g.size().x - 28.0, rect.center().y - 17.0),
            vec2(g.size().x + 28.0, 34.0),
        );
        ui.painter().rect_filled(pill, 17.0, s.card);
        draw_galley(ui.painter(), pill.center(), Align2::CENTER_CENTER, g);
    }
    let resp = icon_btn(
        ui,
        gear_rect,
        Icon::Gear,
        s.card_hi,
        mix(s.card_hi, s.primary, 0.20),
        s.primary,
        24.0,
        0.56,
        "top-gear",
    );
    if resp.clicked() {
        app.settings_open = !app.settings_open;
    }
    let _ = BLACK;
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::vec2;

    fn rects() -> [Rect; 3] {
        [
            Rect::from_min_size(pos2(10.0, 0.0), vec2(100.0, 44.0)),
            Rect::from_min_size(pos2(116.0, 0.0), vec2(100.0, 44.0)),
            Rect::from_min_size(pos2(222.0, 0.0), vec2(100.0, 44.0)),
        ]
    }

    const ACTIVE: Color32 = Color32::from_rgb(60, 40, 120);
    const ON_ACTIVE: Color32 = Color32::from_rgb(226, 220, 240);

    fn hover_rgb() -> (f32, f32, f32) {
        let c = hover_fill(ACTIVE, ON_ACTIVE);
        (c.r() as f32, c.g() as f32, c.b() as f32)
    }

    #[test]
    fn rest_target_is_active_tab_in_active_colour() {
        let r = rects();
        let cur = NavAnim::default();
        let t = nav_target(Some(2), None, &r, ACTIVE, ON_ACTIVE, &cur);
        assert_eq!((t.left, t.right), (r[2].left(), r[2].right()));
        assert_eq!(t.rgb, (60.0, 40.0, 120.0));
        assert_eq!((t.alpha, t.stretch), (1.0, 0.0));
        // hovering the active tab itself does not stretch
        let t = nav_target(Some(2), Some(2), &r, ACTIVE, ON_ACTIVE, &cur);
        assert_eq!((t.left, t.right, t.stretch), (r[2].left(), r[2].right(), 0.0));
    }

    #[test]
    fn hover_other_tab_stretches_span_in_hover_colour() {
        let r = rects();
        let cur = NavAnim::default();
        // Home active, Library hovered -> spans all three tabs
        let t = nav_target(Some(0), Some(2), &r, ACTIVE, ON_ACTIVE, &cur);
        assert_eq!((t.left, t.right), (r[0].left(), r[2].right()));
        assert_eq!(t.rgb, hover_rgb());
        assert_eq!((t.alpha, t.stretch), (1.0, 1.0));
        // hover fill is the active pill lifted toward its on-colour, not a flat neutral grey
        assert!(t.rgb.0 > 60.0 && t.rgb.2 > 120.0 && t.rgb.2 > t.rgb.0, "keeps the pill hue: {t:?}");
        assert_ne!(t.rgb, (97.0, 96.0, 104.0));
        // Library active, Search hovered -> spans Search..Library
        let t = nav_target(Some(2), Some(1), &r, ACTIVE, ON_ACTIVE, &cur);
        assert_eq!((t.left, t.right), (r[1].left(), r[2].right()));
    }

    #[test]
    fn no_active_tab_hover_or_fade() {
        let r = rects();
        let cur = NavAnim::default();
        let t = nav_target(None, Some(1), &r, ACTIVE, ON_ACTIVE, &cur);
        assert_eq!((t.left, t.right, t.alpha), (r[1].left(), r[1].right(), 1.0));
        assert_eq!(t.rgb, hover_rgb());
        let t = nav_target(None, None, &r, ACTIVE, ON_ACTIVE, &cur);
        assert_eq!(t.alpha, 0.0);
        assert_eq!((t.left, t.right), (cur.left, cur.right));
    }

    #[test]
    fn animation_stretches_then_contracts_smoothly() {
        let r = rects();
        let mut anim = NavAnim::default();
        let rest = nav_target(Some(2), None, &r, ACTIVE, ON_ACTIVE, &anim);
        assert!(anim.approach(&rest, 0.016), "first call snaps");
        let stretched = nav_target(Some(2), Some(0), &r, ACTIVE, ON_ACTIVE, &anim);
        // one 16 ms step: moved part of the way, not all of it, still pending
        assert!(!anim.approach(&stretched, 0.016));
        assert!(anim.left < r[2].left() && anim.left > r[0].left());
        assert!((anim.left - r[2].left()).abs() > 20.0, "no teleport");
        assert!(anim.right >= r[2].right() - 0.01);
        // colour is blending from the active pill toward the hover fill
        let (hr, hg, hb) = hover_rgb();
        assert!(anim.r > 60.0 && anim.r < hr, "r between active {} and hover {hr}", anim.r);
        assert!(anim.g > 40.0 && anim.g < hg);
        assert!(anim.b > 120.0 && anim.b < hb);
        // after enough time it converges exactly onto the stretched span and hover colour
        for _ in 0..120 {
            anim.approach(&stretched, 0.016);
        }
        assert_eq!((anim.left, anim.right), (r[0].left(), r[2].right()));
        assert_eq!(anim.color(), hover_fill(ACTIVE, ON_ACTIVE));
        // click on Home: active becomes 0, hover is no longer "other" -> contracts to Home, active colour
        let contracted = nav_target(Some(0), None, &r, ACTIVE, ON_ACTIVE, &anim);
        assert!(!anim.approach(&contracted, 0.016));
        assert!(anim.right < r[2].right() && anim.right > r[0].right(), "contracts in between");
        for _ in 0..120 {
            anim.approach(&contracted, 0.016);
        }
        assert_eq!((anim.left, anim.right), (r[0].left(), r[0].right()));
        assert_eq!(anim.color(), ACTIVE);
        assert_eq!(anim.stretch, 0.0);
    }
}
