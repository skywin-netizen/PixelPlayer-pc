// Search: one pill field, live results split into Song / Album / Playlist / Artist tiles,
// favorites when empty.

use crate::accounts::{Provider, RemotePlaylist, RemoteTrack, RemoteUser};
use crate::app::{LibTab, Page, PixelPlayer, SearchSection};
use crate::icons::Icon;
use crate::theme::{alpha, error_color, mix, WHITE};
use crate::ui::library_page::ROW_H;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Align2, Color32, Rect, Sense, Ui};

const TILE_H: f32 = 78.0;
const TILE_GAP: f32 = 12.0;

impl PixelPlayer {
    pub fn draw_search(&mut self, ui: &mut Ui, rect: Rect) {
        let s = self.scheme;
        // Album / playlist / artist detail opened from Search stays on Search: the panel replaces
        // the results in place and its Back button returns to them.
        if self.open_cloud_playlist.is_some() {
            let title_rect = text(ui.painter(), rect.left_top(), Align2::LEFT_TOP, "Search", font_black(50.0), s.primary);
            let y = title_rect.bottom() + 14.0;
            self.draw_cloud_playlist_detail(ui, rect, y);
            return;
        }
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
                Provider::SoundCloud => "Songs, albums, playlists, artists — or SoundCloud…",
                Provider::Spotify => "Songs, albums, playlists, artists — or Spotify…",
            },
            None => "Songs, albums, playlists, artists…",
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
            if self.search_query.trim().is_empty() {
                self.search_section = SearchSection::Songs;
            }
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
        let clear_r = if self.search_query.is_empty() {
            None
        } else {
            Some(Rect::from_center_size(pos2(field.right() - 12.0 - 18.0, field.center().y), vec2(36.0, 36.0)))
        };
        let mut cleared = false;
        if let Some(clear_r) = clear_r {
            if icon_btn(ui, clear_r, Icon::Close, alpha(s.text, 0.10), alpha(s.text, 0.20), s.text, 18.0, 0.46, "search-clear").clicked() {
                self.search_query.clear();
                self.search_last_query.clear();
                self.search_changed_at = self.frame_time;
                self.search_dirty = true;
                self.search_focus = true;
                self.search_section = SearchSection::Songs;
                cleared = true;
            }
        }
        // Clicking any empty part of the pill focuses the edit; the clear button is excluded.
        if !cleared && !edit_resp.has_focus() {
            let click_pos = ui.input(|i| {
                if i.pointer.primary_clicked() {
                    i.pointer.interact_pos().filter(|p| field.contains(*p))
                } else {
                    None
                }
            });
            if let Some(pos) = click_pos {
                if !clear_r.is_some_and(|r| r.contains(pos)) {
                    edit_resp.request_focus();
                }
            }
        }

        let list = Rect::from_min_max(pos2(rect.left(), field.bottom() + 16.0), rect.max);
        let q = self.search_query.trim().to_lowercase();

