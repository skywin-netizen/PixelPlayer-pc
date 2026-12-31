// First-run welcome overlay ("Bento" C1): pick Folder, Spotify or SoundCloud.
// Designed on a 1140x620 canvas and uniformly scaled/centred to the viewport.

use crate::accounts::Provider;
use crate::app::PixelPlayer;
use crate::covers::paint_cover;
use crate::theme::{alpha, mix, Scheme, BLACK, WHITE};
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Align2, Color32, Context, FontId, Id, Painter, Pos2, Rect, Sense, Stroke, Ui};

pub const SPOTIFY: Color32 = Color32::from_rgb(0x1E, 0xD7, 0x60);
pub const SOUNDCLOUD: Color32 = Color32::from_rgb(0xFF, 0x55, 0x00);

const DW: f32 = 1140.0;
const DH: f32 = 620.0;

const FOLDER_BODY: &str = "Point PixelPlayer at a folder of MP3, FLAC, AAC, OGG, WAV or Opus files. Tagged, sorted and played straight from disk — no account, no internet.";
const FORMATS: &str = "MP3 · FLAC · AAC · OGG · WAV · OPUS";
const FOOTER: &str = "You can connect or switch sources anytime in Settings";
const SPOTIFY_DESC: &str = "Liked songs, playlists and playback control.";
const SOUNDCLOUD_DESC: &str = "Likes, playlists and streams cached locally.";

pub fn provider_color(p: Provider) -> Color32 {
    match p {
        Provider::Spotify => SPOTIFY,
        Provider::SoundCloud => SOUNDCLOUD,
    }
}

pub fn provider_desc(p: Provider) -> &'static str {
    match p {
        Provider::Spotify => SPOTIFY_DESC,
        Provider::SoundCloud => SOUNDCLOUD_DESC,
    }
}

/// Design-space -> screen-space mapping for the 1140x620 welcome canvas.
#[derive(Clone, Copy)]
struct Lay {
    ox: f32,
    oy: f32,
    k: f32,
}

impl Lay {
    fn new(screen: Rect) -> Self {
        let k = (screen.width() / DW).min(screen.height() / DH).max(0.35);
        let ox = screen.center().x - DW * k / 2.0;
        let oy = screen.center().y - DH * k / 2.0;
        Self { ox, oy, k }
    }
    fn p(&self, x: f32, y: f32) -> Pos2 {
        pos2(self.ox + x * self.k, self.oy + y * self.k)
    }
    fn r(&self, x0: f32, y0: f32, x1: f32, y1: f32) -> Rect {
        Rect::from_min_max(self.p(x0, y0), self.p(x1, y1))
    }
    fn d(&self, v: f32) -> f32 {
        v * self.k
    }
}

