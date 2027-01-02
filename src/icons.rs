// Hand-drawn vector icons (no icon font, no bitmaps) so everything stays crisp at any DPI.

use eframe::egui::{pos2, Color32, Painter, Pos2, Rect, Shape, Stroke};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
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
    SearchFilled,
    Home,
    HomeFilled,
    Library,
    LibraryFilled,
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

// ── Material Symbols Rounded SVGs: exact path rendering ─────────────────────────────────────────
// The icons below are drawn from their source SVG path data (viewBox 0 0 24 24) into a
// coverage texture bucketed to the on-screen pixel size, then painted tinted.
// Fill uses even-odd scanline coverage (holes stay transparent, so the pill shows through);
// strokes use a distance field (round caps and joins).

struct PathLex<'a> {
    b: &'a [u8],
    i: usize,
}

impl PathLex<'_> {
    fn sep(&mut self) {
        while self.i < self.b.len() && (self.b[self.i].is_ascii_whitespace() || self.b[self.i] == b',') {
            self.i += 1;
        }
    }

    fn num(&mut self) -> Option<f32> {
        self.sep();
        let start = self.i;
        if self.i < self.b.len() && (self.b[self.i] == b'+' || self.b[self.i] == b'-') {
            self.i += 1;
        }
        let mut digits = false;
        while self.i < self.b.len() && self.b[self.i].is_ascii_digit() {
            self.i += 1;
            digits = true;
        }
        if self.i < self.b.len() && self.b[self.i] == b'.' {
            self.i += 1;
            while self.i < self.b.len() && self.b[self.i].is_ascii_digit() {
                self.i += 1;
                digits = true;
            }
        }
        if digits && self.i < self.b.len() && (self.b[self.i] == b'e' || self.b[self.i] == b'E') {
            let save = self.i;
            self.i += 1;
            if self.i < self.b.len() && (self.b[self.i] == b'+' || self.b[self.i] == b'-') {
                self.i += 1;
            }
            let mut exp_digits = false;
            while self.i < self.b.len() && self.b[self.i].is_ascii_digit() {
                self.i += 1;
                exp_digits = true;
            }
            if !exp_digits {
                self.i = save;
            }
        }
        if !digits {
            self.i = start;
            return None;
        }
        std::str::from_utf8(&self.b[start..self.i]).ok()?.parse().ok()
    }
}

fn svg_arc(x1: f32, y1: f32, mut rx: f32, mut ry: f32, rot_deg: f32, large: bool, sweep: bool, x2: f32, y2: f32, out: &mut Vec<(f32, f32)>) {
    use std::f32::consts::{PI, TAU};
    if rx == 0.0 || ry == 0.0 {
        out.push((x2, y2));
        return;
    }
    rx = rx.abs();
    ry = ry.abs();
    let phi = rot_deg.to_radians();
    let (sp, cp) = phi.sin_cos();
    let dx = (x1 - x2) * 0.5;
    let dy = (y1 - y2) * 0.5;
    let x1p = cp * dx + sp * dy;
    let y1p = -sp * dx + cp * dy;
    let lam = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
    if lam > 1.0 {
        let k = lam.sqrt();
        rx *= k;
        ry *= k;
    }
    let num = (rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p).max(0.0);
    let den = rx * rx * y1p * y1p + ry * ry * x1p * x1p;
    let mut coef = if den > 0.0 { (num / den).sqrt() } else { 0.0 };
    if large == sweep {
        coef = -coef;
    }
    let cxp = coef * rx * y1p / ry;
    let cyp = -coef * ry * x1p / rx;
    let cx = cp * cxp - sp * cyp + (x1 + x2) * 0.5;
    let cy = sp * cxp + cp * cyp + (y1 + y2) * 0.5;
    let angle = |ux: f32, uy: f32, vx: f32, vy: f32| -> f32 {
        let dot = ux * vx + uy * vy;
        let len = (ux * ux + uy * uy).sqrt() * (vx * vx + vy * vy).sqrt();
        let mut a = (dot / len.max(1e-9)).clamp(-1.0, 1.0).acos();
        if ux * vy - uy * vx < 0.0 {
            a = -a;
        }
        a
    };
    let ux = (x1p - cxp) / rx;
    let uy = (y1p - cyp) / ry;
    let vx = (-x1p - cxp) / rx;
    let vy = (-y1p - cyp) / ry;
    let theta1 = angle(1.0, 0.0, ux, uy);
    let mut dtheta = angle(ux, uy, vx, vy);
    if !sweep && dtheta > 0.0 {
        dtheta -= TAU;
    }
    if sweep && dtheta < 0.0 {
        dtheta += TAU;
    }
    let n = ((dtheta.abs() / (PI / 32.0)).ceil() as usize).max(1);
    for k in 1..=n {
        let t = theta1 + dtheta * k as f32 / n as f32;
        let (st, ct) = t.sin_cos();
        out.push((cx + cp * rx * ct - sp * ry * st, cy + sp * rx * ct + cp * ry * st));
    }
}

