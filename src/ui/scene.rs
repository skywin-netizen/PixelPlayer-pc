// Tab scene: the window backdrop gradient morphs over 1 s between Home / Search / Saves,
// plus the content slide+fade timing (0.5 s) used by `ui::draw`.
//
// There is no extra glow layer: the backdrop is the same two-stop vertical gradient the app
// always drew (`gradient_rect` from a primary-tinted top to a darkened bottom). Each tab only
// drives that gradient to a different state, and a tab switch interpolates both stops and the
// base fill.

use crate::app::Page;
use crate::theme::{mix, Scheme, BLACK};
use eframe::egui::Color32;

pub const BG_SECS: f32 = 1.0;
pub const CONTENT_SECS: f32 = 0.5;
/// Opacity moves 1.5× faster than the slide, so text/controls are gone (or fully in) before
/// the travel finishes — the eye reads a clean cross-fade instead of two half-transparent pages.
pub const FADE_FACTOR: f32 = 1.5;
pub const FADE_SECS: f32 = CONTENT_SECS / FADE_FACTOR;
/// Outgoing content fades 2× faster than the base fade (0.167 s), clearing the stage first.
pub const OUT_FADE_SECS: f32 = FADE_SECS / 2.0;
/// Incoming content starts appearing 0.16 s after the switch begins, once the outgoing page is
/// effectively gone; the 0.333 s fade still completes within the 0.5 s content slide.
pub const IN_FADE_DELAY: f32 = 0.16;
/// How far (points) content travels while fading in / out.
pub const CONTENT_SLIDE: f32 = 28.0;

pub fn is_tab_page(page: Page) -> bool {
    matches!(page, Page::Home | Page::Search | Page::Library)
}

/// Smootherstep: gentle start and stop for the 1 s background morph.
pub fn ease_bg(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// Ease-out cubic: quick response, soft landing for the 0.5 s content slide.
pub fn ease_content(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t) * (1.0 - t) * (1.0 - t)
}

/// One state of the backdrop gradient: panel fill plus the gradient's top and bottom stops.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BgLook {
    pub base: Color32,
    pub top: Color32,
    pub bottom: Color32,
}

impl BgLook {
    pub fn for_tab(tab: Page, s: &Scheme) -> Self {
        match tab {
            // Home: the original backdrop — faint primary tint on top, falling off to near black.
            Page::Home => Self {
                base: s.bg,
                top: mix(s.bg, s.primary, 0.055),
                bottom: mix(s.bg, BLACK, 0.32),
            },
            // Search: light pools at the bottom instead of the top — a dim, near-black crown
            // over an indigo (primary_c) foot on a slightly darkened base. Kept low-sat.
            Page::Search => {
                let base = mix(s.bg, BLACK, 0.10);
                Self {
                    base,
                    top: mix(base, BLACK, 0.24),
                    bottom: mix(base, s.primary_c, 0.27),
                }
            }
            // Saves / Library: a darker library base, soft rose (tertiary) bloom at the top,
            // falling to a near-black foot — same shape as Home, warmer and dimmer.
            Page::Library => {
                let base = mix(s.lib_bg, BLACK, 0.22);
                Self {
                    base,
                    top: mix(base, s.tertiary, 0.06),
                    bottom: mix(base, BLACK, 0.30),
                }
            }
            // Now Playing keeps its own base and the original gradient, untouched by tab morphs.
            Page::NowPlaying => Self {
                base: s.np_bg,
                top: mix(s.np_bg, s.primary, 0.055),
                bottom: mix(s.np_bg, BLACK, 0.32),
            },
            // Lyrics: flat fill, no gradient.
            Page::Lyrics => Self { base: s.bg, top: s.bg, bottom: s.bg },
        }
    }

    /// Interpolate the fill and both gradient stops (used during the 1 s switch).
    pub fn blend(a: &BgLook, b: &BgLook, t: f32) -> BgLook {
        BgLook {
            base: mix(a.base, b.base, t),
            top: mix(a.top, b.top, t),
            bottom: mix(a.bottom, b.bottom, t),
        }
    }
}