/// Cached full-window backdrop: vertical gradient plus both radial glows, baked per pixel with
/// interleaved-gradient-noise dithering. One opaque texture: smooth falloff, no mesh rings and no
/// 8-bit contour bands that translucent geometry produced on the dark background.
pub struct Backdrop {
    phys: [usize; 2],
    tex: eframe::egui::TextureHandle,
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Interleaved gradient noise (Jimenez) in [-0.5, 0.5): breaks 8-bit banding into fine grain.
fn ign(x: usize, y: usize) -> f32 {
    let v = 52.9829189 * (0.06711056 * x as f32 + 0.00583715 * y as f32).fract();
    v.fract() - 0.5
}

fn build_backdrop(ctx: &Context, screen: Rect, s: &Scheme) -> Backdrop {
    let ppp = ctx.pixels_per_point();
    let pw = ((screen.width() * ppp).round() as usize).clamp(64, 4096);
    let ph = ((screen.height() * ppp).round() as usize).clamp(64, 4096);
    let l = Lay::new(screen);
    let rgb = |c: Color32| [c.r() as f32, c.g() as f32, c.b() as f32];
    let top = rgb(mix(s.bg, s.primary, 0.075));
    let bot = rgb(mix(s.bg, BLACK, 0.34));
    // (design x, design y, design radius), colour, peak alpha, falloff power (higher = softer).
    // Top-left lavender wash: very subtle and very wide.
    let g1 = (140.0f32, -60.0f32, 1080.0f32, rgb(s.primary), 0.085f32, 2.8f32);
    // Bottom-right accent: saturated blue-violet, smaller radius (560) and 1.5x dimmer peak.
    let g2 = (1100.0f32, 680.0f32, 560.0f32, rgb(crate::theme::hsl(250.0, 0.70, 0.34)), 0.46 / 1.5, 2.2);
    let c1 = pos2(l.ox + g1.0 * l.k, l.oy + g1.1 * l.k);
    let r1 = (g1.2 * l.k).max(1.0);
    let c2 = pos2(l.ox + g2.0 * l.k, l.oy + g2.1 * l.k);
    let r2 = (g2.2 * l.k).max(1.0);

    let mut pixels = vec![0u8; pw * ph * 4];
    for y in 0..ph {
        let sy = screen.top() + (y as f32 + 0.5) / ppp;
        let v = ((sy - screen.top()) / screen.height().max(1.0)).clamp(0.0, 1.0);
        let base = [lerp(top[0], bot[0], v), lerp(top[1], bot[1], v), lerp(top[2], bot[2], v)];
        let d1y = sy - c1.y;
        let d2y = sy - c2.y;
        for x in 0..pw {
            let sx = screen.left() + (x as f32 + 0.5) / ppp;
            let mut c = base;
            let t1 = ((sx - c1.x).powi(2) + d1y * d1y).sqrt() / r1;
            if t1 < 1.0 {
                let a = g1.4 * (1.0 - t1).powf(g1.5);
                for i in 0..3 {
                    c[i] = c[i] * (1.0 - a) + g1.3[i] * a;
                }
            }
            let t2 = ((sx - c2.x).powi(2) + d2y * d2y).sqrt() / r2;
            if t2 < 1.0 {
                let a = g2.4 * (1.0 - t2).powf(g2.5);
                for i in 0..3 {
                    c[i] = c[i] * (1.0 - a) + g2.3[i] * a;
                }
            }
            let n = ign(x, y);
            let o = (y * pw + x) * 4;
            pixels[o] = ((c[0] + n).clamp(0.0, 255.0) + 0.5) as u8;
            pixels[o + 1] = ((c[1] + n).clamp(0.0, 255.0) + 0.5) as u8;
            pixels[o + 2] = ((c[2] + n).clamp(0.0, 255.0) + 0.5) as u8;
            pixels[o + 3] = 255;
        }
    }
    let img = egui::ColorImage::from_rgba_unmultiplied([pw, ph], &pixels);
    let opts = egui::TextureOptions {
        magnification: egui::TextureFilter::Linear,
        minification: egui::TextureFilter::Linear,
        wrap_mode: egui::TextureWrapMode::ClampToEdge,
        mipmap_mode: None,
    };
    Backdrop { phys: [pw, ph], tex: ctx.load_texture("pp-welcome-bg", img, opts) }
}

fn ensure_backdrop(cache: &mut Option<Backdrop>, ctx: &Context, screen: Rect, s: &Scheme) -> eframe::egui::TextureHandle {
    let ppp = ctx.pixels_per_point();
    let want = [
        ((screen.width() * ppp).round() as usize).clamp(64, 4096),
        ((screen.height() * ppp).round() as usize).clamp(64, 4096),
    ];
    if !matches!(cache, Some(b) if b.phys == want) {
        *cache = Some(build_backdrop(ctx, screen, s));
    }
    cache.as_ref().unwrap().tex.clone()
}

/// Letter-spaced single line (eyebrows, badges, format list); returns its bounding rect.
fn tracked(p: &Painter, anchor: Pos2, align: Align2, txt: &str, font: FontId, color: Color32, tracking: f32) -> Rect {
    // Measure with font advances (a space has real advance but an empty galley would not).
    let widths: Vec<(char, f32)> = p
        .ctx()
        .fonts(|f| txt.chars().map(|ch| (ch, f.glyph_width(&font, ch))).collect());
    let mut total: f32 = widths.iter().map(|(_, w)| *w).sum();
    if widths.len() > 1 {
        total += tracking * (widths.len() - 1) as f32;
    }
    let row_h = p.layout_no_wrap("Ag".to_owned(), font.clone(), color).size().y;
    let rect = align.anchor_size(anchor, vec2(total, row_h));
    let mut x = rect.left();
    for (ch, w) in widths {
        if !ch.is_whitespace() {
            let g = p.layout_no_wrap(ch.to_string(), font.clone(), color);
            p.galley(pos2(x, rect.top()), g, Color32::PLACEHOLDER);
        }
        x += w + tracking;
    }
    rect
}

fn wrap_lines(p: &Painter, txt: &str, font: &FontId, max_w: f32) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in txt.split_whitespace() {
        let trial = if cur.is_empty() { word.to_owned() } else { format!("{cur} {word}") };
        let w = p.layout_no_wrap(trial.clone(), font.clone(), Color32::WHITE).size().x;
        if cur.is_empty() || w <= max_w {
            cur = trial;
        } else {
            lines.push(std::mem::take(&mut cur));
            cur = word.to_owned();
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

/// Wrapped paragraph with explicit line spacing; returns the height it occupies.
fn paragraph(p: &Painter, pos: Pos2, max_w: f32, line_h: f32, txt: &str, font: FontId, color: Color32) -> f32 {
    let lines = wrap_lines(p, txt, &font, max_w);
    for (i, line) in lines.iter().enumerate() {
        let g = p.layout_no_wrap(line.clone(), font.clone(), color);
        p.galley(pos2(pos.x, pos.y + i as f32 * line_h), g, Color32::PLACEHOLDER);
    }
    lines.len() as f32 * line_h
}

/// Solid folder silhouette matching the welcome mockup (tab + rounded body).
fn solid_folder(p: &Painter, center: Pos2, side: f32, color: Color32) {
    let x0 = center.x - side * 0.5;
    let y0 = center.y - side * 0.5;
    let at = |fx: f32, fy: f32| pos2(x0 + fx * side, y0 + fy * side);
    p.rect_filled(Rect::from_min_max(at(0.08, 0.22), at(0.46, 0.44)), side * 0.06, color);
    p.rect_filled(Rect::from_min_max(at(0.08, 0.30), at(0.92, 0.84)), side * 0.11, color);
}

fn brand_mark(p: &Painter, tex: Option<&eframe::egui::TextureHandle>, provider: Provider, center: Pos2, tile: f32) {
    let (w_frac, tint) = match provider {
        Provider::Spotify => (0.655, SPOTIFY),
        Provider::SoundCloud => (0.80, SOUNDCLOUD),
    };
    let w = tile * w_frac;
    if let Some(t) = tex {
        let aspect = t.size()[1] as f32 / t.size()[0] as f32;
        let rect = Rect::from_center_size(center, vec2(w, w * aspect));
        p.image(t.id(), rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), WHITE);
    } else if provider == Provider::Spotify {
        p.circle_filled(center, w * 0.5, tint);
    } else {
        p.rect_filled(Rect::from_center_size(center, vec2(w, w * 0.45)), w * 0.22, tint);
    }
}

fn tonal_folder_button(ui: &mut Ui, l: &Lay, x0: f32, y0: f32, w: f32, h: f32, s: &Scheme, label: &str, salt: &str) -> bool {
    let rect = l.r(x0, y0, x0 + w, y0 + h);
    let resp = ui.interact(rect, ui.id().with(salt), Sense::click());
    let t = hover_t(ui, &resp);
    let bg = mix(s.card_hi, s.primary, 0.19);
    let hover = mix(s.card_hi, s.primary, 0.31);
    let fg = mix(s.text, s.primary, 0.08);
    let p = ui.painter();
    let r = rect.height() / 2.0;
    p.rect_filled(rect, r, rgba_mix(bg, hover, t));
    p.rect_stroke(rect, r, Stroke::new(l.d(1.0).max(1.0), alpha(s.primary, 0.35)));
    let font = font_bold(l.d(15.0));
    let g = p.layout_no_wrap(label.to_owned(), font, fg);
    let ico = l.d(17.0);
    let gap = l.d(10.0);
    let total = ico + gap + g.size().x;
    let start = rect.center().x - total / 2.0;
    let cy = rect.center().y + if resp.is_pointer_button_down_on() { l.d(1.0) } else { 0.0 };
    solid_folder(p, pos2(start + ico / 2.0, cy - l.d(0.5)), ico * 0.97, fg);
    p.galley(pos2(start + ico + gap, cy - g.size().y / 2.0), g, Color32::PLACEHOLDER);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.clicked()
}

#[derive(Clone, Copy, PartialEq)]
enum CardPhase {
    Idle,
    Connecting,
    Disabled,
}

#[allow(clippy::too_many_arguments)]
fn account_card(
    ui: &mut Ui,
    p: &Painter,
    l: &Lay,
    s: &Scheme,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    provider: Provider,
    phase: CardPhase,
    tex: Option<&eframe::egui::TextureHandle>,
) -> bool {
    let tint = provider_color(provider);
    let rect = l.r(x0, y0, x1, y1);
    let rounding = l.d(32.0);
    soft_shadow(p, rect, rounding, l.d(22.0), 0.42, l.d(14.0));
    p.rect_filled(rect, rounding, mix(s.card, tint, 0.045));
    p.rect_stroke(rect, rounding, Stroke::new(l.d(0.8).max(1.0), alpha(s.text, 0.075)));

    let inset = 22.0f32;
    let tile = l.r(x0 + inset, y0 + inset, x0 + inset + 58.0, y0 + inset + 58.0);
    p.rect_filled(tile, l.d(19.0), mix(s.card_hi, tint, 0.20));
    p.rect_stroke(tile, l.d(19.0), Stroke::new(l.d(1.0).max(1.0), alpha(tint, 0.26)));
    brand_mark(p, tex, provider, tile.center(), l.d(58.0));

    tracked(
        p,
        l.p(x1 - inset, y0 + inset + 1.0),
        Align2::RIGHT_TOP,
        "ACCOUNT",
        font_semi(l.d(10.0)),
        alpha(s.text_dim, 0.75),
        l.d(1.3),
    );

    let tx = x0 + inset + 58.0 + 15.0;
    text(p, l.p(tx, y0 + inset + 3.0), Align2::LEFT_TOP, provider.label(), font_bold(l.d(20.0)), s.text);
    let body = if phase == CardPhase::Connecting {
        "Finish signing in in the window that just opened."
    } else {
        provider_desc(provider)
    };
    paragraph(
        p,
        l.p(tx, y0 + 54.0),
        l.d(236.0),
        l.d(18.2),
        body,
        font_regular(l.d(13.4)),
        mix(s.text, s.text_dim, 0.55),
    );

    let pr = l.r(x1 - inset - 120.0, y1 - 18.0 - 38.0, x1 - inset, y1 - 18.0);
    let (bg, hov, fg, outline) = match phase {
        CardPhase::Idle => (
            mix(s.card_hi, tint, 0.19),
            mix(s.card_hi, tint, 0.32),
            mix(s.text, tint, 0.08),
            alpha(tint, 0.35),
        ),
        CardPhase::Connecting => (
            mix(s.card_hi, tint, 0.27),
            mix(s.card_hi, tint, 0.27),
            mix(s.text, tint, 0.14),
            alpha(tint, 0.46),
        ),
        CardPhase::Disabled => (
            mix(s.card_hi, tint, 0.08),
            mix(s.card_hi, tint, 0.08),
            alpha(s.text_dim, 0.55),
            alpha(tint, 0.18),
        ),
    };
    let label = if phase == CardPhase::Connecting { "Waiting…" } else { "Connect" };
    let resp = pill_btn(ui, pr, label, l.d(14.5), bg, hov, fg, pr.height() / 2.0, None, ("wc-connect", provider.id()));
    p.rect_stroke(pr, pr.height() / 2.0, Stroke::new(l.d(1.0).max(1.0), outline));
    phase != CardPhase::Disabled && resp.clicked()
}

enum Act {
    Skip,
    ChooseFolder,
    Connect(Provider),
}

/// Draw the welcome overlay when the onboarding gate is open (`app.welcome_due()`).
pub fn draw(app: &mut PixelPlayer, ctx: &Context) {
    if !app.welcome_due() {
        return;
    }
    let s = app.brand_scheme;
    let screen = ctx.screen_rect();
    let bg_tex = ensure_backdrop(&mut app.welcome_bg, ctx, screen, &s);
    let connecting = app.welcome.connecting.as_ref().map(|(p, _)| *p);
    let error_line = app
        .welcome
        .error
        .as_ref()
        .map(|(p, msg)| format!("{}: {}", p.label(), msg));
    let spotify_tex = app.brand_spotify.clone();
    let soundcloud_tex = app.brand_soundcloud.clone();
    let logo_tex = app.logo.clone();
    let version = format!("v{}", env!("CARGO_PKG_VERSION").trim_end_matches("-beta"));
    let mut acts: Vec<Act> = Vec::new();

    egui::Area::new(Id::new("pp-welcome"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            // Opaque full-screen catch layer: nothing underneath receives clicks or drags.
            let (bg_rect, _) = ui.allocate_exact_size(screen.size(), Sense::click_and_drag());
            let l = Lay::new(bg_rect);
            let p = ui.painter().clone();
            p.image(bg_tex.id(), screen, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), WHITE);

            // ── top bar ──
            let logo_r = l.r(54.0, 30.0, 96.0, 72.0);
            soft_shadow(&p, logo_r, l.d(12.0), l.d(14.0), 0.35, l.d(6.0));
            if let Some(logo) = &logo_tex {
                paint_cover(&p, logo, logo_r, l.d(12.0), WHITE);
            }
            text(&p, l.p(108.0, 52.0), Align2::LEFT_CENTER, "PixelPlayer", font_bold(l.d(20.0)), s.text);
            let chip = l.r(1010.0, 38.0, 1084.0, 66.0);
            p.rect_filled(chip, l.d(14.0), alpha(s.text, 0.06));
            p.rect_stroke(chip, l.d(14.0), Stroke::new(l.d(1.0).max(1.0), alpha(s.text, 0.08)));
            text(&p, chip.center(), Align2::CENTER_CENTER, &version, font_semi(l.d(12.0)), s.text_dim);

            let skip_r = l.r(1002.0, 82.0, 1094.0, 110.0);
            let skip_resp = ui.interact(skip_r, ui.id().with("wc-skip"), Sense::click());
            let st = hover_t(ui, &skip_resp);
            if st > 0.01 {
                p.rect_filled(skip_r, skip_r.height() / 2.0, alpha(s.text, 0.07 * st));
            }
            text(
                &p,
                l.p(1084.0, 96.0),
                Align2::RIGHT_CENTER,
                "Skip for now",
                font_semi(l.d(13.0)),
                alpha(mix(s.text_dim, s.text, st), 0.85 + 0.15 * st),
            );
            if skip_resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if skip_resp.clicked() {
                acts.push(Act::Skip);
            }

            // ── heading ──
            tracked(&p, l.p(64.0, 108.0), Align2::LEFT_TOP, "WELCOME", font_semi(l.d(12.5)), s.primary, l.d(2.2));
            text(&p, l.p(64.0, 128.0), Align2::LEFT_TOP, "Bring your music in.", font_black(l.d(40.0)), s.text);
            text(
                &p,
                l.p(64.0, 184.0),
                Align2::LEFT_TOP,
                "Choose where your library lives — connect an account or play straight from disk.",
                font_regular(l.d(15.5)),
                alpha(s.text_dim, 0.92),
            );

            // ── folder card (left) ──
            let (lx0, lx1, top, bot) = (64.0f32, 632.0f32, 238.0f32, 556.0f32);
            let frect = l.r(lx0, top, lx1, bot);
            soft_shadow(&p, frect, l.d(34.0), l.d(22.0), 0.42, l.d(14.0));
            p.rect_filled(frect, l.d(34.0), mix(s.card, s.primary_c, 0.20));
            p.rect_stroke(frect, l.d(34.0), Stroke::new(l.d(1.2).max(1.0), mix(s.primary_c, s.primary, 0.45)));

            let ftile = l.r(lx0 + 28.0, top + 22.0, lx0 + 28.0 + 64.0, top + 22.0 + 64.0);
            p.rect_filled(ftile, l.d(21.0), mix(s.card_hi, s.primary, 0.20));
            p.rect_stroke(ftile, l.d(21.0), Stroke::new(l.d(1.0).max(1.0), alpha(s.primary, 0.28)));
            solid_folder(&p, ftile.center() - vec2(0.0, l.d(1.0)), l.d(38.0), mix(s.primary, WHITE, 0.25));

            let badge = l.r(lx1 - 28.0 - 156.0, top + 22.0, lx1 - 28.0, top + 52.0);
            p.rect_filled(badge, badge.height() / 2.0, mix(s.card_hi, s.primary_c, 0.35));
            p.rect_stroke(badge, badge.height() / 2.0, Stroke::new(l.d(1.0).max(1.0), alpha(s.primary, 0.30)));
            tracked(
                &p,
                badge.center(),
                Align2::CENTER_CENTER,
                "RECOMMENDED",
                font_semi(l.d(10.5)),
                s.primary,
                l.d(1.4),
            );

            text(&p, l.p(lx0 + 28.0, top + 108.0), Align2::LEFT_TOP, "Your music folder", font_black(l.d(31.0)), s.text);
            paragraph(
                &p,
                l.p(lx0 + 29.0, top + 158.0),
                l.d(508.0),
                l.d(22.2),
                FOLDER_BODY,
                font_regular(l.d(15.2)),
                mix(s.text, s.text_dim, 0.45),
            );
            if tonal_folder_button(ui, &l, lx0 + 28.0, bot - 26.0 - 44.0, 196.0, 44.0, &s, "Choose folder", "wc-folder") {
                acts.push(Act::ChooseFolder);
            }
            tracked(
                &p,
                l.p(lx1 - 28.0, bot - 26.0 - 22.0),
                Align2::RIGHT_CENTER,
                FORMATS,
                font_semi(l.d(10.5)),
                alpha(s.text_dim, 0.62),
                l.d(1.5),
            );

            // ── account cards (right, stacked) ──
            let (rx0, rx1) = (652.0f32, 1076.0f32);
            let midy = top + (bot - top - 16.0) / 2.0;
            let cards = [
                (Provider::Spotify, top, midy, spotify_tex.as_ref()),
                (Provider::SoundCloud, midy + 16.0, bot, soundcloud_tex.as_ref()),
            ];
            for (provider, y0, y1, tex) in cards {
                let phase = match connecting {
                    Some(p) if p == provider => CardPhase::Connecting,
                    Some(_) => CardPhase::Disabled,
                    None => CardPhase::Idle,
                };
                if account_card(ui, &p, &l, &s, rx0, y0, rx1, y1, provider, phase, tex) {
                    acts.push(Act::Connect(provider));
                }
            }

            // ── footer: last connect error, otherwise the settings hint ──
            let foot = l.p(570.0, 588.0);
            if let Some(err) = &error_line {
                fitted(ui, &p, foot, Align2::CENTER_TOP, l.d(1010.0), err, font_regular(l.d(13.0)), s.error);
            } else {
                text(&p, foot, Align2::CENTER_TOP, FOOTER, font_regular(l.d(13.0)), alpha(s.text_dim, 0.74));
            }
        });

    for act in acts {
        match act {
            Act::Skip => app.finish_onboarding(),
            Act::ChooseFolder => {
                let c = ctx.clone();
                app.choose_folder_and_finish(&c);
            }
            Act::Connect(provider) => app.connect_provider(provider),
        }
    }
}
