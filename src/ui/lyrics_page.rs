// Lyrics: full-bleed tinted canvas, synced auto-scrolling lines, wavy pill progress at the bottom.

use crate::app::{MenuState, Page, PixelPlayer};
use crate::icons::Icon;
use crate::theme::{alpha, hsl, mix, WHITE};
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Align2, Color32, Rect, Sense, Ui};

impl PixelPlayer {
    pub fn draw_lyrics(&mut self, ui: &mut Ui, full: Rect, _bg: Color32) {
        let s = self.scheme;
        let ctx = ui.ctx().clone();
        let hue = self.hue;
        let sat = self.sat.clamp(0.18, 1.0);
        let top_c = hsl(hue, sat * 0.72, 0.215);
        let bot_c = hsl(hue, sat * 0.58, 0.080);
        gradient_rect(ui.painter(), full, top_c, bot_c);
        let ink = mix(hsl(hue, sat * 0.35, 0.955), WHITE, 0.3);
        let dim = alpha(ink, 0.78);

        let Some(song) = self.current_song().cloned() else {
            let c = full.center();
            text(ui.painter(), c - vec2(0.0, 10.0), Align2::CENTER_CENTER, "Nothing playing yet", font_semi(24.0), ink);
            text(ui.painter(), c + vec2(0.0, 20.0), Align2::CENTER_CENTER, "Start a track to see its lyrics here.", font_regular(15.5), dim);
            return;
        };

        let pad = ((full.width() - 1240.0) / 2.0).max(40.0);

        // ── top chip: cover + title + artist + equalizer ──
        let chip = Rect::from_min_size(pos2(pad, 22.0), vec2(360.0, 68.0));
        let chip_resp = ui.interact(chip, ui.id().with("lyr-chip"), Sense::click());
        let ct = hover_t(ui, &chip_resp);
        ui.painter().rect_filled(chip, 34.0, Color32::from_rgba_unmultiplied(0, 0, 0, (66.0 + 30.0 * ct) as u8));
        let cover_r = Rect::from_center_size(pos2(chip.left() + 34.0, chip.center().y), vec2(52.0, 52.0));
        if let Some(tex) = self.cover_tex(&song.cover) {
            crate::covers::paint_cover_id(ui.painter(), tex, cover_r, 26.0, WHITE);
        } else {
            ui.painter().circle_filled(cover_r.center(), 26.0, s.card_hi);
            crate::icons::draw(ui.painter(), Icon::Library, Rect::from_center_size(cover_r.center(), vec2(24.0, 24.0)), alpha(ink, 0.7));
        }
        fitted(ui, ui.painter(), pos2(cover_r.right() + 14.0, chip.center().y - 10.0), Align2::LEFT_CENTER, 200.0, &song.title, font_semi(17.5), ink);
        fitted(ui, ui.painter(), pos2(cover_r.right() + 14.0, chip.center().y + 11.0), Align2::LEFT_CENTER, 200.0, &song.artist, font_regular(13.5), dim);
        let eq = Rect::from_center_size(pos2(chip.right() - 34.0, chip.center().y), vec2(20.0, 20.0));
        if self.playing {
            eq_bars(ui.painter(), eq, ink, self.frame_time);
        }
        if chip_resp.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if chip_resp.clicked() {
            self.page = Page::NowPlaying;
        }

        // ── bottom controls geometry ──
        let row2_cy = full.bottom() - 26.0 - 24.0;
        let row1_h = 72.0;
        let row1_cy = row2_cy - 24.0 - 16.0 - row1_h / 2.0;
        let area = Rect::from_min_max(pos2(pad, chip.bottom() + 14.0), pos2(full.width() - pad, row1_cy - row1_h / 2.0 - 18.0));

        // ── lyrics body ──
        let has_doc = self.lyrics.as_ref().map(|d| !d.lines.is_empty()).unwrap_or(false);
        let synced_mode = self.synced && self.lyrics.as_ref().map(|d| d.synced).unwrap_or(false);
        let col_w = 780.0f32.min(area.width() - 80.0);
        let col_x = full.center().x - col_w / 2.0;

        if !has_doc {
            let c = area.center() - vec2(0.0, 10.0);
            ui.painter().circle_filled(c - vec2(0.0, 46.0), 44.0, Color32::from_rgba_unmultiplied(0, 0, 0, 60));
            crate::icons::draw(ui.painter(), Icon::Lyrics, Rect::from_center_size(c - vec2(0.0, 46.0), vec2(42.0, 42.0)), alpha(ink, 0.9));
            text(ui.painter(), c, Align2::CENTER_CENTER, "No lyrics for this track", font_semi(24.0), ink);
            text(
                ui.painter(),
                c + vec2(0.0, 32.0),
                Align2::CENTER_CENTER,
                "Add a .lrc file next to the audio file, or embed lyrics in the track's tags.",
                font_regular(15.0),
                dim,
            );
        } else if synced_mode {
            self.draw_synced_lyrics(ui, area, col_x, col_w, top_c, ink, bot_c);
        } else {
            let doc = self.lyrics.clone().unwrap();
            let key = self.lyrics_key.clone().unwrap_or_default();
            let base_col = mix(bot_c, ink, 0.92);
            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(area), |ui| {
                egui::ScrollArea::vertical()
                    .id_salt(("lyrics-static", key))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing = vec2(0.0, 16.0);
                        ui.add_space(4.0);
                        for line in &doc.lines {
                            if line.text.trim().is_empty() {
                                ui.add_space(8.0);
                                continue;
                            }
                            let g = ui.painter().layout(line.text.clone(), font_semi(26.0), base_col, col_w);
                            let h = g.size().y;
                            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
                            ui.painter().galley(pos2(col_x, rect.top()), g, Color32::PLACEHOLDER);
                        }
                        ui.add_space(24.0);
                    });
            });
        }

        // ── row 1: play button + wavy progress pill ──
        let play_r = Rect::from_min_size(pos2(pad, row1_cy - row1_h / 2.0), vec2(row1_h, row1_h));
        let playing = self.playing;
        if icon_btn(
            ui,
            play_r,
            if playing { Icon::Pause } else { Icon::Play },
            s.secondary_c,
            mix(s.secondary_c, WHITE, 0.2),
            s.on_secondary_c,
            22.0,
            0.46,
            "lyr-play",
        )
        .clicked()
        {
            self.toggle_play(&ctx);
        }
        let prog = Rect::from_min_max(pos2(play_r.right() + 16.0, play_r.top()), pos2(full.right() - pad, play_r.bottom()));
        ui.painter().rect_filled(prog, 36.0, Color32::from_rgba_unmultiplied(0, 0, 0, 82));
        let wave_rect = Rect::from_min_max(pos2(prog.left() + 28.0, prog.center().y - 23.0), pos2(prog.right() - 28.0, prog.center().y + 23.0));
        let dur = self.duration.max(0.001);
        let cur = self.drag_pos.unwrap_or(self.position);
        let frac = (cur / dur).clamp(0.0, 1.0) as f32;
        let wout = wave_progress(ui, wave_rect, frac, ink, alpha(ink, 0.30), self.playing, "lyr-wave");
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

        // ── row 2: back, Synced/Static toggle, more ──
        let back_r = Rect::from_center_size(pos2(pad + 24.0, row2_cy), vec2(48.0, 48.0));
        let dark = Color32::from_rgba_unmultiplied(0, 0, 0, 78);
        if icon_btn(ui, back_r, Icon::Back, dark, Color32::from_rgba_unmultiplied(0, 0, 0, 120), ink, 24.0, 0.5, "lyr-back").clicked() {
            self.page = Page::NowPlaying;
        }
        let seg_w = 204.0;
        let seg_h = 46.0;
        let seg_gap = 10.0;
        let total = seg_w * 2.0 + seg_gap;
        let sx = full.center().x - total / 2.0;
        let synced_r = Rect::from_min_size(pos2(sx, row2_cy - seg_h / 2.0), vec2(seg_w, seg_h));
        let static_r = Rect::from_min_size(pos2(sx + seg_w + seg_gap, row2_cy - seg_h / 2.0), vec2(seg_w, seg_h));
        let synced_bg = if self.synced { s.secondary_c } else { Color32::TRANSPARENT };
        let synced_fg = if self.synced { s.on_secondary_c } else { alpha(ink, 0.7) };
        if pill_btn(ui, synced_r, "Synced", font_semi(16.0), synced_bg, mix(s.secondary_c, WHITE, 0.15), synced_fg, seg_h / 2.0, None, "lyr-synced").clicked() {
            self.synced = true;
            self.settings.lyrics_synced = true;
            self.settings.save();
        }
        let static_bg = if !self.synced { s.secondary_c } else { dark };
        let static_fg = if !self.synced { s.on_secondary_c } else { ink };
        if pill_btn(ui, static_r, "Static", font_semi(16.0), static_bg, mix(s.secondary_c, WHITE, 0.15), static_fg, seg_h / 2.0, None, "lyr-static").clicked() {
            self.synced = false;
            self.settings.lyrics_synced = false;
            self.settings.save();
        }
        let more_r = Rect::from_center_size(pos2(full.right() - pad - 24.0, row2_cy), vec2(48.0, 48.0));
        if icon_btn(ui, more_r, Icon::More, dark, Color32::from_rgba_unmultiplied(0, 0, 0, 120), ink, 24.0, 0.58, "lyr-more").clicked() {
            if let Some(idx) = self.now {
                self.menu = Some(MenuState {
                    song: idx,
                    x: (more_r.right() - 236.0).max(8.0),
                    y: (more_r.top() - 190.0).max(8.0),
                });
            }
        }
    }

    fn draw_synced_lyrics(&mut self, ui: &mut Ui, area: Rect, col_x: f32, col_w: f32, top_c: Color32, ink: Color32, bot_c: Color32) {
        let Some(doc) = self.lyrics.clone() else { return };
        let pos = self.drag_pos.unwrap_or(self.position);
        let active = doc.active(pos);
        let active_size = 30.0;
        let rest_size = 27.0;
        let line_gap = 22.0;
        // measure
        let mut layout: Vec<(std::sync::Arc<egui::Galley>, f32, f32)> = Vec::with_capacity(doc.lines.len());
        let mut y = 0.0f32;
        for (i, l) in doc.lines.iter().enumerate() {
            let is_active = Some(i) == active;
            let font = if is_active { font_bold(active_size) } else { font_semi(rest_size) };
            let col = if is_active {
                ink
            } else {
                let d = match active {
                    Some(a) => (i as i32 - a as i32).unsigned_abs(),
                    None => 3,
                };
                let f = match d {
                    0 => 1.0,
                    1 => 0.82,
                    2 => 0.72,
                    3 => 0.64,
                    _ => 0.56,
                };
                mix(top_c, ink, 0.83 * f)
            };
            let text = if l.text.trim().is_empty() { "♪".to_owned() } else { l.text.clone() };
            let g = ui.fonts(|f| f.layout(text, font, col, col_w));
            let h = g.size().y;
            layout.push((g, y, h));
            y += h + line_gap;
        }
        let total_h = y.max(1.0);
        let pad_top = area.height() * 0.40;
        let target = match active {
            Some(i) => (layout[i].1 + layout[i].2 / 2.0) - area.height() * 0.42,
            None => 0.0,
        }
        .clamp(0.0, (pad_top + total_h - area.height() * 0.86).max(0.0));
        if !self.lyrics_scroll_init {
            self.lyrics_scroll = target;
            self.lyrics_scroll_init = true;
        } else {
            let dt = 0.016f32;
            let k = 1.0 - (-dt * 7.0f32).exp();
            self.lyrics_scroll += (target - self.lyrics_scroll) * k;
        }
        let scroll = self.lyrics_scroll;

        let painter = ui.painter().with_clip_rect(area);
        for (i, (g, ly, lh)) in layout.iter().enumerate() {
            let top = area.top() + pad_top + *ly - scroll;
            if top + *lh < area.top() - 10.0 || top > area.bottom() + 10.0 {
                continue;
            }
            let is_active = Some(i) == active;
            if is_active {
                // active line gently brightens
                let pulse = 0.92 + 0.08 * (self.frame_time * 2.0).sin() as f32;
                let r = Rect::from_min_size(pos2(col_x, top), g.size());
                painter.rect_filled(r.expand2(vec2(14.0, 4.0)), 14.0, alpha(top_c, 0.0));
                let _ = pulse;
            }
            painter.galley(pos2(col_x, top), g.clone(), Color32::PLACEHOLDER);
        }
        let _ = (ink, bot_c);
    }
}
