// Now Playing: large cover, big expressive typography, wavy progress, pill controls.

use crate::app::PixelPlayer;
use crate::icons::Icon;
use crate::theme::{alpha, mix, WHITE};
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Align2, Color32, Rect, Ui};

impl PixelPlayer {
    pub fn draw_now_playing(&mut self, ui: &mut Ui, full: Rect) {
        let s = self.scheme;
        let ctx = ui.ctx().clone();
        let pad = ((full.width() - 1240.0) / 2.0).max(32.0);
        let top = Rect::from_min_max(pos2(pad, 16.0), pos2(full.width() - pad, 68.0));
        let back = Rect::from_center_size(pos2(top.left() + 23.0, top.center().y), vec2(46.0, 46.0));
        if icon_btn(ui, back, Icon::Back, mix(s.np_bg, s.primary, 0.12), mix(s.np_bg, s.primary, 0.26), s.primary, 23.0, 0.5, "np-back").clicked() {
            self.back_from_now_playing();
        }
        text(ui.painter(), pos2(back.right() + 16.0, top.center().y), Align2::LEFT_CENTER, "Now Playing", font_semi(20.0), s.primary);
        let lyr_r = Rect::from_center_size(pos2(top.right() - 24.0, top.center().y), vec2(48.0, 48.0));
        if icon_btn(ui, lyr_r, Icon::Lyrics, mix(s.np_bg, s.primary, 0.12), mix(s.np_bg, s.primary, 0.26), s.primary, 24.0, 0.56, "np-lyrics").clicked() {
            self.open_lyrics();
        }

        let Some(song) = self.current_song().cloned() else {
            let c = full.center();
            text(ui.painter(), c - vec2(0.0, 12.0), Align2::CENTER_CENTER, "Nothing playing yet", font_semi(24.0), s.text);
            text(ui.painter(), c + vec2(0.0, 20.0), Align2::CENTER_CENTER, "Pick a track in your Library to start listening.", font_regular(15.5), s.text_dim);
            return;
        };

        let body = Rect::from_min_max(pos2(pad, top.bottom() + 12.0), pos2(full.width() - pad, full.height() - 28.0));
        let gap = (body.width() * 0.045).clamp(28.0, 64.0);
        let cover_side = (body.height() - 8.0).min(body.width() * 0.45).min(620.0);
        let cover = Rect::from_min_size(pos2(body.left(), body.top() + (body.height() - cover_side) / 2.0), vec2(cover_side, cover_side));

        // cover with soft shadow + tinted placeholder
        soft_shadow(ui.painter(), cover, 34.0, 46.0, 0.45, 18.0);
        ui.painter().rect_filled(cover, 34.0, mix(s.np_bg, s.card, 0.7));
        if let Some(tex) = self.cover_tex(&song.cover) {
            crate::covers::paint_cover_id(ui.painter(), tex, cover, 34.0, WHITE);
        } else {
            crate::icons::draw(
                ui.painter(),
                Icon::Library,
                Rect::from_center_size(cover.center(), vec2(cover_side * 0.28, cover_side * 0.28)),
                alpha(s.primary, 0.55),
            );
        }

        let col = Rect::from_min_max(pos2(cover.right() + gap, body.top()), body.max);
        if col.width() < 260.0 {
            return;
        }
        let compact = body.height() < 560.0;

        // ── bottom-up layout anchors ──
        let vol_cy = col.bottom() - 14.0;
        let mode_h: f32 = if compact { 56.0 } else { 64.0 };
        let mode_y = vol_cy - 24.0 - mode_h - 8.0;
        let ctrl_h: f32 = if compact { 76.0 } else { 92.0 };
        let ctrl_y = mode_y - if compact { 12.0 } else { 18.0 } - ctrl_h;
        let times_h = 26.0;
        let times_y = ctrl_y - 16.0 - times_h;
        let wave_h: f32 = if compact { 38.0 } else { 46.0 };
        let wave_y = times_y - 6.0 - wave_h;

        // ── title / artist / album ──
        let mut y = col.top() + 4.0;
        let avail_title = (wave_y - y - 14.0).max(40.0);
        let mut base_size: f32 = if compact { 36.0 } else { 48.0 };
        let galley = loop {
            let g = ui.painter().layout(song.title.clone(), font_bold(base_size), s.text, col.width());
            if g.size().y <= avail_title || base_size <= 24.0 {
                break g;
            }
            base_size -= 4.0;
        };
        let title_h = galley.size().y;
        ui.painter().galley(pos2(col.left(), y), galley, Color32::PLACEHOLDER);
        y += title_h + if compact { 4.0 } else { 8.0 };

        fitted(ui, ui.painter(), pos2(col.left(), y), Align2::LEFT_TOP, col.width(), &song.artist, font_semi(if compact { 18.0 } else { 22.0 }), s.text_dim);
        y += if compact { 26.0 } else { 32.0 };
        let mut sub = song.album.clone();
        if let Some(yr) = song.year {
            if !sub.is_empty() {
                sub.push_str(&format!(" · {}", yr));
            }
        }
        if y + 22.0 < wave_y - 4.0 {
            fitted(ui, ui.painter(), pos2(col.left(), y), Align2::LEFT_TOP, col.width(), &sub, font_regular(15.0), alpha(s.text_dim, 0.8));
        }

        // ── wavy progress ──
        let dur = self.duration.max(0.001);
        let cur = self.drag_pos.unwrap_or(self.position);
        let frac = (cur / dur).clamp(0.0, 1.0) as f32;
        let wave_rect = Rect::from_min_size(pos2(col.left(), wave_y), vec2(col.width(), wave_h));
        let wout = wave_progress(ui, wave_rect, frac, s.primary, alpha(s.text_dim, 0.38), self.playing, "np-wave");
        if let Some(d) = wout.drag {
            self.drag_pos = Some(d as f64 * dur);
        }
        if wout.response.clicked() || wout.response.drag_stopped() {
            if let Some(p) = wout.response.interact_pointer_pos() {
                let f = ((p.x - wave_rect.left()) / wave_rect.width()).clamp(0.0, 1.0) as f64;
                self.drag_pos = None;
                self.seek_to(&ctx, f * dur);
            }
        }

        // ── times + quality chip ──
        let elapsed = self.drag_pos.unwrap_or(self.position);
        let tcy = times_y + times_h / 2.0;
        text(ui.painter(), pos2(col.left() + 2.0, tcy), Align2::LEFT_CENTER, &time_fmt(elapsed), font_semi(15.0), alpha(s.primary, 0.95));
        text(ui.painter(), pos2(col.right() - 2.0, tcy), Align2::RIGHT_CENTER, &time_fmt(self.duration), font_semi(15.0), alpha(s.primary, 0.95));
        let chip = song.quality_chip();
        if !chip.is_empty() {
            let cg = ui.painter().layout_no_wrap(chip, font_semi(13.0), alpha(s.primary, 0.88));
            let cw = cg.size().x + 28.0;
            let cr = Rect::from_center_size(pos2(col.center().x, tcy), vec2(cw, 28.0));
            ui.painter().rect_filled(cr, 14.0, mix(s.np_bg, s.card, 0.75));
            draw_galley(ui.painter(), cr.center(), Align2::CENTER_CENTER, cg);
        }

        // ── transport: prev / play-pause / next ──
        let playing = self.playing;
        let prev_size = if compact { vec2(126.0, 72.0) } else { vec2(150.0, 86.0) };
        let play_size = if compact { vec2(150.0, 78.0) } else { vec2(176.0, 92.0) };
        let next_size = prev_size;
        let g_c = 16.0;
        let total_w = prev_size.x + play_size.x + next_size.x + g_c * 2.0;
        let sx = col.center().x - total_w / 2.0;
        let ccy = ctrl_y + ctrl_h / 2.0;
        let prev_r = Rect::from_center_size(pos2(sx + prev_size.x / 2.0, ccy), prev_size);
        let play_r = Rect::from_center_size(pos2(sx + prev_size.x + g_c + play_size.x / 2.0, ccy), play_size);
        let next_r = Rect::from_center_size(pos2(sx + prev_size.x + g_c + play_size.x + g_c + next_size.x / 2.0, ccy), next_size);

        soft_shadow(ui.painter(), play_r, play_r.height() / 2.0, 22.0, 0.30, 10.0);
        if icon_btn(ui, prev_r, Icon::Prev, s.primary, mix(s.primary, WHITE, 0.18), s.on_primary, prev_r.height() / 2.0, 0.48, "np-prev").clicked() {
            self.prev_track(&ctx);
        }
        if icon_btn(
            ui,
            play_r,
            if playing { Icon::Pause } else { Icon::Play },
            s.secondary_c,
            mix(s.secondary_c, WHITE, 0.2),
            s.on_secondary_c,
            play_r.height() / 2.0,
            0.44,
            "np-play",
        )
        .clicked()
        {
            self.toggle_play(&ctx);
        }
        if icon_btn(ui, next_r, Icon::Next, s.primary, mix(s.primary, WHITE, 0.18), s.on_primary, next_r.height() / 2.0, 0.48, "np-next").clicked() {
            self.next_track(&ctx, false);
        }

        // ── mode row: shuffle / repeat / favorite ──
        let btn_h = mode_h - 12.0;
        let btn_w = if compact { 108.0 } else { 128.0 };
        let pad_m = 6.0;
        let cont_w = btn_w * 3.0 + 8.0 * 2.0 + pad_m * 2.0;
        let cont = Rect::from_center_size(pos2(col.center().x, mode_y + mode_h / 2.0), vec2(cont_w, mode_h));
        ui.painter().rect_filled(cont, mode_h / 2.0, mix(s.np_bg, s.card, 0.72));
        let fav = self.is_favorite(&song);
        let states = [self.shuffle, self.repeat > 0, fav];
        let icons = [
            Icon::Shuffle,
            if self.repeat == 2 { Icon::RepeatOne } else { Icon::Repeat },
            if fav { Icon::HeartFilled } else { Icon::Heart },
        ];
        for i in 0..3 {
            let r = Rect::from_min_size(
                pos2(cont.left() + pad_m + i as f32 * (btn_w + 8.0), cont.top() + (mode_h - btn_h) / 2.0),
                vec2(btn_w, btn_h),
            );
            let (bg, hov, fg) = if states[i] {
                (s.primary_c, mix(s.primary_c, s.primary, 0.16), s.on_primary_c)
            } else {
                (Color32::TRANSPARENT, alpha(s.text, 0.10), s.text_dim)
            };
            let icon = icons[i];
            let resp = icon_only(ui, r, icon, bg, hov, fg, btn_h / 2.0, 0.46, ("np-mode", i));
            if resp.clicked() {
                match i {
                    0 => self.toggle_shuffle(&ctx),
                    1 => self.cycle_repeat(&ctx),
                    _ => self.toggle_favorite(&song),
                }
            }
        }

        // ── volume + equalizer entry ──
        let eq_btn_w = 44.0;
        let vol_w = 292.0;
        let vx = col.center().x - vol_w / 2.0;
        crate::icons::draw(
            ui.painter(),
            Icon::Volume,
            Rect::from_center_size(pos2(vx + 12.0, vol_cy), vec2(20.0, 20.0)),
            s.text_dim,
        );
        let srect = Rect::from_min_size(pos2(vx + 34.0, vol_cy - 10.0), vec2(vol_w - 48.0 - eq_btn_w, 20.0));
        if let Some(v) = slider(ui, srect, self.volume, s.primary, alpha(s.text_dim, 0.32), "np-vol") {
            self.set_volume(v);
        }
        if ui.input(|i| i.pointer.any_released()) && (self.volume - self.settings.volume).abs() > 0.0005 {
            self.settings.volume = self.volume;
            self.settings.save();
        }
        // Equalizer button: lit when the EQ is enabled, opens the panel.
        let eq_on = self.settings.eq_enabled;
        let eq_r = Rect::from_center_size(pos2(vx + vol_w - 22.0, vol_cy), vec2(38.0, 38.0));
        let (eq_bg, eq_hov, eq_fg) = if eq_on || self.eq_open {
            (mix(s.np_bg, s.primary, 0.24), mix(s.np_bg, s.primary, 0.36), s.primary)
        } else {
            (Color32::TRANSPARENT, alpha(s.text, 0.10), s.text_dim)
        };
        if icon_btn(ui, eq_r, Icon::Equalizer, eq_bg, eq_hov, eq_fg, 19.0, 0.50, "np-eq").clicked() {
            self.eq_open = !self.eq_open;
        }
    }
}

/// Pill-shaped button with only an icon (used for the 3 mode toggles).
#[allow(clippy::too_many_arguments)]
fn icon_only(
    ui: &mut Ui,
    rect: Rect,
    icon: Icon,
    bg: Color32,
    hover_bg: Color32,
    fg: Color32,
    rounding: f32,
    icon_scale: f32,
    salt: impl std::hash::Hash,
) -> egui::Response {
    icon_btn(ui, rect, icon, bg, hover_bg, fg, rounding, icon_scale, salt)
}
