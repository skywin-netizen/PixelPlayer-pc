// Hand-drawn vector icons (no icon font, no bitmaps) so everything stays crisp at any DPI.

use eframe::egui::epaint::{Mesh, Vertex, WHITE_UV};
use eframe::egui::{pos2, Color32, Painter, Pos2, Rect, Shape, Stroke};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    Play,
    Pause,
    Prev,
    Next,
    Shuffle,
    Repeat,
    RepeatOne,
    Heart,
    HeartFilled,
    Search,
    Home,
    Library,
    Gear,
    More,
    MoreV,
    Back,
    Lyrics,
    Folder,
    Rescan,
    Volume,
    Speed,
    Close,
    Equalizer,
    Sliders,
    Check,
    Edit,
}

fn pt(r: Rect, x: f32, y: f32) -> Pos2 {
    pos2(r.center().x + x * r.width(), r.center().y + y * r.width())
}

fn tri(p: &Painter, r: Rect, pts: [(f32, f32); 3], color: Color32) {
    let v: Vec<Pos2> = pts.iter().map(|(x, y)| pt(r, *x, *y)).collect();
    p.add(Shape::convex_polygon(v, color, Stroke::NONE));
}

/// Filled polygon with rounded corners (quadratic corner arcs sampled per vertex).
/// Points and radius are in icon units (1.0 = icon width).
fn rounded_poly(p: &Painter, r: Rect, pts: &[(f32, f32)], radius: f32, color: Color32) {
    let n = pts.len();
    let mut out: Vec<Pos2> = Vec::with_capacity(n * 9);
    for i in 0..n {
        let prev = pts[(i + n - 1) % n];
        let cur = pts[i];
        let next = pts[(i + 1) % n];
        let (d1x, d1y) = (prev.0 - cur.0, prev.1 - cur.1);
        let (d2x, d2y) = (next.0 - cur.0, next.1 - cur.1);
        let l1 = (d1x * d1x + d1y * d1y).sqrt();
        let l2 = (d2x * d2x + d2y * d2y).sqrt();
        if l1 < 1e-6 || l2 < 1e-6 {
            out.push(pt(r, cur.0, cur.1));
            continue;
        }
        let d = radius.min(l1 * 0.5).min(l2 * 0.5);
        let a = (cur.0 + d1x / l1 * d, cur.1 + d1y / l1 * d);
        let b = (cur.0 + d2x / l2 * d, cur.1 + d2y / l2 * d);
        for k in 0..=8 {
            let t = k as f32 / 8.0;
            let mt = 1.0 - t;
            out.push(pt(
                r,
                mt * mt * a.0 + 2.0 * mt * t * cur.0 + t * t * b.0,
                mt * mt * a.1 + 2.0 * mt * t * cur.1 + t * t * b.1,
            ));
        }
    }
    p.add(Shape::convex_polygon(out, color, Stroke::NONE));
}

fn with_alpha(c: Color32, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a.clamp(0.0, 1.0) * 255.0).round() as u8)
}

fn line(p: &Painter, r: Rect, a: (f32, f32), b: (f32, f32), w: f32, color: Color32) {
    p.line_segment([pt(r, a.0, a.1), pt(r, b.0, b.1)], Stroke::new(w * r.width(), color));
}

fn poly(p: &Painter, r: Rect, pts: &[(f32, f32)], close: bool, w: f32, color: Color32) {
    let mut v: Vec<Pos2> = pts.iter().map(|(x, y)| pt(r, *x, *y)).collect();
    if close {
        if let Some(first) = v.first().copied() {
            v.push(first);
        }
    }
    p.add(Shape::line(v, Stroke::new(w * r.width(), color)));
}

fn arc(p: &Painter, r: Rect, cx: f32, cy: f32, rad: f32, a0_deg: f32, a1_deg: f32, w: f32, color: Color32) {
    let n = 20;
    let pts: Vec<(f32, f32)> = (0..=n)
        .map(|i| {
            let a = (a0_deg + (a1_deg - a0_deg) * i as f32 / n as f32).to_radians();
            (cx + rad * a.cos(), cy + rad * a.sin())
        })
        .collect();
    poly(p, r, &pts, false, w, color);
}

