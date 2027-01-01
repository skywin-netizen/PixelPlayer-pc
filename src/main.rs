#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod accounts;
mod app;
mod artists_db;
mod audio;
mod covers;
mod drm;
mod eq;
mod handoff;
mod hotkeys;
mod icons;
mod library;
mod lyrics;
mod model;
mod net;
mod palette;
mod theme;
mod ui;
mod web_login;
mod widgets;

use app::PixelPlayer;
use eframe::egui;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

fn main() -> eframe::Result<()> {
    // Optional CLI argument: a music folder to use (overrides the saved setting).
    let cli_folder: Option<PathBuf> = std::env::args()
        .skip(1)
        .find(|a| !a.starts_with("--"))
        .map(PathBuf::from)
        .filter(|p| p.is_dir());

    let icon = {
        let bytes = include_bytes!("../assets/pixelplayer.png");
        image::load_from_memory(bytes).ok().map(|img| {
            let rgba = img.to_rgba8();
            let (w, h) = (rgba.width(), rgba.height());
            egui::IconData {
                rgba: rgba.into_raw(),
                width: w,
                height: h,
            }
        })
    };

    // Single instance: close the running PixelPlayer (any previous version) first. Builds that
    // support the session handoff flush their playback state for us to resume below.
    handoff::take_over_previous();
    let handoff_flag = Arc::new(AtomicBool::new(false));

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("PixelPlayer")
        .with_inner_size([1140.0, 620.0])
        .with_min_inner_size([900.0, 560.0])
        .with_app_id("pixelplayer-pc");
    if let Some(icon) = icon {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    let flag_for_app = handoff_flag.clone();
    eframe::run_native(
        "PixelPlayer",
        options,
        Box::new(move |cc| {
            let mut inner = PixelPlayer::new(cc, cli_folder, flag_for_app);
            inner.media_rx = Some(hotkeys::start(cc.egui_ctx.clone()));
            handoff::start_handoff_watcher(handoff_flag.clone(), cc.egui_ctx.clone());
            Ok(Box::new(PixelPlayerApp { inner }))
        }),
    )
}

struct PixelPlayerApp {
    inner: PixelPlayer,
}

impl eframe::App for PixelPlayerApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let app = &mut self.inner;
        app.update_all(ctx);
        ui::draw(app, ctx);
        let now = ctx.input(|i| i.time);
        let busy = app.playing
            || app.scanning
            || app.scene.active()
            || app.home_animating(now)
            || !app.pending_full.is_empty()
            || !app.pending_thumb.is_empty()
            || app.toast.is_some()
            || app.welcome.connecting.is_some();
        if busy {
            ctx.request_repaint_after(Duration::from_millis(if app.playing { 33 } else { 80 }));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        hotkeys::stop();
        self.inner.settings.volume = self.inner.volume;
        self.inner.settings.playback_speed = self.inner.speed;
        self.inner.settings.save();
        self.inner.save_session();
    }
}
