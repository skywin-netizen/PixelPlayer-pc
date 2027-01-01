// Shared drawing helpers: text layout, pill buttons, soft shadows, gradients, the wavy progress bar.

use crate::icons::{draw as draw_icon, Icon};
use crate::theme::mix;
pub use crate::theme::{font_black, font_bold, font_regular, font_semi};
use eframe::egui::epaint::{Mesh, RectShape};
use eframe::egui::{
    pos2, vec2, Align2, Color32, FontId, Galley, Painter, Pos2, Rect, Response, Rounding, Sense,
    Shape, Stroke, Ui, Vec2,
};
use std::hash::Hash;
use std::sync::Arc;

pub const TAU: f32 = std::f32::consts::TAU;

pub fn rgba_mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_unmultiplied(
        m(a.r(), b.r()),
        m(a.g(), b.g()),
        m(a.b(), b.b()),
        m(a.a(), b.a()),
    )
}

pub fn draw_galley(painter: &Painter, pos: Pos2, align: Align2, galley: Arc<Galley>) -> Rect {
    let rect = align.anchor_size(pos, galley.size());
    painter.galley(rect.min, galley, Color32::PLACEHOLDER);
    rect
}

pub fn text(painter: &Painter, pos: Pos2, align: Align2, text: &str, font: FontId, color: Color32) -> Rect {
    let g = painter.layout_no_wrap(text.to_owned(), font, color);
    draw_galley(painter, pos, align, g)
}

pub fn measure(ui: &Ui, text: &str, font: FontId) -> Vec2 {
    ui.fonts(|f| f.layout_no_wrap(text.to_owned(), font, Color32::WHITE)).size()
}

/// Single-line text that gets elided with "…" when wider than max_w.
pub fn fitted(
    ui: &Ui,
    painter: &Painter,
    pos: Pos2,
    align: Align2,
    max_w: f32,
    text: &str,
    font: FontId,
    color: Color32,
) -> Rect {
    let g = painter.layout_no_wrap(text.to_owned(), font.clone(), color);
    if g.size().x <= max_w || max_w <= 0.0 {
        return draw_galley(painter, pos, align, g);
    }
    let chars: Vec<char> = text.chars().collect();
    let mut lo = 0usize;
    let mut hi = chars.len();
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        let mut s: String = chars[..mid].iter().collect();
        s.push('…');
        let w = ui.fonts(|f| f.layout_no_wrap(s, font.clone(), color)).size().x;
        if w <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let mut s: String = chars[..lo].iter().collect();
    s.push('…');
    let g = painter.layout_no_wrap(s, font, color);
    draw_galley(painter, pos, align, g)
}

/// Wrapped paragraph; returns its bounding rect.
pub fn wrapped(painter: &Painter, pos: Pos2, max_w: f32, text: &str, font: FontId, color: Color32) -> Rect {
    let g = painter.layout(text.to_owned(), font, color, max_w);
    let size = g.size();
    painter.galley(pos, g, Color32::PLACEHOLDER);
    Rect::from_min_size(pos, size)
}

pub fn gradient_rect(painter: &Painter, rect: Rect, top: Color32, bottom: Color32) {
    let mut mesh = Mesh::default();
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(Shape::mesh(mesh));
}

pub fn soft_shadow(painter: &Painter, rect: Rect, rounding: f32, blur: f32, alpha: f32, offset_y: f32) {
    // Fading a page multiplies each primitive's alpha; cubic attenuation keeps the dark
    // shadow blotches from showing through translucent cards during tab transitions.
    let page_alpha = painter.opacity().clamp(0.0, 1.0);
    let shadow_alpha = if page_alpha < 0.99 { page_alpha * page_alpha * page_alpha } else { 1.0 };
    let a = (alpha.clamp(0.0, 1.0) * shadow_alpha * 255.0) as u8;
    let shape = RectShape {
        rect: rect.translate(vec2(0.0, offset_y)),
        rounding: Rounding::same(rounding),
        fill: Color32::from_rgba_unmultiplied(0, 0, 0, a),
        stroke: Stroke::NONE,
        blur_width: blur,
        fill_texture_id: eframe::egui::TextureId::default(),
        uv: Rect::ZERO,
    };
    painter.add(Shape::Rect(shape));
}

pub fn hover_t(ui: &Ui, resp: &Response) -> f32 {
    let target = resp.hovered() || resp.is_pointer_button_down_on();
    ui.ctx().animate_bool_with_time(resp.id.with("hov"), target, 0.11)
}