fn dot(p: &Painter, r: Rect, x: f32, y: f32, rad: f32, color: Color32) {
    p.circle_filled(pt(r, x, y), rad * r.width(), color);
}

fn cubic(p0: (f32, f32), p1: (f32, f32), p2: (f32, f32), p3: (f32, f32), n: usize) -> Vec<(f32, f32)> {
    (1..=n)
        .map(|i| {
            let t = i as f32 / n as f32;
            let mt = 1.0 - t;
            let b0 = mt * mt * mt;
            let b1 = 3.0 * mt * mt * t;
            let b2 = 3.0 * mt * t * t;
            let b3 = t * t * t;
            (
                b0 * p0.0 + b1 * p1.0 + b2 * p2.0 + b3 * p3.0,
                b0 * p0.1 + b1 * p1.1 + b2 * p2.1 + b3 * p3.1,
            )
        })
        .collect()
}

/// Round-capped arc as a polyline + endpoint dots (egui's line has butt caps).
fn arc_round(p: &Painter, r: Rect, cx: f32, cy: f32, rad: f32, a0: f32, a1: f32, w: f32, color: Color32) {
    arc(p, r, cx, cy, rad, a0, a1, w, color);
    for a in [a0, a1] {
        let (x, y) = (a.to_radians().cos(), a.to_radians().sin());
        dot(p, r, cx + rad * x, cy + rad * y, w * 0.5, color);
    }
}

/// Reference gear silhouette in R-normalised units (R = outer radius = 1): eight round lobes
/// (radius 0.19, centres at 0.81) on a body disc (radius 0.68), plus small concave fillets
/// (radius 0.03, tangent to lobe and body) in the valleys. Returns the outer radius at `theta`.
fn gear_radius(theta: f32) -> f32 {
    const BODY: f32 = 0.68;
    const LOBE_C: f32 = 0.81;
    const LOBE_R: f32 = 0.19;
    const FILLET_R: f32 = 0.03;
    const FILLET_D: f32 = BODY + FILLET_R;
    // angle between a lobe axis and the fillet on its side: cos(phi) = (d^2 + c^2 - (r_l + r_f)^2) / (2 d c)
    const FILLET_PHI: f32 = 0.25913; // ~14.85 degrees
    const STEP: f32 = std::f32::consts::FRAC_PI_4;
    const TAU: f32 = std::f32::consts::TAU;
    let mut best = BODY;
    for k in 0..8 {
        let centre = k as f32 * STEP;
        for (c0, dist, rad) in [
            (centre, LOBE_C, LOBE_R),
            (centre + FILLET_PHI, FILLET_D, FILLET_R),
            (centre - FILLET_PHI, FILLET_D, FILLET_R),
        ] {
            let mut d = theta - c0;
            d -= TAU * (d / TAU).round();
            let perp = dist * d.sin();
            if perp.abs() <= rad {
                let rr = dist * d.cos() + (rad * rad - perp * perp).max(0.0).sqrt();
                if rr > best {
                    best = rr;
                }
            }
        }
    }
    best
}