/// Parses the SVG path subset used by the icons: M/L/H/V/Q/A/Z (absolute and relative).
fn parse_svg_path(d: &str) -> Vec<(Vec<(f32, f32)>, bool)> {
    let mut lex = PathLex { b: d.as_bytes(), i: 0 };
    let mut subs: Vec<(Vec<(f32, f32)>, bool)> = Vec::new();
    let mut cur: Vec<(f32, f32)> = Vec::new();
    let mut pos = (0.0f32, 0.0f32);
    let mut start = pos;
    while !d.is_empty() {
        lex.sep();
        if lex.i >= lex.b.len() {
            break;
        }
        let cmd = lex.b[lex.i];
        if !cmd.is_ascii_alphabetic() {
            break;
        }
        lex.i += 1;
        if cmd == b'Z' || cmd == b'z' {
            if cur.len() > 1 {
                subs.push((std::mem::take(&mut cur), true));
            } else {
                cur.clear();
            }
            pos = start;
            continue;
        }
        let rel = cmd.is_ascii_lowercase();
        let mut first = true;
        loop {
            lex.sep();
            if lex.i >= lex.b.len() || lex.b[lex.i].is_ascii_alphabetic() {
                break;
            }
            let (ox, oy) = if rel { pos } else { (0.0, 0.0) };
            match cmd.to_ascii_uppercase() {
                b'M' => {
                    let (Some(x), Some(y)) = (lex.num(), lex.num()) else { break };
                    let p = (x + ox, y + oy);
                    if first {
                        if cur.len() > 1 {
                            subs.push((std::mem::take(&mut cur), false));
                        } else {
                            cur.clear();
                        }
                        cur.push(p);
                        start = p;
                    } else {
                        cur.push(p);
                    }
                    pos = p;
                }
                b'L' => {
                    let (Some(x), Some(y)) = (lex.num(), lex.num()) else { break };
                    pos = (x + ox, y + oy);
                    cur.push(pos);
                }
                b'H' => {
                    let Some(x) = lex.num() else { break };
                    pos = (x + ox, pos.1);
                    cur.push(pos);
                }
                b'V' => {
                    let Some(y) = lex.num() else { break };
                    pos = (pos.0, y + oy);
                    cur.push(pos);
                }
                b'Q' => {
                    let (Some(cx), Some(cy), Some(x), Some(y)) = (lex.num(), lex.num(), lex.num(), lex.num()) else { break };
                    let c = (cx + ox, cy + oy);
                    let e = (x + ox, y + oy);
                    let p0 = pos;
                    for k in 1..=16 {
                        let t = k as f32 / 16.0;
                        let mt = 1.0 - t;
                        cur.push((
                            mt * mt * p0.0 + 2.0 * mt * t * c.0 + t * t * e.0,
                            mt * mt * p0.1 + 2.0 * mt * t * c.1 + t * t * e.1,
                        ));
                    }
                    pos = e;
                }
                b'A' => {
                    let (Some(rx), Some(ry), Some(rot), Some(large), Some(sweep), Some(x), Some(y)) =
                        (lex.num(), lex.num(), lex.num(), lex.num(), lex.num(), lex.num(), lex.num())
                    else {
                        break;
                    };
                    let e = (x + ox, y + oy);
                    svg_arc(pos.0, pos.1, rx, ry, rot, large != 0.0, sweep != 0.0, e.0, e.1, &mut cur);
                    pos = e;
                }
                _ => break,
            }
            first = false;
        }
    }
    if cur.len() > 1 {
        subs.push((cur, false));
    }
    subs
}

