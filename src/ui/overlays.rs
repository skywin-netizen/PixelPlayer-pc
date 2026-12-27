// Overlays: song context menu, sort menu, settings modal, toast.

use crate::app::PixelPlayer;
use crate::icons::Icon;
use crate::theme::{alpha, mix, WHITE};
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Align2, Color32, Context, Id, Rect, Sense, Stroke};

pub fn draw(app: &mut PixelPlayer, ctx: &Context) {
    draw_song_menu(app, ctx);
    draw_sort_menu(app, ctx);
    draw_settings(app, ctx);
    draw_toast(app, ctx);
}

pub fn reveal_in_folder(path: &str) {
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer").arg("/select,").arg(path).spawn();
    }
    #[cfg(not(windows))]
    {
        if let Some(parent) = std::path::Path::new(path).parent() {
            let _ = std::process::Command::new("xdg-open").arg(parent).spawn();
        }
    }
}

fn draw_song_menu(app: &mut PixelPlayer, ctx: &Context) {
    let Some(m) = app.menu.as_ref().map(|m| (m.song, m.x, m.y)) else { return };
    let s = app.scheme;
    let Some(song) = app.lib.songs.get(m.0).cloned() else {
        app.menu = None;
        return;
    };
    let fav = app.is_favorite(&song);
    let items: Vec<(String, Icon)> = vec![
        ("Play now".into(), Icon::Play),
        (
            if fav { "Remove from favorites".into() } else { "Add to favorites".into() },
            if fav { Icon::HeartFilled } else { Icon::Heart },
        ),
        ("Show in folder".into(), Icon::Folder),
    ];
    let w = 236.0;
    let item_h = 42.0;
    let pad = 8.0;
    let h = item_h * items.len() as f32 + pad * 2.0;
    let screen = ctx.screen_rect();
    let mut x = m.1;
    let mut y = m.2;
    if x + w > screen.right() - 8.0 {
        x = screen.right() - 8.0 - w;
    }
    if y + h > screen.bottom() - 8.0 {
        y = (m.2 - 320.0).max(8.0);
    }
    let mut clicked: Option<usize> = None;
    let area = egui::Area::new(Id::new("pp-song-menu"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos2(x, y))
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(s.card_hi2)
                .rounding(22.0)
                .inner_margin(egui::Margin::same(pad))
                .shadow(egui::epaint::Shadow {
                    offset: vec2(0.0, 8.0),
                    blur: 28.0,
                    spread: 0.0,
                    color: Color32::from_black_alpha(130),
                })
                .show(ui, |ui| {
                    let (rect, _) = ui.allocate_exact_size(vec2(w - pad * 2.0, item_h * items.len() as f32), Sense::hover());
                    for (i, (label, icon)) in items.iter().enumerate() {
                        let r = Rect::from_min_size(pos2(rect.left(), rect.top() + i as f32 * item_h), vec2(rect.width(), item_h));
                        let resp = ui.interact(r, ui.id().with(("mi", i)), Sense::click());
                        let t = hover_t(ui, &resp);
                        if t > 0.01 {
                            ui.painter().rect_filled(r, 14.0, alpha(s.text, 0.10 * t));
                        }
                        crate::icons::draw(
                            ui.painter(),
                            *icon,
                            Rect::from_center_size(pos2(r.left() + 24.0, r.center().y), vec2(18.0, 18.0)),
                            s.text_dim,
                        );
                        text(ui.painter(), pos2(r.left() + 44.0, r.center().y), Align2::LEFT_CENTER, label, font_semi(14.5), s.text);
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if resp.clicked() {
                            clicked = Some(i);
                        }
                    }
                });
        });
    let rect = area.response.rect;
    if let Some(i) = clicked {
        match i {
            0 => {
                let c = ctx.clone();
                app.play_from(&c, vec![m.0], 0);
            }
            1 => app.toggle_favorite(&song),
            _ => reveal_in_folder(&song.path),
        }
        app.menu = None;
        return;
    }
    if ctx.input(|i| i.pointer.any_pressed()) {
        if let Some(p) = ctx.input(|i| i.pointer.interact_pos()) {
            if !rect.contains(p) {
                app.menu = None;
            }
        }
    }
}

