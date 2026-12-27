// Floating mini-player pill that sits above the bottom edge on Home / Search / Library.

use crate::app::PixelPlayer;
use crate::icons::Icon;
use crate::theme::{alpha, mix};
use crate::ui::cover_or_placeholder;
use crate::widgets::*;
use eframe::egui::{pos2, vec2, Align2, Color32, Rect, Sense, Ui};

impl PixelPlayer {
    pub fn draw_mini(&mut self, ui: &mut Ui, rect: Rect) {
        let s = self.scheme;
        let Some(song) = self.current_song().cloned() else { return };
        soft_shadow(ui.painter(), rect, 30.0, 34.0, 0.42, 12.0);
        ui.painter().rect_filled(rect, 30.0, s.accent_bg);

        // buttons geometry
        let cy = rect.center().y - 2.0;
        let next_r = Rect::from_center_size(pos2(rect.right() - 16.0 - 23.0, cy), vec2(46.0, 46.0));
        let play_size = 52.0;
        let play_r = Rect::from_center_size(pos2(next_r.left() - 10.0 - play_size / 2.0, cy), vec2(play_size, play_size));
        let prev_r = Rect::from_center_size(pos2(play_r.left() - 10.0 - 23.0, cy), vec2(46.0, 46.0));
        let left_end = prev_r.left() - 12.0;

        // clickable info area opens Now Playing
        let info_r = Rect::from_min_max(rect.min, pos2(left_end, rect.bottom()));
        let info_resp = ui.interact(info_r, ui.id().with("mini-info"), Sense::click());
        if info_resp.hovered() {
            ui.ctx().set_cursor_icon(eframe::egui::CursorIcon::PointingHand);
        }
        if info_resp.clicked() {
            self.open_now_playing();
        }

        // cover
        let cover_r = Rect::from_center_size(pos2(rect.left() + 14.0 + 28.0, cy), vec2(56.0, 56.0));
        ui.painter().rect_filled(cover_r, 16.0, mix(s.accent_bg, s.primary, 0.18));
        if song.cover.is_some() {
            // draw the real cover over the tinted placeholder tile
            if let Some(tex) = self.cover_tex(&song.cover) {
                crate::covers::paint_cover_id(ui.painter(), tex, cover_r, 16.0, Color32::WHITE);
                match &song.cover {
                    Some(_) => {}
                    None => {}
                }
            }
        } else {
            crate::icons::draw(ui.painter(), Icon::Library, Rect::from_center_size(cover_r.center(), vec2(26.0, 26.0)), alpha(s.primary, 0.8));
        }

        // texts
        let tx = cover_r.right() + 14.0;
        let max_w = (left_end - tx - 8.0).max(40.0);
        fitted(ui, ui.painter(), pos2(tx, cy - 10.0), Align2::LEFT_CENTER, max_w, &song.title, font_semi(17.5), s.primary);
        fitted(ui, ui.painter(), pos2(tx, cy + 12.0), Align2::LEFT_CENTER, max_w, &song.artist, font_regular(14.0), alpha(s.on_primary_c, 0.82));

        // thin progress line along the bottom
        let dur = self.duration.max(0.001);
        let frac = (self.position / dur).clamp(0.0, 1.0) as f32;
        let line_y = rect.bottom() - 9.0;
        let lx0 = rect.left() + 26.0;
        let lx1 = rect.right() - 26.0;
        ui.painter().line_segment([pos2(lx0, line_y), pos2(lx1, line_y)], eframe::egui::Stroke::new(2.5, alpha(s.primary, 0.22)));
        if frac > 0.0 {
            let x = lx0 + (lx1 - lx0) * frac;
            ui.painter().line_segment([pos2(lx0, line_y), pos2(x, line_y)], eframe::egui::Stroke::new(2.5, s.primary));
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
