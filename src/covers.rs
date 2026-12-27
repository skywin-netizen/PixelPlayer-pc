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

fn decode_cover(dir: &std::path::Path, key: &str, kind: CoverKind) -> CoverMsg {
    let fail = |kind| CoverMsg::Failed {
        key: key.to_owned(),
        kind,
    };
    let Ok(bytes) = std::fs::read(dir.join(key)) else {
        return fail(kind);
    };
    let Ok(img) = image::load_from_memory(&bytes) else {
        return fail(kind);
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
