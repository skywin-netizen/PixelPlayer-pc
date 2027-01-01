// Cover art: background decoding, organic blob masks for the home collage.

use crate::model::covers_dir;
use eframe::egui::{self, ColorImage, Context, TextureHandle, TextureOptions};
use std::sync::mpsc::{channel, Receiver, Sender};

#[derive(Clone)]
pub struct Thumb {
    pub w: u32,
    pub h: u32,
    /// square, straight-alpha RGBA
    pub rgba: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum CoverKind {
    Full,
    Thumb,
}

pub enum CoverMsg {
    Full { key: String, rgba: Vec<u8>, w: u32, h: u32 },
    Thumb { key: String, thumb: Thumb },
    Failed { key: String, kind: CoverKind },
}

pub struct CoverLoader {
    tx: Sender<(String, CoverKind)>,
    pub rx: Receiver<CoverMsg>,
}

impl CoverLoader {
    pub fn new(ctx: Context) -> Self {
        let (tx, rx) = channel::<(String, CoverKind)>();
        let (out_tx, out_rx) = channel::<CoverMsg>();
        std::thread::spawn(move || {
            let dir = covers_dir();
            while let Ok((key, kind)) = rx.recv() {
                let msg = decode_cover(&dir, &key, kind);
                if out_tx.send(msg).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        });
        Self { tx, rx: out_rx }
    }

    pub fn request_full(&self, key: &str) {
        let _ = self.tx.send((key.to_owned(), CoverKind::Full));
    }
    pub fn request_thumb(&self, key: &str) {
        let _ = self.tx.send((key.to_owned(), CoverKind::Thumb));
    }
}

/// Keys are either local cover file names or remote artwork URLs. URLs are cached on disk under a
/// hash of the URL so the same image is fetched only once.
pub fn cover_file_name(key: &str) -> String {
    if key.starts_with("http://") || key.starts_with("https://") {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in key.bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        format!("remote-{h:016x}.img")
    } else {
        key.to_owned()
    }
}

fn fetch_remote_cover(dir: &std::path::Path, url: &str, file: &std::path::Path) -> Result<(), String> {
    let resp = crate::net::request(
        "GET",
        url,
        &[
            ("Accept", "image/*,*/*".to_owned()),
            ("User-Agent", crate::accounts::WEB_UA.to_owned()),
        ],
        None,
    )?;
    if !(200..300).contains(&resp.status) || resp.body.len() < 128 {
        return Err(format!("artwork HTTP {}", resp.status));
    }
    let _ = std::fs::create_dir_all(dir);
    let mut tmp = file.as_os_str().to_owned();
    tmp.push(".part");
    let tmp = std::path::PathBuf::from(tmp);
    if let Err(e) = std::fs::write(&tmp, &resp.body) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    if let Err(e) = std::fs::rename(&tmp, file) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    Ok(())
}

fn decode_cover(dir: &std::path::Path, key: &str, kind: CoverKind) -> CoverMsg {
    let fail = |kind| CoverMsg::Failed {
        key: key.to_owned(),
        kind,
    };
    let remote = key.starts_with("http://") || key.starts_with("https://");
    let file = dir.join(cover_file_name(key));
    if remote && !file.exists() {
        if fetch_remote_cover(dir, key, &file).is_err() {
            return fail(kind);
        }
    }
    let Ok(bytes) = std::fs::read(&file) else {
        return fail(kind);
    };
    let img = match image::load_from_memory(&bytes) {
        Ok(img) => img,
        Err(_) if remote => {
            // Corrupt cached artwork: drop it and re-download once; never leave a broken file behind.
            let _ = std::fs::remove_file(&file);
            if fetch_remote_cover(dir, key, &file).is_err() {
                let _ = std::fs::remove_file(&file);
                return fail(kind);
            }
            let Ok(fresh) = std::fs::read(&file) else {
                let _ = std::fs::remove_file(&file);
                return fail(kind);
            };
            match image::load_from_memory(&fresh) {
                Ok(img) => img,
                Err(_) => {
                    let _ = std::fs::remove_file(&file);
                    return fail(kind);
                }
            }
        }
        Err(_) => return fail(kind),
    };
    match kind {
        CoverKind::Full => {
            let (w, h) = (img.width(), img.height());
            let img = if w > 720 || h > 720 {
                img.thumbnail(720, 720)
            } else {
                img
            };
            let rgba = img.to_rgba8();
            let (w, h) = (rgba.width(), rgba.height());
            CoverMsg::Full {
                key: key.to_owned(),
                rgba: rgba.into_raw(),
                w,
                h,
            }
        }
        CoverKind::Thumb => {
            let (w, h) = (img.width(), img.height());
            let side = w.min(h).max(1);
            let x = (w - side) / 2;
            let y = (h - side) / 2;
            let cropped = img.crop_imm(x, y, side, side);
            let small = cropped.resize_exact(320, 320, image::imageops::FilterType::Triangle);
            let rgba = small.to_rgba8();
            CoverMsg::Thumb {
                key: key.to_owned(),
                thumb: Thumb {
                    w: 320,
                    h: 320,
                    rgba: rgba.into_raw(),
                },
            }
        }
    }
}

/// Paint a texture clipped to rounded corners (rounding >= half size gives a circle).
pub fn paint_cover_id(painter: &egui::Painter, tex: egui::TextureId, rect: egui::Rect, rounding: f32, tint: egui::Color32) {
    let shape = egui::epaint::RectShape {
        rect,
        rounding: egui::Rounding::same(rounding),
        fill: tint,
        stroke: egui::Stroke::NONE,
        blur_width: 0.0,
        fill_texture_id: tex,
        uv: egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
    };
    painter.add(egui::Shape::Rect(shape));
}

pub fn paint_cover(painter: &egui::Painter, tex: &TextureHandle, rect: egui::Rect, rounding: f32, tint: egui::Color32) {
    paint_cover_id(painter, tex.id(), rect, rounding, tint);
}

/// Placeholder shape: an 11-lobe rounded star (inner radius 0.71 of the outer one, Material
/// corner rounding 0.5) — halfway between Material's Soft Burst (10 lobes) and 12-Sided Cookie.
/// Unit outline pre-baked from the graphics-shapes rounding math, normalized to radius 0.5.
const PLACEHOLDER_OUTLINE: &[(f32, f32)] = &[
    (-0.07305, -0.44348), (-0.06372, -0.45582), (-0.05283, -0.46592), (-0.04071, -0.47378),
    (-0.02766, -0.47939), (-0.01398, -0.48276), (0.00000, -0.48388), (0.01398, -0.48276),
    (0.02766, -0.47939), (0.04071, -0.47378), (0.05283, -0.46592), (0.06372, -0.45582),
    (0.07305, -0.44348), (0.07932, -0.43474), (0.08648, -0.42699), (0.09442, -0.42026),
    (0.10302, -0.41460), (0.11218, -0.41002), (0.12180, -0.40657), (0.13175, -0.40428),
    (0.14193, -0.40317), (0.15223, -0.40329), (0.16254, -0.40465), (0.17275, -0.40730),
    (0.18276, -0.41127), (0.19728, -0.41661), (0.21190, -0.41922), (0.22634, -0.41927),
    (0.24036, -0.41694), (0.25368, -0.41238), (0.26605, -0.40576), (0.27721, -0.39726),
    (0.28689, -0.38703), (0.29484, -0.37525), (0.30079, -0.36209), (0.30449, -0.34771),
    (0.30566, -0.33228), (0.30621, -0.32153), (0.30804, -0.31114), (0.31108, -0.30120),
    (0.31526, -0.29178), (0.32050, -0.28298), (0.32672, -0.27488), (0.33385, -0.26757),
    (0.34182, -0.26113), (0.35054, -0.25566), (0.35996, -0.25123), (0.36998, -0.24794),
    (0.38054, -0.24587), (0.39565, -0.24251), (0.40935, -0.23680), (0.42153, -0.22904),
    (0.43206, -0.21950), (0.44080, -0.20846), (0.44763, -0.19620), (0.45242, -0.18302),
    (0.45504, -0.16918), (0.45536, -0.15497), (0.45325, -0.14068), (0.44858, -0.12659),
    (0.44123, -0.11298), (0.43588, -0.10364), (0.43181, -0.09390), (0.42899, -0.08389),
    (0.42741, -0.07371), (0.42706, -0.06348), (0.42791, -0.05330), (0.42996, -0.04329),
    (0.43318, -0.03357), (0.43756, -0.02425), (0.44309, -0.01544), (0.44974, -0.00725),
    (0.45750, 0.00021), (0.46839, 0.01120), (0.47684, 0.02341), (0.48289, 0.03652),
    (0.48659, 0.05024), (0.48797, 0.06426), (0.48709, 0.07826), (0.48399, 0.09194),
    (0.47872, 0.10500), (0.47130, 0.11712), (0.46180, 0.12800), (0.45026, 0.13733),
    (0.43671, 0.14481), (0.42716, 0.14978), (0.41847, 0.15576), (0.41069, 0.16266),
    (0.40386, 0.17037), (0.39803, 0.17879), (0.39324, 0.18781), (0.38956, 0.19734),
    (0.38701, 0.20726), (0.38566, 0.21747), (0.38554, 0.22787), (0.38671, 0.23836),
    (0.38921, 0.24882), (0.39243, 0.26396), (0.39294, 0.27880), (0.39094, 0.29310),
    (0.38663, 0.30664), (0.38022, 0.31918), (0.37191, 0.33048), (0.36190, 0.34032),
    (0.35040, 0.34845), (0.33761, 0.35464), (0.32374, 0.35866), (0.30898, 0.36026),
    (0.29354, 0.35923), (0.28282, 0.35825), (0.27228, 0.35858), (0.26200, 0.36018),
    (0.25208, 0.36297), (0.24263, 0.36690), (0.23372, 0.37191), (0.22547, 0.37793),
    (0.21797, 0.38489), (0.21131, 0.39275), (0.20559, 0.40144), (0.20090, 0.41089),
    (0.19735, 0.42105), (0.19187, 0.43552), (0.18428, 0.44828), (0.17486, 0.45923),
    (0.16392, 0.46829), (0.15174, 0.47538), (0.13864, 0.48039), (0.12491, 0.48326),
    (0.11084, 0.48388), (0.09673, 0.48217), (0.08289, 0.47805), (0.06960, 0.47143),
    (0.05717, 0.46221), (0.04869, 0.45559), (0.03964, 0.45017), (0.03013, 0.44595),
    (0.02028, 0.44294), (0.01019, 0.44114), (0.00000, 0.44053), (-0.01019, 0.44114),
    (-0.02028, 0.44294), (-0.03013, 0.44595), (-0.03964, 0.45017), (-0.04869, 0.45559),
    (-0.05717, 0.46221), (-0.06960, 0.47143), (-0.08289, 0.47805), (-0.09673, 0.48217),
    (-0.11084, 0.48388), (-0.12491, 0.48326), (-0.13864, 0.48039), (-0.15174, 0.47538),
    (-0.16392, 0.46829), (-0.17486, 0.45923), (-0.18428, 0.44828), (-0.19187, 0.43552),
    (-0.19735, 0.42105), (-0.20090, 0.41089), (-0.20559, 0.40144), (-0.21131, 0.39275),
    (-0.21797, 0.38489), (-0.22547, 0.37793), (-0.23372, 0.37191), (-0.24263, 0.36690),
    (-0.25208, 0.36297), (-0.26200, 0.36018), (-0.27228, 0.35858), (-0.28282, 0.35825),
    (-0.29354, 0.35923), (-0.30898, 0.36026), (-0.32374, 0.35866), (-0.33761, 0.35464),
    (-0.35040, 0.34845), (-0.36190, 0.34032), (-0.37191, 0.33048), (-0.38022, 0.31918),
    (-0.38663, 0.30664), (-0.39094, 0.29310), (-0.39294, 0.27880), (-0.39243, 0.26396),
    (-0.38921, 0.24882), (-0.38671, 0.23836), (-0.38554, 0.22787), (-0.38566, 0.21747),
    (-0.38701, 0.20726), (-0.38956, 0.19734), (-0.39324, 0.18781), (-0.39803, 0.17879),
    (-0.40386, 0.17037), (-0.41069, 0.16266), (-0.41847, 0.15576), (-0.42716, 0.14978),
    (-0.43671, 0.14481), (-0.45026, 0.13733), (-0.46180, 0.12800), (-0.47130, 0.11712),
    (-0.47872, 0.10500), (-0.48399, 0.09194), (-0.48709, 0.07826), (-0.48797, 0.06426),
    (-0.48659, 0.05024), (-0.48289, 0.03652), (-0.47684, 0.02341), (-0.46839, 0.01120),
    (-0.45750, 0.00021), (-0.44974, -0.00725), (-0.44309, -0.01544), (-0.43756, -0.02425),
    (-0.43318, -0.03357), (-0.42996, -0.04329), (-0.42791, -0.05330), (-0.42706, -0.06348),
    (-0.42741, -0.07371), (-0.42899, -0.08389), (-0.43181, -0.09390), (-0.43588, -0.10364),
    (-0.44123, -0.11298), (-0.44858, -0.12659), (-0.45325, -0.14068), (-0.45536, -0.15497),
    (-0.45504, -0.16918), (-0.45242, -0.18302), (-0.44763, -0.19620), (-0.44080, -0.20846),
    (-0.43206, -0.21950), (-0.42153, -0.22904), (-0.40935, -0.23680), (-0.39565, -0.24251),
    (-0.38054, -0.24587), (-0.36998, -0.24794), (-0.35996, -0.25123), (-0.35054, -0.25566),
    (-0.34182, -0.26113), (-0.33385, -0.26757), (-0.32672, -0.27488), (-0.32050, -0.28298),
    (-0.31526, -0.29178), (-0.31108, -0.30120), (-0.30804, -0.31114), (-0.30621, -0.32153),
    (-0.30566, -0.33228), (-0.30449, -0.34771), (-0.30079, -0.36209), (-0.29484, -0.37525),
    (-0.28689, -0.38703), (-0.27721, -0.39726), (-0.26605, -0.40576), (-0.25368, -0.41238),
    (-0.24036, -0.41694), (-0.22634, -0.41927), (-0.21190, -0.41922), (-0.19728, -0.41661),
    (-0.18276, -0.41127), (-0.17275, -0.40730), (-0.16254, -0.40465), (-0.15223, -0.40329),
    (-0.14193, -0.40317), (-0.13175, -0.40428), (-0.12180, -0.40657), (-0.11218, -0.41002),
    (-0.10302, -0.41460), (-0.09442, -0.42026), (-0.08648, -0.42699), (-0.07932, -0.43474),
];

/// Minimal vector placeholder for a track without cover art: the 11-lobe rounded star shape
/// in the accent colour with a single contrasting dot, slowly spinning with `spin`.
pub fn paint_placeholder(
    painter: &egui::Painter,
    rect: egui::Rect,
    rounding: f32,
    bg: egui::Color32,
    shape_color: egui::Color32,
    dot_color: egui::Color32,
    spin: f32,
) {
    use eframe::egui::{pos2, Color32, Mesh, Pos2, Shape, Vec2};
    painter.rect_filled(rect, rounding, bg);
    let d = rect.width().min(rect.height());
    if d < 8.0 {
        return;
    }
    let c = rect.center();
    let half = d * 0.31;
    let unit = PLACEHOLDER_OUTLINE;
    let max_r = unit
        .iter()
        .map(|p| (p.0 * p.0 + p.1 * p.1).sqrt())
        .fold(0.0f32, f32::max)
        .max(1e-4);
    let scale = half / max_r;
    let (sin, cos) = spin.sin_cos();
    let pts: Vec<Pos2> = unit
        .iter()
        .map(|&(x, y)| {
            let (x, y) = (x * scale, y * scale);
            pos2(c.x + x * cos - y * sin, c.y + x * sin + y * cos)
        })
        .collect();
    let n = pts.len();
    // outward normals from the neighbouring outline points
    let mut normals: Vec<Vec2> = Vec::with_capacity(n);
    for i in 0..n {
        let prev = pts[(i + n - 1) % n];
        let next = pts[(i + 1) % n];
        let (tx, ty) = (next.x - prev.x, next.y - prev.y);
        let len = (tx * tx + ty * ty).sqrt().max(1e-6);
        let (mut nx, mut ny) = (ty / len, -tx / len);
        if nx * (pts[i].x - c.x) + ny * (pts[i].y - c.y) < 0.0 {
            nx = -nx;
            ny = -ny;
        }
        normals.push(Vec2::new(nx, ny));
    }
    // star-shaped outline: triangle fan from the centre, with a 1 physical px feathered rim
    let feather = 0.5 / painter.ctx().pixels_per_point();
    let mut mesh = Mesh::default();
    let centre_idx = mesh.vertices.len() as u32;
    mesh.colored_vertex(c, shape_color);
    let mut inner = Vec::with_capacity(n);
    let mut outer = Vec::with_capacity(n);
    for i in 0..n {
        inner.push(mesh.vertices.len() as u32);
        mesh.colored_vertex(pts[i] - normals[i] * feather, shape_color);
    }
    for i in 0..n {
        outer.push(mesh.vertices.len() as u32);
        mesh.colored_vertex(pts[i] + normals[i] * feather, Color32::TRANSPARENT);
    }
    for i in 0..n {
        let j = (i + 1) % n;
        mesh.add_triangle(centre_idx, inner[i], inner[j]);
        mesh.add_triangle(inner[i], outer[i], outer[j]);
        mesh.add_triangle(inner[i], outer[j], inner[j]);
    }
    painter.add(Shape::Mesh(mesh));
    painter.circle_filled(c, (d * 0.10 / 1.5).max(1.6), dot_color);
}

// ───────────────────────── organic masks ─────────────────────────

#[derive(Clone, Copy)]
pub enum BlobShape {
    /// perfect circle
    Circle,
    /// rounded square (squircle)
    Squircle,
    /// wobbly organic pebble
    Pebble,
    /// soft droplet
    Droplet,
}

fn mask_distance(shape: BlobShape, x: f32, y: f32) -> f32 {
    let (n, r, wob_amp, phase) = match shape {
        BlobShape::Circle => (2.0f32, 0.93f32, 0.0f32, 0.0f32),
        BlobShape::Squircle => (5.0, 0.88, 0.0, 0.0),
        BlobShape::Pebble => (3.0, 0.86, 0.075, 0.4),
        BlobShape::Droplet => (2.35, 0.86, 0.055, 1.9),
    };
    let norm = (x.abs().powf(n) + y.abs().powf(n)).powf(1.0 / n);
    let wob = if wob_amp > 0.0 {
        wob_amp * (3.0 * y.atan2(x) + phase).sin()
    } else {
        0.0
    };
    norm + wob - r
}

/// Render a cover into an RGBA image (out×out) shaped by an organic mask and rotated.
pub fn make_blob(thumb: &Thumb, out: u32, shape: BlobShape, rotation_deg: f32) -> Vec<u8> {
    let mut buf = vec![0u8; (out * out * 4) as usize];
    let rot = rotation_deg.to_radians();
    let (sin, cos) = rot.sin_cos();
    let aa = 2.5 * (2.0 / out as f32);
    let sw = thumb.w as i32;
    let sh = thumb.h as i32;
    let k = 0.55;

    let sample = |u: f32, v: f32| -> [f32; 4] {
        let fx = u.clamp(0.0, 1.0) * (sw as f32 - 1.0);
        let fy = v.clamp(0.0, 1.0) * (sh as f32 - 1.0);
        let x0 = fx.floor() as i32;
        let y0 = fy.floor() as i32;
        let x1 = (x0 + 1).min(sw - 1);
        let y1 = (y0 + 1).min(sh - 1);
        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;
        let px = |x: i32, y: i32| -> [f32; 4] {
            let i = ((y * sw + x) * 4) as usize;
            [
                thumb.rgba[i] as f32,
                thumb.rgba[i + 1] as f32,
                thumb.rgba[i + 2] as f32,
                thumb.rgba[i + 3] as f32,
            ]
        };
        let a = px(x0, y0);
        let b = px(x1, y0);
        let c = px(x0, y1);
        let d = px(x1, y1);
        let mut o = [0.0f32; 4];
        for ch in 0..4 {
            let top = a[ch] + (b[ch] - a[ch]) * tx;
            let bot = c[ch] + (d[ch] - c[ch]) * tx;
            o[ch] = top + (bot - top) * ty;
        }
        o
    };

    for oy in 0..out {
        let py = (oy as f32 + 0.5) / out as f32 * 2.0 - 1.0;
        for ox in 0..out {
            let px = (ox as f32 + 0.5) / out as f32 * 2.0 - 1.0;
            // rotate into shape's own frame
            let rx = px * cos + py * sin;
            let ry = -px * sin + py * cos;
            let d = mask_distance(shape, rx, ry);
            if d >= aa {
                continue;
            }
            let a = ((-d / aa).clamp(0.0, 1.0)) * 255.0;
            let u = 0.5 + rx * k;
            let v = 0.5 + ry * k;
            let s = sample(u, v);
            let i = ((oy * out + ox) * 4) as usize;
            buf[i] = s[0].clamp(0.0, 255.0) as u8;
            buf[i + 1] = s[1].clamp(0.0, 255.0) as u8;
            buf[i + 2] = s[2].clamp(0.0, 255.0) as u8;
            buf[i + 3] = (a * s[3] / 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    buf
}

pub fn blob_texture(ctx: &Context, thumb: &Thumb, out: u32, shape: BlobShape, rotation_deg: f32, name: &str) -> TextureHandle {
    let rgba = make_blob(thumb, out, shape, rotation_deg);
    let img = ColorImage::from_rgba_unmultiplied([out as usize, out as usize], &rgba);
    ctx.load_texture(name, img, TextureOptions::LINEAR)
}
