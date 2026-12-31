// Library: Songs / Albums / Artists tabs inside the dark panel, plus album and artist details.

use crate::app::{LibTab, MenuState, PixelPlayer, SavesTab};
use crate::icons::Icon;
use crate::theme::{alpha, mix};
use crate::ui::cover_or_placeholder;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Align2, Color32, Rect, Sense, Ui};

pub const ROW_H: f32 = 88.0;
const CARD_H: f32 = 78.0;

pub enum RowLead {
    Cover(Option<String>),
    Number(u32),
}

pub fn sort_label(sort: u8) -> &'static str {
    match sort {
        1 => "Artist",
        2 => "Album",
        3 => "Duration",
        _ => "Title",
    }
}

impl PixelPlayer {
    pub fn draw_library(&mut self, ui: &mut Ui, rect: Rect) {
        // With SoundCloud linked the Library page is the SoundCloud Saves page
        // (Songs / Playlists / Albums / Following), mirroring soundcloud.com/you/library.
        if self.saves_active() {
            self.draw_saves(ui, rect);
            return;
        }
        let s = self.scheme;
        // Big gradient-ish title
        let title_rect = text(ui.painter(), rect.left_top(), Align2::LEFT_TOP, "Library", font_black(54.0), s.primary);
        let y = title_rect.bottom() + 14.0;

        // Cloud playlist detail takes over the body when open (Library → Cloud).
        if self.lib_tab == LibTab::Cloud && self.open_cloud_playlist.is_some() {
            self.draw_cloud_playlist_detail(ui, rect, y);
            return;
        }
        // Details take over the body when open
        if let Some(ai) = self.album_open {
            if ai < self.lib.albums.len() {
                self.draw_album_detail(ui, rect, y, ai);
            } else {
                self.album_open = None;
            }
            return;
        }
        if let Some(ai) = self.artist_open {
            if ai < self.lib.artists.len() {
                self.draw_artist_detail(ui, rect, y, ai);
            } else {
                self.artist_open = None;
            }
            return;
        }

        // Tabs
        let mut tabs: Vec<(LibTab, &str)> = vec![
            (LibTab::Songs, "SONGS"),
            (LibTab::Albums, "ALBUMS"),
            (LibTab::Artists, "ARTISTS"),
        ];
        if self.cloud_any() {
            tabs.push((LibTab::Cloud, "CLOUD"));
        } else if self.lib_tab == LibTab::Cloud {
            self.lib_tab = LibTab::Songs;
        }
        let mut x = rect.left();
        for (tab, label) in tabs {
            let tw = ui.fonts(|f| f.layout_no_wrap(label.to_owned(), font_bold(15.0), s.text)).size().x + 56.0;
            let r = Rect::from_min_size(pos2(x, y), vec2(tw, 48.0));
            let active = self.lib_tab == tab;
            let (bg, hover_bg, fg) = if active {
                (s.primary, mix(s.primary, crate::theme::WHITE, 0.15), s.on_primary)
            } else {
                (s.card, mix(s.card, s.primary, 0.12), s.text)
            };
            if pill_btn(ui, r, label, 15.0, bg, hover_bg, fg, 24.0, None, ("libtab", label)).clicked() {
                self.lib_tab = tab;
                self.sort_menu = false;
                if tab != LibTab::Cloud {
                    self.open_cloud_playlist = None;
                }
            }
            x += tw + 12.0;
        }

        // Panel
        let panel = Rect::from_min_max(pos2(rect.left(), y + 48.0 + 14.0), rect.max);
        ui.painter().rect_filled(panel, 36.0, s.panel);
        let inner = panel.shrink2(vec2(18.0, 16.0));

        // Toolbar
        let count_label = match self.lib_tab {
            LibTab::Songs => format!("{} tracks", self.local_song_count()),
            LibTab::Albums => format!("{} albums", self.lib.albums.len()),
            LibTab::Artists => format!("{} artists", self.lib.artists.len()),
            LibTab::Cloud => {
                let p = self.primary_cloud();
                p.map(|p| {
                    let lib = self.cloud(p);
                    format!("{} · {} playlists · {} liked", p.label(), lib.playlists.len(), lib.likes.len())
                })
                .unwrap_or_else(|| "No account connected".to_owned())
            }
        };
        let count_w = ui.fonts(|f| f.layout_no_wrap(count_label.clone(), font_regular(14.5), s.text_dim)).size().x;

        let list = Rect::from_min_max(pos2(inner.left(), inner.top() + 46.0 + 10.0), inner.max);
        if self.lib_tab == LibTab::Cloud {
            // Cloud toolbar: no sort / local shuffle; a Refresh pill on the right.
            self.sort_rect = None;
            let btn_w = 128.0;
            let ref_r = Rect::from_min_size(pos2(inner.right() - btn_w, inner.top()), vec2(btn_w, 46.0));
            if pill_btn(ui, ref_r, "Refresh", 15.0, s.card_hi, mix(s.card_hi, s.primary, 0.15), s.text, 23.0, Some((Icon::Rescan, 0.42)), "cloud-refresh").clicked() {
                let ctx = ui.ctx().clone();
                for prov in [crate::accounts::Provider::SoundCloud, crate::accounts::Provider::Spotify] {
                    if self.accounts.is_connected(prov) {
                        self.cloud_mut(prov).loaded = false;
                        self.load_cloud_library(&ctx, prov);
                    }
                }
            }
            text(
                ui.painter(),
                pos2(ref_r.left() - 16.0 - count_w, ref_r.center().y),
                Align2::LEFT_CENTER,
                &count_label,
                font_regular(14.5),
                s.text_dim,
            );
            self.draw_cloud_tab(ui, list);
            return;
        }

        let sort_w = 150.0;
        let sort_r = Rect::from_min_size(pos2(inner.right() - sort_w, inner.top()), vec2(sort_w, 46.0));
        let sort_active = self.sort_menu;
        let sort_resp = pill_btn(
            ui,
            sort_r,
            &format!("Sort: {}", sort_label(self.settings.sort)),
            14.5,
            if sort_active { s.primary_c } else { s.card_hi },
            if sort_active { mix(s.primary_c, s.primary, 0.14) } else { mix(s.card_hi, s.primary, 0.15) },
            if sort_active { s.on_primary_c } else { s.text },
            23.0,
            Some((Icon::Equalizer, 0.42)),
            "sort-btn",
        );
        if sort_resp.clicked() {
            self.sort_menu = !self.sort_menu;
            self.menu = None;
        }
        self.sort_rect = Some(sort_r);
        text(
            ui.painter(),
            pos2(sort_r.left() - 16.0 - count_w, sort_r.center().y),
            Align2::LEFT_CENTER,
            &count_label,
            font_regular(14.5),
            s.text_dim,
        );

        // Shuffle pill
        let shuffle_label = "Shuffle";
        let sw = ui.fonts(|f| f.layout_no_wrap(shuffle_label.to_owned(), font_bold(15.5), s.text)).size().x + 64.0;
        let sh_r = Rect::from_min_size(inner.min, vec2(sw.max(132.0), 46.0));
        if pill_btn(ui, sh_r, shuffle_label, 15.5, s.primary_c, mix(s.primary_c, s.primary, 0.16), s.on_primary_c, 23.0, Some((Icon::Shuffle, 0.44)), "lib-shuffle").clicked() {
            let ctx = ui.ctx().clone();
            self.play_all(&ctx, true);
        }

        match self.lib_tab {
            LibTab::Songs => {
                let order = self.sorted_indices();
                if order.is_empty() {
                    self.draw_empty_panel(ui, list, "No songs yet", if self.scanning { "Scanning your folder…" } else { "Add audio files to your music folder and rescan." });
                } else {
                    self.draw_song_rows(ui, list, order, ("songs",));
                }
            }
            LibTab::Albums => self.draw_album_grid(ui, list),
            LibTab::Artists => self.draw_artists(ui, list),
            LibTab::Cloud => {}
        }
    }