fn blend_at(cov: &mut [f32], idx: usize, c: f32, alpha: f32) {
    if c <= 0.0 {
        return;
    }
    let c = c * alpha;
    cov[idx] = 1.0 - (1.0 - cov[idx]) * (1.0 - c);
}

fn add_span(cov: &mut [f32], row: usize, a: f32, b: f32, w: f32, res: usize) {
    let a = a.clamp(0.0, res as f32);
    let b = b.clamp(0.0, res as f32);
    if b <= a {
        return;
    }
    let ia = a.floor() as usize;
    let ib = (b.ceil() as usize).min(res);
    for px in ia..ib {
        let l = a.max(px as f32);
        let r = b.min(px as f32 + 1.0);
        if r > l {
            cov[row * res + px] += (r - l) * w;
        }
    }
}

/// Even-odd scanline fill over closed subpaths, with 8 subrows per pixel row.
fn fill_paths(cov: &mut [f32], paths: &[&str], alpha: f32, res: usize) {
    const SUB: usize = 8;
    let scale = res as f32 / 24.0;
    let mut edges: Vec<(f32, f32, f32, f32)> = Vec::new();
    for d in paths {
        for (pts, _) in parse_svg_path(d) {
            let n = pts.len();
            for i in 0..n {
                let a = pts[i];
                let b = pts[(i + 1) % n];
                if (a.1 - b.1).abs() > 1e-6 {
                    edges.push((a.0, a.1, b.0, b.1));
                }
            }
        }
    }
    let mut tmp = vec![0.0f32; res * res];
    let mut xs: Vec<f32> = Vec::new();
    for row in 0..res {
        for s in 0..SUB {
            let y = (row as f32 + (s as f32 + 0.5) / SUB as f32) / scale;
            xs.clear();
            for &(x1, y1, x2, y2) in &edges {
                if (y1 > y) != (y2 > y) {
                    xs.push((x1 + (y - y1) * (x2 - x1) / (y2 - y1)) * scale);
                }
            }
            xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let mut k = 0;
            while k + 1 < xs.len() {
                add_span(&mut tmp, row, xs[k], xs[k + 1], 1.0 / SUB as f32, res);
                k += 2;
            }
        }
    }
    for i in 0..cov.len() {
        let c = tmp[i].min(1.0) * alpha;
        if c > 0.0 {
            cov[i] = 1.0 - (1.0 - cov[i]) * (1.0 - c);
        }
    }
}

