// Desktop top bar: brand, centred nav pills, settings.

use crate::app::{Page, PixelPlayer};
use crate::covers::paint_cover;
use crate::icons::Icon;
use crate::theme::{alpha, mix, BLACK, WHITE};
use crate::widgets::*;
use eframe::egui::{pos2, vec2, Align2, Color32, Rect, Ui};

pub fn draw(app: &mut PixelPlayer, ui: &mut Ui, rect: Rect) {
    let s = app.scheme;
    // brand
    let logo_rect = Rect::from_center_size(pos2(rect.left() + 20.0, rect.center().y), vec2(40.0, 40.0));
    if let Some(logo) = &app.logo {
        paint_cover(ui.painter(), logo, logo_rect, 12.0, WHITE);
    }
    text(
        ui.painter(),
        pos2(rect.left() + 54.0, rect.center().y),
        Align2::LEFT_CENTER,
        "PixelPlayer",
        font_bold(21.0),
        s.text,
    );

    // centre nav
    let tabs = [
        (Page::Home, "Home", Icon::Home),
        (Page::Search, "Search", Icon::Search),
        (Page::Library, "Library", Icon::Library),
    ];
    let tab_w = 132.0;
    let gap = 6.0;
    let total = tab_w * 3.0 + gap * 2.0 + 12.0;
    let nav_rect = Rect::from_center_size(pos2(rect.center().x, rect.center().y), vec2(total, 56.0));
    soft_shadow(ui.painter(), nav_rect, 28.0, 18.0, 0.25, 6.0);
    ui.painter().rect_filled(nav_rect, 28.0, s.card);
    let painter = ui.painter().clone();
    for (i, (page, label, icon)) in tabs.iter().enumerate() {
        let r = Rect::from_min_size(
            nav_rect.min + vec2(6.0 + i as f32 * (tab_w + gap), 6.0),
            vec2(tab_w, 44.0),
        );
        let active = app.page == *page;
        let (bg, hover_bg, fg) = if active {
            (s.primary_c, mix(s.primary_c, s.primary, 0.16), s.on_primary_c)
        } else {
            (Color32::TRANSPARENT, alpha(s.text, 0.10), s.text_dim)
        };
        // hover text brightening for inactive tabs
        let resp = {
            let resp = ui.interact(r, ui.id().with(("nav", i)), eframe::egui::Sense::click());
            let t = hover_t(ui, &resp);
            let p = &painter;
            if bg.a() > 0 {
                p.rect_filled(r, 22.0, rgba_mix(bg, hover_bg, t));
            } else if t > 0.01 {
                p.rect_filled(r, 22.0, Color32::from_rgba_unmultiplied(255, 255, 255, (20.0 * t) as u8));
            }
            let icon_side = 20.0;
            let g = p.layout_no_wrap((*label).to_owned(), font_semi(15.0), if t > 0.01 { rgba_mix(fg, s.text, t) } else { fg });
            let total = g.size().x + icon_side + 9.0;
            let sx = r.center().x - total / 2.0;
            let irect = Rect::from_center_size(pos2(sx + icon_side / 2.0, r.center().y), vec2(icon_side, icon_side));
            crate::icons::draw(p, *icon, irect, if t > 0.01 { rgba_mix(fg, s.text, t) } else { fg });
            p.galley(pos2(sx + icon_side + 9.0, r.center().y - g.size().y / 2.0), g, Color32::PLACEHOLDER);
            if resp.hovered() {
                ui.ctx().set_cursor_icon(eframe::egui::CursorIcon::PointingHand);
            }
            resp
        };
        if resp.clicked() {
            if app.page == Page::Library && *page == Page::Library {
                app.album_open = None;
                app.artist_open = None;
            }
            app.page = *page;
            app.menu = None;
            app.sort_menu = false;
        }
    }

    // right: scan status + settings
    let gear_rect = Rect::from_center_size(pos2(rect.right() - 24.0, rect.center().y), vec2(48.0, 48.0));
    if app.scanning {
        let label = format!("Scanning… {}", app.scan_found);
        let g = ui.fonts(|f| f.layout_no_wrap(label.clone(), font_semi(13.0), s.primary));
        let pill = Rect::from_min_size(
            pos2(gear_rect.left() - 14.0 - g.size().x - 28.0, rect.center().y - 17.0),
            vec2(g.size().x + 28.0, 34.0),
        );
        ui.painter().rect_filled(pill, 17.0, s.card);
        draw_galley(ui.painter(), pill.center(), Align2::CENTER_CENTER, g);
    }
    let resp = icon_btn(
        ui,
        gear_rect,
        Icon::Gear,
        s.card_hi,
        mix(s.card_hi, s.primary, 0.20),
        s.primary,
        24.0,
        0.56,
        "top-gear",
    );
    if resp.clicked() {
        app.settings_open = !app.settings_open;
    }
    let _ = BLACK;
}