fn draw_sort_menu(app: &mut PixelPlayer, ctx: &Context) {
    if !app.sort_menu {
        return;
    }
    let Some(anchor) = app.sort_rect else {
        app.sort_menu = false;
        return;
    };
    let s = app.scheme;
    let items = ["Title", "Artist", "Album", "Duration"];
    let w = anchor.width().max(190.0);
    let item_h = 40.0;
    let pad = 8.0;
    let h = item_h * items.len() as f32 + pad * 2.0;
    let screen = ctx.screen_rect();
    let mut x = anchor.left();
    if x + w > screen.right() - 8.0 {
        x = screen.right() - 8.0 - w;
    }
    let y = (anchor.bottom() + 6.0).min(screen.bottom() - h - 8.0);
    let mut clicked: Option<u8> = None;
    let area = egui::Area::new(Id::new("pp-sort-menu"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos2(x, y))
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(s.card_hi2)
                .rounding(22.0)
                .inner_margin(egui::Margin::same(pad))
                .shadow(egui::epaint::Shadow {
                    offset: vec2(0.0, 8.0),
                    blur: 28.0,
                    spread: 0.0,
                    color: Color32::from_black_alpha(130),
                })
                .show(ui, |ui| {
                    let (rect, _) = ui.allocate_exact_size(vec2(w - pad * 2.0, item_h * items.len() as f32), Sense::hover());
                    for (i, label) in items.iter().enumerate() {
                        let r = Rect::from_min_size(pos2(rect.left(), rect.top() + i as f32 * item_h), vec2(rect.width(), item_h));
                        let resp = ui.interact(r, ui.id().with(("si", i)), Sense::click());
                        let t = hover_t(ui, &resp);
                        if t > 0.01 {
                            ui.painter().rect_filled(r, 14.0, alpha(s.text, 0.10 * t));
                        }
                        let active = app.settings.sort == i as u8;
                        text(ui.painter(), pos2(r.left() + 18.0, r.center().y), Align2::LEFT_CENTER, label, font_semi(14.5), if active { s.primary } else { s.text });
                        if active {
                            crate::icons::draw(ui.painter(), Icon::Check, Rect::from_center_size(pos2(r.right() - 24.0, r.center().y), vec2(18.0, 18.0)), s.primary);
                        }
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if resp.clicked() {
                            clicked = Some(i as u8);
                        }
                    }
                });
        });
    let rect = area.response.rect;
    if let Some(i) = clicked {
        app.settings.sort = i;
        app.settings.save();
        app.sort_menu = false;
        return;
    }
    if ctx.input(|i| i.pointer.any_pressed()) {
        if let Some(p) = ctx.input(|i| i.pointer.interact_pos()) {
            if !rect.contains(p) && !anchor.contains(p) {
                app.sort_menu = false;
            }
        }
    }
}