    // ───────────────────────── SoundCloud Saves (the Library page while connected) ─────────────────────────

    fn draw_saves(&mut self, ui: &mut Ui, rect: Rect) {
        use crate::accounts::Provider;
        let s = self.scheme;
        let title_rect = text(ui.painter(), rect.left_top(), Align2::LEFT_TOP, "Saves", font_black(54.0), s.primary);
        let y = title_rect.bottom() + 14.0;

        // Playlist / album detail takes over the body.
        if self.open_cloud_playlist.is_some() {
            self.draw_cloud_playlist_detail(ui, rect, y);
            return;
        }

        // All four sections mirror SoundCloud's Library; every tab is always present.
        let tabs: [(SavesTab, &str); 4] = [
            (SavesTab::Songs, "SONGS"),
            (SavesTab::Playlists, "PLAYLISTS"),
            (SavesTab::Albums, "ALBUMS"),
            (SavesTab::Following, "FOLLOWING"),
        ];
        let mut x = rect.left();
        for (tab, label) in tabs {
            let tw = ui.fonts(|f| f.layout_no_wrap(label.to_owned(), font_bold(15.0), s.text)).size().x + 56.0;
            let r = Rect::from_min_size(pos2(x, y), vec2(tw, 48.0));
            let active = self.saves_tab == tab;
            let (bg, hover_bg, fg) = if active {
                (s.primary, mix(s.primary, crate::theme::WHITE, 0.15), s.on_primary)
            } else {
                (s.card, mix(s.card, s.primary, 0.12), s.text)
            };
            if pill_btn(ui, r, label, 15.0, bg, hover_bg, fg, 24.0, None, ("savestab", label)).clicked() {
                self.saves_tab = tab;
                self.sort_menu = false;
                self.menu = None;
            }
            x += tw + 12.0;
        }

        // Panel
        let panel = Rect::from_min_max(pos2(rect.left(), y + 48.0 + 14.0), rect.max);
        ui.painter().rect_filled(panel, 36.0, s.panel);
        let inner = panel.shrink2(vec2(18.0, 16.0));

        let (loading, loaded, error, n_songs, n_playlists, n_albums, n_following) = {
            let lib = self.cloud(Provider::SoundCloud);
            (
                lib.loading,
                lib.loaded,
                lib.error.clone(),
                lib.likes.len(),
                lib.playlists.len(),
                lib.albums.len(),
                lib.following.len(),
            )
        };
        let count_label = match self.saves_tab {
            SavesTab::Songs => format!("{n_songs} liked track{}", if n_songs == 1 { "" } else { "s" }),
            SavesTab::Playlists => format!("{n_playlists} playlist{}", if n_playlists == 1 { "" } else { "s" }),
            SavesTab::Albums => format!("{n_albums} album{}", if n_albums == 1 { "" } else { "s" }),
            SavesTab::Following => format!("{n_following} following"),
        };
        let head_label = match &error {
            Some(e) if loaded => format!("Couldn't refresh: {e}"),
            _ => count_label,
        };

        // Toolbar: count on the left; Refresh and (on Playlists) New playlist on the right.
        let btn_h = 46.0;
        let ref_w = 126.0;
        let ref_r = Rect::from_min_size(pos2(inner.right() - ref_w, inner.top()), vec2(ref_w, btn_h));
        if pill_btn(ui, ref_r, "Refresh", 15.0, s.card_hi, mix(s.card_hi, s.primary, 0.15), s.text, 23.0, Some((Icon::Rescan, 0.42)), "saves-refresh").clicked() {
            let ctx = ui.ctx().clone();
            self.reload_cloud_library(&ctx, Provider::SoundCloud);
        }
        let mut left_w = inner.width() - ref_w - 24.0;
        if self.saves_tab == SavesTab::Playlists {
            let label = "New playlist";
            let nw = (ui.fonts(|f| f.layout_no_wrap(label.to_owned(), font_bold(15.5), s.text)).size().x + 64.0).max(150.0);
            let nr = Rect::from_min_size(pos2(ref_r.left() - 10.0 - nw, inner.top()), vec2(nw, btn_h));
            if pill_btn(ui, nr, label, 15.5, s.primary, mix(s.primary, crate::theme::WHITE, 0.15), s.on_primary, 23.0, None, "saves-new-playlist").clicked() {
                self.open_new_playlist_dialog();
            }
            left_w = nr.left() - 16.0 - (inner.left() + 4.0);
        }
        fitted(
            ui,
            ui.painter(),
            pos2(inner.left() + 4.0, inner.top() + btn_h * 0.5),
            Align2::LEFT_CENTER,
            left_w.max(120.0),
            &head_label,
            font_regular(14.5),
            if error.is_some() && loaded { Color32::from_rgb(255, 138, 128) } else { s.text_dim },
        );

        let list = Rect::from_min_max(pos2(inner.left(), inner.top() + 46.0 + 10.0), inner.max);

        if loading && !loaded {
            self.draw_empty_panel(ui, list, "Loading your SoundCloud library…", "Fetching liked songs, playlists, albums and following.");
            return;
        }
        if let Some(e) = &error {
            if !loaded {
                self.draw_empty_panel(ui, list, "Couldn't load your SoundCloud library", e);
                return;
            }
        }

        match self.saves_tab {
            SavesTab::Songs => {
                let tracks = self.cloud(Provider::SoundCloud).likes.clone();
                if tracks.is_empty() {
                    self.draw_empty_panel(ui, list, "No liked songs yet", "Like tracks on SoundCloud and they will show up here.");
                } else {
                    let pad = self.mini_reserve;
                    virtual_list(ui, list, ("saves-songs",), ROW_H, tracks.len(), pad, |ui, row_rect, i| {
                        self.draw_remote_track_row(ui, row_rect, &tracks[i], &tracks, i, ("savesongrow", i));
                    });
                }
            }
            SavesTab::Playlists => {
                let items = self.cloud(Provider::SoundCloud).playlists.clone();
                if items.is_empty() {
                    self.draw_empty_panel(ui, list, "No playlists yet", "Use “New playlist” above to create one on your SoundCloud account.");
                } else {
                    self.draw_saves_grid(ui, list, items, "saves-playlists");
                }
            }
            SavesTab::Albums => {
                let items = self.cloud(Provider::SoundCloud).albums.clone();
                if items.is_empty() {
                    self.draw_empty_panel(ui, list, "No albums yet", "Albums you save or upload on SoundCloud show up here.");
                } else {
                    self.draw_saves_grid(ui, list, items, "saves-albums");
                }
            }
            SavesTab::Following => {
                let users = self.cloud(Provider::SoundCloud).following.clone();
                if users.is_empty() {
                    self.draw_empty_panel(ui, list, "You aren't following anyone yet", "Artists you follow on SoundCloud show up here.");
                } else {
                    self.draw_saves_following(ui, list, users);
                }
            }
        }
    }