/// Gear icon as a single triangle-strip ring mesh: outer clover silhouette -> opaque fill ->
/// round bore, with 1 px transparent feather bands outside the silhouette and inside the bore.
/// Drawn as one mesh so nothing overlaps (separate AA circles/strokes leave seams at 24-28 px).
fn gear_mesh(r: Rect, color: Color32) -> Mesh {
    const N: usize = 96; // 12 segments per tooth
    const BIG: f32 = 0.44; // outer radius in icon units (glyph spans 0.88 of the box)
    const HOLE: f32 = 0.285; // bore radius in R units
    const FEATHER: f32 = 1.0; // px
    let s = r.width();
    let c = r.center();
    let clear = Color32::TRANSPARENT;
    let mut mesh = Mesh::default();
    for i in 0..N {
        let theta = i as f32 / N as f32 * std::f32::consts::TAU;
        let (st, ct) = theta.sin_cos();
        let ro = gear_radius(theta) * BIG * s;
        let ri = HOLE * BIG * s;
        let radii = [ro + FEATHER, ro, ri, (ri - FEATHER).max(0.0)];
        let cols = [clear, color, color, clear];
        for j in 0..4 {
            mesh.vertices.push(Vertex {
                pos: pos2(c.x + radii[j] * ct, c.y + radii[j] * st),
                uv: WHITE_UV,
                color: cols[j],
            });
        }
    }
    for i in 0..N {
        let i1 = (i + 1) % N;
        for band in 0..3usize {
            let a = (i * 4 + band) as u32;
            let b = (i1 * 4 + band) as u32;
            let c2 = (i1 * 4 + band + 1) as u32;
            let d = (i * 4 + band + 1) as u32;
            mesh.indices.extend_from_slice(&[a, b, c2, a, c2, d]);
        }
    }
    mesh
}

