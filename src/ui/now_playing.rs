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

        // Equalizer pill left of Lyrics: faders glyph + "EQ", fills primary while EQ is on or open.
        let eq_on = self.settings.eq_enabled || self.eq_open;
        let eq_r = Rect::from_center_size(pos2(lyr_r.left() - 12.0 - 41.0, top.center().y), vec2(82.0, 44.0));
        let eq_resp = ui.interact(eq_r, ui.id().with("np-top-eq"), egui::Sense::click());
        let t = hover_t(ui, &eq_resp);
        let (eq_bg, eq_hov, eq_fg) = if eq_on {
            (s.primary, mix(s.primary, WHITE, 0.14), s.on_primary)
        } else {
            (mix(s.np_bg, s.primary, 0.14), mix(s.np_bg, s.primary, 0.26), s.primary)
        };
        ui.painter().rect_filled(eq_r, 22.0, mix(eq_bg, eq_hov, t));
        if !eq_on {
            ui.painter().rect_stroke(eq_r, 22.0, egui::Stroke::new(1.2_f32, alpha(s.primary, 0.30)));
        }
        let press_y = if eq_resp.is_pointer_button_down_on() { 1.0 } else { 0.0 };
        let glyph = ui.painter().layout_no_wrap("EQ".to_owned(), font_bold(15.0), eq_fg);
        let cy = eq_r.center().y + press_y;
        let icon_side = 22.0;
        let icon_ink_w = icon_side * 0.83; // sliders glyph spans ±(0.30 + 0.115) icon widths
        let gap = 6.0;
        // center the icon + label group by their actual ink bounds, not the layout boxes
        let ink = glyph
            .rows
            .first()
            .map(|r| r.visuals.mesh_bounds)
            .filter(|b| b.is_finite() && b.width() > 0.0 && b.height() > 0.0);
        let (tw, ty_off, tx_off) = match ink {
            Some(b) => (b.width(), (b.top() + b.bottom()) / 2.0, b.left()),
            None => (glyph.size().x, glyph.size().y / 2.0, 0.0),
        };
        let ink_left = eq_r.center().x - (icon_ink_w + gap + tw) / 2.0;
        crate::icons::draw(
            ui.painter(),
            Icon::Sliders,
            Rect::from_center_size(pos2(ink_left + icon_ink_w / 2.0, cy), vec2(icon_side, icon_side)),
            eq_fg,
        );
        draw_galley(
            ui.painter(),
            pos2(ink_left + icon_ink_w + gap - tx_off, cy - ty_off),
            Align2::LEFT_TOP,
            glyph,
        );
        if eq_resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if eq_resp.clicked() {
            self.eq_open = !self.eq_open;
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

        // cover with soft shadow; missing art gets the monochrome vinyl placeholder
        soft_shadow(ui.painter(), cover, 34.0, 46.0, 0.45, 18.0);
        let cover_bg = mix(s.np_bg, s.card, 0.7);
        if let Some(tex) = self.cover_tex(&song.cover) {
            ui.painter().rect_filled(cover, 34.0, cover_bg);
            crate::covers::paint_cover_id(ui.painter(), tex, cover, 34.0, WHITE);
        } else {
            crate::covers::paint_placeholder(ui.painter(), cover, 34.0, cover_bg, s.primary_c, s.np_bg, self.spin);
        }

        let col = Rect::from_min_max(pos2(cover.right() + gap, body.top()), body.max);
        if col.width() < 260.0 {
            return;
        }
        let compact = body.height() < 560.0;

        // ── bottom-up layout anchors ──
        // Bottom row: one tonal capsule holding both the speed and the volume slider (44 high,
        // 14 px above the bottom edge). The mode row sits 32 px above the capsule so the floating
        // readout bubble (22 high + caret) fits in the gap while dragging.
        let cap_h = 44.0;
        let cap_bottom = col.bottom() - 14.0;
        let row_cy = cap_bottom - cap_h / 2.0;
        let mode_h: f32 = if compact { 56.0 } else { 64.0 };
        let mode_y = row_cy - cap_h / 2.0 - 32.0 - mode_h;
        let ctrl_h: f32 = if compact { 76.0 } else { 92.0 };
        let ctrl_y = mode_y - if compact { 12.0 } else { 18.0 } - ctrl_h;
        let times_h = 26.0;
        let times_y = ctrl_y - 16.0 - times_h;
        let wave_h: f32 = if compact { 38.0 } else { 46.0 };
        let wave_y = times_y - 6.0 - wave_h;

        // ── title / artist / album ──
        // Align by the font's cap-height line instead of the actual glyph ink, so titles
        // without capitals land identically. The cap top sits half a line below the cover top.
        const CAP_RATIO: f32 = 0.701; // Segoe UI cap height, in em
        let mut base_size: f32 = if compact { 36.0 } else { 48.0 };
        let galley = loop {
            let avail = (wave_y - (cover.top() + 0.5 * base_size * 1.2) - 14.0).max(40.0);
            let g = ui.painter().layout(song.title.clone(), font_bold(base_size), s.text, col.width());
            if g.size().y <= avail || base_size <= 24.0 {
                break g;
            }
            base_size -= 4.0;
        };
        let line_h = galley.rows.first().map(|r| r.rect.height()).unwrap_or(base_size * 1.2);
        let baseline = galley
            .rows
            .first()
            .and_then(|r| r.glyphs.first())
            .map(|g| g.pos.y)
            .unwrap_or(base_size * 0.9);
        let cap_top_rel = baseline - CAP_RATIO * base_size;
        let title_top = cover.top() + 0.5 * line_h;
        let title_h = galley.size().y;
        ui.painter().galley(pos2(col.left(), title_top - cap_top_rel), galley, Color32::PLACEHOLDER);
        let mut y = title_top + title_h - cap_top_rel + if compact { 4.0 } else { 8.0 };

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
        let wout = wave_progress(ui, wave_rect, frac, s.primary, alpha(s.text_dim, 0.38), self.wave_phase, 5.5, 11.25, "np-wave");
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

        // ── speed + volume: one tonal capsule, glyph-led halves, hairline divider ──
        let cap_w = (col.width() - 40.0).min(440.0);
        let cap = Rect::from_center_size(pos2(col.center().x, row_cy), vec2(cap_w, cap_h));
        let cy = cap.center().y;
        let mid = cap.center().x;
        ui.painter().rect_filled(cap, cap_h / 2.0, mix(s.np_bg, s.primary, 0.085));
        ui.painter().rect_stroke(cap, cap_h / 2.0, egui::Stroke::new(1.0_f32, alpha(s.primary, 0.15)));
        ui.painter().rect_filled(Rect::from_center_size(pos2(mid, cy), vec2(1.0, 20.0)), 0.0, alpha(s.text, 0.10));
        let gcol = alpha(mix(s.text_dim, s.primary, 0.35), 0.96);
        let track_col = alpha(s.text_dim, 0.28);

        // speed half (left)
        crate::icons::draw(ui.painter(), Icon::Speed, Rect::from_center_size(pos2(cap.left() + 26.0, cy), vec2(15.0, 15.0)), gcol);
        let sx0 = cap.left() + 47.0;
        let sx1 = mid - 16.0;
        // volume half (right)
        if let Some(tex) = &self.vol_icon {
            crate::app::paint_vol_icon(ui.painter(), tex, pos2(mid + 27.0, cy), 21.0, gcol);
        } else {
            crate::icons::draw(ui.painter(), Icon::Volume, Rect::from_center_size(pos2(mid + 27.0, cy), vec2(19.5, 19.5)), gcol);
        }
        let vx0 = mid + 49.0;
        let vx1 = cap.right() - 18.0;

        // ── speed slider: 0.6..=1.4, snaps to the 0.1 grid ──
        let now_t = ctx.input(|i| i.time);
        let srect = Rect::from_min_max(pos2(sx0 - 9.0, cy - 18.0), pos2(sx1 + 9.0, cy + 18.0));
        let sresp = ui.interact(srect, ui.id().with("np-speed"), egui::Sense::click_and_drag());
        let sraw = if sresp.is_pointer_button_down_on() || sresp.dragged() {
            sresp.interact_pointer_pos().map(|p| ((p.x - sx0) / (sx1 - sx0)).clamp(0.0, 1.0))
        } else {
            None
        };
        if let Some(t) = sraw {
            let v = crate::audio::snap_speed(crate::audio::SPEED_MIN + t * (crate::audio::SPEED_MAX - crate::audio::SPEED_MIN));
            self.set_speed(v);
        } else if sresp.clicked() {
            if let Some(p) = sresp.interact_pointer_pos() {
                let t = ((p.x - sx0) / (sx1 - sx0)).clamp(0.0, 1.0);
                let v = crate::audio::snap_speed(crate::audio::SPEED_MIN + t * (crate::audio::SPEED_MAX - crate::audio::SPEED_MIN));
                self.set_speed(v);
            }
        }
        let sfrac = ((self.speed - crate::audio::SPEED_MIN) / (crate::audio::SPEED_MAX - crate::audio::SPEED_MIN)).clamp(0.0, 1.0);
        let sthumb = paint_slider(ui.painter(), sx0, cy, sx1, sfrac, s.primary, track_col);

        // ── volume slider: 0..=1 ──
        let vrect = Rect::from_min_max(pos2(vx0 - 9.0, cy - 18.0), pos2(vx1 + 9.0, cy + 18.0));
        let vresp = ui.interact(vrect, ui.id().with("np-volume"), egui::Sense::click_and_drag());
        let vraw = if vresp.is_pointer_button_down_on() || vresp.dragged() {
            vresp.interact_pointer_pos().map(|p| ((p.x - vx0) / (vx1 - vx0)).clamp(0.0, 1.0))
        } else {
            None
        };
        if let Some(t) = vraw {
            self.set_volume(t);
        } else if vresp.clicked() {
            if let Some(p) = vresp.interact_pointer_pos() {
                self.set_volume(((p.x - vx0) / (vx1 - vx0)).clamp(0.0, 1.0));
            }
        }
        let vthumb = paint_slider(ui.painter(), vx0, cy, vx1, self.volume, s.primary, track_col);
        if sresp.hovered() || vresp.hovered() || sraw.is_some() || vraw.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }

        // ── readout bubbles: shown while dragging, fade out over 0.5 s after release ──
        if sraw.is_some() {
            self.speed_fade = 1.0;
            self.speed_fade_last = now_t;
        } else if self.speed_fade > 0.0 {
            let dt = (now_t - self.speed_fade_last).max(0.0) as f32;
            self.speed_fade = (1.0 - dt / 0.5).clamp(0.0, 1.0);
            if self.speed_fade > 0.0 {
                ctx.request_repaint_after(std::time::Duration::from_millis(16));
            }
        }
        if vraw.is_some() {
            self.volume_fade = 1.0;
            self.volume_fade_last = now_t;
        } else if self.volume_fade > 0.0 {
            let dt = (now_t - self.volume_fade_last).max(0.0) as f32;
            self.volume_fade = (1.0 - dt / 0.5).clamp(0.0, 1.0);
            if self.volume_fade > 0.0 {
                ctx.request_repaint_after(std::time::Duration::from_millis(16));
            }
        }
        let bubble_bottom = cap.top() - 6.0;
        let bubble_min = (col.left() + 2.0).max(cap.left() - 30.0);
        let bubble_max = (col.right() - 2.0).min(cap.right() + 30.0);
        let speed_txt = format!("{:.1}×", self.speed);
        value_bubble(ui.painter(), sthumb, bubble_bottom, &speed_txt, s.primary, s.on_primary, bubble_min, bubble_max, self.speed_fade);
        let vol_txt = format!("{}", (self.volume * 100.0).round() as i32);
        value_bubble(ui.painter(), vthumb, bubble_bottom, &vol_txt, s.primary, s.on_primary, bubble_min, bubble_max, self.volume_fade);

        // commit volume / speed once the pointer is released
        if ui.input(|i| i.pointer.any_released()) {
            let mut dirty = false;
            if (self.volume - self.settings.volume).abs() > 0.0005 {
                self.settings.volume = self.volume;
                dirty = true;
            }
            if (self.speed - self.settings.playback_speed).abs() > 0.0005 {
                self.settings.playback_speed = self.speed;
                dirty = true;
            }
            if dirty {
                self.settings.save();
                self.save_session();
            }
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
