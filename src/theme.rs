// Material 3 Expressive-flavoured dynamic scheme, derived from the current album cover.

use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily, FontId};
use std::fs;
use std::sync::Arc;

#[derive(Clone, Copy, Debug)]
pub struct Scheme {
    /// Home / default backdrop
    pub bg: Color32,
    /// Now Playing backdrop (slightly richer tint)
    pub np_bg: Color32,
    /// Library backdrop (lighter, browner)
    pub lib_bg: Color32,
    /// Panel sitting inside the library backdrop (darker)
    pub panel: Color32,
    /// Row cards and containers
    pub card: Color32,
    /// Hovered / raised containers, inactive pills
    pub card_hi: Color32,
    /// Highest container
    pub card_hi2: Color32,
    pub text: Color32,
    pub text_dim: Color32,
    pub outline: Color32,
    pub primary: Color32,
    pub on_primary: Color32,
    pub primary_c: Color32,
    pub on_primary_c: Color32,
    pub secondary: Color32,
    pub secondary_c: Color32,
    pub on_secondary_c: Color32,
    pub tertiary: Color32,
    /// Mini-player / accent container
    pub accent_bg: Color32,
    /// Destructive actions (reset, disconnect)
    pub error: Color32,
    pub on_error: Color32,
}

pub fn hsl(h: f32, s: f32, l: f32) -> Color32 {
    let h = h.rem_euclid(360.0);
    let s = s.clamp(0.0, 1.0);
    let l = l.clamp(0.0, 1.0);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = h / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r1, g1, b1) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    let to = |v: f32| ((v + m).clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgb(to(r1), to(g1), to(b1))
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

pub fn alpha(c: Color32, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a.clamp(0.0, 1.0) * 255.0).round() as u8)
}

pub const BLACK: Color32 = Color32::from_rgb(0, 0, 0);
pub const WHITE: Color32 = Color32::from_rgb(255, 255, 255);

impl Scheme {
    /// Build a dark Material-style scheme from a seed hue/saturation (degrees, 0..1).
    pub fn from_hue(mut h: f32, s: f32) -> Self {
        let s = s.clamp(0.14, 1.0);
        h = h.rem_euclid(360.0);
        let h2 = h + 48.0;
        let h3 = h + 96.0;
        Self {
            bg: hsl(h, s * 0.30, 0.060),
            np_bg: hsl(h, s * 0.42, 0.105),
            lib_bg: hsl(h, s * 0.36, 0.105),
            panel: hsl(h, s * 0.30, 0.050),
            card: hsl(h, s * 0.28, 0.090),
            card_hi: hsl(h, s * 0.26, 0.142),
            card_hi2: hsl(h, s * 0.24, 0.200),
            text: hsl(h, s * 0.15, 0.945),
            text_dim: hsl(h, s * 0.20, 0.745),
            outline: hsl(h, s * 0.16, 0.46),
            primary: hsl(h, s.clamp(0.30, 0.82) * 0.68, 0.805),
            on_primary: hsl(h, s * 0.60, 0.135),
            primary_c: hsl(h, s * 0.64, 0.265),
            on_primary_c: hsl(h, s * 0.55, 0.905),
            secondary: hsl(h2, s * 0.50, 0.83),
            secondary_c: hsl(h2, s * 0.55, 0.755),
            on_secondary_c: hsl(h2, s * 0.55, 0.115),
            tertiary: hsl(h3, s * 0.50, 0.82),
            accent_bg: hsl(h, s * 0.46, 0.235),
            error: hsl(6.0, 0.80, 0.80),
            on_error: hsl(6.0, 0.55, 0.14),
        }
    }

    pub fn brand() -> Self {
        Self::from_hue(252.0, 0.70)
    }
}

/// Soft error ink that stays legible over the current scheme's backgrounds:
/// close to #FF8A80 on dark backgrounds, darker red on light ones.
pub fn error_color(s: &Scheme) -> Color32 {
    let luma = (0.2126 * s.bg.r() as f32 + 0.7152 * s.bg.g() as f32 + 0.0722 * s.bg.b() as f32) / 255.0;
    if luma > 0.45 {
        mix(Color32::from_rgb(183, 28, 28), s.text, 0.12)
    } else {
        mix(Color32::from_rgb(255, 138, 128), s.text, 0.12)
    }
}