/// Rounded button with just an icon centred in it.
pub fn icon_btn(
    ui: &mut Ui,
    rect: Rect,
    icon: Icon,
    bg: Color32,
    hover_bg: Color32,
    fg: Color32,
    rounding: f32,
    icon_scale: f32,
    salt: impl Hash,
) -> Response {
    let resp = ui.interact(rect, ui.id().with(salt), Sense::click());
    let t = hover_t(ui, &resp);
    if bg.a() > 0 {
        ui.painter().rect_filled(rect, rounding, rgba_mix(bg, hover_bg, t));
    } else if t > 0.01 {
        let c = hover_bg;
        ui.painter().rect_filled(rect, rounding, Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (c.a() as f32 * t) as u8));
    }
    let press = if resp.is_pointer_button_down_on() { vec2(0.0, 1.0) } else { Vec2::ZERO };
    let side = rect.height() * icon_scale;
    let irect = Rect::from_center_size(rect.center() + press, Vec2::splat(side));
    draw_icon(ui.painter(), icon, irect, fg);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(eframe::egui::CursorIcon::PointingHand);
    }
    resp
}

/// Pill button with a label and an optional leading icon. Every labeled button in the app
/// shares one bold UI face (matching the EQ pill); callers only choose the size.
pub fn pill_btn(
    ui: &mut Ui,
    rect: Rect,
    label: &str,
    size: f32,
    bg: Color32,
    hover_bg: Color32,
    fg: Color32,
    rounding: f32,
    icon: Option<(Icon, f32)>,
    salt: impl Hash,
) -> Response {
    let resp = ui.interact(rect, ui.id().with(salt), Sense::click());
    let t = hover_t(ui, &resp);
    let painter = ui.painter();
    if bg.a() > 0 {
        painter.rect_filled(rect, rounding, rgba_mix(bg, hover_bg, t));
    } else if t > 0.01 {
        painter.rect_filled(rect, rounding, Color32::from_rgba_unmultiplied(hover_bg.r(), hover_bg.g(), hover_bg.b(), (hover_bg.a() as f32 * t) as u8));
    }
    let g = painter.layout_no_wrap(label.to_owned(), font_bold(size), fg);
    let icon_side = icon.map(|(_, sc)| rect.height() * sc).unwrap_or(0.0);
    let gap = if icon.is_some() { rect.height() * 0.16 } else { 0.0 };
    let total = g.size().x + if icon.is_some() { icon_side + gap } else { 0.0 };
    let press = if resp.is_pointer_button_down_on() { 1.0 } else { 0.0 };
    let start_x = rect.center().x - total / 2.0;
    let cy = rect.center().y + press;
    if let Some((ic, _)) = icon {
        let irect = Rect::from_center_size(pos2(start_x + icon_side / 2.0, cy), Vec2::splat(icon_side));
        draw_icon(painter, ic, irect, fg);
    }
    let tx = start_x + if icon.is_some() { icon_side + gap } else { 0.0 };
    painter.galley(pos2(tx, cy - g.size().y / 2.0), g, Color32::PLACEHOLDER);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(eframe::egui::CursorIcon::PointingHand);
    }
    resp
}

