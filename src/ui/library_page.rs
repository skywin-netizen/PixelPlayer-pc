// Library: Songs / Albums / Artists tabs inside the dark panel, plus album and artist details.

use crate::app::{LibTab, MenuState, PixelPlayer};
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
        let s = self.scheme;
        // Big gradient-ish title
        let title_rect = text(ui.painter(), rect.left_top(), Align2::LEFT_TOP, "Library", font_black(54.0), s.primary);
        let y = title_rect.bottom() + 14.0;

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
        let tabs = [
            (LibTab::Songs, "SONGS"),
            (LibTab::Albums, "ALBUMS"),
            (LibTab::Artists, "ARTISTS"),
        ];
        let mut x = rect.left();
        for (tab, label) in tabs {
            let tw = ui.fonts(|f| f.layout_no_wrap(label.to_owned(), font_semi(15.0), s.text)).size().x + 56.0;
            let r = Rect::from_min_size(pos2(x, y), vec2(tw, 48.0));
            let active = self.lib_tab == tab;
            let (bg, hover_bg, fg) = if active {
                (s.primary, mix(s.primary, crate::theme::WHITE, 0.15), s.on_primary)
            } else {
                (s.card, mix(s.card, s.primary, 0.12), s.text)
            };
            if pill_btn(ui, r, label, font_semi(15.0), bg, hover_bg, fg, 24.0, None, ("libtab", label)).clicked() {
                self.lib_tab = tab;
                self.sort_menu = false;
            }
            x += tw + 12.0;
        }

        // Panel
        let panel = Rect::from_min_max(pos2(rect.left(), y + 48.0 + 14.0), rect.max);
        ui.painter().rect_filled(panel, 36.0, s.panel);
        let inner = panel.shrink2(vec2(18.0, 16.0));

        // Toolbar
        let count_label = match self.lib_tab {
            LibTab::Songs => format!("{} tracks", self.lib.songs.len()),
            LibTab::Albums => format!("{} albums", self.lib.albums.len()),
            LibTab::Artists => format!("{} artists", self.lib.artists.len()),
        };
        let count_w = ui.fonts(|f| f.layout_no_wrap(count_label.clone(), font_regular(14.5), s.text_dim)).size().x;

        let sort_w = 150.0;
        let sort_r = Rect::from_min_size(pos2(inner.right() - sort_w, inner.top()), vec2(sort_w, 46.0));
        let sort_active = self.sort_menu;
        let sort_resp = pill_btn(
            ui,
            sort_r,
            &format!("Sort: {}", sort_label(self.settings.sort)),
            font_semi(14.5),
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

        let mut toolbar_right = sort_r.left() - 24.0;
        // Shuffle pill
        let shuffle_label = "Shuffle";
        let sw = ui.fonts(|f| f.layout_no_wrap(shuffle_label.to_owned(), font_semi(15.5), s.text)).size().x + 64.0;
        let sh_r = Rect::from_min_size(inner.min, vec2(sw.max(132.0), 46.0));
        if pill_btn(ui, sh_r, shuffle_label, font_semi(15.5), s.primary_c, mix(s.primary_c, s.primary, 0.16), s.on_primary_c, 23.0, Some((Icon::Shuffle, 0.44)), "lib-shuffle").clicked() {
            let ctx = ui.ctx().clone();
            self.play_all(&ctx, true);
        }
        toolbar_right = toolbar_right.max(sh_r.right() + 8.0);

        let list = Rect::from_min_max(pos2(inner.left(), inner.top() + 46.0 + 10.0), inner.max);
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
        let s = self.scheme;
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
        if pill_btn(ui, play_r, "Play album", font_semi(15.5), s.primary, mix(s.primary, crate::theme::WHITE, 0.15), s.on_primary, 24.0, Some((Icon::Play, 0.4)), "album-play").clicked() {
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
        if pill_btn(ui, play_r, "Play artist", font_semi(15.0), s.primary, mix(s.primary, crate::theme::WHITE, 0.15), s.on_primary, 23.0, Some((Icon::Play, 0.4)), "artist-play").clicked() {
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