/// Keep stock widget selection highlights in step with the dynamic scheme.
pub fn apply_selection_style(ctx: &egui::Context, s: &Scheme) {
    let mut style = (*ctx.style()).clone();
    style.visuals.selection.bg_fill = alpha(s.primary, 0.35);
    style.visuals.selection.stroke.color = s.primary;
    ctx.set_style(style);
}

// ───────────────────────────── typography ─────────────────────────────

pub const FAM_SEMI: &str = "pp-semibold";
pub const FAM_BOLD: &str = "pp-bold";
pub const FAM_BLACK: &str = "pp-black";

fn add_face(
    fonts: &mut FontDefinitions,
    key: &str,
    fam: &str,
    candidates: &[&str],
    fallback: &[u8],
) {
    let data = candidates
        .iter()
        .find_map(|p| fs::read(p).ok())
        .unwrap_or_else(|| fallback.to_vec());
    fonts.font_data.insert(key.to_owned(), FontData::from_owned(data));
    fonts
        .families
        .insert(FontFamily::Name(fam.into()), vec![key.to_owned(), "Ubuntu-Light".into()]);
}

pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let regular = fs::read("C:/Windows/Fonts/segoeui.ttf")
        .or_else(|_| fs::read("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"))
        .ok();

    let has_custom = regular.is_some();
    if let Some(reg) = &regular {
        let fallback = reg.clone();
        add_face(
            &mut fonts,
            "pp-regular",
            "pp-regular",
            &["C:/Windows/Fonts/segoeui.ttf"],
            &fallback,
        );
        add_face(
            &mut fonts,
            "pp-semibold",
            FAM_SEMI,
            &["C:/Windows/Fonts/seguisb.ttf", "C:/Windows/Fonts/segoeuib.ttf"],
            &fallback,
        );
        add_face(
            &mut fonts,
            "pp-bold",
            FAM_BOLD,
            &["C:/Windows/Fonts/segoeuib.ttf", "C:/Windows/Fonts/segoeuib.ttf"],
            &fallback,
        );
        add_face(
            &mut fonts,
            "pp-black",
            FAM_BLACK,
            &["C:/Windows/Fonts/seguibl.ttf", "C:/Windows/Fonts/segoeuib.ttf"],
            &fallback,
        );
        fonts.families.insert(
            FontFamily::Proportional,
            vec!["pp-regular".to_owned(), "Ubuntu-Light".to_owned()],
        );
    } else {
        // Non-Windows fallback: reuse the bundled egui faces under our family names.
        for (key, fam) in [
            ("pp-semibold", FAM_SEMI),
            ("pp-bold", FAM_BOLD),
            ("pp-black", FAM_BLACK),
        ] {
            fonts.families.insert(
                FontFamily::Name(fam.into()),
                vec!["Ubuntu-Light".to_owned()],
            );
            let _ = key;
        }
    }
    let _ = has_custom;
    ctx.set_fonts(fonts);
}

pub fn font_regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}
pub fn font_semi(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(FAM_SEMI.into()))
}
pub fn font_bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(FAM_BOLD.into()))
}
pub fn font_black(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(FAM_BLACK.into()))
}

/// System-ui default styling for the few stock widgets we use (text edit).
pub fn install_style(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    style.spacing.scroll.floating = true;
    style.spacing.scroll.bar_width = 6.0;
    style.spacing.scroll.floating_allocated_width = 10.0;
    let brand = Scheme::brand();
    style.visuals.selection.bg_fill = alpha(brand.primary, 0.35);
    style.visuals.selection.stroke.color = brand.primary;
    style.visuals.widgets.inactive.bg_fill = Color32::TRANSPARENT;
    style.visuals.widgets.hovered.bg_fill = Color32::TRANSPARENT;
    style.visuals.widgets.active.bg_fill = Color32::TRANSPARENT;
    ctx.set_style(style);
}

pub fn _unused(_: Arc<str>) {}