    fn draw_saves_grid(&mut self, ui: &mut Ui, list: Rect, items: Vec<crate::accounts::RemotePlaylist>, salt: &'static str) {
        use crate::accounts::Provider;
        let width = list.width();
        let pad = self.mini_reserve;
        ui.allocate_new_ui(egui::UiBuilder::new().max_rect(list), |ui| {
            egui::ScrollArea::vertical()
                .id_salt(salt)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_width(width);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    self.draw_cloud_playlist_grid_rows(ui, width, Provider::SoundCloud, &items);
                    ui.add_space(pad);
                });
        });
    }

    /// Cover grid of cloud playlists / albums inside an already-open scroll area. Shared by
    /// Saves (Playlists / Albums) and the Search section tiles.
    pub fn draw_cloud_playlist_grid_rows(
        &mut self,
        ui: &mut Ui,
        width: f32,
        p: crate::accounts::Provider,
        items: &[crate::accounts::RemotePlaylist],
    ) {
        let cols = (((width - 8.0) / 178.0).floor() as usize).clamp(2, 8);
        let cell_w = (width - 8.0) / cols as f32;
        let cover = (cell_w - 24.0).min(180.0);
        let row_h = cover + 66.0;
        let n = items.len();
        let rows = (n + cols - 1) / cols;
        for r in 0..rows {
            let (row_rect, _) = ui.allocate_exact_size(vec2(width - 8.0, row_h), Sense::hover());
            for c in 0..cols {
                let idx = r * cols + c;
                if idx >= n {
                    break;
                }
                let cell = Rect::from_min_size(pos2(row_rect.left() + c as f32 * cell_w, row_rect.top()), vec2(cell_w, row_h));
                self.draw_cloud_playlist_cell(ui, cell, p, &items[idx], cover);
            }
        }
    }

    fn draw_saves_following(&mut self, ui: &mut Ui, list: Rect, users: Vec<crate::accounts::RemoteUser>) {
        let width = list.width();
        let pad = self.mini_reserve;
        ui.allocate_new_ui(egui::UiBuilder::new().max_rect(list), |ui| {
            egui::ScrollArea::vertical()
                .id_salt("saves-following")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_width(width);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for (i, u) in users.iter().enumerate() {
                        let (row_rect, _) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::hover());
                        self.draw_remote_artist_row(ui, row_rect, u, ("savesfollow", i));
                    }
                    ui.add_space(pad);
                });
        });
    }

    /// An artist row shared by Search → Artists and Saves → Following: avatar, name, handle,
    /// follower/track counts and a Follow / Following toggle. Clicking the row opens the artist's
    /// tracks in the playlist detail frame.
    pub fn draw_remote_artist_row(
        &mut self,
        ui: &mut Ui,
        row_rect: Rect,
        u: &crate::accounts::RemoteUser,
        salt: impl std::hash::Hash + Clone,
    ) {
        use crate::accounts::Provider;
        let s = self.scheme;
        let card = Rect::from_min_size(row_rect.min, vec2(row_rect.width(), CARD_H));
        let resp = ui.interact(card, ui.id().with(("remartist", salt.clone())), Sense::click());
        let t = hover_t(ui, &resp);
        ui.painter().rect_filled(card, 26.0, mix(s.card, s.card_hi, t));
        let av = Rect::from_center_size(pos2(card.left() + 12.0 + 27.0, card.center().y), vec2(54.0, 54.0));
        cover_or_placeholder(self, ui, av, &u.avatar, 27.0);

        let btn_w = 124.0;
        let btn_h = 38.0;
        let btn = Rect::from_center_size(pos2(card.right() - 18.0 - btn_w / 2.0, card.center().y), vec2(btn_w, btn_h));
        let following = self.is_following(&u.id);
        let can_sync = self.accounts.is_connected(Provider::SoundCloud);

        let text_x = av.right() + 16.0;
        let meta_w = 220.0;
        let name_max = (btn.left() - 14.0 - meta_w - 12.0 - text_x).max(80.0);
        let name = if u.name.trim().is_empty() { "Unknown artist" } else { u.name.as_str() };
        fitted(ui, ui.painter(), pos2(text_x, card.center().y - 11.0), Align2::LEFT_CENTER, name_max, name, font_bold(18.0), s.text);
        let sub = u
            .permalink_url
            .trim_start_matches("https://")
            .trim_start_matches("http://")
            .trim_end_matches('/');
        let sub = if sub.is_empty() { "SoundCloud artist" } else { sub };
        fitted(ui, ui.painter(), pos2(text_x, card.center().y + 13.0), Align2::LEFT_CENTER, name_max, sub, font_regular(14.5), s.text_dim);
        let meta = format!(
            "{} follower{} · {} track{}",
            u.followers,
            if u.followers == 1 { "" } else { "s" },
            u.track_count,
            if u.track_count == 1 { "" } else { "s" }
        );
        fitted(ui, ui.painter(), pos2(btn.left() - 14.0, card.center().y), Align2::RIGHT_CENTER, meta_w, &meta, font_regular(14.0), s.text_dim);

        let follow_clicked = if can_sync {
            let (label, bg, hover_bg, fg) = if following {
                ("Following", s.card_hi, mix(s.card_hi, s.primary, 0.16), s.text)
            } else {
                ("Follow", s.primary, mix(s.primary, crate::theme::WHITE, 0.15), s.on_primary)
            };
            pill_btn(ui, btn, label, 14.5, bg, hover_bg, fg, 19.0, None, ("followbtn", salt.clone())).clicked()
        } else {
            false
        };
        if follow_clicked {
            self.toggle_follow(u);
        }
        if resp.clicked() && !follow_clicked {
            let ctx = ui.ctx().clone();
            if can_sync {
                // The detail opens in place: Search shows it on the Search page, Saves on Saves.
                self.open_cloud_artist(&ctx, u.clone());
            }
        }
        if resp.hovered() && !ui.rect_contains_pointer(btn) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
    }

    // ───────────────────────── cloud (SoundCloud / Spotify) ─────────────────────────

    fn draw_cloud_tab(&mut self, ui: &mut Ui, list: Rect) {
        use crate::accounts::Provider;
        let s = self.scheme;
        let providers: Vec<Provider> = [Provider::SoundCloud, Provider::Spotify]
            .into_iter()
            .filter(|p| self.accounts.is_connected(*p))
            .collect();
        if providers.is_empty() {
            self.draw_empty_panel(
                ui,
                list,
                "No cloud account connected",
                "Connect SoundCloud or Spotify in Settings → Accounts to see your playlists here.",
            );
            return;
        }
        let width = list.width();
        let pad = self.mini_reserve;
        ui.allocate_new_ui(egui::UiBuilder::new().max_rect(list), |ui| {
            egui::ScrollArea::vertical()
                .id_salt("cloud-tab")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_width(width);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for p in providers {
                        self.draw_cloud_section(ui, width, p);
                        let (gap, _) = ui.allocate_exact_size(vec2(width, 22.0), Sense::hover());
                        let _ = gap;
                    }
                    ui.add_space(pad);
                });
        });
        let _ = s;
    }

    fn draw_cloud_section(&mut self, ui: &mut Ui, width: f32, p: crate::accounts::Provider) {
        let s = self.scheme;
        let lib = self.cloud(p);
        let loading = lib.loading;
        let loaded = lib.loaded;
        let error = lib.error.clone();
        let playlists = lib.playlists.clone();
        let likes = lib.likes.clone();
        let who = self
            .accounts
            .link(p)
            .map(|l| l.user_name.trim().to_owned())
            .filter(|u| !u.is_empty())
            .unwrap_or_else(|| p.label().to_owned());

        // Section header: provider · account
        let (hdr, _) = ui.allocate_exact_size(vec2(width, 40.0), Sense::hover());
        let brand = match p {
            crate::accounts::Provider::SoundCloud => &self.brand_soundcloud,
            crate::accounts::Provider::Spotify => &self.brand_spotify,
        };
        if let Some(tex) = brand {
            let br = Rect::from_center_size(pos2(hdr.left() + 16.0, hdr.center().y), vec2(24.0, 24.0));
            ui.painter().image(tex.id(), br, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), crate::theme::WHITE);
        }
        text(
            ui.painter(),
            pos2(hdr.left() + 40.0, hdr.center().y),
            Align2::LEFT_CENTER,
            &format!("{} · {}", p.label(), who),
            font_bold(20.0),
            s.text,
        );
        // Liked tracks quick play, right-aligned inside the header row.
        if !likes.is_empty() {
            let label = format!("Play liked · {}", likes.len());
            let lw = (label.chars().count() as f32 * 8.2 + 64.0).clamp(150.0, width * 0.5);
            let r = Rect::from_min_size(pos2(hdr.left() + width - lw, hdr.top() + 2.0), vec2(lw, 36.0));
            if pill_btn(ui, r, &label, 14.5, s.primary, mix(s.primary, crate::theme::WHITE, 0.15), s.on_primary, 18.0, Some((Icon::Play, 0.4)), ("cloud-liked", p.id())).clicked() {
                let ctx = ui.ctx().clone();
                self.play_cloud_tracks(&ctx, p, likes.clone(), 0);
            }
        }

        if loading && playlists.is_empty() {
            let (row, _) = ui.allocate_exact_size(vec2(width, 34.0), Sense::hover());
            text(
                ui.painter(),
                pos2(row.left() + 4.0, row.center().y),
                Align2::LEFT_CENTER,
                &format!("Loading your {} playlists…", p.label()),
                font_regular(14.5),
                s.text_dim,
            );
            return;
        }
        if let Some(e) = &error {
            let (row, _) = ui.allocate_exact_size(vec2(width, 34.0), Sense::hover());
            fitted(ui, ui.painter(), pos2(row.left() + 4.0, row.center().y), Align2::LEFT_CENTER, width - 8.0, &format!("Couldn't load {}: {}", p.label(), e), font_regular(14.5), s.text_dim);
        }
        if playlists.is_empty() {
            if loaded && error.is_none() {
                let (row, _) = ui.allocate_exact_size(vec2(width, 34.0), Sense::hover());
                text(
                    ui.painter(),
                    pos2(row.left() + 4.0, row.center().y),
                    Align2::LEFT_CENTER,
                    &format!("No playlists on this {} account yet", p.label()),
                    font_regular(14.5),
                    s.text_dim,
                );
            }
            return;
        }

        // Playlist cover grid (same rhythm as the album grid).
        let cols = (((width - 8.0) / 178.0).floor() as usize).clamp(2, 8);
        let cell_w = (width - 8.0) / cols as f32;
        let cover = (cell_w - 24.0).min(180.0);
        let row_h = cover + 66.0;
        let n = playlists.len();
        let rows = (n + cols - 1) / cols;
        for r in 0..rows {
            let (row_rect, _) = ui.allocate_exact_size(vec2(width - 8.0, row_h), Sense::hover());
            for c in 0..cols {
                let pi = r * cols + c;
                if pi >= n {
                    break;
                }
                let cell = Rect::from_min_size(pos2(row_rect.left() + c as f32 * cell_w, row_rect.top()), vec2(cell_w, row_h));
                self.draw_cloud_playlist_cell(ui, cell, p, &playlists[pi], cover);
            }
        }
    }

    fn draw_cloud_playlist_cell(&mut self, ui: &mut Ui, cell: Rect, p: crate::accounts::Provider, pl: &crate::accounts::RemotePlaylist, cover: f32) {
        let s = self.scheme;
        let hit_rect = Rect::from_min_size(pos2(cell.left() + 6.0, cell.top() + 6.0), vec2(cell.width() - 12.0, cell.height() - 10.0));
        let resp = ui.interact(hit_rect, ui.id().with(("cloudpl", p.id(), &pl.id)), Sense::click());
        let t = hover_t(ui, &resp);
        let lift = 1.0 + 0.025 * t;
        let side = cover * lift;
        let center = pos2(cell.center().x, cell.top() + 6.0 + cover / 2.0);
        let cr = Rect::from_center_size(center, vec2(side, side));
        if t > 0.02 {
            soft_shadow(ui.painter(), cr, 28.0, 30.0, 0.32 * t, 12.0);
        }
        let cbase = Rect::from_center_size(center, vec2(cover, cover));
        cover_or_placeholder(self, ui, cbase, &pl.artwork, 28.0);
        if t > 0.02 {
            let badge = Rect::from_center_size(pos2(cbase.right() - 26.0, cbase.bottom() - 26.0), vec2(40.0, 40.0));
            ui.painter().circle_filled(badge.center(), 20.0, alpha(s.primary, 0.96 * t));
            crate::icons::draw(ui.painter(), Icon::Play, badge.shrink(10.0), Color32::from_rgba_unmultiplied(s.on_primary.r(), s.on_primary.g(), s.on_primary.b(), (255.0 * t) as u8));
        }
        // SoundCloud like toggle for sets the user doesn't own (liked playlists and albums live in
        // the same grid as the owned ones; the heart flips the account like).
        let mut heart_clicked = false;
        if p == crate::accounts::Provider::SoundCloud && !pl.owned {
            let liked = self.is_playlist_liked(pl);
            let hr = Rect::from_center_size(pos2(cbase.right() - 28.0, cbase.top() + 28.0), vec2(38.0, 38.0));
            let bg = alpha(s.bg, if liked { 0.72 } else { 0.45 + 0.25 * t });
            heart_clicked = icon_btn(
                ui,
                hr,
                if liked { Icon::HeartFilled } else { Icon::Heart },
                bg,
                alpha(s.bg, 0.86),
                if liked { s.primary } else { s.text },
                19.0,
                0.56,
                ("plheart", p.id(), &pl.id),
            )
            .clicked();
            if heart_clicked {
                self.toggle_playlist_like(pl);
            }
        }
        let tx = cell.center().x;
        let ty = cell.top() + 6.0 + cover + 14.0;
        fitted(ui, ui.painter(), pos2(tx, ty), Align2::CENTER_TOP, cell.width() - 24.0, &pl.name, font_semi(16.0), s.text);
        let sub = if pl.owner.trim().is_empty() {
            format!("{} track{}", pl.track_count, if pl.track_count == 1 { "" } else { "s" })
        } else {
            format!("{} · {} track{}", pl.owner, pl.track_count, if pl.track_count == 1 { "" } else { "s" })
        };
        fitted(ui, ui.painter(), pos2(tx, ty + 24.0), Align2::CENTER_TOP, cell.width() - 24.0, &sub, font_regular(13.5), s.text_dim);
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.clicked() && !heart_clicked {
            let ctx = ui.ctx().clone();
            // Works from Saves, Library → Cloud and Search: the helper moves to Library and opens
            // the detail frame there.
            self.open_remote_playlist(&ctx, p, pl.clone());
            self.sort_menu = false;
            self.menu = None;
        }
    }

    pub fn draw_cloud_playlist_detail(&mut self, ui: &mut Ui, rect: Rect, y: f32) {
        let s = self.scheme;
        let Some(open) = self.open_cloud_playlist.clone() else { return };
        let back = Rect::from_min_size(pos2(rect.left(), y), vec2(46.0, 46.0));
        if icon_btn(ui, back, Icon::Back, s.card_hi, mix(s.card_hi, s.primary, 0.2), s.primary, 23.0, 0.5, "cloud-pl-back").clicked() {
            self.open_cloud_playlist = None;
            self.open_cloud_rx = None;
            self.cloud_autoplay = false;
        }
        let crumb = if self.page == crate::app::Page::Search {
            "Search"
        } else if self.saves_active() {
            "Saves"
        } else {
            "Cloud"
        };
        text(ui.painter(), pos2(back.right() + 14.0, back.center().y), Align2::LEFT_CENTER, &format!("{crumb} · {}", open.provider.label()), font_semi(17.0), s.text_dim);

        let panel = Rect::from_min_max(pos2(rect.left(), y + 46.0 + 12.0), rect.max);
        ui.painter().rect_filled(panel, 36.0, s.panel);
        let inner = panel.shrink2(vec2(18.0, 16.0));
        let cover_side = 148.0;
        let crate_rect = Rect::from_min_size(inner.min, vec2(cover_side, cover_side));
        soft_shadow(ui.painter(), crate_rect, 28.0, 26.0, 0.35, 10.0);
        cover_or_placeholder(self, ui, crate_rect, &open.playlist.artwork, 28.0);

        let tx = crate_rect.right() + 24.0;
        let play_w = 146.0;
        let tw = (inner.right() - tx - play_w - 20.0).max(200.0);
        let g = ui.painter().layout(open.playlist.name.clone(), font_bold(34.0), s.text, tw);
        let th = g.size().y.min(84.0);
        let ty = inner.top() + 4.0;
        let kicker = if open.artist.is_some() {
            "ARTIST"
        } else if open.playlist.is_album {
            "ALBUM"
        } else {
            "PLAYLIST"
        };
        text(ui.painter(), pos2(tx, ty), Align2::LEFT_TOP, kicker, font_semi(12.5), alpha(s.primary, 0.9));
        draw_galley_clipped(ui, pos2(tx, ty + 20.0), Rect::from_min_max(pos2(tx, ty + 20.0), pos2(tx + tw, ty + 20.0 + th)), g);
        let mut yy = ty + 20.0 + th + 4.0;
        let owner = if open.playlist.owner.trim().is_empty() {
            open.provider.label().to_owned()
        } else {
            open.playlist.owner.clone()
        };
        fitted(ui, ui.painter(), pos2(tx, yy), Align2::LEFT_TOP, tw, &owner, font_semi(19.0), s.primary);
        yy += 28.0;
        let total: f64 = open.tracks.iter().map(|t| t.duration_ms as f64 / 1000.0).sum();
        let meta = if open.loading {
            "Loading tracks…".to_owned()
        } else if open.tracks.is_empty() {
            format!("{} track{}", open.playlist.track_count, if open.playlist.track_count == 1 { "" } else { "s" })
        } else {
            format!("{} tracks · {}", open.tracks.len(), time_fmt(total))
        };
        if yy + 20.0 <= inner.top() + cover_side + 2.0 {
            fitted(ui, ui.painter(), pos2(tx, yy), Align2::LEFT_TOP, tw, &meta, font_regular(14.5), s.text_dim);
        }
        let play_r = Rect::from_min_size(pos2(inner.right() - play_w, inner.top() + cover_side - 48.0), vec2(play_w, 48.0));
        let can_play = !open.tracks.is_empty() && !open.loading;
        let play_label = if open.artist.is_some() {
            "Play tracks"
        } else if open.playlist.is_album {
            "Play album"
        } else {
            "Play playlist"
        };
        if pill_btn(ui, play_r, play_label, 15.5, s.primary, mix(s.primary, crate::theme::WHITE, 0.15), s.on_primary, 24.0, Some((Icon::Play, 0.4)), "cloud-pl-play").clicked() && can_play {
            let ctx = ui.ctx().clone();
            self.play_cloud_tracks(&ctx, open.provider, open.tracks.clone(), 0);
        }
        let side_r = Rect::from_min_size(pos2(play_r.left() - 10.0 - 148.0, play_r.top()), vec2(148.0, 48.0));
        if let Some(user) = &open.artist {
            // Artist detail: the same Follow / Following toggle as the artist rows.
            let following = self.is_following(&user.id);
            let (label, bg, hover_bg, fg) = if following {
                ("Following", s.card_hi, mix(s.card_hi, s.primary, 0.16), s.text)
            } else {
                ("Follow", s.card_hi, mix(s.card_hi, s.primary, 0.22), s.primary)
            };
            if pill_btn(ui, side_r, label, 15.0, bg, hover_bg, fg, 24.0, None, "cloud-artist-follow").clicked() {
                self.toggle_follow(user);
            }
        } else if open.provider == crate::accounts::Provider::SoundCloud && open.playlist.owned {
            // Owned SoundCloud playlists can be filled from the liked songs in-app.
            if pill_btn(ui, side_r, "Add tracks", 15.0, s.card_hi, mix(s.card_hi, s.primary, 0.15), s.text, 24.0, None, "cloud-pl-addtracks").clicked() {
                self.open_add_tracks_dialog(open.playlist.clone());
            }
        } else if open.provider == crate::accounts::Provider::SoundCloud {
            // Someone else's playlist / album: one tap likes it on SoundCloud and files it in Saves.
            let liked = self.is_playlist_liked(&open.playlist);
            let (label, icon, fg) = if liked {
                ("Liked", Icon::HeartFilled, s.primary)
            } else {
                ("Like", Icon::Heart, s.text)
            };
            if pill_btn(
                ui,
                side_r,
                label,
                15.0,
                s.card_hi,
                mix(s.card_hi, s.primary, 0.18),
                fg,
                24.0,
                Some((icon, 0.44)),
                "cloud-pl-like",
            )
            .clicked()
            {
                self.toggle_playlist_like(&open.playlist);
            }
        }

        let list = Rect::from_min_max(pos2(inner.left(), inner.top() + cover_side + 16.0), inner.max);
        if let Some(e) = &open.error {
            text(ui.painter(), pos2(list.left() + 4.0, list.top() + 8.0), Align2::LEFT_TOP, e, font_regular(15.0), s.text_dim);
            return;
        }
        if open.loading {
            text(ui.painter(), pos2(list.left() + 4.0, list.top() + 8.0), Align2::LEFT_TOP, "Loading tracks…", font_regular(15.0), s.text_dim);
            return;
        }
        if open.tracks.is_empty() {
            let msg = if open.provider == crate::accounts::Provider::SoundCloud && open.playlist.owned {
                "This playlist is empty — use Add tracks to add songs from your likes"
            } else {
                "This playlist is empty"
            };
            text(ui.painter(), pos2(list.left() + 4.0, list.top() + 8.0), Align2::LEFT_TOP, msg, font_regular(15.0), s.text_dim);
            return;
        }
        let tracks = open.tracks.clone();
        let pad = self.mini_reserve;
        virtual_list(ui, list, ("cloud-pl-tracks", &open.playlist.id), ROW_H, tracks.len(), pad, |ui, row_rect, i| {
            let t = &tracks[i];
            self.draw_remote_track_row(ui, row_rect, t, &tracks, i, ("cloudplrow", &open.playlist.id, i));
        });
    }

    /// A remote (SoundCloud / Spotify) track row: cover, title, artist, duration; click plays from
    /// the provided list.
    pub fn draw_remote_track_row(
        &mut self,
        ui: &mut Ui,
        row_rect: Rect,
        track: &crate::accounts::RemoteTrack,
        tracks: &[crate::accounts::RemoteTrack],
        pos: usize,
        salt: impl std::hash::Hash + Clone,
    ) {
        let s = self.scheme;
        let card = Rect::from_min_size(row_rect.min, vec2(row_rect.width(), CARD_H));
        let row_id = ui.id().with(("remrowhit", salt.clone()));
        let resp = ui.interact(card, row_id, Sense::click());
        let t = hover_t(ui, &resp);
        let is_current = self
            .cloud_queue
            .as_ref()
            .and_then(|q| q.current())
            .map(|c| c.provider == track.provider && c.id == track.id)
            .unwrap_or(false);
        let base = if is_current { mix(s.card, s.primary_c, 0.22) } else { s.card };
        ui.painter().rect_filled(card, 26.0, mix(base, s.card_hi, t));

        let lead_rect = Rect::from_center_size(pos2(card.left() + 12.0 + 27.0, card.center().y), vec2(54.0, 54.0));
        cover_or_placeholder(self, ui, lead_rect, &track.artwork, 16.0);

        let dur_label = time_fmt(track.duration_ms as f64 / 1000.0);
        let dur_w = 64.0;
        // SoundCloud rows carry the like heart; Spotify rows keep the plain duration on the right.
        let heartable = track.provider == crate::accounts::Provider::SoundCloud && self.accounts.is_connected(crate::accounts::Provider::SoundCloud);
        let heart_r = Rect::from_center_size(pos2(card.right() - 14.0 - 19.0, card.center().y), vec2(38.0, 38.0));
        let dur_x = if heartable { heart_r.left() - 10.0 - dur_w } else { card.right() - 20.0 - dur_w };
        fitted(ui, ui.painter(), pos2(dur_x + dur_w, card.center().y), Align2::RIGHT_CENTER, dur_w, &dur_label, font_regular(14.0), s.text_dim);

        let text_x = lead_rect.right() + 16.0;
        let text_max = dur_x - 12.0 - text_x;
        let title_color = if is_current { s.primary } else { s.text };
        let title = if track.title.trim().is_empty() { "Unknown Title" } else { track.title.as_str() };
        let artist = if track.artist.trim().is_empty() { "Unknown Artist" } else { track.artist.as_str() };
        let tr = fitted(ui, ui.painter(), pos2(text_x, card.center().y - 11.0), Align2::LEFT_CENTER, text_max, title, font_bold(18.0), title_color);
        if is_current && self.playing {
            let eq = Rect::from_min_size(pos2(tr.right() + 10.0, card.center().y - 19.0), vec2(18.0, 16.0));
            eq_bars(ui.painter(), eq, s.primary, self.frame_time);
        }
        fitted(ui, ui.painter(), pos2(text_x, card.center().y + 13.0), Align2::LEFT_CENTER, text_max, artist, font_regular(14.5), s.text_dim);

        let mut heart_clicked = false;
        if heartable {
            let liked = self.is_track_liked(track);
            heart_clicked = icon_btn(
                ui,
                heart_r,
                if liked { Icon::HeartFilled } else { Icon::Heart },
                Color32::TRANSPARENT,
                alpha(s.text, 0.12),
                if liked { s.primary } else { s.text_dim },
                19.0,
                0.52,
                ("remheart", salt.clone()),
            )
            .clicked();
            if heart_clicked {
                self.toggle_track_like(track);
            }
        }
        if resp.clicked() && !heart_clicked {
            let ctx = ui.ctx().clone();
            self.play_cloud_tracks(&ctx, track.provider, tracks.to_vec(), pos);
        }
        if resp.hovered() && !(heartable && ui.rect_contains_pointer(heart_r)) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
    }

    fn draw_empty_panel(&mut self, ui: &mut Ui, rect: Rect, title: &str, sub: &str) {
        let s = self.scheme;
        let c = rect.center();
        ui.painter().circle_filled(c - vec2(0.0, 26.0), 42.0, s.card);
        crate::icons::draw(ui.painter(), Icon::Library, Rect::from_center_size(c - vec2(0.0, 26.0), vec2(40.0, 40.0)), alpha(s.primary, 0.8));
        text(ui.painter(), c + vec2(0.0, 38.0), Align2::CENTER_CENTER, title, font_semi(19.0), s.text);
        text(ui.painter(), c + vec2(0.0, 64.0), Align2::CENTER_CENTER, sub, font_regular(14.5), s.text_dim);
    }

    pub fn draw_song_rows(&mut self, ui: &mut Ui, list: Rect, order: Vec<usize>, salt: impl std::hash::Hash + Clone) {
        let order_for_rows = order.clone();
        let pad = self.mini_reserve;
        virtual_list(ui, list, ("songrows", salt.clone()), ROW_H, order.len(), pad, |ui, row_rect, i| {
            let idx = order_for_rows[i];
            let lead = RowLead::Cover(self.lib.songs[idx].cover.clone());
            self.draw_song_row(ui, row_rect, idx, &order_for_rows, i, lead, ("row", salt.clone(), i));
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_song_row(
        &mut self,
        ui: &mut Ui,
        row_rect: Rect,
        idx: usize,
        order: &[usize],
        pos: usize,
        lead: RowLead,
        salt: impl std::hash::Hash + Clone,
    ) {
        let s = self.scheme;
        let Some(song) = self.lib.songs.get(idx).cloned() else { return };
        let card = Rect::from_min_size(row_rect.min + vec2(0.0, 0.0), vec2(row_rect.width(), CARD_H));
        let row_id = ui.id().with(("rowhit", salt.clone()));
        let resp = ui.interact(card, row_id, Sense::click());
        let t = hover_t(ui, &resp);
        let active = self.now == Some(idx);
        let base = if active { mix(s.card, s.primary_c, 0.22) } else { s.card };
        ui.painter().rect_filled(card, 26.0, mix(base, s.card_hi, t));

        // lead: cover or track number
        let lead_rect = Rect::from_center_size(pos2(card.left() + 12.0 + 27.0, card.center().y), vec2(54.0, 54.0));
        match lead {
            RowLead::Cover(cover) => cover_or_placeholder(self, ui, lead_rect, &cover, 16.0),
            RowLead::Number(n) => {
                ui.painter().rect_filled(lead_rect, 16.0, mix(s.card_hi, s.primary_c, if active { 0.5 } else { 0.0 }));
                text(ui.painter(), lead_rect.center(), Align2::CENTER_CENTER, &n.to_string(), font_semi(18.0), if active { s.primary } else { s.text_dim });
            }
        }

        // action buttons at the right
        let more_r = Rect::from_center_size(pos2(card.right() - 14.0 - 19.0, card.center().y), vec2(38.0, 38.0));
        let heart_r = Rect::from_center_size(pos2(more_r.left() - 6.0 - 19.0, card.center().y), vec2(38.0, 38.0));
        let fav = self.is_favorite(&song);

        // texts
        let text_x = lead_rect.right() + 16.0;
        let text_max = heart_r.left() - 12.0 - text_x;
        let title_color = if active { s.primary } else { s.text };
        let tr = fitted(ui, ui.painter(), pos2(text_x, card.center().y - 11.0), Align2::LEFT_CENTER, text_max, &song.title, font_bold(18.0), title_color);
        if active {
            let eq = Rect::from_min_size(pos2(tr.right() + 10.0, card.center().y - 19.0), vec2(18.0, 16.0));
            let time = self.frame_time;
            eq_bars(ui.painter(), eq, s.primary, time);
        }
        fitted(ui, ui.painter(), pos2(text_x, card.center().y + 13.0), Align2::LEFT_CENTER, text_max, &song.artist, font_regular(14.5), s.text_dim);

        // play on row click
        if resp.clicked() {
            let ctx = ui.ctx().clone();
            self.play_from(&ctx, order.to_vec(), pos);
        }
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }

        if icon_btn(
            ui,
            heart_r,
            if fav { Icon::HeartFilled } else { Icon::Heart },
            Color32::TRANSPARENT,
            alpha(s.text, 0.12),
            if fav { s.primary } else { s.text_dim },
            19.0,
            0.52,
            ("heart", salt.clone()),
        )
        .clicked()
        {
            self.toggle_favorite(&song);
        }
        if icon_btn(
            ui,
            more_r,
            Icon::MoreV,
            Color32::TRANSPARENT,
            alpha(s.text, 0.12),
            s.text_dim,
            19.0,
            0.56,
            ("more", salt),
        )
        .clicked()
        {
            self.menu = Some(MenuState {
                song: idx,
                x: (more_r.right() - 236.0).max(8.0),
                y: more_r.bottom() + 6.0,
            });
            self.sort_menu = false;
        }
    }

    // ───────────────────────── albums ─────────────────────────

    fn draw_album_grid(&mut self, ui: &mut Ui, list: Rect) {
        let _s = self.scheme;
        if self.lib.albums.is_empty() {
            self.draw_empty_panel(ui, list, "No albums yet", if self.scanning { "Scanning your folder…" } else { "Albums are built from your files' tags." });
            return;
        }
        let width = list.width();
        let pad = self.mini_reserve;
        ui.allocate_new_ui(egui::UiBuilder::new().max_rect(list), |ui| {
        egui::ScrollArea::vertical()
            .id_salt("album-grid")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing.y = 0.0;
                let cols = (((width - 8.0) / 178.0).floor() as usize).clamp(2, 8);
                let cell_w = (width - 8.0) / cols as f32;
                let cover = (cell_w - 24.0).min(180.0);
                let row_h = cover + 66.0;
                let n = self.lib.albums.len();
                let rows = (n + cols - 1) / cols;
                for r in 0..rows {
                    let (row_rect, _) = ui.allocate_exact_size(vec2(width - 8.0, row_h), Sense::hover());
                    for c in 0..cols {
                        let ai = r * cols + c;
                        if ai >= n {
                            break;
                        }
                        let cell = Rect::from_min_size(pos2(row_rect.left() + c as f32 * cell_w, row_rect.top()), vec2(cell_w, row_h));
                        self.draw_album_cell(ui, cell, ai, cover);
                    }
                }
                ui.add_space(pad);
            });
        });
    }

    fn draw_album_cell(&mut self, ui: &mut Ui, cell: Rect, ai: usize, cover: f32) {
        let s = self.scheme;
        let Some(album) = self.lib.albums.get(ai).cloned() else { return };
        let hit_rect = Rect::from_min_size(pos2(cell.left() + 6.0, cell.top() + 6.0), vec2(cell.width() - 12.0, cell.height() - 10.0));
        let resp = ui.interact(hit_rect, ui.id().with(("album", ai)), Sense::click());
        let t = hover_t(ui, &resp);
        // cover rises slightly on hover
        let lift = 1.0 + 0.025 * t;
        let side = cover * lift;
        let center = pos2(cell.center().x, cell.top() + 6.0 + cover / 2.0);
        let cr = Rect::from_center_size(center, vec2(side, side));
        if t > 0.02 {
            soft_shadow(ui.painter(), cr, 28.0, 30.0, 0.32 * t, 12.0);
        }
        let cbase = Rect::from_center_size(center, vec2(cover, cover));
        cover_or_placeholder(self, ui, cbase, &album.cover, 28.0);
        // hover play badge
        if t > 0.02 {
            let badge = Rect::from_center_size(pos2(cbase.right() - 26.0, cbase.bottom() - 26.0), vec2(40.0, 40.0));
            ui.painter().circle_filled(badge.center(), 20.0, alpha(s.primary, 0.96 * t));
            crate::icons::draw(ui.painter(), Icon::Play, badge.shrink(10.0), Color32::from_rgba_unmultiplied(s.on_primary.r(), s.on_primary.g(), s.on_primary.b(), (255.0 * t) as u8));
        }
        let tx = cell.center().x;
        let ty = cell.top() + 6.0 + cover + 14.0;
        fitted(ui, ui.painter(), pos2(tx, ty), Align2::CENTER_TOP, cell.width() - 24.0, &album.title, font_semi(16.0), s.text);
        fitted(ui, ui.painter(), pos2(tx, ty + 24.0), Align2::CENTER_TOP, cell.width() - 24.0, &album.artist, font_regular(13.5), s.text_dim);
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.clicked() {
            self.album_open = Some(ai);
            self.sort_menu = false;
            self.menu = None;
        }
    }

    fn draw_album_detail(&mut self, ui: &mut Ui, rect: Rect, y: f32, ai: usize) {
        let s = self.scheme;
        let Some(album) = self.lib.albums.get(ai).cloned() else { return };
        let back = Rect::from_min_size(pos2(rect.left(), y), vec2(46.0, 46.0));
        if icon_btn(ui, back, Icon::Back, s.card_hi, mix(s.card_hi, s.primary, 0.2), s.primary, 23.0, 0.5, "album-back").clicked() {
            self.album_open = None;
        }
        text(ui.painter(), pos2(back.right() + 14.0, back.center().y), Align2::LEFT_CENTER, "Albums", font_semi(17.0), s.text_dim);

        let panel = Rect::from_min_max(pos2(rect.left(), y + 46.0 + 12.0), rect.max);
        ui.painter().rect_filled(panel, 36.0, s.panel);
        let inner = panel.shrink2(vec2(18.0, 16.0));
        let cover_side = 148.0;
        let crate_rect = Rect::from_min_size(inner.min, vec2(cover_side, cover_side));
        soft_shadow(ui.painter(), crate_rect, 28.0, 26.0, 0.35, 10.0);
        cover_or_placeholder(self, ui, crate_rect, &album.cover, 28.0);

        let tx = crate_rect.right() + 24.0;
        let play_w = 146.0;
        let tw = (inner.right() - tx - play_w - 20.0).max(200.0);
        // title may wrap 2 lines
        let g = ui.painter().layout(album.title.clone(), font_bold(34.0), s.text, tw);
        let th = g.size().y.min(84.0);
        let ty = inner.top() + 4.0;
        text(ui.painter(), pos2(tx, ty), Align2::LEFT_TOP, "ALBUM", font_semi(12.5), alpha(s.primary, 0.9));
        draw_galley_clipped(ui, pos2(tx, ty + 20.0), Rect::from_min_max(pos2(tx, ty + 20.0), pos2(tx + tw, ty + 20.0 + th)), g);
        let mut yy = ty + 20.0 + th + 4.0;
        fitted(ui, ui.painter(), pos2(tx, yy), Align2::LEFT_TOP, tw, &album.artist, font_semi(19.0), s.primary);
        yy += 28.0;
        let total: f64 = album.songs.iter().filter_map(|&i| self.lib.songs.get(i)).map(|x| x.duration).sum();
        let mut meta = format!("{} tracks · {}", album.songs.len(), time_fmt(total));
        if let Some(yr) = album.year {
            meta.push_str(&format!(" · {}", yr));
        }
        if yy + 20.0 <= inner.top() + cover_side + 2.0 {
            fitted(ui, ui.painter(), pos2(tx, yy), Align2::LEFT_TOP, tw, &meta, font_regular(14.5), s.text_dim);
        }

        // play album button — bottom-right of the header block, clear of the text column
        let play_r = Rect::from_min_size(pos2(inner.right() - play_w, inner.top() + cover_side - 48.0), vec2(play_w, 48.0));
        if pill_btn(ui, play_r, "Play album", 15.5, s.primary, mix(s.primary, crate::theme::WHITE, 0.15), s.on_primary, 24.0, Some((Icon::Play, 0.4)), "album-play").clicked() {
            let ctx = ui.ctx().clone();
            self.play_from(&ctx, album.songs.clone(), 0);
        }

        let list = Rect::from_min_max(pos2(inner.left(), inner.top() + cover_side + 16.0), inner.max);
        let mut numbered: Vec<(usize, u32)> = Vec::new();
        for (i, &si) in album.songs.iter().enumerate() {
            let n = self.lib.songs.get(si).and_then(|s| s.track).unwrap_or(i as u32 + 1);
            numbered.push((si, n));
        }
        let order: Vec<usize> = numbered.iter().map(|(i, _)| *i).collect();
        let pad = self.mini_reserve;
        virtual_list(ui, list, ("album-detail", ai), ROW_H, order.len(), pad, |ui, row_rect, i| {
            let (si, n) = numbered[i];
            self.draw_song_row(ui, row_rect, si, &order, i, RowLead::Number(n), ("albumrow", ai, i));
        });
    }

    // ───────────────────────── artists ─────────────────────────

    fn draw_artists(&mut self, ui: &mut Ui, list: Rect) {
        let s = self.scheme;
        if self.lib.artists.is_empty() {
            self.draw_empty_panel(ui, list, "No artists yet", if self.scanning { "Scanning your folder…" } else { "Artists come from your files' tags." });
            return;
        }
        let width = list.width();
        let pad = self.mini_reserve;
        let count = self.lib.artists.len();
        virtual_list(ui, list, "artist-grid", ROW_H, count, pad, |ui, row_rect, i| {
            let Some(artist) = self.lib.artists.get(i).cloned() else { return };
            let card = Rect::from_min_size(row_rect.min, vec2(width, CARD_H));
            let resp = ui.interact(card, ui.id().with(("artist", i)), Sense::click());
            let t = hover_t(ui, &resp);
            ui.painter().rect_filled(card, 26.0, mix(s.card, s.card_hi, t));
            let av = Rect::from_center_size(pos2(card.left() + 12.0 + 27.0, card.center().y), vec2(54.0, 54.0));
            cover_or_placeholder(self, ui, av, &artist.cover, 27.0);
            let tx = av.right() + 16.0;
            let maxw = card.right() - 20.0 - tx;
            fitted(ui, ui.painter(), pos2(tx, card.center().y - 11.0), Align2::LEFT_CENTER, maxw, &artist.name, font_bold(17.5), s.text);
            let sub = format!("{} songs · {} albums", artist.song_count, artist.album_count);
            fitted(ui, ui.painter(), pos2(tx, card.center().y + 12.0), Align2::LEFT_CENTER, maxw, &sub, font_regular(14.5), s.text_dim);
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if resp.clicked() {
                self.artist_open = Some(i);
                self.menu = None;
            }
        });
    }

    fn draw_artist_detail(&mut self, ui: &mut Ui, rect: Rect, y: f32, ai: usize) {
        let s = self.scheme;
        let Some(artist) = self.lib.artists.get(ai).cloned() else { return };
        let back = Rect::from_min_size(pos2(rect.left(), y), vec2(46.0, 46.0));
        if icon_btn(ui, back, Icon::Back, s.card_hi, mix(s.card_hi, s.primary, 0.2), s.primary, 23.0, 0.5, "artist-back").clicked() {
            self.artist_open = None;
        }
        text(ui.painter(), pos2(back.right() + 14.0, back.center().y), Align2::LEFT_CENTER, "Artists", font_semi(17.0), s.text_dim);

        let panel = Rect::from_min_max(pos2(rect.left(), y + 46.0 + 12.0), rect.max);
        ui.painter().rect_filled(panel, 36.0, s.panel);
        let inner = panel.shrink2(vec2(18.0, 16.0));
        let side = 124.0;
        let av = Rect::from_min_size(inner.min, vec2(side, side));
        soft_shadow(ui.painter(), av, side / 2.0, 24.0, 0.32, 10.0);
        cover_or_placeholder(self, ui, av, &artist.cover, side / 2.0);
        let tx = av.right() + 24.0;
        let tw = inner.right() - tx;
        text(ui.painter(), pos2(tx, inner.top() + 8.0), Align2::LEFT_TOP, "ARTIST", font_semi(12.5), alpha(s.primary, 0.9));
        fitted(ui, ui.painter(), pos2(tx, inner.top() + 28.0), Align2::LEFT_TOP, tw, &artist.name, font_bold(36.0), s.text);
        let sub = format!("{} songs · {} albums", artist.song_count, artist.album_count);
        fitted(ui, ui.painter(), pos2(tx, inner.top() + 78.0), Align2::LEFT_TOP, tw, &sub, font_regular(15.5), s.text_dim);

        let order: Vec<usize> = self
            .lib
            .songs
            .iter()
            .enumerate()
            .filter(|(_, s2)| s2.artist == artist.name)
            .map(|(i, _)| i)
            .collect();
        let play_r = Rect::from_min_size(pos2(tx, inner.top() + side - 46.0), vec2(146.0, 46.0));
        if pill_btn(ui, play_r, "Play artist", 15.0, s.primary, mix(s.primary, crate::theme::WHITE, 0.15), s.on_primary, 23.0, Some((Icon::Play, 0.4)), "artist-play").clicked() {
            let ctx = ui.ctx().clone();
            self.play_from(&ctx, order.clone(), 0);
        }

        let list = Rect::from_min_max(pos2(inner.left(), inner.top() + side + 16.0), inner.max);
        self.draw_song_rows(ui, list, order, ("artistrows", ai));
    }
}

