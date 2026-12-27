// Root drawing: chrome, page dispatch, overlays.

pub mod home;
pub mod library_page;
pub mod lyrics_page;
pub mod mini;
pub mod now_playing;
pub mod overlays;
pub mod search;
pub mod topbar;

use crate::app::{Page, PixelPlayer};
use crate::covers::paint_cover_id;
use crate::theme::{self, mix};
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Align2, Color32, Context, Rect, Ui};

pub fn draw(app: &mut PixelPlayer, ctx: &Context) {
    let page = app.page;
    let scheme = app.scheme;
    let bg = match page {
        Page::Home | Page::Search => scheme.bg,
        Page::Library => scheme.lib_bg,
        Page::NowPlaying => scheme.np_bg,
        Page::Lyrics => scheme.bg,
    };
    egui::CentralPanel::default()
        .frame(egui::Frame::none().fill(bg))
        .show(ctx, |ui| {
            let full = ui.max_rect();
            if page != Page::Lyrics {
                gradient_rect(
                    ui.painter(),
                    full,
                    mix(bg, scheme.primary, 0.055),
                    mix(bg, theme::BLACK, 0.32),
                );
            }
            let w = full.width();
            let h = full.height();
            let pad = ((w - 1240.0) / 2.0).max(32.0);
            let topbar = Rect::from_min_max(pos2(pad, 16.0), pos2(w - pad, 74.0));
            let chrome = matches!(page, Page::Home | Page::Search | Page::Library);
            let show_mini = chrome && app.now.is_some();
            let mini_w = (w - 64.0).min(920.0);
            let mini_rect = Rect::from_min_size(pos2((w - mini_w) / 2.0, h - 22.0 - 84.0), vec2(mini_w, 84.0));
            let content_bottom = h - 20.0;
            app.mini_reserve = if show_mini { 110.0 } else { 0.0 };
            let content = Rect::from_min_max(pos2(pad, topbar.bottom() + 10.0), pos2(w - pad, content_bottom));

            match page {
                Page::Home => {
                    topbar::draw(app, ui, topbar);
                    app.draw_home(ui, content);
                }
                Page::Search => {
                    topbar::draw(app, ui, topbar);
                    app.draw_search(ui, content);
                }
                Page::Library => {
                    topbar::draw(app, ui, topbar);
                    app.draw_library(ui, content);
                }
                Page::NowPlaying => app.draw_now_playing(ui, full),
                Page::Lyrics => app.draw_lyrics(ui, full, bg),
            }
            if show_mini {
                app.draw_mini(ui, mini_rect);
            }
        });
    overlays::draw(app, ctx);
}

/// Small round album thumb with a graceful fallback (primary-tinted tile + note icon).
pub fn cover_or_placeholder(
    app: &mut PixelPlayer,
    ui: &Ui,
    rect: Rect,
    cover: &Option<String>,
    rounding: f32,
) {
    if let Some(tex) = app.cover_tex(cover) {
        paint_cover_id(ui.painter(), tex, rect, rounding, Color32::WHITE);
        let _ = ui;
    } else {
        let s = app.scheme;
        ui.painter().rect_filled(rect, rounding, s.card_hi);
        let side = rect.width() * 0.5;
        let irect = Rect::from_center_size(rect.center(), vec2(side, side));
        crate::icons::draw(ui.painter(), crate::icons::Icon::Library, irect, alpha_of(s.primary, 0.55));
    }
}

fn alpha_of(c: Color32, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a * 255.0) as u8)
}

pub fn _use(_: Align2) {}

#[cfg(test)]
mod headless_tests {
    use super::*;
    use crate::app::{EditorState, MenuState};

    fn run_frame(ctx: &Context, app: &mut PixelPlayer, w: f32, h: f32, time: f64) {
        let mut raw = egui::RawInput::default();
        raw.screen_rect = Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(w, h)));
        raw.time = Some(time);
        let _ = ctx.run(raw, |ctx| draw(app, ctx));
    }

    #[test]
    fn every_overlay_draws_without_panicking() {
        let ctx = Context::default();
        let mut app = PixelPlayer::headless(&ctx);
        app.lib.songs.push(crate::model::Song {
            path: "C:/music/nowhere/test - track.mp3".into(),
            title: "Test Track".into(),
            artist: "Unknown Artist".into(),
            album: "Unknown Album".into(),
            ..Default::default()
        });
        app.lib.rebuild();
        app.now = Some(0);
        for (w, h) in [(1140.0, 620.0), (900.0, 560.0)] {
            let mut t = 0.0;
            for page in [Page::Home, Page::Search, Page::Library, Page::NowPlaying, Page::Lyrics] {
                app.page = page;
                t += 0.05;
                run_frame(&ctx, &mut app, w, h, t);
            }
            app.page = Page::Library;
            app.menu = Some(MenuState { song: 0, x: 300.0, y: 200.0 });
            run_frame(&ctx, &mut app, w, h, t + 1.0);
            app.menu = None;
            app.settings_open = true;
            run_frame(&ctx, &mut app, w, h, t + 1.1);
            app.settings_open = false;
            app.eq_open = true;
            run_frame(&ctx, &mut app, w, h, t + 1.2);
            app.eq_open = false;
            app.page = Page::NowPlaying;
            app.eq_open = true;
            run_frame(&ctx, &mut app, w, h, t + 1.3);
            app.eq_open = false;
            app.editor = Some(EditorState {
                path: "C:/music/nowhere/test - track.mp3".into(),
                title: "Test Track".into(),
                artist: String::new(),
                album: String::new(),
                album_artist: String::new(),
                track: "1".into(),
                year: "2024".into(),
                error: Some("Example error text".into()),
            });
            run_frame(&ctx, &mut app, w, h, t + 1.4);
            app.editor = None;
        }
    }
}
