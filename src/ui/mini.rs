// Floating mini-player pill that sits above the bottom edge on Home / Search / Library.

use crate::app::PixelPlayer;
use crate::icons::Icon;
use crate::theme::{alpha, mix};
use crate::ui::cover_or_placeholder;
use crate::widgets::*;
use eframe::egui::{pos2, vec2, Align2, Color32, Rect, Sense, Ui};

/// Total height of the floating mini player pill.
pub const MINI_H: f32 = 112.0;
/// Height of the rounded seek band along the bottom of the pill.
pub const MINI_WAVE_H: f32 = 28.0;
/// Gap between the seek band and the pill's bottom edge.
pub const MINI_BOTTOM_INSET: f32 = 9.0;
const MINI_SIDE_INSET: f32 = 22.0;

impl PixelPlayer {
    pub fn draw_mini(&mut self, ui: &mut Ui, rect: Rect) {
        let s = self.scheme;
        let Some(song) = self.current_song().cloned() else { return };
        soft_shadow(ui.painter(), rect, 30.0, 34.0, 0.42, 12.0);
        ui.painter().rect_filled(rect, 30.0, s.accent_bg);

        // seek band along the bottom; the info / transport row sits in the space above it
        let wave_top = rect.bottom() - MINI_BOTTOM_INSET - MINI_WAVE_H;
        let wave_rect = Rect::from_min_size(
            pos2(rect.left() + MINI_SIDE_INSET, wave_top),
            vec2(rect.width() - MINI_SIDE_INSET * 2.0, MINI_WAVE_H),
        );
        let cy = rect.top() + (wave_top - rect.top()) * 0.5;

        // buttons geometry
        let next_r = Rect::from_center_size(pos2(rect.right() - 16.0 - 23.0, cy), vec2(46.0, 46.0));
        let play_size = 52.0;
        let play_r = Rect::from_center_size(pos2(next_r.left() - 10.0 - play_size / 2.0, cy), vec2(play_size, play_size));
        let prev_r = Rect::from_center_size(pos2(play_r.left() - 10.0 - 23.0, cy), vec2(46.0, 46.0));
        let left_end = prev_r.left() - 12.0;

        // clickable info area opens Now Playing (above the seek band so drags reach the wave)
        let info_r = Rect::from_min_max(rect.min, pos2(left_end, wave_top - 2.0));
        let info_resp = ui.interact(info_r, ui.id().with("mini-info"), Sense::click());
        if info_resp.hovered() {
            ui.ctx().set_cursor_icon(eframe::egui::CursorIcon::PointingHand);
        }
        if info_resp.clicked() {
            self.open_now_playing();
        }

        // cover
        let cover_r = Rect::from_center_size(pos2(rect.left() + 16.0 + 28.0, cy), vec2(56.0, 56.0));
        ui.painter().rect_filled(cover_r, 16.0, mix(s.accent_bg, s.primary, 0.18));
        if song.cover.is_some() {
            // draw the real cover over the tinted placeholder tile
            if let Some(tex) = self.cover_tex(&song.cover) {
                crate::covers::paint_cover_id(ui.painter(), tex, cover_r, 16.0, Color32::WHITE);
            }
        } else {
            crate::covers::paint_placeholder(ui.painter(), cover_r, 16.0, mix(s.accent_bg, s.primary, 0.18), s.primary_c, s.np_bg, self.spin);
        }

        // texts
        let tx = cover_r.right() + 16.0;
        let max_w = (left_end - tx - 8.0).max(40.0);
        fitted(ui, ui.painter(), pos2(tx, cy - 11.0), Align2::LEFT_CENTER, max_w, &song.title, font_semi(18.0), s.primary);
        fitted(ui, ui.painter(), pos2(tx, cy + 12.0), Align2::LEFT_CENTER, max_w, &song.artist, font_regular(14.5), alpha(s.on_primary_c, 0.82));

        // wavy seek bar: draggable, thicker stroke with rounded ends, fitted to the pill
        let dur = self.duration.max(0.001);
        let cur = self.drag_pos.unwrap_or(self.position);
        let frac = (cur / dur).clamp(0.0, 1.0) as f32;
        let wout = wave_progress(
            ui,
            wave_rect,
            frac,
            s.primary,
            alpha(s.primary, 0.32),
            self.wave_phase,
            7.0,
            9.0,
            "mini-wave",
        );
        if let Some(d) = wout.drag {
            self.drag_pos = Some(d as f64 * dur);
        }
        if wout.response.clicked() || wout.response.drag_stopped() {
            if let Some(p) = wout.response.interact_pointer_pos() {
                let f = ((p.x - wave_rect.left()) / wave_rect.width()).clamp(0.0, 1.0) as f64;
                self.drag_pos = None;
                let ctx = ui.ctx().clone();
                self.seek_to(&ctx, f * dur);
            }
        }

        // buttons
        let dark_bg = mix(s.accent_bg, s.bg, 0.52);
        let dark_hov = mix(dark_bg, s.primary, 0.2);
        if icon_btn(ui, prev_r, Icon::Prev, dark_bg, dark_hov, s.primary, 23.0, 0.5, "mini-prev").clicked() {
            let ctx = ui.ctx().clone();
            self.prev_track(&ctx);
        }
        let playing = self.playing;
        if icon_btn(
            ui,
            play_r,
            if playing { Icon::Pause } else { Icon::Play },
            s.primary,
            mix(s.primary, Color32::WHITE, 0.2),
            s.on_primary,
            play_size / 2.0,
            0.5,
            "mini-play",
        )
        .clicked()
        {
            let ctx = ui.ctx().clone();
            self.toggle_play(&ctx);
        }
        if icon_btn(ui, next_r, Icon::Next, dark_bg, dark_hov, s.primary, 23.0, 0.5, "mini-next").clicked() {
            let ctx = ui.ctx().clone();
            self.next_track(&ctx, false);
        }
        let _ = cover_or_placeholder;
    }
}