/// Transition state between the three top-bar tabs. `observe` is called once per frame with the
/// current page; the progress getters drive `ui::draw`.
#[derive(Clone, Copy, Debug)]
pub struct SceneAnim {
    shown: Option<Page>,
    active: bool,
    from: Page,
    to: Page,
    start: f64,
    /// Backdrop gradient the outgoing tab had (or the mid-morph state when a switch is interrupted).
    pub from_look: BgLook,
    /// Outgoing content alpha / offset at the moment the switch started (for smooth interruption).
    pub from_alpha: f32,
    pub from_dy: f32,
}

impl Default for SceneAnim {
    fn default() -> Self {
        let look = BgLook::for_tab(Page::Home, &Scheme::brand());
        Self {
            shown: None,
            active: false,
            from: Page::Home,
            to: Page::Home,
            start: 0.0,
            from_look: look,
            from_alpha: 1.0,
            from_dy: 0.0,
        }
    }
}

impl SceneAnim {
    pub fn observe(&mut self, page: Page, now: f64, scheme: &Scheme) {
        let Some(prev) = self.shown else {
            self.shown = Some(page);
            self.snap(page, now, scheme);
            return;
        };
        if prev == page {
            return;
        }
        self.shown = Some(page);
        if is_tab_page(prev) && is_tab_page(page) {
            // If the last switch is still running, continue from what is on screen right now.
            let (look, alpha, dy) = if self.active {
                let bp = ease_bg(self.bg_progress(now));
                let cp = ease_content(self.content_progress(now));
                let fp = ease_content(self.out_fade_progress(now));
                (
                    BgLook::blend(&self.from_look, &BgLook::for_tab(self.to, scheme), bp),
                    fp,
                    CONTENT_SLIDE * (1.0 - cp),
                )
            } else {
                (BgLook::for_tab(prev, scheme), 1.0, 0.0)
            };
            self.from = prev;
            self.to = page;
            self.start = now;
            self.from_look = look;
            self.from_alpha = alpha;
            self.from_dy = dy;
            self.active = true;
        } else {
            self.snap(page, now, scheme);
        }
    }

    fn snap(&mut self, page: Page, now: f64, scheme: &Scheme) {
        self.active = false;
        self.from = page;
        self.to = page;
        self.start = now;
        self.from_look = BgLook::for_tab(page, scheme);
        self.from_alpha = 1.0;
        self.from_dy = 0.0;
    }

    /// End the switch once the 1 s background morph has finished.
    pub fn tick(&mut self, now: f64) {
        if self.active && (now - self.start).max(0.0) as f32 >= BG_SECS {
            self.active = false;
        }
    }

    pub fn active(&self) -> bool {
        self.active
    }

    pub fn from(&self) -> Page {
        self.from
    }

    pub fn to(&self) -> Page {
        self.to
    }

    pub fn bg_progress(&self, now: f64) -> f32 {
        (((now - self.start).max(0.0) as f32) / BG_SECS).clamp(0.0, 1.0)
    }

    /// Raw progress of the slide (0..1 over 0.5 s).
    pub fn content_progress(&self, now: f64) -> f32 {
        (((now - self.start).max(0.0) as f32) / CONTENT_SECS).clamp(0.0, 1.0)
    }

    /// Raw progress of the outgoing fade (0..1 over 0.222 s, 1.5× faster than the base fade).
    pub fn out_fade_progress(&self, now: f64) -> f32 {
        (((now - self.start).max(0.0) as f32) / OUT_FADE_SECS).clamp(0.0, 1.0)
    }