/// Virtualized single-column list inside `rect`. The trailing `bottom_pad` lets the last row
/// scroll clear of the floating mini-player while rows keep scrolling underneath it.
pub fn virtual_list(
    ui: &mut Ui,
    rect: Rect,
    id_salt: impl std::hash::Hash,
    row_h: f32,
    count: usize,
    bottom_pad: f32,
    mut add_row: impl FnMut(&mut Ui, Rect, usize),
) {
    let width = rect.width();
    let total_h = row_h * count as f32 + bottom_pad;
    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(rect), |ui| {
        egui::ScrollArea::vertical()
            .id_salt(("vlist", id_salt))
            .auto_shrink([false, false])
            .max_width(width)
            .show_viewport(ui, |ui, viewport| {
                ui.set_width(width);
                ui.set_height(total_h);
                let first = (viewport.min.y / row_h).floor().max(0.0) as usize;
                let last = (((viewport.max.y / row_h).ceil() as usize) + 1).min(count);
                if first >= last {
                    return;
                }
                let top = ui.max_rect().top() + first as f32 * row_h;
                let bottom = ui.max_rect().top() + last as f32 * row_h;
                let rows_rect = Rect::from_x_y_ranges(rect.x_range(), top..=bottom);
                ui.allocate_new_ui(egui::UiBuilder::new().max_rect(rows_rect), |ui| {
                    ui.skip_ahead_auto_ids(first);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.set_width(width);
                    for i in first..last {
                        let (row_rect, _) = ui.allocate_exact_size(vec2(width, row_h), Sense::hover());
                        add_row(ui, row_rect, i);
                    }
                });
            });
    });
}

/// Draw a galley clipped to `clip` (for large titles that may exceed their box).
pub fn draw_galley_clipped(ui: &Ui, pos: egui::Pos2, clip: Rect, galley: std::sync::Arc<egui::Galley>) {
    let p = ui.painter().with_clip_rect(clip);
    p.galley(pos, galley, Color32::PLACEHOLDER);
}