fn draw_settings(app: &mut PixelPlayer, ctx: &Context) {
    if !app.settings_open {
        return;
    }
    enum Act {
        Close,
        ChangeFolder,
        Rescan,
        OpenFolder,
    }
    let s = app.scheme;
    let screen = ctx.screen_rect();
    let mut acts: Vec<Act> = Vec::new();
    egui::Area::new(Id::new("pp-settings"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (bg_rect, bg_resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(bg_rect, 0.0, Color32::from_rgba_unmultiplied(0, 0, 0, 150));
            if bg_resp.clicked() {
                acts.push(Act::Close);
            }
            let cw = 640.0f32.min(screen.width() - 40.0);
            let ch = 580.0f32.min(screen.height() - 32.0);
            let card = Rect::from_center_size(bg_rect.center(), vec2(cw, ch));
            // swallow clicks on the card background
            let _ = ui.interact(card, ui.id().with("settings-card"), Sense::click());
            soft_shadow(ui.painter(), card, 34.0, 54.0, 0.5, 22.0);
            ui.painter().rect_filled(card, 34.0, s.card);
            ui.painter().rect_stroke(card, 34.0, Stroke::new(1.0, alpha(s.text, 0.09)));

            let x = card.left() + 32.0;
            let r = card.right() - 32.0;
            let w = r - x;
            let mut y = card.top() + 28.0;

            text(ui.painter(), pos2(x, y), Align2::LEFT_TOP, "Settings", font_bold(28.0), s.text);
            let close_r = Rect::from_center_size(pos2(r - 20.0, y + 18.0), vec2(40.0, 40.0));
            if icon_btn(ui, close_r, Icon::Close, alpha(s.text, 0.08), alpha(s.text, 0.18), s.text, 20.0, 0.46, "set-close").clicked() {
                acts.push(Act::Close);
            }
            y += 58.0;

            // ── music folder ──
            text(ui.painter(), pos2(x, y), Align2::LEFT_TOP, "MUSIC FOLDER", font_semi(12.5), alpha(s.primary, 0.95));
            y += 24.0;
            let path_rect = Rect::from_min_size(pos2(x, y), vec2(w, 56.0));
            ui.painter().rect_filled(path_rect, 18.0, s.panel);
            let folder_text = app
                .settings
                .music_folder
                .clone()
                .unwrap_or_else(|| "No folder selected yet".into());
            fitted(ui, ui.painter(), pos2(path_rect.left() + 18.0, path_rect.center().y), Align2::LEFT_CENTER, w - 36.0, &folder_text, font_regular(14.5), s.text);
            y += 56.0 + 12.0;

            let has_folder = app.settings.music_folder.is_some();
            let b1 = Rect::from_min_size(pos2(x, y), vec2(176.0, 46.0));
            if pill_btn(ui, b1, "Change folder", font_semi(15.0), s.primary, mix(s.primary, WHITE, 0.15), s.on_primary, 23.0, Some((Icon::Folder, 0.42)), "set-change").clicked() {
                acts.push(Act::ChangeFolder);
            }
            let b2 = Rect::from_min_size(pos2(b1.right() + 10.0, y), vec2(122.0, 46.0));
            let rescan_fg = if has_folder { s.text } else { alpha(s.text_dim, 0.45) };
            if pill_btn(ui, b2, "Rescan", font_semi(15.0), s.card_hi, mix(s.card_hi, s.primary, 0.16), rescan_fg, 23.0, Some((Icon::Rescan, 0.42)), "set-rescan").clicked() && has_folder {
                acts.push(Act::Rescan);
            }
            let b3 = Rect::from_min_size(pos2(b2.right() + 10.0, y), vec2(148.0, 46.0));
            let open_fg = if has_folder { s.text } else { alpha(s.text_dim, 0.45) };
            if pill_btn(ui, b3, "Open folder", font_semi(15.0), s.card_hi, mix(s.card_hi, s.primary, 0.16), open_fg, 23.0, Some((Icon::Folder, 0.42)), "set-open").clicked() && has_folder {
                acts.push(Act::OpenFolder);
            }
            y += 46.0 + 16.0;

            let stats = if app.scanning {
                format!("{} tracks so far · scanning…", app.scan_found)
            } else {
                format!("{} tracks · {} albums · {} artists", app.lib.songs.len(), app.lib.albums.len(), app.lib.artists.len())
            };
            text(ui.painter(), pos2(x, y), Align2::LEFT_TOP, &stats, font_regular(14.5), s.text_dim);
            y += 34.0;
            ui.painter().line_segment([pos2(x, y), pos2(r, y)], Stroke::new(1.0, alpha(s.text, 0.08)));
            y += 20.0;

            // ── volume ──
            text(ui.painter(), pos2(x, y), Align2::LEFT_TOP, "VOLUME", font_semi(12.5), alpha(s.primary, 0.95));
            y += 26.0;
            let vol_lbl = format!("{}%", (app.volume * 100.0).round() as i32);
            text(ui.painter(), pos2(r, y + 3.0), Align2::RIGHT_TOP, &vol_lbl, font_semi(15.0), s.text);
            crate::icons::draw(ui.painter(), Icon::Volume, Rect::from_center_size(pos2(x + 10.0, y + 14.0), vec2(20.0, 20.0)), s.text_dim);
            let vol_rect = Rect::from_min_size(pos2(x + 34.0, y + 3.0), vec2(w - 34.0 - 16.0, 22.0));
            if let Some(v) = slider(ui, vol_rect, app.volume, s.primary, alpha(s.text_dim, 0.35), "set-vol") {
                app.set_volume(v);
            }
            if ui.input(|i| i.pointer.any_released()) && (app.volume - app.settings.volume).abs() > 0.0005 {
                app.settings.volume = app.volume;
                app.settings.save();
            }
            y += 22.0 + 22.0;
            ui.painter().line_segment([pos2(x, y), pos2(r, y)], Stroke::new(1.0, alpha(s.text, 0.08)));
            y += 20.0;

            // ── shortcuts ──
            text(ui.painter(), pos2(x, y), Align2::LEFT_TOP, "SHORTCUTS", font_semi(12.5), alpha(s.primary, 0.95));
            y += 24.0;
            let sc = "Space — play / pause        ← / → — seek 5 s        ↑ / ↓ — volume\nCtrl + F — search        Esc — back / close";
            let sc_rect = wrapped(ui.painter(), pos2(x, y), w, sc, font_regular(14.0), s.text_dim);
            let _ = sc_rect;

            // ── footer ──
            let fy = card.bottom() - 46.0;
            text(
                ui.painter(),
                pos2(x, fy),
                Align2::LEFT_CENTER,
                "PixelPlayer for PC · design ported from PixelPlayer (GPL-3.0)",
                font_regular(12.5),
                alpha(s.text_dim, 0.8),
            );
            let done_r = Rect::from_min_size(pos2(r - 104.0, fy - 20.0), vec2(104.0, 40.0));
            if pill_btn(ui, done_r, "Done", font_semi(15.0), s.primary, mix(s.primary, WHITE, 0.15), s.on_primary, 20.0, None, "set-done").clicked() {
                acts.push(Act::Close);
            }
        });
    for a in acts {
        match a {
            Act::Close => app.settings_open = false,
            Act::ChangeFolder => {
                let c = ctx.clone();
                app.pick_folder(&c);
            }
            Act::Rescan => {
                let c = ctx.clone();
                app.start_scan(&c);
            }
            Act::OpenFolder => {
                if let Some(f) = &app.settings.music_folder {
                    #[cfg(windows)]
                    let _ = std::process::Command::new("explorer").arg(f).spawn();
                    #[cfg(not(windows))]
                    let _ = std::process::Command::new("xdg-open").arg(f).spawn();
                }
            }
        }
    }
}

fn draw_toast(app: &mut PixelPlayer, ctx: &Context) {
    let Some(t) = &app.toast else { return };
    let s = app.scheme;
    let msg = t.text.clone();
    let font = font_semi(14.5);
    let tw = ctx.fonts(|f| f.layout_no_wrap(msg.clone(), font.clone(), s.text)).size().x;
    let w = (tw + 44.0).min(ctx.screen_rect().width() - 40.0);
    egui::Area::new(Id::new("pp-toast"))
        .order(egui::Order::Tooltip)
        .anchor(Align2::CENTER_BOTTOM, [0.0, -124.0])
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(s.card_hi2)
                .rounding(22.0)
                .inner_margin(egui::Margin::symmetric(22.0, 11.0))
                .shadow(egui::epaint::Shadow {
                    offset: vec2(0.0, 6.0),
                    blur: 24.0,
                    spread: 0.0,
                    color: Color32::from_black_alpha(120),
                })
                .show(ui, |ui| {
                    ui.set_max_width(w);
                    let _ = ui.label(egui::RichText::new(msg).font(font).color(s.text));
                });
        });
}