        if q.is_empty() {
            self.search_section = SearchSection::Songs;
            // Favorites
            let favs: Vec<usize> = (0..self.lib.songs.len())
                .filter(|&i| !self.lib.songs[i].cloud && self.favorites.contains(&self.lib.songs[i].path))
                .collect();
            // No "Favorites" heading (even when a cloud account is linked): favourites and the hint
            // sit directly under the search field.
            let rows = list;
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
                    "Type a song, album, playlist or artist — or tap the heart on any track to keep it here.",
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
        let remote_ok = cloud_provider.is_some() && self.search_remote.provider == cloud_provider;
        let remote_tracks: Vec<RemoteTrack> = if remote_ok { self.search_remote.tracks.clone() } else { Vec::new() };
        let remote_albums: Vec<RemotePlaylist> = if remote_ok { self.search_remote.albums.clone() } else { Vec::new() };
        let remote_playlists: Vec<RemotePlaylist> = if remote_ok { self.search_remote.playlists.clone() } else { Vec::new() };
        let remote_artists: Vec<RemoteUser> = if remote_ok { self.search_remote.artists.clone() } else { Vec::new() };
        let remote_loading = remote_ok && self.search_remote.loading;
        let remote_error = if remote_ok { self.search_remote.error.clone() } else { None };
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

        let counts = [
            remote_tracks.len() + song_order.len(),
            remote_albums.len() + album_hits.len(),
            remote_playlists.len(),
            remote_artists.len() + artist_hits.len(),
        ];
        let total = counts.iter().sum::<usize>();
        if total == 0 {
            let c = list.center() - vec2(0.0, 20.0);
            if remote_loading {
                text(ui.painter(), c - vec2(0.0, 26.0), Align2::CENTER_CENTER, "Searching…", font_semi(20.0), s.text);
                if let Some(p) = cloud_provider {
                    text(ui.painter(), c + vec2(0.0, 4.0), Align2::CENTER_CENTER, &format!("Looking for “{}” on {} and in your folder", q_raw, p.label()), font_regular(14.5), s.text_dim);
                }
                return;
            }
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

        // Section tiles: Song / Album / Playlist / Artist with live counts, right under the field.
        // Any provider supports all four sections on SoundCloud; Spotify's tracks/albums/artists
        // search works without extra scopes, playlists may come back empty and show an empty tile.
        let tiles_w = list.width().min(980.0);
        let tile_w = ((tiles_w - TILE_GAP * 3.0) / 4.0).max(150.0);
        let mut tile_clicked: Option<SearchSection> = None;
        let specs: [(SearchSection, &str, &str, Icon); 4] = [
            (SearchSection::Songs, "Songs", "song", Icon::Play),
            (SearchSection::Albums, "Albums", "album", Icon::Library),
            (SearchSection::Playlists, "Playlists", "playlist", Icon::Folder),
            (SearchSection::Artists, "Artists", "artist", Icon::Equalizer),
        ];
        for (i, (section, label, unit, icon)) in specs.iter().enumerate() {
            let r = Rect::from_min_size(pos2(list.left() + i as f32 * (tile_w + TILE_GAP), list.top()), vec2(tile_w, TILE_H));
            let active = self.search_section == *section;
            let resp = ui.interact(r, ui.id().with(("search-tile", *section as u8)), Sense::click());
            let t = hover_t(ui, &resp);
            let fill = if active {
                mix(s.card, s.primary, 0.26)
            } else {
                rgba_mix_local(s.card, mix(s.card, s.primary, 0.14), t)
            };
            ui.painter().rect_filled(r, 24.0, fill);
            if active {
                ui.painter().rect_stroke(r, 24.0, eframe::egui::Stroke::new(1.4, alpha(s.primary, 0.7)));
            }
            let circle = Rect::from_center_size(pos2(r.left() + 14.0 + 24.0, r.center().y), vec2(48.0, 48.0));
            ui.painter().circle_filled(circle.center(), 24.0, alpha(s.bg, if active { 0.55 } else { 0.36 }));
            crate::icons::draw(ui.painter(), *icon, circle.shrink(14.0), if active { s.primary } else { s.text_dim });
            let text_x = circle.right() + 14.0;
            let text_max = (r.right() - 12.0 - text_x).max(40.0);
            fitted(ui, ui.painter(), pos2(text_x, r.center().y - 11.0), Align2::LEFT_CENTER, text_max, label, font_semi(16.5), if active { s.text } else { s.text_dim });
            let n = counts[i];
            let sub = if n == 1 { format!("{n} {unit}") } else { format!("{n} {unit}s") };
            fitted(ui, ui.painter(), pos2(text_x, r.center().y + 12.0), Align2::LEFT_CENTER, text_max, &sub, font_regular(13.5), if active { s.primary } else { alpha(s.text_dim, 0.85) });
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if resp.clicked() {
                tile_clicked = Some(*section);
            }
        }
        if let Some(sec) = tile_clicked {
            self.search_section = sec;
        }

        // Status line under the tiles (refresh spinner / provider error).
        let mut content_top = list.top() + TILE_H + 14.0;
        if let Some(p) = cloud_provider {
            let status = if let Some(e) = &remote_error {
                Some((format!("{}: {}", p.label(), e), error_color(&s)))
            } else if remote_loading {
                Some((format!("Searching {}…", p.label()), s.text_dim))
            } else {
                None
            };
            if let Some((msg, color)) = status {
                fitted(ui, ui.painter(), pos2(list.left() + 4.0, content_top + 10.0), Align2::LEFT_CENTER, list.width() - 8.0, &msg, font_regular(14.0), color);
                content_top += 26.0;
            }
        }
        let content = Rect::from_min_max(pos2(list.left(), content_top), list.max);
        let width = list.width() - 8.0;
        let pad = self.mini_reserve;
        let section = self.search_section;
        ui.allocate_new_ui(egui::UiBuilder::new().max_rect(content), |ui| {
            egui::ScrollArea::vertical()
                .id_salt(("search-results", section as u8))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.set_width(width);
                    match section {
                        SearchSection::Songs => {
                            let mut shown = 0usize;
                            // Cloud results (SoundCloud / Spotify), same results as the provider's own search.
                            if let Some(p) = cloud_provider {
                                let header = if remote_loading && remote_tracks.is_empty() {
                                    format!("Searching {}…", p.label())
                                } else {
                                    format!("{} · {}", p.label(), remote_tracks.len())
                                };
                                let (hdr, _) = ui.allocate_exact_size(vec2(width, 34.0), Sense::hover());
                                text(ui.painter(), hdr.left_top() + vec2(4.0, 8.0), Align2::LEFT_TOP, &header, font_semi(15.0), s.text_dim);
                                for (i, tr) in remote_tracks.iter().enumerate() {
                                    let (row_rect, _) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::hover());
                                    self.draw_remote_track_row(ui, row_rect, tr, &remote_tracks, i, ("srchremote", i));
                                }
                                if !remote_tracks.is_empty() {
                                    let (gap, _) = ui.allocate_exact_size(vec2(width, 12.0), Sense::hover());
                                    let _ = gap;
                                    shown += remote_tracks.len();
                                }
                            }
                            // local songs
                            if !song_order.is_empty() {
                                let (hdr, _) = ui.allocate_exact_size(vec2(width, 34.0), Sense::hover());
                                let label = if cloud_provider.is_some() {
                                    format!("In your folder · {}", song_order.len())
                                } else {
                                    format!("Songs · {}", song_order.len())
                                };
                                text(ui.painter(), hdr.left_top() + vec2(4.0, 8.0), Align2::LEFT_TOP, &label, font_semi(15.0), s.text_dim);
                                for (i, &si) in song_order.iter().enumerate() {
                                    let (row_rect, _) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::hover());
                                    let lead = crate::ui::library_page::RowLead::Cover(self.lib.songs[si].cover.clone());
                                    self.draw_song_row(ui, row_rect, si, &song_order, i, lead, ("srchrow", i));
                                }
                                shown += song_order.len();
                            }
                            if shown == 0 && !remote_loading {
                                let c = content_rect_center(ui, width);
                                text(ui.painter(), c, Align2::CENTER_CENTER, &format!("No songs match “{}”", q_raw), font_regular(15.5), s.text_dim);
                            }
                        }
                        SearchSection::Albums => {
                            let mut shown = 0usize;
                            if let Some(p) = cloud_provider {
                                if !remote_albums.is_empty() {
                                    let (hdr, _) = ui.allocate_exact_size(vec2(width, 34.0), Sense::hover());
                                    fitted(ui, ui.painter(), pos2(hdr.left() + 4.0, hdr.center().y), Align2::LEFT_CENTER, width - 8.0, &format!("Albums on {} · {}", p.label(), remote_albums.len()), font_semi(15.0), s.text_dim);
                                    self.draw_cloud_playlist_grid_rows(ui, width, p, &remote_albums);
                                    shown += remote_albums.len();
                                    let (gap, _) = ui.allocate_exact_size(vec2(width, 14.0), Sense::hover());
                                    let _ = gap;
                                } else if remote_loading {
                                    let (hdr, _) = ui.allocate_exact_size(vec2(width, 34.0), Sense::hover());
                                    fitted(ui, ui.painter(), pos2(hdr.left() + 4.0, hdr.center().y), Align2::LEFT_CENTER, width - 8.0, &format!("Searching {} albums…", p.label()), font_semi(15.0), s.text_dim);
                                }
                            }
                            // local album chips
                            if !album_hits.is_empty() {
                                let (hdr, _) = ui.allocate_exact_size(vec2(width, 34.0), Sense::hover());
                                let label = if cloud_provider.is_some() { format!("Albums in your folder · {}", album_hits.len()) } else { format!("Albums · {}", album_hits.len()) };
                                text(ui.painter(), hdr.left_top() + vec2(4.0, 8.0), Align2::LEFT_TOP, &label, font_semi(15.0), s.text_dim);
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
                                shown += album_hits.len();
                            }
                            if shown == 0 && !remote_loading {
                                let c = content_rect_center(ui, width);
                                text(ui.painter(), c, Align2::CENTER_CENTER, &format!("No albums match “{}”", q_raw), font_regular(15.5), s.text_dim);
                            }
                        }
                        SearchSection::Playlists => {
                            if let Some(p) = cloud_provider {
                                if !remote_playlists.is_empty() {
                                    let (hdr, _) = ui.allocate_exact_size(vec2(width, 34.0), Sense::hover());
                                    fitted(ui, ui.painter(), pos2(hdr.left() + 4.0, hdr.center().y), Align2::LEFT_CENTER, width - 8.0, &format!("Playlists on {} · {}", p.label(), remote_playlists.len()), font_semi(15.0), s.text_dim);
                                    self.draw_cloud_playlist_grid_rows(ui, width, p, &remote_playlists);
                                } else if remote_loading {
                                    let (hdr, _) = ui.allocate_exact_size(vec2(width, 34.0), Sense::hover());
                                    fitted(ui, ui.painter(), pos2(hdr.left() + 4.0, hdr.center().y), Align2::LEFT_CENTER, width - 8.0, &format!("Searching {} playlists…", p.label()), font_semi(15.0), s.text_dim);
                                } else {
                                    let c = content_rect_center(ui, width);
                                    text(ui.painter(), c, Align2::CENTER_CENTER, &format!("No playlists match “{}” on {}", q_raw, p.label()), font_regular(15.5), s.text_dim);
                                }
                            } else {
                                let c = content_rect_center(ui, width);
                                text(ui.painter(), c, Align2::CENTER_CENTER, "Connect SoundCloud or Spotify to search playlists", font_regular(15.5), s.text_dim);
                            }
                        }
                        SearchSection::Artists => {
                            let mut shown = 0usize;
                            if let Some(p) = cloud_provider {
                                if !remote_artists.is_empty() {
                                    let (hdr, _) = ui.allocate_exact_size(vec2(width, 34.0), Sense::hover());
                                    fitted(ui, ui.painter(), pos2(hdr.left() + 4.0, hdr.center().y), Align2::LEFT_CENTER, width - 8.0, &format!("Artists on {} · {}", p.label(), remote_artists.len()), font_semi(15.0), s.text_dim);
                                    for (i, u) in remote_artists.iter().enumerate() {
                                        let (row_rect, _) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::hover());
                                        self.draw_remote_artist_row(ui, row_rect, u, ("srchartist", i));
                                    }
                                    shown += remote_artists.len();
                                    let (gap, _) = ui.allocate_exact_size(vec2(width, 12.0), Sense::hover());
                                    let _ = gap;
                                } else if remote_loading {
                                    let (hdr, _) = ui.allocate_exact_size(vec2(width, 34.0), Sense::hover());
                                    fitted(ui, ui.painter(), pos2(hdr.left() + 4.0, hdr.center().y), Align2::LEFT_CENTER, width - 8.0, &format!("Searching {} artists…", p.label()), font_semi(15.0), s.text_dim);
                                }
                            }
                            // local artist chips
                            if !artist_hits.is_empty() {
                                let (hdr, _) = ui.allocate_exact_size(vec2(width, 34.0), Sense::hover());
                                let label = if cloud_provider.is_some() { format!("Artists in your folder · {}", artist_hits.len()) } else { format!("Artists · {}", artist_hits.len()) };
                                text(ui.painter(), hdr.left_top() + vec2(4.0, 8.0), Align2::LEFT_TOP, &label, font_semi(15.0), s.text_dim);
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
                                shown += artist_hits.len();
                            }
                            if shown == 0 && !remote_loading {
                                let c = content_rect_center(ui, width);
                                text(ui.painter(), c, Align2::CENTER_CENTER, &format!("No artists match “{}”", q_raw), font_regular(15.5), s.text_dim);
                            }
                        }
                    }
                    // Trailing pad lets the last result scroll clear of the floating mini-player.
                    ui.add_space(pad);
                });
        });
        let _ = (WHITE, Color32::TRANSPARENT);
    }
}

fn rgba_mix_local(a: Color32, b: Color32, t: f32) -> Color32 {
    mix(a, b, t.clamp(0.0, 1.0))
}

/// Rough centre of the visible results area, used for per-section empty messages.
fn content_rect_center(ui: &Ui, width: f32) -> eframe::egui::Pos2 {
    let top = ui.cursor().top();
    let bottom = ui.max_rect().bottom();
    pos2(ui.max_rect().left() + width * 0.5, top + ((bottom - top) * 0.38).max(40.0))
}