pub fn time_fmt(secs: f64) -> String {
    let s = if secs.is_finite() && secs > 0.0 { secs as u64 } else { 0 };
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

pub struct WaveOut {
    pub response: Response,
    /// Set while the user is scrubbing: proposed fraction 0..1.
    pub drag: Option<f32>,
}

/// The PixelPlayer wavy progress bar. Elapsed part is a living wave, remaining part a thin line.
/// `phase` advances only while playback runs, so a paused bar freezes in place and resumes from
/// the same wave position. `thick` is the elapsed-wave stroke width (rounded caps on both ends).
pub fn wave_progress(
    ui: &mut Ui,
    rect: Rect,
    frac: f32,
    active: Color32,
    track: Color32,
    phase: f32,
    thick: f32,
    knob: f32,
    salt: impl Hash,
) -> WaveOut {
    let resp = ui.interact(rect, ui.id().with(salt), Sense::click_and_drag());
    let drag = if resp.is_pointer_button_down_on() || resp.dragged() {
        resp.interact_pointer_pos().map(|p| ((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0))
    } else {
        None
    };
    let frac = drag.unwrap_or(frac).clamp(0.0, 1.0);
    let p = ui.painter();
    let cy = rect.center().y;
    let left = rect.left();
    let right = rect.right();
    let x_end = left + rect.width() * frac;
    let thick = thick.max(3.0);
    let track_thick = (thick * 0.55).clamp(3.0, 4.5);

    // remaining: one pill-shaped bar (rounded caps built into the rect) instead of a butt-ended
    // line plus a separate dot at the end, which read as a circle overlapping the line.
    let track_h = 3.0f32.max(track_thick * 0.7);
    let track_start = x_end.min(right - track_h);
    let track_rect = Rect::from_min_max(pos2(track_start, cy - track_h * 0.5), pos2(right, cy + track_h * 0.5));
    p.rect_filled(track_rect, track_h * 0.5, track);

    // elapsed wave
    if x_end > left + 1.0 {
        let t = phase;
        let amp = ((rect.height() * 0.17).clamp(4.0, 8.0) + (thick - 5.5) * 0.45).clamp(3.0, 9.0);
        let lambda = 34.0f32;
        let mut pts: Vec<Pos2> = Vec::new();
        let mut x = left;
        while x < x_end {
            let ramp = ((x - left) / 14.0).clamp(0.0, 1.0);
            let y = cy + ((x - left) / lambda * TAU + t).sin() * amp * ramp;
            pts.push(pos2(x, y));
            x += 2.0;
        }
        let ramp = ((x_end - left) / 14.0).clamp(0.0, 1.0);
        pts.push(pos2(x_end, cy + ((x_end - left) / lambda * TAU + t).sin() * amp * ramp));
        if pts.len() >= 2 {
            // Round cap at the left end (stroke lines have butt ends); the right end sits under the knob.
            p.circle_filled(pos2(left, cy), thick * 0.5, active);
            p.add(Shape::line(pts, Stroke::new(thick, active)));
        }
    }
    // knob
    let hover = hover_t(ui, &resp);
    p.circle_filled(pos2(x_end, cy), knob + hover * 1.8, active);
    if resp.hovered() || drag.is_some() {
        ui.ctx().set_cursor_icon(eframe::egui::CursorIcon::PointingHand);
    }
    WaveOut { response: resp, drag }
}

/// Slim straight slider used for volume.
pub fn slider(ui: &mut Ui, rect: Rect, frac: f32, active: Color32, track: Color32, salt: impl Hash) -> Option<f32> {
    let resp = ui.interact(rect, ui.id().with(salt), Sense::click_and_drag());
    let drag = if resp.is_pointer_button_down_on() || resp.dragged() {
        resp.interact_pointer_pos().map(|p| ((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0))
    } else {
        None
    };
    let frac = drag.unwrap_or(frac).clamp(0.0, 1.0);
    let p = ui.painter();
    let cy = rect.center().y;
    let x = rect.left() + rect.width() * frac;
    p.line_segment([pos2(rect.left(), cy), pos2(rect.right(), cy)], Stroke::new(4.0, track));
    p.line_segment([pos2(rect.left(), cy), pos2(x, cy)], Stroke::new(4.0, active));
    let hover = hover_t(ui, &resp);
    p.circle_filled(pos2(x, cy), 7.0 + hover, active);
    if resp.hovered() || drag.is_some() {
        ui.ctx().set_cursor_icon(eframe::egui::CursorIcon::PointingHand);
    }
    drag
}

/// Draw a slim slider (4 px track, round thumb) at a given fraction without handling input.
/// Returns the thumb x position.
pub fn paint_slider(painter: &Painter, x0: f32, cy: f32, x1: f32, frac: f32, active: Color32, track: Color32) -> f32 {
    let frac = frac.clamp(0.0, 1.0);
    let x = x0 + (x1 - x0) * frac;
    painter.line_segment([pos2(x0, cy), pos2(x1, cy)], Stroke::new(4.0, track));
    painter.line_segment([pos2(x0, cy), pos2(x, cy)], Stroke::new(4.0, active));
    painter.circle_filled(pos2(x, cy), 7.4, active);
    x
}

/// Floating value pill above a slider thumb: filled bubble, bold ink text ink-centred on the thumb,
/// caret pointing down at it. `fade` (0..=1) drives the 0.5 s fade-out after release.
#[allow(clippy::too_many_arguments)]
pub fn value_bubble(
    painter: &Painter,
    thumb_x: f32,
    bottom_y: f32,
    text: &str,
    fill: Color32,
    ink: Color32,
    min_x: f32,
    max_x: f32,
    fade: f32,
) {
    if fade <= 0.001 {
        return;
    }
    let g = painter.layout_no_wrap(text.to_owned(), font_bold(13.0), crate::theme::alpha(ink, fade));
    let w = g.size().x + 18.0;
    let h = 22.0;
    let cx = thumb_x.clamp(min_x + w / 2.0, (max_x - w / 2.0).max(min_x + w / 2.0));
    let rect = Rect::from_min_size(pos2(cx - w / 2.0, bottom_y - h), vec2(w, h));
    let c = crate::theme::alpha(fill, fade);
    painter.add(Shape::convex_polygon(
        vec![pos2(cx - 4.2, bottom_y - 0.8), pos2(cx + 4.2, bottom_y - 0.8), pos2(cx, bottom_y + 4.4)],
        c,
        Stroke::NONE,
    ));
    painter.rect_filled(rect, 11.0, c);
    draw_galley(painter, rect.center(), Align2::CENTER_CENTER, g);
}

/// Vertical fader for the equalizer bands. `value` is -1.0..=1.0 (bottom to top), zero at centre.
/// Returns the response (for double-click reset) and the dragged value, if any.
pub fn vslider(
    ui: &mut Ui,
    rect: Rect,
    value: f32,
    active: Color32,
    track: Color32,
    salt: impl Hash,
) -> (Response, Option<f32>) {
    let resp = ui.interact(rect, ui.id().with(salt), Sense::click_and_drag());
    let drag = if resp.is_pointer_button_down_on() || resp.dragged() {
        resp.interact_pointer_pos()
            .map(|p| 1.0 - 2.0 * ((p.y - rect.top()) / rect.height()).clamp(0.0, 1.0))
    } else {
        None
    };
    let v = drag.unwrap_or(value).clamp(-1.0, 1.0);
    let p = ui.painter();
    let cx = rect.center().x;
    let cy = rect.center().y;
    let track_rect = Rect::from_center_size(rect.center(), vec2(8.0, rect.height()));
    p.rect_filled(track_rect, 4.0, track);
    // zero tick
    p.line_segment([pos2(cx - 9.0, cy), pos2(cx + 9.0, cy)], Stroke::new(1.0, track));
    let y = cy - v * rect.height() / 2.0;
    let top = y.min(cy);
    let bot = y.max(cy);
    if bot - top > 0.5 {
        p.rect_filled(Rect::from_min_max(pos2(cx - 4.0, top), pos2(cx + 4.0, bot)), 4.0, active);
    }
    let hover = hover_t(ui, &resp);
    let knob = Rect::from_center_size(pos2(cx, y), vec2(24.0 + hover * 2.0, 12.0 + hover));
    p.rect_filled(knob, 7.0, active);
    if resp.hovered() || drag.is_some() {
        ui.ctx().set_cursor_icon(eframe::egui::CursorIcon::ResizeVertical);
    }
    (resp, drag)
}

/// Tiny animated equalizer shown next to the currently playing track.
pub fn eq_bars(painter: &Painter, rect: Rect, color: Color32, time: f64) {
    let n = 4;
    let w = rect.width() / (n as f32 * 2.0 - 1.0);
    for i in 0..n {
        let phase = time * (3.2 + i as f64 * 0.9) + i as f64 * 1.7;
        let h = 0.35 + 0.65 * (phase.sin() * 0.5 + 0.5) as f32;
        let bh = rect.height() * h;
        let x = rect.left() + i as f32 * (w + w);
        let r = Rect::from_min_max(pos2(x, rect.bottom() - bh), pos2(x + w, rect.bottom()));
        painter.rect_filled(r, w / 2.0, color);
    }
}

pub fn mix_color(a: Color32, b: Color32, t: f32) -> Color32 {
    mix(a, b, t)
}

#[cfg(test)]
mod tests {
    use super::time_fmt;

    #[test]
    fn time_fmt_rolls_into_hours() {
        assert_eq!(time_fmt(0.0), "0:00");
        assert_eq!(time_fmt(76.916), "1:16");
        assert_eq!(time_fmt(294.43), "4:54");
        assert_eq!(time_fmt(3599.0), "59:59");
        assert_eq!(time_fmt(3600.0), "1:00:00");
        assert_eq!(time_fmt(7834.0), "2:10:34");
    }
}
