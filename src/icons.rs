// Hand-drawn vector icons (no icon font, no bitmaps) so everything stays crisp at any DPI.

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
    Close,
    Equalizer,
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

pub fn draw(p: &Painter, icon: Icon, rect: Rect, color: Color32) {
    let s = rect.width();
    let r = rect;
    let w = 0.085; // default stroke weight in icon units
    match icon {
        Icon::Play => tri(p, r, [(-0.22, -0.32), (0.36, 0.0), (-0.22, 0.32)], color),
        Icon::Pause => {
            for x in [-0.19f32, 0.07] {
                let rc = Rect::from_min_max(pt(r, x, -0.32), pt(r, x + 0.13, 0.32));
                p.rect_filled(rc, s * 0.05, color);
            }
        }
        Icon::Prev => {
            let bar = Rect::from_min_max(pt(r, -0.40, -0.32), pt(r, -0.27, 0.32));
            p.rect_filled(bar, s * 0.045, color);
            tri(p, r, [(0.36, -0.32), (-0.20, 0.0), (0.36, 0.32)], color);
        }
        Icon::Next => {
            let bar = Rect::from_min_max(pt(r, 0.27, -0.32), pt(r, 0.40, 0.32));
            p.rect_filled(bar, s * 0.045, color);
            tri(p, r, [(-0.36, -0.32), (0.20, 0.0), (-0.36, 0.32)], color);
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
            for k in 0..8 {
                let a = (k as f32 * 45.0).to_radians();
                let (sa, ca) = a.sin_cos();
                line(p, r, (0.25 * ca, 0.25 * sa), (0.37 * ca, 0.37 * sa), 0.115, color);
            }
            p.circle_stroke(pt(r, 0.0, 0.0), 0.215 * s, Stroke::new(w * 1.15 * s, color));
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
            tri(p, r, [(-0.22, -0.09), (-0.06, -0.28), (-0.06, 0.28), ], color);
            tri(p, r, [(-0.22, 0.09), (-0.06, 0.28), (-0.06, -0.28)], color);
            let bar = Rect::from_min_max(pt(r, -0.42, -0.09), pt(r, -0.22, 0.09));
            p.rect_filled(bar, 0.0, color);
            arc(p, r, -0.02, 0.0, 0.20, -45.0, 45.0, w, color);
            arc(p, r, -0.02, 0.0, 0.36, -45.0, 45.0, w, color);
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