pub fn draw(p: &Painter, icon: Icon, rect: Rect, color: Color32) {
    let s = rect.width();
    let r = rect;
    let w = 0.085; // default stroke weight in icon units
    match icon {
        Icon::Play => rounded_poly(p, r, &[(-0.24, -0.34), (0.38, 0.0), (-0.24, 0.34)], 0.115, color),
        Icon::Pause => {
            for x in [-0.19f32, 0.07] {
                let rc = Rect::from_min_max(pt(r, x, -0.32), pt(r, x + 0.13, 0.32));
                p.rect_filled(rc, s * 0.065, color);
            }
        }
        Icon::Prev => {
            let bar = Rect::from_min_max(pt(r, -0.40, -0.32), pt(r, -0.27, 0.32));
            p.rect_filled(bar, s * 0.065, color);
            rounded_poly(p, r, &[(0.39, -0.34), (-0.25, 0.0), (0.39, 0.34)], 0.105, color);
        }
        Icon::Next => {
            let bar = Rect::from_min_max(pt(r, 0.27, -0.32), pt(r, 0.40, 0.32));
            p.rect_filled(bar, s * 0.065, color);
            rounded_poly(p, r, &[(-0.39, -0.34), (0.25, 0.0), (-0.39, 0.34)], 0.105, color);
        }
        Icon::Shuffle => {
            poly(p, r, &[(-0.40, -0.25), (-0.20, -0.25), (0.16, 0.25), (0.32, 0.25)], false, w, color);
            poly(p, r, &[(-0.40, 0.25), (-0.22, 0.25), (-0.09, 0.085)], false, w, color);
            poly(p, r, &[(0.066, -0.085), (0.16, -0.25), (0.32, -0.25)], false, w, color);
            poly(p, r, &[(0.22, 0.13), (0.34, 0.25), (0.22, 0.37)], false, w, color);
            poly(p, r, &[(0.22, -0.37), (0.34, -0.25), (0.22, -0.13)], false, w, color);
        }
        Icon::Repeat | Icon::RepeatOne => {
            // two half-circle arrows
            arc(p, r, 0.0, 0.0, 0.32, 200.0, 340.0, w, color);
            tri(p, r, [(0.17, -0.21), (0.36, -0.09), (0.17, -0.02)], color);
            arc(p, r, 0.0, 0.0, 0.32, 20.0, 160.0, w, color);
            tri(p, r, [(-0.17, 0.21), (-0.36, 0.09), (-0.17, 0.02)], color);
            if icon == Icon::RepeatOne {
                p.text(
                    pt(r, 0.0, -0.01),
                    eframe::egui::Align2::CENTER_CENTER,
                    "1",
                    eframe::egui::FontId::new(s * 0.42, eframe::egui::FontFamily::Proportional),
                    color,
                );
            }
        }
        Icon::Heart | Icon::HeartFilled => {
            // scaled implicit heart curve
            let n = 44;
            let pts: Vec<(f32, f32)> = (0..n)
                .map(|i| {
                    let t = i as f32 / n as f32 * std::f32::consts::TAU;
                    let x = 16.0 * t.sin().powi(3);
                    let y = 13.0 * t.cos() - 5.0 * (2.0 * t).cos() - 2.0 * (3.0 * t).cos() - (4.0 * t).cos();
                    (x / 34.0, -y / 34.0 - 0.02)
                })
                .collect();
            if icon == Icon::HeartFilled {
                tri(p, r, [(-0.40, 0.02), (0.40, 0.02), (0.0, 0.42)], color);
                dot(p, r, -0.20, -0.11, 0.235, color);
                dot(p, r, 0.20, -0.11, 0.235, color);
            }
            poly(p, r, &pts, true, w, color);
        }
        Icon::Search => {
            p.circle_stroke(pt(r, -0.07, -0.07), 0.24 * s, Stroke::new(w * s, color));
            line(p, r, (0.11, 0.11), (0.37, 0.37), 0.095, color);
        }
        Icon::Home => {
            poly(
                p,
                r,
                &[
                    (-0.33, 0.38),
                    (-0.33, 0.02),
                    (-0.46, 0.02),
                    (0.0, -0.38),
                    (0.46, 0.02),
                    (0.33, 0.02),
                    (0.33, 0.38),
                    (-0.33, 0.38),
                ],
                false,
                w,
                color,
            );
            poly(p, r, &[(-0.09, 0.38), (-0.09, 0.14), (0.09, 0.14), (0.09, 0.38)], false, w * 0.9, color);
        }
        Icon::Library => {
            line(p, r, (-0.42, -0.32), (-0.42, 0.32), 0.09, color);
            line(p, r, (-0.27, -0.32), (-0.27, 0.32), 0.09, color);
            let body = Rect::from_min_max(pt(r, -0.13, -0.32), pt(r, 0.42, 0.32));
            p.rect_stroke(body, s * 0.07, Stroke::new(w * s, color));
            dot(p, r, 0.045, 0.16, 0.075, color);
            line(p, r, (0.105, 0.16), (0.105, -0.16), 0.06, color);
            line(p, r, (0.105, -0.16), (0.24, -0.10), 0.06, color);
        }
        Icon::Gear => {
            // One feathered mesh (see `gear_mesh`): no overlapping shapes, no seams.
            p.add(Shape::mesh(gear_mesh(r, color)));
        }
        Icon::More => {
            for x in [-0.25f32, 0.0, 0.25] {
                dot(p, r, x, 0.0, 0.06, color);
            }
        }
        Icon::MoreV => {
            for y in [-0.25f32, 0.0, 0.25] {
                dot(p, r, 0.0, y, 0.06, color);
            }
        }
        Icon::Back => {
            line(p, r, (-0.28, 0.0), (0.30, 0.0), 0.10, color);
            poly(p, r, &[(-0.06, -0.22), (-0.29, 0.0), (-0.06, 0.22)], false, 0.10, color);
        }
        Icon::Lyrics => {
            poly(p, r, &[(-0.38, -0.24), (0.06, -0.24)], false, w, color);
            poly(p, r, &[(-0.38, 0.0), (0.16, 0.0)], false, w, color);
            poly(p, r, &[(-0.38, 0.24), (-0.14, 0.24)], false, w, color);
            dot(p, r, 0.24, 0.25, 0.085, color);
            line(p, r, (0.305, 0.25), (0.305, -0.18), 0.065, color);
            poly(p, r, &[(0.305, -0.18), (0.44, -0.10)], false, 0.065, color);
        }
        Icon::Folder => {
            poly(
                p,
                r,
                &[
                    (-0.42, -0.28),
                    (-0.14, -0.28),
                    (-0.04, -0.18),
                    (0.42, -0.18),
                    (0.42, 0.30),
                    (-0.42, 0.30),
                    (-0.42, -0.28),
                ],
                false,
                w,
                color,
            );
        }
        Icon::Rescan => {
            arc(p, r, 0.0, 0.0, 0.30, -50.0, 240.0, w, color);
            // arrow head at the end (240°)
            let a = 240f32.to_radians();
            let tip = (0.30 * a.cos(), 0.30 * a.sin());
            let t = (-a.sin(), a.cos());
            let px = a.cos();
            let py = a.sin();
            let p1 = (tip.0 - t.0 * 0.16 + px * 0.12, tip.1 - t.1 * 0.16 + py * 0.12);
            let p2 = (tip.0 - t.0 * 0.16 - px * 0.12, tip.1 - t.1 * 0.16 - py * 0.12);
            tri(p, r, [tip, p1, p2], color);
        }
        Icon::Volume => {
            // Soft flared horn + three round-capped arcs (reference glyph).
            // Natural units: ink spans x -0.5..0.39, y -0.38..0.38; remapped so the ink box is centred and 1.0 wide.
            let k = 1.1236f32;
            let ox = 0.055f32;
            let q = |x: f32, y: f32| pt(r, (x + ox) * k, y * k);
            let qx = |x: f32| pt(r, (x + ox) * k, 0.0).x;
            let qy = |y: f32| pt(r, 0.0, y * k).y;
            // back block
            p.rect_filled(
                Rect::from_min_max(q(-0.50, -0.17), q(-0.285, 0.17)),
                s * 0.062,
                color,
            );
            // horn silhouette (clockwise from the top shoulder)
            let mut outline: Vec<Pos2> = Vec::with_capacity(64);
            for (x, y) in cubic((-0.335, -0.172), (-0.24, -0.172), (-0.185, -0.19), (-0.135, -0.255), 8) {
                outline.push(q(x, y));
            }
            for (x, y) in cubic((-0.135, -0.255), (-0.105, -0.30), (-0.085, -0.345), (-0.065, -0.38), 8) {
                outline.push(q(x, y));
            }
            for i in 0..=8 {
                let a = (-90.0 + 90.0 * i as f32 / 8.0).to_radians();
                outline.push(q(-0.065 + 0.085 * a.cos(), -0.295 + 0.085 * a.sin()));
            }
            outline.push(q(0.020, 0.295));
            for i in 0..=8 {
                let a = (90.0 * i as f32 / 8.0).to_radians();
                outline.push(q(-0.065 + 0.085 * a.cos(), 0.295 + 0.085 * a.sin()));
            }
            for (x, y) in cubic((-0.065, 0.38), (-0.085, 0.345), (-0.105, 0.30), (-0.135, 0.255), 8) {
                outline.push(q(x, y));
            }
            for (x, y) in cubic((-0.135, 0.255), (-0.185, 0.19), (-0.24, 0.172), (-0.335, 0.172), 8) {
                outline.push(q(x, y));
            }
            p.add(Shape::convex_polygon(outline, color, Stroke::NONE));
            // seam between block and shoulder
            p.rect_filled(
                Rect::from_min_max(pos2(qx(-0.335), qy(-0.172)), pos2(qx(-0.28), qy(0.172))),
                0.0,
                color,
            );
            // three arcs centred at the horn mouth
            let acx = (0.025 + ox) * k;
            let aw = 0.105f32;
            for (r_u, half) in [(0.185f32, 58.0f32), (0.275, 50.0), (0.365, 44.0)] {
                arc_round(p, r, acx, 0.0, r_u * k, -half, half, aw, color);
            }
        }
        Icon::Speed => {
            // speedometer: dome arc, needle up-right, hub dot
            arc_round(p, r, 0.0, 0.26, 0.58, 200.0, 340.0, 0.095, color);
            let a = 58f32.to_radians();
            line(p, r, (0.0, 0.26), (0.36 * a.cos(), 0.26 - 0.36 * a.sin()), 0.095, color);
            dot(p, r, 0.0, 0.26, 0.068, color);
        }
        Icon::Close => {
            line(p, r, (-0.26, -0.26), (0.26, 0.26), 0.10, color);
            line(p, r, (0.26, -0.26), (-0.26, 0.26), 0.10, color);
        }
        Icon::Equalizer => {
            for (x, h) in [(-0.22f32, 0.30f32), (0.0, 0.64), (0.22, 0.44)] {
                let rc = Rect::from_min_max(pt(r, x - 0.07, -h / 2.0), pt(r, x + 0.07, h / 2.0));
                p.rect_filled(rc, s * 0.05, color);
            }
        }
        Icon::Sliders => {
            // three vertical faders with round knobs (equalizer / mixer glyph)
            for (i, ky) in [0.19f32, -0.204, 0.034].iter().enumerate() {
                let x = (i as f32 - 1.0) * 0.30;
                let track = Rect::from_min_max(pt(r, x - 0.0425, -0.34), pt(r, x + 0.0425, 0.34));
                p.rect_filled(track, s * 0.0425, with_alpha(color, 0.45));
                p.circle_filled(pt(r, x, *ky), s * 0.115, color);
            }
        }
        Icon::Check => {
            poly(p, r, &[(-0.28, 0.02), (-0.08, 0.22), (0.30, -0.20)], false, 0.11, color);
        }
        Icon::Edit => {
            // pencil body
            poly(
                p,
                r,
                &[(-0.34, 0.34), (-0.26, 0.10), (0.16, -0.32), (0.32, -0.16), (-0.10, 0.26), (-0.34, 0.34)],
                false,
                w,
                color,
            );
            line(p, r, (0.08, -0.24), (0.24, -0.08), w * 0.9, color);
            line(p, r, (-0.34, 0.34), (-0.10, 0.26), w * 0.9, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::vec2;

    #[test]
    fn gear_silhouette_matches_reference_profile() {
        // outer radius in R units sampled like the reference measurements
        assert!((gear_radius(0.0) - 1.0).abs() < 1e-4);
        assert!((gear_radius(45f32.to_radians()) - 1.0).abs() < 1e-4);
        assert!((gear_radius(10f32.to_radians()) - 0.925).abs() < 0.01);
        assert!((gear_radius(20f32.to_radians()) - 0.68).abs() < 1e-4);
        assert!((gear_radius(22.5f32.to_radians()) - 0.68).abs() < 1e-4);
    }

    #[test]
    fn gear_is_one_feathered_mesh() {
        let r = Rect::from_min_size(pos2(0.0, 0.0), vec2(24.0, 24.0));
        let c = Color32::from_rgb(10, 20, 30);
        let m = gear_mesh(r, c);
        assert_eq!(m.vertices.len(), 96 * 4);
        assert_eq!(m.indices.len(), 96 * 3 * 6);
        assert!(m.indices.iter().all(|&i| (i as usize) < m.vertices.len()));
        for i in 0..96 {
            let ring = &m.vertices[i * 4..i * 4 + 4];
            assert_eq!(ring[0].color.a(), 0, "outer feather transparent");
            assert_eq!(ring[1].color, c);
            assert_eq!(ring[2].color, c);
            assert_eq!(ring[3].color.a(), 0, "bore feather transparent");
            // radii strictly decrease: outer feather > silhouette > bore > bore feather
            let rad = |v: &Vertex| ((v.pos.x - r.center().x).powi(2) + (v.pos.y - r.center().y).powi(2)).sqrt();
            assert!(rad(&ring[0]) > rad(&ring[1]) && rad(&ring[1]) > rad(&ring[2]) && rad(&ring[2]) > rad(&ring[3]));
        }
        // tooth peak at 0 deg: 0.44 * 24 + 1 px feather; valley at 22.5 deg: 0.68 * 0.44 * 24
        assert!((m.vertices[0].pos.x - (r.center().x + 0.44 * 24.0 + 1.0)).abs() < 0.02);
        let vi = 6; // 6 / 96 * 360 = 22.5 deg
        let want = (0.68 * 0.44 * 24.0 + 1.0) * (22.5f32.to_radians().cos());
        assert!((m.vertices[vi * 4].pos.x - r.center().x - want).abs() < 0.05);
    }
}
