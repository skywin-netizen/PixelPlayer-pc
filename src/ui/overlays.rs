// Overlays: song context menu, sort menu, settings modal, toast.

use crate::app::PixelPlayer;
use crate::icons::Icon;
use crate::theme::{alpha, error_color, mix, WHITE};
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Align2, Color32, Context, Id, Rect, Sense, Stroke};

pub fn draw(app: &mut PixelPlayer, ctx: &Context) {
    draw_song_menu(app, ctx);
    draw_sort_menu(app, ctx);
    draw_settings(app, ctx);
    draw_equalizer(app, ctx);
    draw_editor(app, ctx);
    draw_playlist_dialog(app, ctx);
    // First-run overlay sits above every page widget; the reset confirmation dialog stacks on
    // top of it.
    crate::ui::welcome::draw(app, ctx);
    draw_reset_confirm(app, ctx);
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
    // Cloud entries live in the stream cache and have no tags to edit; hide local-only actions.
    let mut items: Vec<(String, Icon, u8)> = vec![
        ("Play now".into(), Icon::Play, 0),
        (
            if fav { "Remove from favorites".into() } else { "Add to favorites".into() },
            if fav { Icon::HeartFilled } else { Icon::Heart },
            1,
        ),
    ];
    if !song.cloud {
        items.push(("Edit metadata".into(), Icon::Edit, 2));
        items.push(("Show in folder".into(), Icon::Folder, 3));
    } else if !song.path.ends_with(".pending") {
        items.push(("Show in folder".into(), Icon::Folder, 3));
    }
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
                    for (i, (label, icon, _)) in items.iter().enumerate() {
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
        match items.get(i).map(|it| it.2) {
            Some(0) => {
                let c = ctx.clone();
                app.play_from(&c, vec![m.0], 0);
            }
            Some(1) => app.toggle_favorite(&song),
            Some(2) => app.open_editor(m.0),
            Some(3) => reveal_in_folder(&song.path),
            _ => {}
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
    use crate::accounts::Provider;
    enum Act {
        Close,
        ChangeFolder,
        Rescan,
        OpenFolder,
        OpenEq,
        Reset,
        Connect(Provider),
        Disconnect(Provider),
    }
    let s = app.scheme;
    let screen = ctx.screen_rect();
    let mut acts: Vec<Act> = Vec::new();
    let connecting = app.welcome.connecting.as_ref().map(|(p, _)| *p);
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
            let ch = 604.0f32.min(screen.height() - 24.0);
            let card = Rect::from_center_size(bg_rect.center(), vec2(cw, ch));
            let _ = ui.interact(card, ui.id().with("settings-card"), Sense::click());
            soft_shadow(ui.painter(), card, 34.0, 54.0, 0.5, 22.0);
            ui.painter().rect_filled(card, 34.0, s.card);
            ui.painter().rect_stroke(card, 34.0, Stroke::new(1.0, alpha(s.text, 0.09)));

            let x = card.left() + 30.0;
            let r = card.right() - 30.0;
            let w = r - x;
            let mut y = card.top() + 22.0;

            text(ui.painter(), pos2(x, y), Align2::LEFT_TOP, "Settings", font_bold(27.0), s.text);
            let close_r = Rect::from_center_size(pos2(r - 18.0, y + 17.0), vec2(38.0, 38.0));
            if icon_btn(ui, close_r, Icon::Close, alpha(s.text, 0.08), alpha(s.text, 0.18), s.text, 20.0, 0.46, "set-close").clicked() {
                acts.push(Act::Close);
            }
            y += 44.0;

            // ── music folder ──
            text(ui.painter(), pos2(x, y), Align2::LEFT_TOP, "MUSIC FOLDER", font_semi(12.0), alpha(s.primary, 0.95));
            y += 19.0;
            let path_rect = Rect::from_min_size(pos2(x, y), vec2(w, 46.0));
            ui.painter().rect_filled(path_rect, 16.0, s.panel);
            let folder_text = app
                .settings
                .music_folder
                .clone()
                .unwrap_or_else(|| "No folder selected yet".into());
            fitted(ui, ui.painter(), pos2(path_rect.left() + 16.0, path_rect.center().y), Align2::LEFT_CENTER, w - 32.0, &folder_text, font_regular(14.0), s.text);
            y += 46.0 + 8.0;

            let has_folder = app.settings.music_folder.is_some();
            let b1 = Rect::from_min_size(pos2(x, y), vec2(164.0, 40.0));
            if pill_btn(ui, b1, "Change folder", 14.0, s.primary, mix(s.primary, WHITE, 0.15), s.on_primary, 20.0, Some((Icon::Folder, 0.42)), "set-change").clicked() {
                acts.push(Act::ChangeFolder);
            }
            let b2 = Rect::from_min_size(pos2(b1.right() + 8.0, y), vec2(108.0, 40.0));
            let rescan_fg = if has_folder { s.text } else { alpha(s.text_dim, 0.45) };
            if pill_btn(ui, b2, "Rescan", 14.0, s.card_hi, mix(s.card_hi, s.primary, 0.16), rescan_fg, 20.0, Some((Icon::Rescan, 0.42)), "set-rescan").clicked() && has_folder {
                acts.push(Act::Rescan);
            }
            let b3 = Rect::from_min_size(pos2(b2.right() + 8.0, y), vec2(132.0, 40.0));
            let open_fg = if has_folder { s.text } else { alpha(s.text_dim, 0.45) };
            if pill_btn(ui, b3, "Open folder", 14.0, s.card_hi, mix(s.card_hi, s.primary, 0.16), open_fg, 20.0, Some((Icon::Folder, 0.42)), "set-open").clicked() && has_folder {
                acts.push(Act::OpenFolder);
            }
            y += 40.0 + 7.0;

            let stats = if app.scanning {
                format!("{} tracks so far · scanning…", app.scan_found)
            } else {
                format!("{} tracks · {} albums · {} artists", app.lib.songs.len(), app.lib.albums.len(), app.lib.artists.len())
            };
            text(ui.painter(), pos2(x, y), Align2::LEFT_TOP, &stats, font_regular(13.5), s.text_dim);
            y += 24.0;
            ui.painter().line_segment([pos2(x, y), pos2(r, y)], Stroke::new(1.0, alpha(s.text, 0.08)));
            y += 11.0;

            // ── accounts: one tonal row per provider with Connect / Disconnect ──
            text(ui.painter(), pos2(x, y), Align2::LEFT_TOP, "ACCOUNTS", font_semi(12.0), alpha(s.primary, 0.95));
            y += 19.0;
            for provider in [Provider::Spotify, Provider::SoundCloud] {
                let tint = crate::ui::welcome::provider_color(provider);
                let row = Rect::from_min_size(pos2(x, y), vec2(w, 36.0));
                ui.painter().rect_filled(row, 18.0, mix(s.card_hi, tint, 0.10));
                ui.painter().rect_stroke(row, 18.0, Stroke::new(1.0, alpha(tint, 0.22)));
                let connected = app.accounts.is_connected(provider);
                let tex = match provider {
                    Provider::Spotify => app.brand_spotify.as_ref(),
                    Provider::SoundCloud => app.brand_soundcloud.as_ref(),
                };
                let mark_center = pos2(row.left() + 21.0, row.center().y);
                let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                match (provider, tex) {
                    (Provider::Spotify, Some(t)) => {
                        let rect = Rect::from_center_size(mark_center, vec2(21.0, 21.0));
                        ui.painter().image(t.id(), rect, uv, WHITE);
                    }
                    (Provider::SoundCloud, Some(t)) => {
                        let rect = Rect::from_center_size(mark_center, vec2(25.0, 25.0 * 230.0 / 512.0));
                        ui.painter().image(t.id(), rect, uv, WHITE);
                    }
                    (_, None) => {
                        ui.painter().circle_filled(mark_center, 10.5, tint);
                    }
                }
                text(ui.painter(), pos2(row.left() + 40.0, row.center().y), Align2::LEFT_CENTER, provider.label(), font_bold(14.0), s.text);

                let this_connecting = connecting == Some(provider);
                let other_connecting = connecting.is_some() && !this_connecting;
                let btn = Rect::from_min_size(pos2(row.right() - 4.0 - 102.0, row.top() + 4.0), vec2(102.0, 28.0));
                let (status, btn_label) = if this_connecting {
                    ("Finish signing in in the open window…".to_owned(), "Waiting…")
                } else if connected {
                    let name = app
                        .accounts
                        .link(provider)
                        .map(|l| l.user_name.trim().to_owned())
                        .unwrap_or_default();
                    let status = if name.is_empty() { "Connected".to_owned() } else { format!("Connected as {name}") };
                    (status, "Disconnect")
                } else {
                    ("Not connected".to_owned(), "Connect")
                };
                let stat_left = row.left() + 148.0;
                let stat_max = (btn.left() - 10.0 - stat_left).max(20.0);
                fitted(
                    ui,
                    ui.painter(),
                    pos2(btn.left() - 10.0, row.center().y),
                    Align2::RIGHT_CENTER,
                    stat_max,
                    &status,
                    font_regular(12.0),
                    if this_connecting { mix(s.text_dim, tint, 0.25) } else { alpha(s.text_dim, 0.85) },
                );
                let (bg, hov, fg, outline) = if this_connecting || other_connecting {
                    (mix(s.card_hi, tint, 0.08), mix(s.card_hi, tint, 0.08), alpha(s.text_dim, 0.55), alpha(tint, 0.18))
                } else if connected {
                    (mix(s.card_hi, tint, 0.22), mix(s.card_hi, tint, 0.34), mix(s.text, tint, 0.10), alpha(tint, 0.36))
                } else {
                    (mix(s.card_hi, tint, 0.16), mix(s.card_hi, tint, 0.28), mix(s.text, tint, 0.08), alpha(tint, 0.30))
                };
                if pill_btn(ui, btn, btn_label, 12.5, bg, hov, fg, 14.0, None, ("set-acct", provider.id())).clicked() && !this_connecting && !other_connecting {
                    if connected {
                        acts.push(Act::Disconnect(provider));
                    } else {
                        acts.push(Act::Connect(provider));
                    }
                }
                ui.painter().rect_stroke(btn, 14.0, Stroke::new(1.0, outline));
                y += 36.0 + 5.0;
            }
            y -= 5.0;
            y += 9.0;
            ui.painter().line_segment([pos2(x, y), pos2(r, y)], Stroke::new(1.0, alpha(s.text, 0.08)));
            y += 11.0;

            // ── volume ──
            text(ui.painter(), pos2(x, y), Align2::LEFT_TOP, "VOLUME", font_semi(12.0), alpha(s.primary, 0.95));
            y += 19.0;
            let vcy = y + 12.0;
            let vol_lbl = format!("{}%", (app.volume * 100.0).round() as i32);
            text(ui.painter(), pos2(r, vcy), Align2::RIGHT_CENTER, &vol_lbl, font_semi(14.5), s.text);
            if let Some(tex) = &app.vol_icon {
                crate::app::paint_vol_icon(ui.painter(), tex, pos2(x + 10.0, vcy), 21.5, s.text_dim);
            } else {
                crate::icons::draw(ui.painter(), Icon::Volume, Rect::from_center_size(pos2(x + 10.0, vcy), vec2(20.0, 20.0)), s.text_dim);
            }
            let vol_rect = Rect::from_min_size(pos2(x + 34.0, vcy - 11.0), vec2(w - 34.0 - 52.0, 22.0));
            if let Some(v) = slider(ui, vol_rect, app.volume, s.primary, alpha(s.text_dim, 0.35), "set-vol") {
                app.set_volume(v);
            }
            if ui.input(|i| i.pointer.any_released()) && (app.volume - app.settings.volume).abs() > 0.0005 {
                app.settings.volume = app.volume;
                app.settings.save();
            }
            y += 24.0 + 8.0;
            ui.painter().line_segment([pos2(x, y), pos2(r, y)], Stroke::new(1.0, alpha(s.text, 0.08)));
            y += 11.0;

            // ── equalizer ──
            let eq_btn = Rect::from_min_size(pos2(r - 166.0, y), vec2(166.0, 36.0));
            text(ui.painter(), pos2(x, y + 18.0), Align2::LEFT_CENTER, "EQUALIZER", font_semi(12.0), alpha(s.primary, 0.95));
            let eq_status = app.eq_status_text();
            let eq_txt_x = x + 96.0;
            fitted(ui, ui.painter(), pos2(eq_txt_x, y + 18.0), Align2::LEFT_CENTER, (eq_btn.left() - 12.0 - eq_txt_x).max(20.0), &eq_status, font_regular(13.0), s.text_dim);
            if pill_btn(ui, eq_btn, "Open equalizer", 14.0, s.card_hi, mix(s.card_hi, s.primary, 0.16), s.text, 18.0, Some((Icon::Equalizer, 0.42)), "set-eq").clicked() {
                acts.push(Act::OpenEq);
            }
            y += 36.0 + 8.0;
            ui.painter().line_segment([pos2(x, y), pos2(r, y)], Stroke::new(1.0, alpha(s.text, 0.08)));
            y += 11.0;

            // ── shortcuts (only when the window is tall enough to hold them) ──
            let foot_line_y = card.bottom() - 18.0 - 40.0 - 12.0;
            if foot_line_y - 6.0 - y >= 36.0 {
                text(ui.painter(), pos2(x, y), Align2::LEFT_TOP, "SHORTCUTS", font_semi(12.0), alpha(s.primary, 0.95));
                y += 19.0;
                let sc = "Space play / pause · ← / → seek 5 s · ↑ / ↓ volume · Ctrl + F search · Esc back / close";
                fitted(ui, ui.painter(), pos2(x, y), Align2::LEFT_TOP, w, sc, font_regular(12.5), s.text_dim);
            }

            // ── footer: reset (left), credit (middle), done (right) ──
            let fy = card.bottom() - 18.0 - 40.0;
            let reset_r = Rect::from_min_size(pos2(x, fy), vec2(170.0, 40.0));
            if pill_btn(ui, reset_r, "Reset to default", 13.5, mix(s.card_hi, s.error, 0.16), mix(s.card_hi, s.error, 0.28), mix(s.text, s.error, 0.35), 20.0, None, "set-reset").clicked() {
                acts.push(Act::Reset);
            }
            ui.painter().rect_stroke(reset_r, 20.0, Stroke::new(1.0, alpha(s.error, 0.32)));
            let done_r = Rect::from_min_size(pos2(r - 96.0, fy), vec2(96.0, 40.0));
            if pill_btn(ui, done_r, "Done", 14.5, s.primary, mix(s.primary, WHITE, 0.15), s.on_primary, 20.0, None, "set-done").clicked() {
                acts.push(Act::Close);
            }
            let credit_r = done_r.left() - 12.0;
            let credit_l = reset_r.right() + 10.0;
            fitted(
                ui,
                ui.painter(),
                pos2(credit_r, fy + 20.0),
                Align2::RIGHT_CENTER,
                (credit_r - credit_l).max(10.0),
                "PixelPlayer for PC · GPL-3.0-or-later",
                font_regular(12.0),
                alpha(s.text_dim, 0.7),
            );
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
            Act::OpenEq => {
                app.eq_open = true;
                app.settings_open = false;
            }
            Act::Reset => app.reset_confirm = true,
            Act::Connect(p) => app.connect_provider(p),
            Act::Disconnect(p) => app.disconnect_provider(p),
        }
    }
}