    /// Raw progress of the incoming fade (0..1 over 0.333 s, starting 0.1 s after the switch).
    pub fn in_fade_progress(&self, now: f64) -> f32 {
        (((now - self.start).max(0.0) as f32 - IN_FADE_DELAY) / FADE_SECS).clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Perceived brightness (0..1) of a colour, for "kept dark" checks.
    fn luma(c: Color32) -> f32 {
        (0.2126 * c.r() as f32 + 0.7152 * c.g() as f32 + 0.0722 * c.b() as f32) / 255.0
    }

    /// HSL saturation proxy (max - min) / max, 0..1.
    fn chroma(c: Color32) -> f32 {
        let (r, g, b) = (c.r() as f32, c.g() as f32, c.b() as f32);
        let mx = r.max(g).max(b);
        let mn = r.min(g).min(b);
        if mx <= 0.0 { 0.0 } else { (mx - mn) / mx }
    }

    #[test]
    fn every_tab_has_its_own_gradient_state() {
        let s = Scheme::brand();
        let home = BgLook::for_tab(Page::Home, &s);
        let search = BgLook::for_tab(Page::Search, &s);
        let saves = BgLook::for_tab(Page::Library, &s);
        // Home keeps the original backdrop: primary-tinted top over a black-mixed bottom.
        assert_eq!(home.base, s.bg);
        assert_eq!(home.top, mix(s.bg, s.primary, 0.055));
        assert_eq!(home.bottom, mix(s.bg, BLACK, 0.32));
        // Search is its own state, darker than the original backdrop base.
        assert_ne!(search, home);
        assert!(luma(search.base) < luma(s.bg));
        assert!(luma(search.bottom) > luma(search.top), "Search light pools at the bottom");
        // Saves is darker than the original library backdrop.
        assert!(luma(saves.base) < luma(s.lib_bg));
        assert_ne!(saves.top, home.top);
        assert_ne!(saves.bottom, home.bottom);
        // Light placement differs: Home bright-at-top, Search bright-at-bottom, Saves brightest
        // at the top with a dark foot.
        assert!(luma(home.top) > luma(home.bottom));
        assert!(luma(saves.top) > luma(saves.bottom));
        // Nothing overly saturated or bright: every stop stays dark and close to grey.
        for look in [home, search, saves] {
            for c in [look.base, look.top, look.bottom] {
                assert!(luma(c) < 0.20, "stop too bright: {c:?}");
                assert!(chroma(c) < 0.62, "stop too saturated: {c:?}");
            }
        }
        // Non-tab pages: Now Playing unchanged, Lyrics flat.
        let np = BgLook::for_tab(Page::NowPlaying, &s);
        assert_eq!(np.base, s.np_bg);
        assert_eq!(np.top, mix(s.np_bg, s.primary, 0.055));
        let ly = BgLook::for_tab(Page::Lyrics, &s);
        assert_eq!((ly.base, ly.top, ly.bottom), (s.bg, s.bg, s.bg));
        // The gradient is dynamic: another cover hue yields another gradient, still dark.
        let other = Scheme::from_hue(20.0, 0.8);
        for tab in [Page::Home, Page::Search, Page::Library] {
            assert_ne!(BgLook::for_tab(tab, &other), BgLook::for_tab(tab, &s));
            let look = BgLook::for_tab(tab, &other);
            for c in [look.base, look.top, look.bottom] {
                assert!(luma(c) < 0.20 && chroma(c) < 0.62, "{tab:?} stop out of range: {c:?}");
            }
        }
    }

    #[test]
    fn blend_hits_both_ends() {
        let s = Scheme::brand();
        let a = BgLook::for_tab(Page::Home, &s);
        let b = BgLook::for_tab(Page::Search, &s);
        assert_eq!(BgLook::blend(&a, &b, 0.0), a);
        assert_eq!(BgLook::blend(&a, &b, 1.0), b);
        let mid = BgLook::blend(&a, &b, 0.5);
        // Every channel of every stop sits between the two looks.
        for (m, x, y) in [(mid.top, a.top, b.top), (mid.bottom, a.bottom, b.bottom), (mid.base, a.base, b.base)] {
            for (mv, xv, yv) in [(m.r(), x.r(), y.r()), (m.g(), x.g(), y.g()), (m.b(), x.b(), y.b())] {
                assert!(mv >= xv.min(yv) && mv <= xv.max(yv));
            }
        }
    }

    #[test]
    fn background_morphs_in_one_second_and_content_in_half() {
        let s = Scheme::brand();
        let mut sc = SceneAnim::default();
        sc.observe(Page::Home, 10.0, &s);
        assert!(!sc.active());
        sc.observe(Page::Search, 20.0, &s);
        assert!(sc.active());
        assert_eq!(sc.from(), Page::Home);
        assert_eq!(sc.to(), Page::Search);
        assert_eq!(sc.bg_progress(20.0), 0.0);
        assert_eq!(sc.content_progress(20.0), 0.0);
        // Half a second later the content animation is done, the background is halfway.
        assert_eq!(sc.content_progress(20.5), 1.0);
        assert!((sc.bg_progress(20.5) - 0.5).abs() < 1e-6);
        assert!((ease_bg(0.5) - 0.5).abs() < 1e-6);
        assert_eq!(ease_content(1.0), 1.0);
        assert!(ease_content(0.25) > 0.5, "content eases out quickly");
        // Outgoing opacity fades 2× faster than the base fade: done at ~0.167 s.
        assert_eq!(sc.out_fade_progress(20.0), 0.0);
        assert!((sc.out_fade_progress(20.0 + OUT_FADE_SECS as f64) - 1.0).abs() < 1e-5);
        assert!((FADE_SECS - CONTENT_SECS / 1.5).abs() < 1e-6);
        assert!((OUT_FADE_SECS - FADE_SECS / 2.0).abs() < 1e-6);
        // Incoming opacity stays at zero until 0.16 s, then fades over 0.333 s.
        assert_eq!(sc.in_fade_progress(20.0), 0.0);
        assert_eq!(sc.in_fade_progress(20.0 + IN_FADE_DELAY as f64), 0.0);
        assert!((sc.in_fade_progress(20.0 + IN_FADE_DELAY as f64 + FADE_SECS as f64) - 1.0).abs() < 1e-5);
        assert!(IN_FADE_DELAY + FADE_SECS <= CONTENT_SECS, "incoming fade fits the slide");
        assert!((ease_content(sc.in_fade_progress(20.2)) - 0.319).abs() < 0.01);
        assert!(ease_content(sc.content_progress(20.2)) < 0.9);
        // By the time the incoming page appears, the outgoing one has almost vanished.
        assert!(ease_content(sc.out_fade_progress(20.0 + IN_FADE_DELAY as f64)) > 0.995);
        // Incoming is still invisible at 0.05 s while the outgoing tab is already fading.
        assert!(sc.out_fade_progress(20.05) > 0.0);
        assert_eq!(sc.in_fade_progress(20.05), 0.0);
        // Background finishes at exactly 1 s; tick then clears the active flag.
        assert_eq!(sc.bg_progress(21.0), 1.0);
        sc.tick(20.9);
        assert!(sc.active());
        sc.tick(21.0);
        assert!(!sc.active());
    }

    #[test]
    fn non_tab_switch_snaps_without_transition() {
        let s = Scheme::brand();
        let mut sc = SceneAnim::default();
        sc.observe(Page::Home, 0.0, &s);
        sc.observe(Page::NowPlaying, 0.1, &s);
        assert!(!sc.active());
        sc.observe(Page::Library, 0.2, &s);
        assert!(!sc.active());
        assert_eq!(sc.from(), Page::Library);
    }

    #[test]
    fn interrupted_switch_continues_from_current_state() {
        let s = Scheme::brand();
        let mut sc = SceneAnim::default();
        sc.observe(Page::Home, 0.0, &s);
        sc.observe(Page::Search, 1.0, &s);
        // 0.1 s in: slide is at 0.2, outgoing fade is at 0.45 of its 0.222 s window.
        let want_alpha = ease_content(sc.out_fade_progress(1.1));
        let want_dy = CONTENT_SLIDE * (1.0 - ease_content(sc.content_progress(1.1)));
        let want_look = BgLook::blend(&BgLook::for_tab(Page::Home, &s), &BgLook::for_tab(Page::Search, &s), ease_bg(0.1));
        sc.observe(Page::Library, 1.1, &s);
        assert!(sc.active());
        assert_eq!(sc.from(), Page::Search);
        assert_eq!(sc.to(), Page::Library);
        assert!((sc.from_alpha - want_alpha).abs() < 1e-5, "outgoing alpha continues from {}", sc.from_alpha);
        assert!((sc.from_dy - want_dy).abs() < 1e-4);
        // The stored look is between Home and Search, not reset to Search.
        assert_eq!(sc.from_look, want_look);
        // New switch still runs its full second, then settles.
        assert_eq!(sc.bg_progress(2.1), 1.0);
        sc.tick(2.1);
        assert!(!sc.active());
    }
}
