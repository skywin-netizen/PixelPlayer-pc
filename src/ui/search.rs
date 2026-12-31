// Search: one pill field, live results over songs / albums / artists, favorites when empty.

use crate::app::{LibTab, Page, PixelPlayer};
use crate::icons::Icon;
use crate::theme::{alpha, mix, WHITE};
use crate::ui::library_page::ROW_H;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Align2, Color32, Rect, Sense, Ui};

impl PixelPlayer {
    pub fn draw_search(&mut self, ui: &mut Ui, rect: Rect) {
        let s = self.scheme;
        let title_rect = text(ui.painter(), rect.left_top(), Align2::LEFT_TOP, "Search", font_black(50.0), s.primary);
        let y = title_rect.bottom() + 12.0;

        // search field
        let field = Rect::from_min_size(pos2(rect.left(), y), vec2(rect.width().min(780.0), 56.0));
        ui.painter().rect_filled(field, 28.0, s.card);
        crate::icons::draw(
            ui.painter(),
            Icon::Search,
            Rect::from_center_size(pos2(field.left() + 28.0, field.center().y), vec2(20.0, 20.0)),
            s.text_dim,
        );
        let clear_w = if self.search_query.is_empty() { 0.0 } else { 44.0 };
        let edit_rect = Rect::from_min_size(
            pos2(field.left() + 52.0, field.center().y - 16.0),
            vec2(field.width() - 52.0 - clear_w - 14.0, 32.0),
        );
        let cloud_provider = self.primary_cloud();
        let hint = match cloud_provider {
            Some(p) => match p {
                crate::accounts::Provider::SoundCloud => "Songs, albums, artists — or SoundCloud…",
                crate::accounts::Provider::Spotify => "Songs, albums, artists — or Spotify…",
            },
            None => "Songs, albums, artists…",
        };
        let edit = egui::TextEdit::singleline(&mut self.search_query)
            .id(egui::Id::new("pp-search"))
            .frame(false)
            .font(font_regular(19.0))
            .text_color(s.text)
            .hint_text(egui::RichText::new(hint).color(alpha(s.text_dim, 0.65)).font(font_regular(19.0)))
            .margin(egui::Margin::same(0.0))
            .desired_width(edit_rect.width());
        let edit_resp = ui.put(edit_rect, edit);
        if edit_resp.changed() {
            // Debounced provider search is dispatched by `poll_cloud` ~0.3 s after the last keystroke.
            self.search_last_query = self.search_query.clone();
            self.search_changed_at = self.frame_time;
            self.search_dirty = true;
        }
        if self.search_focus {
            edit_resp.request_focus();
            self.search_focus = false;
        }
        let focused_or_hover = edit_resp.has_focus() || ui.rect_contains_pointer(field);
        ui.painter().rect_stroke(
            field,
            28.0,
            eframe::egui::Stroke::new(if edit_resp.has_focus() { 1.6 } else { 1.0 }, if edit_resp.has_focus() { alpha(s.primary, 0.75) } else if focused_or_hover { alpha(s.text, 0.16) } else { alpha(s.text, 0.07) }),
        );
        if !self.search_query.is_empty() {
            let clear_r = Rect::from_center_size(pos2(field.right() - 12.0 - 18.0, field.center().y), vec2(36.0, 36.0));
            if icon_btn(ui, clear_r, Icon::Close, alpha(s.text, 0.10), alpha(s.text, 0.20), s.text, 18.0, 0.46, "search-clear").clicked() {
                self.search_query.clear();
                self.search_last_query.clear();
                self.search_changed_at = self.frame_time;
                self.search_dirty = true;
                self.search_focus = true;
            }
        }
        // click anywhere on the pill focuses the edit
        let pill_hit = ui.interact(Rect::from_min_max(field.min, pos2(field.left() + 48.0, field.bottom())), ui.id().with("search-pill-left"), Sense::click());
        if pill_hit.clicked() {
            edit_resp.request_focus();
        }

        let list = Rect::from_min_max(pos2(rect.left(), field.bottom() + 16.0), rect.max);
        let q = self.search_query.trim().to_lowercase();

        if q.is_empty() {
            // Favorites
            let favs: Vec<usize> = (0..self.lib.songs.len())
                .filter(|&i| !self.lib.songs[i].cloud && self.favorites.contains(&self.lib.songs[i].path))
                .collect();
            let label = format!("Favorites · {}", favs.len());
            text(ui.painter(), pos2(list.left() + 4.0, list.top()), Align2::LEFT_TOP, &label, font_semi(18.0), s.text);
            let rows = Rect::from_min_max(pos2(list.left(), list.top() + 34.0), list.max);
            if favs.is_empty() {
                let c = list.center() - vec2(0.0, 30.0);
                let ring = Rect::from_center_size(c - vec2(0.0, 30.0), vec2(84.0, 84.0));
                ui.painter().circle_filled(ring.center(), 42.0, s.card);
                crate::icons::draw(ui.painter(), Icon::Search, ring.shrink(24.0), alpha(s.primary, 0.85));
                text(ui.painter(), c + vec2(0.0, 26.0), Align2::CENTER_CENTER, "Find anything in your folder", font_semi(19.0), s.text);
                text(
                    ui.painter(),
                    c + vec2(0.0, 54.0),
                    Align2::CENTER_CENTER,
                    "Type a song, album or artist — or tap the heart on any track to keep it here.",
                    font_regular(14.5),
                    s.text_dim,
                );
            } else {
                self.draw_song_rows(ui, rows, favs, ("favs",));
            }
            return;
        }

        // Results
        let q_raw = self.search_query.trim().to_owned();
        let remote_tracks: Vec<crate::accounts::RemoteTrack> = if cloud_provider.is_some() {
            self.search_remote.tracks.clone()
        } else {
            Vec::new()
        };
        let remote_loading = cloud_provider.is_some() && self.search_remote.loading;
        let remote_error = self.search_remote.error.clone();
        let songs = &self.lib.songs;
        let song_order: Vec<usize> = (0..songs.len())
            .filter(|&i| {
                let s2 = &songs[i];
                !s2.cloud
                    && (s2.title.to_lowercase().contains(&q)
                        || s2.artist.to_lowercase().contains(&q)
                        || s2.album.to_lowercase().contains(&q))
            })
            .collect();
        let album_hits: Vec<(usize, String, String)> = self
            .lib
            .albums
            .iter()
            .enumerate()
            .filter(|(_, a)| a.title.to_lowercase().contains(&q) || a.artist.to_lowercase().contains(&q))
            .take(8)
            .map(|(i, a)| (i, a.title.clone(), a.artist.clone()))
            .collect();
        let artist_hits: Vec<(usize, String)> = self
            .lib
            .artists
            .iter()
            .enumerate()
            .filter(|(_, a)| a.name.to_lowercase().contains(&q))
            .take(8)
            .map(|(i, a)| (i, a.name.clone()))
            .collect();

        let total_hits = song_order.len() + album_hits.len() + artist_hits.len();
        if cloud_provider.is_some() && (remote_loading || !remote_tracks.is_empty()) {
            // Provider results are on their way / already here: keep the list visible.
        } else if total_hits == 0 {
            let c = list.center() - vec2(0.0, 20.0);
            if let Some(p) = cloud_provider {
                text(ui.painter(), c - vec2(0.0, 26.0), Align2::CENTER_CENTER, "No matches", font_semi(20.0), s.text);
                let sub = match &remote_error {
                    Some(e) => format!("{} search failed: {}", p.label(), e),
                    None => format!("Nothing on {} or in your folder matches “{}”", p.label(), q_raw),
                };
                text(ui.painter(), c + vec2(0.0, 4.0), Align2::CENTER_CENTER, &sub, font_regular(14.5), s.text_dim);
            } else {
                text(ui.painter(), c - vec2(0.0, 26.0), Align2::CENTER_CENTER, "No matches", font_semi(20.0), s.text);
                text(ui.painter(), c + vec2(0.0, 4.0), Align2::CENTER_CENTER, &format!("Nothing in your folder matches “{}”", q_raw), font_regular(14.5), s.text_dim);
            }
            return;
        }

        let width = list.width() - 8.0;
        let pad = self.mini_reserve;
        ui.allocate_new_ui(egui::UiBuilder::new().max_rect(list), |ui| {
            egui::ScrollArea::vertical()
                .id_salt("search-results")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.set_width(width);
                // Cloud results (SoundCloud / Spotify), same results as the provider's own search.
                if let Some(p) = cloud_provider {
                    let header = if remote_loading && remote_tracks.is_empty() {
                        format!("Searching {}…", p.label())
                    } else {
                        format!("{} · {}", p.label(), remote_tracks.len())
                    };
                    let (hdr, _) = ui.allocate_exact_size(vec2(width, 34.0), Sense::hover());
                    text(ui.painter(), hdr.left_top() + vec2(4.0, 8.0), Align2::LEFT_TOP, &header, font_semi(15.0), s.text_dim);
                    if let Some(e) = &remote_error {
                        let (row, _) = ui.allocate_exact_size(vec2(width, 30.0), Sense::hover());
                        fitted(ui, ui.painter(), pos2(row.left() + 4.0, row.center().y), Align2::LEFT_CENTER, width - 8.0, &format!("{}: {}", p.label(), e), font_regular(14.0), s.text_dim);
                    }
                    for (i, tr) in remote_tracks.iter().enumerate() {
                        let (row_rect, _) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::hover());
                        self.draw_remote_track_row(ui, row_rect, tr, &remote_tracks, i, ("srchremote", i));
                    }
                    if !remote_tracks.is_empty() || remote_error.is_some() {
                        let (gap, _) = ui.allocate_exact_size(vec2(width, 12.0), Sense::hover());
                        let _ = gap;
                    }
                }
                // artists chips
                if !artist_hits.is_empty() {
                    let (hdr, _) = ui.allocate_exact_size(vec2(width, 34.0), Sense::hover());
                    text(ui.painter(), hdr.left_top() + vec2(4.0, 8.0), Align2::LEFT_TOP, "Artists", font_semi(15.0), s.text_dim);
                    let (row, _) = ui.allocate_exact_size(vec2(width, 44.0), Sense::hover());
                    let mut x = row.left() + 4.0;
                    for (ai, name) in &artist_hits {
                        let tw = ui.fonts(|f| f.layout_no_wrap(name.clone(), font_bold(14.5), s.text)).size().x;
                        let cw = tw + 32.0;
                        if x + cw > row.right() {
                            break;
                        }
                        let chip = Rect::from_min_size(pos2(x, row.top() + 2.0), vec2(cw, 38.0));
                        if pill_btn(ui, chip, name, 14.5, s.card, mix(s.card, s.primary, 0.16), s.text, 19.0, None, ("srch-artist", *ai)).clicked() {
                            self.lib_tab = LibTab::Artists;
                            self.artist_open = Some(*ai);
                            self.album_open = None;
                            self.page = Page::Library;
                        }
                        x += cw + 8.0;
                    }
                    let (gap, _) = ui.allocate_exact_size(vec2(width, 10.0), Sense::hover());
                    let _ = gap;
                }
                // albums chips
                if !album_hits.is_empty() {
                    let (hdr, _) = ui.allocate_exact_size(vec2(width, 34.0), Sense::hover());
                    text(ui.painter(), hdr.left_top() + vec2(4.0, 8.0), Align2::LEFT_TOP, "Albums", font_semi(15.0), s.text_dim);
                    let (row, _) = ui.allocate_exact_size(vec2(width, 44.0), Sense::hover());
                    let mut x = row.left() + 4.0;
                    for (ai, title, artist) in &album_hits {
                        let label = format!("{} — {}", title, artist);
                        let tw = ui.fonts(|f| f.layout_no_wrap(label.clone(), font_bold(14.5), s.text)).size().x;
                        let cw = tw + 32.0;
                        if x + cw > row.right() {
                            break;
                        }
                        let chip = Rect::from_min_size(pos2(x, row.top() + 2.0), vec2(cw, 38.0));
                        if pill_btn(ui, chip, &label, 14.5, s.card, mix(s.card, s.primary, 0.16), s.text, 19.0, None, ("srch-album", *ai)).clicked() {
                            self.lib_tab = LibTab::Albums;
                            self.album_open = Some(*ai);
                            self.artist_open = None;
                            self.page = Page::Library;
                        }
                        x += cw + 8.0;
                    }
                    let (gap, _) = ui.allocate_exact_size(vec2(width, 10.0), Sense::hover());
                    let _ = gap;
                }
                // songs
                if !song_order.is_empty() {
                    let (hdr, _) = ui.allocate_exact_size(vec2(width, 34.0), Sense::hover());
                    text(ui.painter(), hdr.left_top() + vec2(4.0, 8.0), Align2::LEFT_TOP, &format!("Songs · {}", song_order.len()), font_semi(15.0), s.text_dim);
                    for (i, &si) in song_order.iter().enumerate() {
                        let (row_rect, _) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::hover());
                        let lead = crate::ui::library_page::RowLead::Cover(self.lib.songs[si].cover.clone());
                        self.draw_song_row(ui, row_rect, si, &song_order, i, lead, ("srchrow", i));
                    }
                    }
                // Trailing pad lets the last result scroll clear of the floating mini-player.
                ui.add_space(pad);
                });
        });
        let _ = (WHITE, Color32::TRANSPARENT);
    }
}