fn dB_text(db: f32) -> String {
    if db.abs() < 0.05 {
        "0".to_owned()
    } else if (db - db.round()).abs() < 0.05 {
        format!("{:+.0}", db)
    } else {
        format!("{:+.1}", db)
    }
}

/// Equalizer panel: on/off switch, preset chips, ten vertical band faders, preamp and reset.
fn draw_equalizer(app: &mut PixelPlayer, ctx: &Context) {
    if !app.eq_open {
        return;
    }
    enum EqAct {
        Close,
        Toggle,
        Preset(usize),
        Reset,
        SaveOpen,
        SaveCancel,
        SaveConfirm,
        ApplyUser(usize),
        DeleteUser(usize),
    }
    let s = app.scheme;
    let screen = ctx.screen_rect();
    let cw = 760.0f32.min(screen.width() - 40.0);
    let ch = 528.0f32.min(screen.height() - 28.0);
    let mut acts: Vec<EqAct> = Vec::new();
    egui::Area::new(Id::new("pp-equalizer"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (bg_rect, bg_resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(bg_rect, 0.0, Color32::from_rgba_unmultiplied(0, 0, 0, 150));
            if bg_resp.clicked() {
                acts.push(EqAct::Close);
            }
            let card = Rect::from_center_size(bg_rect.center(), vec2(cw, ch));
            let _ = ui.interact(card, ui.id().with("eq-card"), Sense::click());
            soft_shadow(ui.painter(), card, 34.0, 54.0, 0.5, 22.0);
            ui.painter().rect_filled(card, 34.0, s.card);
            ui.painter().rect_stroke(card, 34.0, Stroke::new(1.0, alpha(s.text, 0.09)));

            let x = card.left() + 32.0;
            let r = card.right() - 32.0;
            let w = r - x;
            let mut y = card.top() + 24.0;

            text(ui.painter(), pos2(x, y), Align2::LEFT_TOP, "Equalizer", font_bold(28.0), s.text);
            let enabled = app.settings.eq_enabled;
            let toggle_r = Rect::from_center_size(pos2(r - 42.0, y + 18.0), vec2(84.0, 38.0));
            let (tbg, thov, tfg, tlabel) = if enabled {
                (s.primary, mix(s.primary, WHITE, 0.15), s.on_primary, "On")
            } else {
                (s.card_hi, mix(s.card_hi, s.primary, 0.18), s.text_dim, "Off")
            };
            if pill_btn(ui, toggle_r, tlabel, 14.0, tbg, thov, tfg, 19.0, None, "eq-toggle").clicked() {
                acts.push(EqAct::Toggle);
            }
            let close_r = Rect::from_center_size(pos2(toggle_r.left() - 28.0, y + 18.0), vec2(38.0, 38.0));
            if icon_btn(ui, close_r, Icon::Close, alpha(s.text, 0.08), alpha(s.text, 0.18), s.text, 19.0, 0.42, "eq-close").clicked() {
                acts.push(EqAct::Close);
            }
            y += 52.0;

            // ── built-in presets ──
            text(ui.painter(), pos2(x, y), Align2::LEFT_TOP, "PRESETS", font_semi(12.5), alpha(s.primary, 0.95));
            y += 22.0;
            let mut cx = x;
            let mut chips_y = y;
            for (i, p) in crate::eq::PRESETS.iter().enumerate() {
                let tw = measure(ui, p.name, font_bold(13.5)).x;
                let chip_w = tw + 26.0;
                if cx + chip_w > r && cx > x {
                    cx = x;
                    chips_y += 38.0;
                }
                let chip = Rect::from_min_size(pos2(cx, chips_y), vec2(chip_w, 32.0));
                let active = app.settings.eq_preset == i as u8;
                let bg = if active { s.primary_c } else { s.card_hi };
                let hov = if active { mix(s.primary_c, s.primary, 0.16) } else { mix(s.card_hi, s.primary, 0.16) };
                let fg = if active { s.on_primary_c } else { s.text_dim };
                if pill_btn(ui, chip, p.name, 13.5, bg, hov, fg, 16.0, None, ("eq-preset", i)).clicked() {
                    acts.push(EqAct::Preset(i));
                }
                cx += chip_w + 8.0;
            }
            y = chips_y + 32.0 + 12.0;

            // ── user presets: label row with Save preset (and Delete when a user preset is active) ──
            text(ui.painter(), pos2(x, y), Align2::LEFT_TOP, "MY PRESETS", font_semi(12.5), alpha(s.primary, 0.95));
            let save_r = Rect::from_min_size(pos2(r - 132.0, y - 6.0), vec2(132.0, 30.0));
            if pill_btn(ui, save_r, "Save preset", 13.5, s.card_hi, mix(s.card_hi, s.primary, 0.16), s.text, 15.0, None, "eq-save-open").clicked() {
                acts.push(EqAct::SaveOpen);
            }
            if let Some(ui_idx) = app.eq_active_user() {
                let del_r = Rect::from_min_size(pos2(save_r.left() - 8.0 - 88.0, y - 6.0), vec2(88.0, 30.0));
                if pill_btn(ui, del_r, "Delete", 13.5, s.card_hi, mix(s.card_hi, s.primary, 0.16), s.text_dim, 15.0, None, "eq-user-delete").clicked() {
                    acts.push(EqAct::DeleteUser(ui_idx));
                }
            }
            y += 26.0;
            if app.eq_save_open {
                // inline name field: [name .......] [Cancel] [Save]
                let save_b = Rect::from_min_size(pos2(r - 84.0, y + 2.0), vec2(84.0, 36.0));
                let cancel_b = Rect::from_min_size(pos2(save_b.left() - 8.0 - 78.0, y + 2.0), vec2(78.0, 36.0));
                let field = Rect::from_min_size(pos2(x, y), vec2((cancel_b.left() - 10.0 - x).max(120.0), 40.0));
                edit_field(ui, field, &mut app.eq_save_name, "Preset name", &s, "eq-save-name");
                if pill_btn(ui, cancel_b, "Cancel", 13.5, s.card_hi, mix(s.card_hi, s.primary, 0.16), s.text_dim, 15.0, None, "eq-save-cancel").clicked() {
                    acts.push(EqAct::SaveCancel);
                }
                if pill_btn(ui, save_b, "Save", 13.5, s.primary, mix(s.primary, WHITE, 0.15), s.on_primary, 15.0, None, "eq-save-confirm").clicked()
                    || ui.input(|i| i.key_pressed(egui::Key::Enter))
                {
                    acts.push(EqAct::SaveConfirm);
                }
                y += 40.0 + 10.0;
            } else if app.settings.eq_user.is_empty() {
                text(ui.painter(), pos2(x, y + 14.0), Align2::LEFT_CENTER, "No saved presets yet — shape the bands and press Save preset.", font_regular(12.5), alpha(s.text_dim, 0.75));
                y += 28.0;
            } else {
                let user = app.settings.eq_user.clone();
                let mut ucx = x;
                let mut uy = y;
                for (i, p) in user.iter().enumerate() {
                    let tw = measure(ui, &p.name, font_bold(13.5)).x;
                    let chip_w = tw + 26.0;
                    if ucx + chip_w > r && ucx > x {
                        ucx = x;
                        uy += 38.0;
                    }
                    let chip = Rect::from_min_size(pos2(ucx, uy), vec2(chip_w, 32.0));
                    let active = app.settings.eq_preset == crate::eq::user_preset_code(i);
                    let bg = if active { s.primary_c } else { mix(s.card_hi, s.primary, 0.06) };
                    let hov = if active { mix(s.primary_c, s.primary, 0.16) } else { mix(s.card_hi, s.primary, 0.18) };
                    let fg = if active { s.on_primary_c } else { s.text };
                    if pill_btn(ui, chip, &p.name, 13.5, bg, hov, fg, 16.0, None, ("eq-user-preset", i)).clicked() {
                        acts.push(EqAct::ApplyUser(i));
                    }
                    if !active {
                        ui.painter().rect_stroke(chip, 16.0, Stroke::new(1.0_f32, alpha(s.primary, 0.28)));
                    }
                    ucx += chip_w + 8.0;
                }
                y = uy + 32.0 + 10.0;
            }

            // ── preamp + reset anchored to the bottom ──
            let preamp_y = card.bottom() - 22.0 - 38.0;
            let reset_r = Rect::from_min_size(pos2(r - 104.0, preamp_y), vec2(104.0, 38.0));
            if pill_btn(ui, reset_r, "Reset", 14.0, s.card_hi, mix(s.card_hi, s.primary, 0.16), s.text_dim, 19.0, None, "eq-reset").clicked() {
                acts.push(EqAct::Reset);
            }
            // ── ten band faders between presets and preamp ──
            let bands_bottom = preamp_y - 12.0;
            let col_w = w / crate::eq::BAND_COUNT as f32;
            let fader_top = y + 22.0;
            let fader_h = (bands_bottom - fader_top - 22.0).max(40.0);
            let fader_cy = fader_top + fader_h / 2.0;
            for band in 0..crate::eq::BAND_COUNT {
                let bcx = x + col_w * (band as f32 + 0.5);
                let db = app.settings.eq_bands[band];
                let fader = Rect::from_center_size(pos2(bcx, fader_cy), vec2((col_w - 18.0).max(18.0), fader_h));
                let (resp, drag) = vslider(ui, fader, db / crate::eq::MAX_DB, s.primary, alpha(s.text_dim, 0.28), ("eq-band", band));
                let mut shown = db;
                if let Some(v) = drag {
                    let nd = ((v * crate::eq::MAX_DB) * 2.0).round() / 2.0;
                    if (nd - db).abs() > 0.001 {
                        app.eq_set_band(band, nd);
                    }
                    shown = nd;
                } else if resp.double_clicked() && db.abs() > 0.001 {
                    app.eq_set_band(band, 0.0);
                    shown = 0.0;
                }
                let val_col = if shown.abs() < 0.05 { alpha(s.text_dim, 0.85) } else { s.primary };
                text(ui.painter(), pos2(bcx, y + 8.0), Align2::CENTER_CENTER, &dB_text(shown), font_semi(13.0), val_col);
                text(ui.painter(), pos2(bcx, bands_bottom - 8.0), Align2::CENTER_CENTER, crate::eq::LABELS[band], font_semi(12.5), s.text_dim);
            }

            // ── preamp row ──
            text(ui.painter(), pos2(x, preamp_y + 19.0), Align2::LEFT_CENTER, "PREAMP", font_semi(12.5), alpha(s.primary, 0.95));
            let pre_val_r = r - 104.0 - 12.0;
            let val_lbl = format!("{} dB", dB_text(app.settings.eq_preamp));
            text(ui.painter(), pos2(pre_val_r, preamp_y + 19.0), Align2::RIGHT_CENTER, &val_lbl, font_semi(13.5), s.text);
            let ps_x = x + 82.0;
            let ps_w = (pre_val_r - 58.0 - ps_x).max(60.0);
            let ps_rect = Rect::from_min_size(pos2(ps_x, preamp_y + 9.0), vec2(ps_w, 20.0));
            let frac = ((app.settings.eq_preamp / crate::eq::MAX_DB) + 1.0) / 2.0;
            if let Some(t) = slider(ui, ps_rect, frac, s.primary, alpha(s.text_dim, 0.32), "eq-preamp") {
                let nd = (((t * 2.0 - 1.0) * crate::eq::MAX_DB) * 2.0).round() / 2.0;
                if (nd - app.settings.eq_preamp).abs() > 0.001 {
                    app.eq_set_preamp(nd);
                }
            }
            if ui.input(|i| i.pointer.any_released()) {
                app.eq_save();
            }
        });
    for a in acts {
        match a {
            EqAct::Close => app.eq_open = false,
            EqAct::Toggle => app.toggle_eq_enabled(),
            EqAct::Preset(i) => {
                app.eq_set_preset(i);
                app.eq_save_open = false;
            }
            EqAct::Reset => {
                app.eq_set_preset(0);
                app.eq_save_open = false;
            }
            EqAct::SaveOpen => {
                app.eq_save_open = true;
                app.eq_save_name = app.eq_active_user().and_then(|i| app.settings.eq_user.get(i).map(|p| p.name.clone())).unwrap_or_default();
            }
            EqAct::SaveCancel => {
                app.eq_save_open = false;
                app.eq_save_name.clear();
            }
            EqAct::SaveConfirm => {
                let name = app.eq_save_name.clone();
                app.eq_save_user_preset(&name);
                app.eq_save_open = false;
                app.eq_save_name.clear();
            }
            EqAct::ApplyUser(i) => {
                app.eq_apply_user_preset(i);
                app.eq_save_open = false;
            }
            EqAct::DeleteUser(i) => {
                app.eq_delete_user_preset(i);
                app.eq_save_open = false;
            }
        }
    }
}

fn edit_field(
    ui: &mut egui::Ui,
    rect: Rect,
    value: &mut String,
    hint: &str,
    s: &crate::theme::Scheme,
    salt: &str,
) -> bool {
    ui.painter().rect_filled(rect, 14.0, s.panel);
    let edit_rect = rect.shrink2(vec2(14.0, 9.0));
    let edit = egui::TextEdit::singleline(value)
        .id(Id::new(("pp-edit", salt)))
        .frame(false)
        .font(font_regular(16.0))
        .text_color(s.text)
        .hint_text(egui::RichText::new(hint).color(alpha(s.text_dim, 0.55)).font(font_regular(16.0)))
        .margin(egui::Margin::same(0.0))
        .desired_width(edit_rect.width());
    let resp = ui.put(edit_rect, edit);
    ui.painter().rect_stroke(
        rect,
        14.0,
        Stroke::new(
            if resp.has_focus() { 1.6 } else { 1.0 },
            if resp.has_focus() { alpha(s.primary, 0.8) } else { alpha(s.text, 0.08) },
        ),
    );
    resp.changed()
}

/// Metadata editor modal: title, artist, album, album artist, track, year written into the file.
fn draw_editor(app: &mut PixelPlayer, ctx: &Context) {
    if app.editor.is_none() {
        return;
    }
    let s = app.scheme;
    let screen = ctx.screen_rect();
    let cw = 560.0f32.min(screen.width() - 40.0);
    let ch = 484.0f32.min(screen.height() - 24.0);
    let mut close = false;
    let mut save = false;
    let file_name = app
        .editor
        .as_ref()
        .map(|e| {
            std::path::Path::new(&e.path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&e.path)
                .to_owned()
        })
        .unwrap_or_default();
    egui::Area::new(Id::new("pp-editor"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (bg_rect, bg_resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(bg_rect, 0.0, Color32::from_rgba_unmultiplied(0, 0, 0, 150));
            if bg_resp.clicked() {
                close = true;
            }
            let card = Rect::from_center_size(bg_rect.center(), vec2(cw, ch));
            let _ = ui.interact(card, ui.id().with("edit-card"), Sense::click());
            soft_shadow(ui.painter(), card, 34.0, 54.0, 0.5, 22.0);
            ui.painter().rect_filled(card, 34.0, s.card);
            ui.painter().rect_stroke(card, 34.0, Stroke::new(1.0, alpha(s.text, 0.09)));

            let x = card.left() + 32.0;
            let r = card.right() - 32.0;
            let w = r - x;
            let mut y = card.top() + 22.0;

            text(ui.painter(), pos2(x, y), Align2::LEFT_TOP, "Edit metadata", font_bold(26.0), s.text);
            let close_r = Rect::from_center_size(pos2(r - 18.0, y + 16.0), vec2(38.0, 38.0));
            if icon_btn(ui, close_r, Icon::Close, alpha(s.text, 0.08), alpha(s.text, 0.18), s.text, 19.0, 0.42, "edit-close").clicked() {
                close = true;
            }
            y += 40.0;
            fitted(ui, ui.painter(), pos2(x, y), Align2::LEFT_TOP, w, &file_name, font_regular(12.5), alpha(s.text_dim, 0.8));
            y += 22.0;

            let Some(ed) = app.editor.as_mut() else { return };
            let lc = alpha(s.primary, 0.95);
            text(ui.painter(), pos2(x, y), Align2::LEFT_TOP, "TITLE", font_semi(11.5), lc);
            y += 16.0;
            edit_field(ui, Rect::from_min_size(pos2(x, y), vec2(w, 40.0)), &mut ed.title, "Song title", &s, "title");
            y += 40.0 + 8.0;
            text(ui.painter(), pos2(x, y), Align2::LEFT_TOP, "ARTIST", font_semi(11.5), lc);
            y += 16.0;
            edit_field(ui, Rect::from_min_size(pos2(x, y), vec2(w, 40.0)), &mut ed.artist, "Artist name", &s, "artist");
            y += 40.0 + 8.0;
            text(ui.painter(), pos2(x, y), Align2::LEFT_TOP, "ALBUM", font_semi(11.5), lc);
            y += 16.0;
            edit_field(ui, Rect::from_min_size(pos2(x, y), vec2(w, 40.0)), &mut ed.album, "Album name", &s, "album");
            y += 40.0 + 8.0;
            text(ui.painter(), pos2(x, y), Align2::LEFT_TOP, "ALBUM ARTIST", font_semi(11.5), lc);
            y += 16.0;
            edit_field(ui, Rect::from_min_size(pos2(x, y), vec2(w, 40.0)), &mut ed.album_artist, "Album artist", &s, "albumartist");
            y += 40.0 + 8.0;
            let col_w = (w - 12.0) / 2.0;
            text(ui.painter(), pos2(x, y), Align2::LEFT_TOP, "TRACK", font_semi(11.5), lc);
            text(ui.painter(), pos2(x + col_w + 12.0, y), Align2::LEFT_TOP, "YEAR", font_semi(11.5), lc);
            y += 16.0;
            edit_field(ui, Rect::from_min_size(pos2(x, y), vec2(col_w, 40.0)), &mut ed.track, "1", &s, "track");
            edit_field(ui, Rect::from_min_size(pos2(x + col_w + 12.0, y), vec2(col_w, 40.0)), &mut ed.year, "2024", &s, "year");

            // footer: error on the left, Cancel + Save on the right
            let fy = card.bottom() - 20.0 - 42.0;
            let save_r = Rect::from_min_size(pos2(r - 116.0, fy), vec2(116.0, 42.0));
            let cancel_r = Rect::from_min_size(pos2(save_r.left() - 10.0 - 104.0, fy), vec2(104.0, 42.0));
            if let Some(err) = &ed.error {
                fitted(ui, ui.painter(), pos2(x, fy + 21.0), Align2::LEFT_CENTER, (cancel_r.left() - 12.0 - x).max(20.0), err, font_regular(13.0), error_color(&s));
            } else {
                let hint_txt = "Written into the audio file · Enter saves";
                fitted(ui, ui.painter(), pos2(x, fy + 21.0), Align2::LEFT_CENTER, (cancel_r.left() - 12.0 - x).max(20.0), hint_txt, font_regular(12.5), alpha(s.text_dim, 0.75));
            }
            if pill_btn(ui, cancel_r, "Cancel", 14.5, s.card_hi, mix(s.card_hi, s.primary, 0.16), s.text, 21.0, None, "edit-cancel").clicked() {
                close = true;
            }
            if pill_btn(ui, save_r, "Save", 14.5, s.primary, mix(s.primary, WHITE, 0.15), s.on_primary, 21.0, None, "edit-save").clicked() {
                save = true;
            }
            if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                save = true;
            }
        });
    if save {
        app.save_editor(ctx);
    } else if close {
        app.editor = None;
    }
}

/// "New playlist" / "Add tracks" modal: title, visibility, and a picker of liked SoundCloud songs.
/// Actual writes run on a worker thread through the hidden WebView; this only gathers input.
fn draw_playlist_dialog(app: &mut PixelPlayer, ctx: &Context) {
    use crate::app::PlaylistDialogMode;
    use crate::accounts::Provider;
    if app.playlist_dialog.is_none() {
        return;
    }
    let s = app.scheme;
    let screen = ctx.screen_rect();
    let likes: Vec<crate::accounts::RemoteTrack> = app.cloud(Provider::SoundCloud).likes.clone();
    let is_new = matches!(
        app.playlist_dialog.as_ref().map(|d| &d.mode),
        Some(PlaylistDialogMode::New)
    );
    let cw = 560.0f32.min(screen.width() - 40.0);
    let ch = (if is_new { 560.0f32 } else { 520.0f32 }).min(screen.height() - 24.0);
    let mut close = false;
    let mut submit = false;
    egui::Area::new(Id::new("pp-playlist-dialog"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (bg_rect, bg_resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(bg_rect, 0.0, Color32::from_rgba_unmultiplied(0, 0, 0, 150));
            if bg_resp.clicked() {
                close = true;
            }
            let card = Rect::from_center_size(bg_rect.center(), vec2(cw, ch));
            let _ = ui.interact(card, ui.id().with("pl-card"), Sense::click());
            soft_shadow(ui.painter(), card, 34.0, 54.0, 0.5, 22.0);
            ui.painter().rect_filled(card, 34.0, s.card);
            ui.painter().rect_stroke(card, 34.0, Stroke::new(1.0, alpha(s.text, 0.09)));

            let x = card.left() + 32.0;
            let r = card.right() - 32.0;
            let w = r - x;
            let mut y = card.top() + 22.0;

            let heading = if is_new { "New playlist" } else { "Add tracks" };
            text(ui.painter(), pos2(x, y), Align2::LEFT_TOP, heading, font_bold(26.0), s.text);
            let close_r = Rect::from_center_size(pos2(r - 18.0, y + 16.0), vec2(38.0, 38.0));
            if icon_btn(ui, close_r, Icon::Close, alpha(s.text, 0.08), alpha(s.text, 0.18), s.text, 19.0, 0.42, "pl-close").clicked() {
                close = true;
            }
            y += 40.0;

            let Some(dlg) = app.playlist_dialog.as_mut() else { return };
            let sub = match &dlg.mode {
                PlaylistDialogMode::New => "Created on your SoundCloud account".to_owned(),
                PlaylistDialogMode::AddTo { playlist } => format!("Add liked songs to “{}”", playlist.name),
            };
            fitted(ui, ui.painter(), pos2(x, y), Align2::LEFT_TOP, w, &sub, font_regular(12.5), alpha(s.text_dim, 0.85));
            y += 22.0;
            let lc = alpha(s.primary, 0.95);

            if is_new {
                text(ui.painter(), pos2(x, y), Align2::LEFT_TOP, "TITLE", font_semi(11.5), lc);
                y += 16.0;
                edit_field(ui, Rect::from_min_size(pos2(x, y), vec2(w, 40.0)), &mut dlg.title, "Playlist title", &s, "pl-title");
                if dlg.title.is_empty() && !dlg.busy {
                    ui.memory_mut(|m| m.request_focus(Id::new(("pp-edit", "pl-title"))));
                }
                y += 40.0 + 10.0;
                text(ui.painter(), pos2(x, y), Align2::LEFT_TOP, "VISIBILITY", font_semi(11.5), lc);
                let priv_r = Rect::from_min_size(pos2(x, y + 18.0), vec2(104.0, 38.0));
                let pub_r = Rect::from_min_size(pos2(priv_r.right() + 10.0, y + 18.0), vec2(104.0, 38.0));
                if pill_btn(
                    ui, priv_r, "Private", 14.0,
                    if !dlg.public { s.primary } else { s.card_hi },
                    mix(if !dlg.public { s.primary } else { s.card_hi }, s.primary, 0.15),
                    if !dlg.public { s.on_primary } else { s.text },
                    19.0, None, "pl-private",
                ).clicked() {
                    dlg.public = false;
                }
                if pill_btn(
                    ui, pub_r, "Public", 14.0,
                    if dlg.public { s.primary } else { s.card_hi },
                    mix(if dlg.public { s.primary } else { s.card_hi }, s.primary, 0.15),
                    if dlg.public { s.on_primary } else { s.text },
                    19.0, None, "pl-public",
                ).clicked() {
                    dlg.public = true;
                }
                fitted(
                    ui, ui.painter(),
                    pos2(pub_r.right() + 12.0, pub_r.center().y), Align2::LEFT_CENTER,
                    (r - pub_r.right() - 14.0).max(40.0),
                    if dlg.public { "Shows on your SoundCloud profile" } else { "Only you can see it" },
                    font_regular(12.0), alpha(s.text_dim, 0.85),
                );
                y += 18.0 + 38.0 + 14.0;
            }

            text(ui.painter(), pos2(x, y), Align2::LEFT_TOP, "LIKED SONGS", font_semi(11.5), lc);
            text(
                ui.painter(), pos2(r, y), Align2::RIGHT_TOP,
                &format!("{} selected", dlg.selected.len()),
                font_regular(11.5), alpha(s.text_dim, 0.9),
            );
            y += 18.0;
            let footer_y = card.bottom() - 20.0 - 42.0;
            let picker = Rect::from_min_max(pos2(x, y), pos2(r, (footer_y - 14.0).max(y + 60.0)));
            ui.painter().rect_filled(picker, 18.0, s.panel);
            if likes.is_empty() {
                text(ui.painter(), picker.center(), Align2::CENTER_CENTER, "No liked songs on SoundCloud yet", font_regular(14.0), s.text_dim);
            } else {
                let pad = 8.0;
                let row_h = 42.0;
                let inner_w = (picker.width() - 2.0 * pad).max(40.0);
                ui.allocate_new_ui(egui::UiBuilder::new().max_rect(picker.shrink(pad)), |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("pl-picker")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.set_width(inner_w);
                            ui.spacing_mut().item_spacing.y = 4.0;
                            for t in &likes {
                                let (row, resp) = ui.allocate_exact_size(vec2(inner_w, row_h), Sense::click());
                                let ticked = dlg.selected.iter().any(|id| id == &t.id);
                                let t_hover = hover_t(ui, &resp);
                                let row_bg = if ticked { mix(s.card, s.primary, 0.20) } else { s.card };
                                ui.painter().rect_filled(row, 12.0, mix(row_bg, s.card_hi, t_hover * 0.6));
                                let box_r = Rect::from_center_size(pos2(row.left() + 20.0, row.center().y), vec2(20.0, 20.0));
                                if ticked {
                                    ui.painter().circle_filled(box_r.center(), 10.0, s.primary);
                                    crate::icons::draw(ui.painter(), Icon::Check, box_r.shrink(4.0), s.on_primary);
                                } else {
                                    ui.painter().circle_stroke(box_r.center(), 9.0, Stroke::new(1.4, alpha(s.text_dim, 0.8)));
                                }
                                let title = if t.title.trim().is_empty() { "Unknown Title" } else { t.title.as_str() };
                                let artist = if t.artist.trim().is_empty() { "Unknown Artist" } else { t.artist.as_str() };
                                let dur = time_fmt(t.duration_ms as f64 / 1000.0);
                                let dur_w = 48.0;
                                fitted(ui, ui.painter(), pos2(row.right() - 12.0, row.center().y), Align2::RIGHT_CENTER, dur_w, &dur, font_regular(13.0), s.text_dim);
                                let tx = box_r.right() + 12.0;
                                let maxw = (row.right() - 12.0 - dur_w - 8.0 - tx).max(40.0);
                                fitted(ui, ui.painter(), pos2(tx, row.center().y - 8.0), Align2::LEFT_CENTER, maxw, title, font_semi(14.5), s.text);
                                fitted(ui, ui.painter(), pos2(tx, row.center().y + 10.0), Align2::LEFT_CENTER, maxw, artist, font_regular(12.0), s.text_dim);
                                if resp.clicked() {
                                    if ticked {
                                        dlg.selected.retain(|id| id != &t.id);
                                    } else {
                                        dlg.selected.push(t.id.clone());
                                    }
                                }
                                if resp.hovered() {
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                }
                            }
                        });
                });
            }

            // footer: error/hint on the left, Cancel + primary action on the right
            let fy = footer_y;
            let primary_label = if dlg.busy {
                if is_new { "Creating…" } else { "Adding…" }
            } else if is_new {
                "Create playlist"
            } else {
                "Add selected"
            };
            let primary_w = 150.0;
            let ok_r = Rect::from_min_size(pos2(r - primary_w, fy), vec2(primary_w, 42.0));
            let cancel_r = Rect::from_min_size(pos2(ok_r.left() - 10.0 - 104.0, fy), vec2(104.0, 42.0));
            if let Some(err) = &dlg.error {
                fitted(ui, ui.painter(), pos2(x, fy + 21.0), Align2::LEFT_CENTER, (cancel_r.left() - 12.0 - x).max(20.0), err, font_regular(13.0), error_color(&s));
            } else {
                let hint = if is_new { "Sent to SoundCloud · Enter creates" } else { "Adds songs after the existing tracks" };
                fitted(ui, ui.painter(), pos2(x, fy + 21.0), Align2::LEFT_CENTER, (cancel_r.left() - 12.0 - x).max(20.0), hint, font_regular(12.5), alpha(s.text_dim, 0.75));
            }
            if pill_btn(ui, cancel_r, "Cancel", 14.5, s.card_hi, mix(s.card_hi, s.primary, 0.16), s.text, 21.0, None, "pl-cancel").clicked() && !dlg.busy {
                close = true;
            }
            if pill_btn(ui, ok_r, primary_label, 14.5, s.primary, mix(s.primary, WHITE, 0.15), s.on_primary, 21.0, None, "pl-submit").clicked() && !dlg.busy {
                submit = true;
            }
            if is_new && !dlg.busy && !dlg.title.trim().is_empty() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                submit = true;
            }
            if !dlg.busy && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                close = true;
            }
        });
    let busy = app.playlist_dialog.as_ref().is_some_and(|d| d.busy);
    if submit && !busy {
        app.submit_playlist_dialog(ctx);
    } else if close && !busy {
        app.playlist_dialog = None;
    }
}