/// Round-capped / round-joined stroke coverage via the distance field of its polyline segments.
fn stroke_path(cov: &mut [f32], paths: &[&str], width: f32, res: usize) {
    let scale = res as f32 / 24.0;
    let mut segs: Vec<(f32, f32, f32, f32)> = Vec::new();
    for d in paths {
        for (pts, closed) in parse_svg_path(d) {
            let n = pts.len();
            let m = if closed { n } else { n.saturating_sub(1) };
            for i in 0..m {
                let a = pts[i];
                let b = pts[(i + 1) % n];
                segs.push((a.0 * scale, a.1 * scale, b.0 * scale, b.1 * scale));
            }
        }
    }
    let hw = width * 0.5 * scale;
    for row in 0..res {
        for col in 0..res {
            let px = col as f32 + 0.5;
            let py = row as f32 + 0.5;
            let mut best = 0.0f32;
            for &(x1, y1, x2, y2) in &segs {
                let dx = x2 - x1;
                let dy = y2 - y1;
                let l2 = dx * dx + dy * dy;
                let t = if l2 > 1e-9 { (((px - x1) * dx + (py - y1) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
                let qx = x1 + dx * t - px;
                let qy = y1 + dy * t - py;
                let c = (hw + 0.5 - (qx * qx + qy * qy).sqrt()).clamp(0.0, 1.0);
                if c > best {
                    best = c;
                    if best >= 1.0 {
                        break;
                    }
                }
            }
            if best > 0.0 {
                blend_at(cov, row * res + col, best, 1.0);
            }
        }
    }
}

fn fill_circle(cov: &mut [f32], cx: f32, cy: f32, rad: f32, alpha: f32, res: usize) {
    let scale = res as f32 / 24.0;
    let ccx = cx * scale;
    let ccy = cy * scale;
    let r = rad * scale;
    let x0 = ((ccx - r - 1.0).floor().max(0.0)) as usize;
    let x1 = ((ccx + r + 1.0).ceil().min(res as f32)) as usize;
    let y0 = ((ccy - r - 1.0).floor().max(0.0)) as usize;
    let y1 = ((ccy + r + 1.0).ceil().min(res as f32)) as usize;
    for row in y0..y1 {
        for col in x0..x1 {
            let dx = col as f32 + 0.5 - ccx;
            let dy = row as f32 + 0.5 - ccy;
            let c = (r + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0);
            blend_at(cov, row * res + col, c, alpha);
        }
    }
}

fn stroke_circle(cov: &mut [f32], cx: f32, cy: f32, rad: f32, width: f32, res: usize) {
    let scale = res as f32 / 24.0;
    let ccx = cx * scale;
    let ccy = cy * scale;
    let r = rad * scale;
    let hw = width * 0.5 * scale;
    let x0 = ((ccx - r - hw - 1.0).floor().max(0.0)) as usize;
    let x1 = ((ccx + r + hw + 1.0).ceil().min(res as f32)) as usize;
    let y0 = ((ccy - r - hw - 1.0).floor().max(0.0)) as usize;
    let y1 = ((ccy + r + hw + 1.0).ceil().min(res as f32)) as usize;
    for row in y0..y1 {
        for col in x0..x1 {
            let dx = col as f32 + 0.5 - ccx;
            let dy = row as f32 + 0.5 - ccy;
            let c = (hw + 0.5 - ((dx * dx + dy * dy).sqrt() - r).abs()).clamp(0.0, 1.0);
            blend_at(cov, row * res + col, c, 1.0);
        }
    }
}

fn build_icon_coverage(icon: Icon, res: usize) -> Vec<f32> {
    let mut cov = vec![0.0f32; res * res];
    match icon {
        Icon::Home => {
            stroke_path(&mut cov, &["M10.9 4.15a1.75 1.75 0 0 1 2.2 0l5.95 4.86a2.1 2.1 0 0 1 .77 1.62V17.9a2.1 2.1 0 0 1-2.1 2.1H6.28a2.1 2.1 0 0 1-2.1-2.1v-7.27a2.1 2.1 0 0 1 .77-1.62Z"], 1.9, res);
            stroke_path(&mut cov, &["M9.8 19.9v-4.2a2.2 2.2 0 0 1 4.4 0v4.2"], 1.9, res);
        }
        Icon::HomeFilled => {
            fill_paths(&mut cov, &["M10.75 3.68a2 2 0 0 1 2.5 0l6.25 5.15a2.5 2.5 0 0 1 .9 1.92V18.2a2.6 2.6 0 0 1-2.6 2.6h-3.1a.9.9 0 0 1-.9-.9v-4.4a1.8 1.8 0 0 0-3.6 0v4.4a.9.9 0 0 1-.9.9H6.2a2.6 2.6 0 0 1-2.6-2.6v-7.45a2.5 2.5 0 0 1 .9-1.92Z"], 1.0, res);
        }
        Icon::Search => {
            stroke_circle(&mut cov, 10.4, 10.4, 6.1, 1.95, res);
            stroke_path(&mut cov, &["M14.95 14.95L19.6 19.6"], 1.95, res);
        }
        Icon::SearchFilled => {
            // Filled state thickens the ring and handle only; the lens stays transparent so the
            // tab pill does not show a lighter disc inside the magnifier.
            stroke_circle(&mut cov, 10.4, 10.4, 6.1, 2.65, res);
            stroke_path(&mut cov, &["M15.0 15.0L19.6 19.6"], 2.8, res);
        }
        Icon::Library => {
            stroke_path(&mut cov, &["M4.0 8.2v9.6a2.8 2.8 0 0 0 2.8 2.8h9.6"], 1.85, res);
            stroke_path(&mut cov, &["M10.2 3.4H17.6A3 3 0 0 1 20.6 6.4V13.8A3 3 0 0 1 17.6 16.8H10.2A3 3 0 0 1 7.2 13.8V6.4A3 3 0 0 1 10.2 3.4Z"], 1.85, res);
            fill_circle(&mut cov, 12.4, 12.0, 1.85, 1.0, res);
            stroke_path(&mut cov, &["M13.525 12.0V6.975h2.525"], 1.65, res);
        }
        Icon::LibraryFilled => {
            stroke_path(&mut cov, &["M3.9 7.9v9.9a2.9 2.9 0 0 0 2.9 2.9h9.9"], 2.0, res);
            fill_paths(&mut cov, &["M10.3 3.4H17.5A3.1 3.1 0 0 1 20.6 6.5V13.7A3.1 3.1 0 0 1 17.5 16.8H10.3A3.1 3.1 0 0 1 7.2 13.7V6.5A3.1 3.1 0 0 1 10.3 3.4ZM14.35 12A1.95 1.95 0 1 1 12.7 10.073V6.975A0.825 0.825 0 0 1 13.525 6.15H16.05A0.825 0.825 0 0 1 16.05 7.8H14.35Z"], 1.0, res);
        }
        Icon::Gear => {
            fill_paths(&mut cov, &["M9.21 6.06 Q9.99 5.61 10.07 4.71 L10.18 3.55 Q10.27 2.66 11.17 2.66 L12.83 2.66 Q13.73 2.66 13.82 3.55 L13.93 4.71 Q14.01 5.61 14.79 6.06 L15.75 6.61 Q16.53 7.06 17.35 6.69 L18.40 6.20 Q19.22 5.83 19.67 6.61 L20.51 8.05 Q20.96 8.83 20.22 9.35 L19.27 10.03 Q18.54 10.55 18.54 11.45 L18.54 12.55 Q18.54 13.45 19.27 13.97 L20.22 14.65 Q20.96 15.17 20.51 15.95 L19.67 17.39 Q19.22 18.17 18.40 17.80 L17.35 17.31 Q16.53 16.94 15.75 17.39 L14.79 17.94 Q14.01 18.39 13.93 19.29 L13.82 20.45 Q13.73 21.34 12.83 21.34 L11.17 21.34 Q10.27 21.34 10.18 20.45 L10.07 19.29 Q9.99 18.39 9.21 17.94 L8.25 17.39 Q7.47 16.94 6.65 17.31 L5.60 17.80 Q4.78 18.17 4.33 17.39 L3.49 15.95 Q3.04 15.17 3.78 14.65 L4.73 13.97 Q5.46 13.45 5.46 12.55 L5.46 11.45 Q5.46 10.55 4.73 10.03 L3.78 9.35 Q3.04 8.83 3.49 8.05 L4.33 6.61 Q4.78 5.83 5.60 6.20 L6.65 6.69 Q7.47 7.06 8.25 6.61 Z M15.3 12A3.3 3.3 0 1 1 8.7 12A3.3 3.3 0 1 1 15.3 12Z"], 1.0, res);
        }
        Icon::Lyrics => {
            stroke_path(&mut cov, &["M3.6 7.2H13.4M3.6 12H12.2M3.6 16.8H9.2"], 2.35, res);
            fill_circle(&mut cov, 15.3, 16.5, 2.55, 1.0, res);
            stroke_path(&mut cov, &["M17.1 16.5V7.3H20.4"], 2.15, res);
        }
        Icon::Rescan => {
            stroke_path(&mut cov, &["M18.92 13.98A7.2 7.2 0 1 1 17.35 7.18"], 2.55, res);
            stroke_path(&mut cov, &["M17.85 3.25V7.65H13.45"], 2.55, res);
        }
        Icon::Volume => {
            // Flared horn silhouette + back block + three round-capped arcs, rasterised through
            // the even-odd scanline pipeline so the concave shoulders stay cut out.
            let k = 1.1236f32;
            let ox = 0.055f32;
            let u = |x: f32, y: f32| -> (f32, f32) { (12.0 + (x + ox) * k * 24.0, 12.0 + y * k * 24.0) };
            let mut horn: Vec<(f32, f32)> = Vec::with_capacity(64);
            horn.push(u(-0.335, -0.172));
            for (x, y) in cubic((-0.335, -0.172), (-0.24, -0.172), (-0.185, -0.19), (-0.135, -0.255), 8) {
                horn.push(u(x, y));
            }
            for (x, y) in cubic((-0.135, -0.255), (-0.105, -0.30), (-0.085, -0.345), (-0.065, -0.38), 8) {
                horn.push(u(x, y));
            }
            for i in 0..=8 {
                let a = (-90.0 + 90.0 * i as f32 / 8.0).to_radians();
                horn.push(u(-0.065 + 0.085 * a.cos(), -0.295 + 0.085 * a.sin()));
            }
            horn.push(u(0.020, 0.295));
            for i in 0..=8 {
                let a = (90.0 * i as f32 / 8.0).to_radians();
                horn.push(u(-0.065 + 0.085 * a.cos(), 0.295 + 0.085 * a.sin()));
            }
            for (x, y) in cubic((-0.065, 0.38), (-0.085, 0.345), (-0.105, 0.30), (-0.135, 0.255), 8) {
                horn.push(u(x, y));
            }
            for (x, y) in cubic((-0.135, 0.255), (-0.185, 0.19), (-0.24, 0.172), (-0.335, 0.172), 8) {
                horn.push(u(x, y));
            }
            let mut horn_d = format!("M{:.3} {:.3}", horn[0].0, horn[0].1);
            for p in &horn[1..] {
                horn_d.push_str(&format!("L{:.3} {:.3}", p.0, p.1));
            }
            horn_d.push('Z');
            fill_paths(&mut cov, &[horn_d.as_str()], 1.0, res);

            // back block with rounded corners
            let (bx0, by0) = u(-0.50, -0.17);
            let (bx1, by1) = u(-0.285, 0.17);
            let br = 0.062 * 24.0;
            let block = format!(
                "M{:.3} {:.3}L{:.3} {:.3}Q{:.3} {:.3} {:.3} {:.3}L{:.3} {:.3}Q{:.3} {:.3} {:.3} {:.3}L{:.3} {:.3}Q{:.3} {:.3} {:.3} {:.3}L{:.3} {:.3}Q{:.3} {:.3} {:.3} {:.3}Z",
                bx0 + br, by0, bx1 - br, by0, bx1, by0, bx1, by0 + br,
                bx1, by1 - br, bx1, by1, bx1 - br, by1,
                bx0 + br, by1, bx0, by1, bx0, by1 - br,
                bx0, by0 + br, bx0, by0, bx0 + br, by0
            );
            fill_paths(&mut cov, &[block.as_str()], 1.0, res);

            // seam between block and shoulder
            let (sx0, sy0) = u(-0.335, -0.172);
            let (sx1, sy1) = u(-0.28, 0.172);
            let seam = format!("M{:.3} {:.3}L{:.3} {:.3}L{:.3} {:.3}L{:.3} {:.3}Z", sx0, sy0, sx1, sy0, sx1, sy1, sx0, sy1);
            fill_paths(&mut cov, &[seam.as_str()], 1.0, res);

            // three round-capped arcs centred at the horn mouth
            let acx = 12.0 + (0.025 + ox) * k * 24.0;
            let mut arcs = String::new();
            for (r_u, half) in [(0.185f32, 58.0f32), (0.275, 50.0), (0.365, 44.0)] {
                let rad = r_u * k * 24.0;
                let h = half.to_radians();
                let x1 = acx + rad * (-h).cos();
                let y1 = 12.0 + rad * (-h).sin();
                let x2 = acx + rad * h.cos();
                let y2 = 12.0 + rad * h.sin();
                arcs.push_str(&format!("M{:.3} {:.3}A{:.3} {:.3} 0 0 1 {:.3} {:.3}", x1, y1, rad, rad, x2, y2));
            }
            stroke_path(&mut cov, &[arcs.as_str()], 0.105 * 24.0, res);
        }
        _ => {}
    }
    cov
}

thread_local! {
    static SVG_ICON_TEX: std::cell::RefCell<std::collections::HashMap<(Icon, usize), eframe::egui::TextureHandle>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

fn svg_icon_texture(ctx: &eframe::egui::Context, icon: Icon, px: usize) -> eframe::egui::TextureHandle {
    SVG_ICON_TEX.with(|cell| {
        let mut map = cell.borrow_mut();
        if let Some(t) = map.get(&(icon, px)) {
            return t.clone();
        }
        let cov = build_icon_coverage(icon, px);
        let pixels: Vec<Color32> = cov
            .iter()
            .map(|&a| Color32::from_rgba_unmultiplied(255, 255, 255, (a.clamp(0.0, 1.0) * 255.0).round() as u8))
            .collect();
        let img = eframe::egui::ColorImage { size: [px, px], pixels };
        let tex = ctx.load_texture(format!("pp-svg-{icon:?}-{px}"), img, eframe::egui::TextureOptions::LINEAR);
        map.insert((icon, px), tex.clone());
        tex
    })
}

/// Renders a Material Symbols Rounded icon from its exact SVG geometry, tinted `color`.
/// Textures are rasterised at fixed pixel buckets so scale-pop animation and DPI changes reuse a
/// small set of GPU textures; `TextureOptions::LINEAR` smooths the in-between sizes, and holes
/// stay transparent so the pill shows through.
pub fn draw_nav(p: &Painter, icon: Icon, rect: Rect, color: Color32) {
    let ppp = p.ctx().pixels_per_point();
    let raw = (rect.width() * ppp).ceil() as usize;
    let px = if raw <= 64 { 64 } else if raw <= 128 { 128 } else { 256 };
    let tex = svg_icon_texture(p.ctx(), icon, px);
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    p.image(tex.id(), rect, uv, color);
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
        Icon::Search | Icon::Home | Icon::Library | Icon::SearchFilled | Icon::HomeFilled | Icon::LibraryFilled => {
            draw_nav(p, icon, r, color);
        }
        Icon::Gear => {
            draw_nav(p, icon, r, color);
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
            draw_nav(p, icon, r, color);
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
            draw_nav(p, icon, r, color);
        }
        Icon::Volume => {
            draw_nav(p, icon, r, color);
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

    #[test]
    fn svg_gear_has_six_filled_teeth_and_round_bore() {
        let cov = build_icon_coverage(Icon::Gear, 128);
        let at = |x: f32, y: f32| cov[(y * 128.0 / 24.0) as usize * 128 + (x * 128.0 / 24.0) as usize];
        assert!(at(12.0, 3.2) > 0.9, "top tooth tip is filled");
        assert!(at(12.0, 12.0) < 0.05, "centre bore is transparent");
        assert!(at(12.0, 16.3) > 0.9, "ring below the bore is filled");
        assert!(at(5.0, 5.0) < 0.05, "corner is empty");
    }

    #[test]
    fn svg_home_door_and_search_ring_are_transparent() {
        let home = build_icon_coverage(Icon::HomeFilled, 128);
        let hat = |x: f32, y: f32| home[(y * 128.0 / 24.0) as usize * 128 + (x * 128.0 / 24.0) as usize];
        assert!(hat(12.0, 8.0) > 0.9, "roof is filled");
        assert!(hat(12.0, 18.5) < 0.05, "door cutout shows the pill through");
        let search = build_icon_coverage(Icon::Search, 128);
        let sat = |x: f32, y: f32| search[(y * 128.0 / 24.0) as usize * 128 + (x * 128.0 / 24.0) as usize];
        assert!(sat(10.4, 10.4) < 0.05, "lens interior is empty");
        assert!(sat(10.4, 4.3) > 0.8, "lens ring is stroked");
        assert!(sat(18.5, 18.5) > 0.8, "handle is stroked");
    }

    #[test]
    fn svg_volume_keeps_the_concave_shoulder_open() {
        let cov = build_icon_coverage(Icon::Volume, 128);
        let at = |x: f32, y: f32| cov[(y * 128.0 / 24.0) as usize * 128 + (x * 128.0 / 24.0) as usize];
        // The notch above the shoulder is outside the horn but inside its convex hull.
        assert!(at(8.63, 5.26) < 0.05, "concave shoulder notch stays empty");
        assert!(at(10.79, 12.0) > 0.9, "horn body is filled");
        assert!(at(3.0, 12.0) > 0.9, "back block is filled");
        assert!(at(21.57, 12.0) > 0.8, "middle sound arc is stroked");
    }
}
