// Home: "Your Mix" hero, shuffle FAB and the organic cover collage.

use crate::app::PixelPlayer;
use crate::covers::paint_cover;
use crate::icons::Icon;
use crate::theme::{alpha, mix, WHITE};
use crate::widgets::*;
use eframe::egui::{pos2, vec2, Align2, Color32, Rect, Ui};

impl PixelPlayer {
    pub fn draw_home(&mut self, ui: &mut Ui, rect: Rect) {
        let s = self.scheme;
        let left_w = (rect.width() * 0.42).clamp(340.0, 560.0);
        let hero = Rect::from_min_size(rect.min, vec2(left_w, rect.height()));
        let stage = Rect::from_min_max(pos2(rect.left() + left_w - 30.0, rect.top()), rect.max);
        let now = ui.input(|i| i.time);
        // Motion settles after a short intro (or artwork change), so an idle Home needs no repaints.
        // Advance a monotonic phase by the eased animation factor instead of scaling the clock:
        // `now * anim` rewinds as `anim` falls, jerking the collage and dots backwards.
        let anim = ((self.home_anim_until - now) / crate::app::HOME_ANIM_SECS as f64).clamp(0.0, 1.0);
        let dt = (now - self.home_phase_last).clamp(0.0, 0.05) as f32;
        self.home_phase_last = now;
        let ease_anim = (anim * anim * (3.0 - 2.0 * anim)) as f32;
        self.home_phase += dt * ease_anim;
        let t = self.home_phase;
        // Scanning dots follow the live clock so they keep pulsing while the folder scan runs.
        let scan_t = now as f32;

        // ── hero title ──
        let size = (rect.height() * 0.168).clamp(64.0, 110.0);
        let painter = ui.painter();
        let galley = painter.layout("Your\nMix".to_owned(), font_black(size), s.text, left_w);
        let title_h = galley.size().y;
        painter.galley(pos2(hero.left(), hero.top() + 8.0), galley, Color32::PLACEHOLDER);
        let mut y = hero.top() + 8.0 + title_h + 12.0;

        let sub_rect = text(
            ui.painter(),
            pos2(hero.left() + 6.0, y),
            Align2::LEFT_TOP,
            "Today's Mix for you",
            font_regular(21.0),
            s.text_dim,
        );
        y = sub_rect.bottom() + 10.0;

        let n = self.local_song_count();
        let has_folder = self.settings.music_folder.is_some();
        let cloud = self.cloud_any();
        // A connected SoundCloud / Spotify account with no local folder drives Home with Play.
        let cloud_home = !has_folder && cloud;
        let stats = if cloud_home {
            let p = self.primary_cloud().unwrap_or(crate::accounts::Provider::SoundCloud);
            let lib = self.cloud(p);
            let who = self
                .accounts
                .link(p)
                .map(|l| l.user_name.trim().to_owned())
                .filter(|u| !u.is_empty())
                .unwrap_or_else(|| p.label().to_owned());
            if lib.loading {
                format!("Loading your {} playlists…", p.label())
            } else if let Some(e) = &lib.error {
                format!("{}: {}", p.label(), e)
            } else {
                format!(
                    "{} · {} playlists · {} liked",
                    who,
                    lib.playlists.len(),
                    lib.likes.len()
                )
            }
        } else if !has_folder {
            "One folder. Nothing else is scanned.".to_owned()
        } else if self.scanning {
            format!("Scanning your folder… {} tracks found", self.scan_found)
        } else {
            format!(
                "{} tracks · {} albums · {} artists",
                n,
                self.lib.albums.len(),
                self.lib.artists.len()
            )
        };
        let stats_rect = text(
            ui.painter(),
            pos2(hero.left() + 6.0, y),
            Align2::LEFT_TOP,
            &stats,
            font_regular(15.0),
            alpha(s.primary, 0.85),
        );
        y = stats_rect.bottom() + 30.0;

        // ── hero controls ──
        let cy = y + 36.0;
        if cloud_home {
            // Connected SoundCloud / Spotify without a local folder: Play + Shuffle instead of Choose folder.
            let play_rect = Rect::from_center_size(pos2(hero.left() + 38.0, cy), vec2(76.0, 76.0));
            let playing_home = self.playing;
            if icon_btn(
                ui,
                play_rect,
                if playing_home { Icon::Pause } else { Icon::Play },
                s.card_hi,
                mix(s.card_hi, s.primary, 0.22),
                s.primary,
                38.0,
                0.48,
                "home-cloud-play",
            )
            .clicked()
            {
                let ctx = ui.ctx().clone();
                if self.cloud_queue.is_some() {
                    self.toggle_play(&ctx);
                } else {
                    self.cloud_primary_action(&ctx, false);
                }
            }
            let fab = Rect::from_center_size(pos2(hero.left() + 168.0, cy), vec2(112.0, 112.0));
            soft_shadow(ui.painter(), fab, 56.0, 26.0, 0.35, 12.0);
            let fab_bg = s.primary_c;
            let fab_fg = s.on_primary_c;
            if icon_btn(ui, fab, Icon::Shuffle, fab_bg, mix(fab_bg, s.primary, 0.18), fab_fg, 56.0, 0.46, "home-cloud-fab").clicked() {
                let ctx = ui.ctx().clone();
                self.cloud_primary_action(&ctx, true);
            }
        } else if !has_folder {
            let r = Rect::from_min_size(pos2(hero.left(), y), vec2(268.0, 60.0));
            if pill_btn(ui, r, "Choose music folder", 17.0, s.primary, mix(s.primary, WHITE, 0.18), s.on_primary, 30.0, Some((Icon::Folder, 0.42)), "home-choose").clicked() {
                let ctx = ui.ctx().clone();
                self.pick_folder(&ctx);
            }
        } else if n == 0 {
            if self.scanning {
                // scanning indicator dots
                for i in 0..3 {
                    let a = ((scan_t * 2.2 - i as f32 * 0.45).sin() * 0.5 + 0.5).clamp(0.0, 1.0);
                    ui.painter().circle_filled(pos2(hero.left() + 10.0 + i as f32 * 22.0, y + 30.0), 6.0, alpha(s.primary, 0.25 + 0.75 * a));
                }
            } else {
                let r1 = Rect::from_min_size(pos2(hero.left(), y), vec2(230.0, 56.0));
                if pill_btn(ui, r1, "Choose another folder", 16.0, s.primary, mix(s.primary, WHITE, 0.18), s.on_primary, 28.0, Some((Icon::Folder, 0.42)), "home-choose2").clicked() {
                    let ctx = ui.ctx().clone();
                    self.pick_folder(&ctx);
                }
                let r2 = Rect::from_min_size(pos2(hero.left() + 246.0, y), vec2(130.0, 56.0));
                if pill_btn(ui, r2, "Rescan", 16.0, s.card_hi, mix(s.card_hi, s.primary, 0.18), s.text, 28.0, Some((Icon::Rescan, 0.42)), "home-rescan").clicked() {
                    let ctx = ui.ctx().clone();
                    self.start_scan(&ctx);
                }
            }
        } else {
            // Play/pause circle (same toggle as the mini-player) + big shuffling FAB
            let play_rect = Rect::from_center_size(pos2(hero.left() + 38.0, cy), vec2(76.0, 76.0));
            let playing_home = self.playing;
            if icon_btn(
                ui,
                play_rect,
                if playing_home { Icon::Pause } else { Icon::Play },
                s.card_hi,
                mix(s.card_hi, s.primary, 0.22),
                s.primary,
                38.0,
                0.48,
                "home-play",
            )
            .clicked()
            {
                let ctx = ui.ctx().clone();
                self.toggle_play(&ctx);
            }
            let fab = Rect::from_center_size(pos2(hero.left() + 168.0, cy), vec2(112.0, 112.0));
            soft_shadow(ui.painter(), fab, 56.0, 26.0, 0.35, 12.0);
            let playing_mix = self.playing;
            let fab_bg = if playing_mix { s.secondary_c } else { s.primary_c };
            let fab_fg = if playing_mix { s.on_secondary_c } else { s.on_primary_c };
            if icon_btn(ui, fab, Icon::Shuffle, fab_bg, mix(fab_bg, s.primary, 0.18), fab_fg, 56.0, 0.46, "home-fab").clicked() {
                let ctx = ui.ctx().clone();
                if !self.shuffle {
                    self.toggle_shuffle(&ctx);
                    self.play_all(&ctx, true);
                } else {
                    self.play_all(&ctx, true);
                }
            }
        }

        // ── stage: collage ──
        let has_collage = !self.collage.is_empty();
        if has_collage {
            let w = stage.width();
            let h = stage.height();
            for (i, item) in self.collage.iter().enumerate() {
                let phase = i as f32 * 1.37;
                let bob = (t * 0.55 + phase).sin() * 4.0;
                let center = pos2(stage.left() + item.cx * w, stage.top() + item.cy * h + bob);
                let side = item.size * h;
                let r = Rect::from_center_size(center, vec2(side, side));
                soft_shadow(ui.painter(), r.shrink(side * 0.06), side * 0.42, 34.0, 0.38, 14.0);
                ui.painter().image(
                    item.tex.id(),
                    r,
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    WHITE,
                );
            }
        } else {
            // decorative placeholder (no cover art yet / loading)
            let c = pos2(stage.left() + stage.width() * 0.52, stage.top() + stage.height() * 0.48);
            let rad = (stage.height() * 0.27).clamp(90.0, 190.0);
            let breathe = 1.0 + (t * 0.8).sin() * 0.02;
            soft_shadow(ui.painter(), Rect::from_center_size(c, vec2(rad * 2.0 * breathe, rad * 2.0 * breathe)), rad, 40.0, 0.35, 14.0);
            ui.painter().circle_filled(c, rad * breathe, s.card_hi);
            ui.painter().circle_stroke(c, rad * breathe, eframe::egui::Stroke::new(2.0, alpha(s.primary, 0.25)));
            if let Some(logo) = &self.logo {
                let lr = Rect::from_center_size(c, vec2(rad * 0.95, rad * 0.95));
                paint_cover(ui.painter(), logo, lr, rad * 0.28, WHITE);
            }
            // orbiting small dots for life
            for i in 0..3 {
                let ang = t * 0.4 + i as f32 * std::f32::consts::TAU / 3.0;
                let p = c + vec2(ang.cos(), ang.sin()) * (rad * 1.22);
                ui.painter().circle_filled(p, 7.0, alpha(s.primary, 0.35 + 0.25 * (t * 1.3 + i as f32).sin()));
            }
        }
    }
}