/// Confirmation dialog for "Reset to default": destructive red action, Cancel on the left.
fn draw_reset_confirm(app: &mut PixelPlayer, ctx: &Context) {
    if !app.reset_confirm {
        return;
    }
    let s = app.scheme;
    let screen = ctx.screen_rect();
    let cw = 468.0f32.min(screen.width() - 40.0);
    let ch = 268.0f32;
    let mut cancel = false;
    let mut confirm = false;
    egui::Area::new(Id::new("pp-reset-confirm"))
        .order(egui::Order::Tooltip)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (bg_rect, bg_resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(bg_rect, 0.0, Color32::from_rgba_unmultiplied(0, 0, 0, 150));
            if bg_resp.clicked() {
                cancel = true;
            }
            let card = Rect::from_center_size(bg_rect.center(), vec2(cw, ch));
            let _ = ui.interact(card, ui.id().with("reset-card"), Sense::click());
            soft_shadow(ui.painter(), card, 32.0, 54.0, 0.55, 22.0);
            ui.painter().rect_filled(card, 32.0, s.card);
            ui.painter().rect_stroke(card, 32.0, Stroke::new(1.0, alpha(s.error, 0.22)));

            let x = card.left() + 30.0;
            let r = card.right() - 30.0;
            let w = r - x;
            let mut y = card.top() + 26.0;

            // warning badge: tinted rounded square with the close glyph reused as an alert dot
            let badge = Rect::from_min_size(pos2(x, y), vec2(40.0, 40.0));
            ui.painter().rect_filled(badge, 13.0, mix(s.card, s.error, 0.22));
            ui.painter().rect_stroke(badge, 13.0, Stroke::new(1.0, alpha(s.error, 0.38)));
            text(ui.painter(), badge.center(), Align2::CENTER_CENTER, "!", font_black(22.0), s.error);

            text(ui.painter(), pos2(x + 52.0, y + 2.0), Align2::LEFT_TOP, "Reset to default?", font_bold(23.0), s.text);
            text(
                ui.painter(),
                pos2(x + 52.0, y + 30.0),
                Align2::LEFT_TOP,
                "This cannot be undone.",
                font_regular(13.0),
                alpha(s.text_dim, 0.85),
            );
            y += 58.0;

            wrapped(
                ui.painter(),
                pos2(x, y),
                w,
                "Your settings, favorites, library cache, saved session and linked Spotify / SoundCloud accounts will be erased. Your audio files on disk are not touched, and the welcome screen will appear again.",
                font_regular(14.0),
                mix(s.text, s.text_dim, 0.35),
            );

            let fy = card.bottom() - 24.0 - 42.0;
            let reset_r = Rect::from_min_size(pos2(r - 124.0, fy), vec2(124.0, 42.0));
            let cancel_r = Rect::from_min_size(pos2(reset_r.left() - 10.0 - 104.0, fy), vec2(104.0, 42.0));
            if pill_btn(ui, cancel_r, "Cancel", 14.5, s.card_hi, mix(s.card_hi, s.text, 0.08), s.text, 21.0, None, "reset-cancel").clicked() {
                cancel = true;
            }
            if pill_btn(ui, reset_r, "Reset", 14.5, s.error, mix(s.error, WHITE, 0.16), s.on_error, 21.0, None, "reset-confirm").clicked() {
                confirm = true;
            }
        });
    if confirm {
        app.reset_confirm = false;
        app.reset_to_default(ctx);
        app.toast("Everything reset to default".to_owned());
    } else if cancel {
        app.reset_confirm = false;
    }
}

fn draw_toast(app: &mut PixelPlayer, ctx: &Context) {
    let Some(t) = &app.toast else { return };
    let s = app.scheme;
    let msg = t.text.clone();
    let font = font_semi(14.5);
    let pad_x = 22.0;
    let max_outer = (ctx.screen_rect().width() - 48.0).min(640.0).max(120.0);
    let max_inner = (max_outer - pad_x * 2.0).max(60.0);
    let galley = ctx.fonts(|f| f.layout(msg.clone(), font.clone(), s.text, max_inner));
    // Sit above the mini-player when it is visible, otherwise near the bottom edge.
    let offset_y = if app.mini_reserve > 0.0 {
        -(app.mini_reserve + 8.0)
    } else {
        -28.0
    };
    egui::Area::new(Id::new("pp-toast"))
        .order(egui::Order::Tooltip)
        .anchor(Align2::CENTER_BOTTOM, [0.0, offset_y])
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(s.card_hi2)
                .rounding(22.0)
                .inner_margin(egui::Margin::symmetric(pad_x, 11.0))
                .shadow(egui::epaint::Shadow {
                    offset: vec2(0.0, 6.0),
                    blur: 24.0,
                    spread: 0.0,
                    color: Color32::from_black_alpha(120),
                })
                .show(ui, |ui| {
                    ui.set_max_width(max_inner);
                    ui.label(galley);
                });
        });
}
