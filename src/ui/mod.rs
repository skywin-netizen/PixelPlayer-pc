// Root drawing: chrome, page dispatch, overlays.

pub mod home;
pub mod library_page;
pub mod lyrics_page;
pub mod mini;
pub mod now_playing;
pub mod overlays;
pub mod search;
pub mod topbar;
pub mod welcome;

use crate::app::{Page, PixelPlayer};
use crate::covers::paint_cover_id;
use crate::theme::{self, mix};
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Align2, Color32, Context, Rect, Ui};

pub fn draw(app: &mut PixelPlayer, ctx: &Context) {
    let page = app.page;
    let scheme = app.scheme;
    let bg = match page {
        Page::Home | Page::Search => scheme.bg,
        Page::Library => scheme.lib_bg,
        Page::NowPlaying => scheme.np_bg,
        Page::Lyrics => scheme.bg,
    };
    egui::CentralPanel::default()
        .frame(egui::Frame::none().fill(bg))
        .show(ctx, |ui| {
            let full = ui.max_rect();
            if page != Page::Lyrics {
                gradient_rect(
                    ui.painter(),
                    full,
                    mix(bg, scheme.primary, 0.055),
                    mix(bg, theme::BLACK, 0.32),
                );
            }
            let w = full.width();
            let h = full.height();
            let pad = ((w - 1240.0) / 2.0).max(32.0);
            let topbar = Rect::from_min_max(pos2(pad, 16.0), pos2(w - pad, 74.0));
            let chrome = matches!(page, Page::Home | Page::Search | Page::Library);
            let show_mini = chrome && app.now.is_some();
            let mini_w = (w - 64.0).min(920.0);
            let mini_rect = Rect::from_min_size(pos2((w - mini_w) / 2.0, h - 22.0 - 84.0), vec2(mini_w, 84.0));
            let content_bottom = h - 20.0;
            app.mini_reserve = if show_mini { 110.0 } else { 0.0 };
            let content = Rect::from_min_max(pos2(pad, topbar.bottom() + 10.0), pos2(w - pad, content_bottom));

            match page {
                Page::Home => {
                    topbar::draw(app, ui, topbar);
                    app.draw_home(ui, content);
                }
                Page::Search => {
                    topbar::draw(app, ui, topbar);
                    app.draw_search(ui, content);
                }
                Page::Library => {
                    topbar::draw(app, ui, topbar);
                    app.draw_library(ui, content);
                }
                Page::NowPlaying => app.draw_now_playing(ui, full),
                Page::Lyrics => app.draw_lyrics(ui, full, bg),
            }
            if show_mini {
                app.draw_mini(ui, mini_rect);
            }
        });
    overlays::draw(app, ctx);
}

/// Small round album thumb with a graceful fallback (primary-tinted tile + note icon).
pub fn cover_or_placeholder(
    app: &mut PixelPlayer,
    ui: &Ui,
    rect: Rect,
    cover: &Option<String>,
    rounding: f32,
) {
    if let Some(tex) = app.cover_tex(cover) {
        paint_cover_id(ui.painter(), tex, rect, rounding, Color32::WHITE);
        let _ = ui;
    } else {
        let s = app.scheme;
        crate::covers::paint_placeholder(ui.painter(), rect, rounding, s.card_hi, s.primary_c, s.np_bg, 0.0);
    }
}

pub fn _use(_: Align2) {}

#[cfg(test)]
mod headless_tests {
    use super::*;
    use crate::app::{EditorState, MenuState};

    fn run_frame(ctx: &Context, app: &mut PixelPlayer, w: f32, h: f32, time: f64) {
        let mut raw = egui::RawInput::default();
        raw.screen_rect = Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(w, h)));
        raw.time = Some(time);
        let _ = ctx.run(raw, |ctx| draw(app, ctx));
    }

    #[test]
    fn every_overlay_draws_without_panicking() {
        let ctx = Context::default();
        let mut app = PixelPlayer::headless(&ctx);
        app.lib.songs.push(crate::model::Song {
            path: "C:/music/nowhere/test - track.mp3".into(),
            title: "Test Track".into(),
            artist: "Unknown Artist".into(),
            album: "Unknown Album".into(),
            ..Default::default()
        });
        app.lib.rebuild();
        app.now = Some(0);
        for (w, h) in [(1140.0, 620.0), (900.0, 560.0)] {
            let mut t = 0.0;
            for page in [Page::Home, Page::Search, Page::Library, Page::NowPlaying, Page::Lyrics] {
                app.page = page;
                t += 0.05;
                run_frame(&ctx, &mut app, w, h, t);
            }
            app.page = Page::Library;
            app.menu = Some(MenuState { song: 0, x: 300.0, y: 200.0 });
            run_frame(&ctx, &mut app, w, h, t + 1.0);
            app.menu = None;
            app.settings_open = true;
            run_frame(&ctx, &mut app, w, h, t + 1.1);
            app.settings_open = false;
            app.eq_open = true;
            run_frame(&ctx, &mut app, w, h, t + 1.2);
            app.eq_open = false;
            app.page = Page::NowPlaying;
            app.eq_open = true;
            run_frame(&ctx, &mut app, w, h, t + 1.3);
            app.eq_open = false;
            app.editor = Some(EditorState {
                path: "C:/music/nowhere/test - track.mp3".into(),
                title: "Test Track".into(),
                artist: String::new(),
                album: String::new(),
                album_artist: String::new(),
                track: "1".into(),
                year: "2024".into(),
                error: Some("Example error text".into()),
            });
            run_frame(&ctx, &mut app, w, h, t + 1.4);
            app.editor = None;
        }
    }

    #[test]
    fn onboarding_gate_and_reset_to_default() {
        let ctx = Context::default();
        let mut app = PixelPlayer::headless(&ctx);
        assert!(app.welcome_due(), "fresh state needs the welcome flow");
        app.finish_onboarding();
        assert!(!app.welcome_due(), "finishing onboarding closes it for good");

        // Dirty every surface reset_to_default must clear.
        app.volume = 0.3;
        app.speed = 1.3;
        app.synced = false;
        app.settings.music_folder = Some("C:/music".into());
        app.settings.eq_enabled = true;
        app.settings.eq_preset = 3;
        app.settings.favorites.push("x".into());
        app.settings.onboarding_done = true;
        app.favorites.insert("x".into());
        app.shuffle = true;
        app.repeat = 2;
        app.lib.songs.push(crate::model::Song {
            title: "T".into(),
            path: "C:/music/t.mp3".into(),
            ..Default::default()
        });
        app.lib.rebuild();
        app.now = Some(0);
        app.queue = vec![0];
        app.playing = true;
        app.settings_open = true;
        app.eq_open = true;
        app.page = Page::Library;

        app.reset_to_default(&ctx);
        assert!(app.welcome_due(), "reset brings the welcome back");
        assert_eq!(app.volume, 0.8);
        assert_eq!(app.speed, 1.0);
        assert!(app.synced);
        assert!(app.settings.music_folder.is_none());
        assert!(!app.settings.eq_enabled);
        assert!(app.settings.favorites.is_empty());
        assert!(app.favorites.is_empty());
        assert!(!app.shuffle && app.repeat == 0);
        assert!(app.lib.songs.is_empty() && app.lib.albums.is_empty());
        assert!(app.now.is_none() && !app.playing && app.queue.is_empty());
        assert!(!app.settings_open && !app.eq_open);
        assert_eq!(app.page, Page::Home);
    }

    #[test]
    fn welcome_overlay_and_reset_dialog_render() {
        // Connect itself opens a native WebView window, so the headless test drives the overlay
        // through its connecting / error states directly instead of calling connect_provider.
        use crate::accounts::Provider;
        let ctx = Context::default();
        let mut app = PixelPlayer::headless(&ctx);
        assert!(app.welcome_due());
        for (w, h) in [(1140.0, 620.0), (900.0, 560.0)] {
            run_frame(&ctx, &mut app, w, h, 0.1);
            let (_tx, rx) = std::sync::mpsc::channel::<Result<crate::accounts::Link, String>>();
            app.welcome.connecting = Some((Provider::Spotify, rx));
            app.welcome.error = Some((Provider::SoundCloud, "Example error".into()));
            run_frame(&ctx, &mut app, w, h, 0.2);
            app.welcome.connecting = None;
            app.welcome.error = None;
        }

        // Settings reset dialog renders above the page at both window sizes.
        app.finish_onboarding();
        assert!(!app.welcome_due());
        app.settings_open = true;
        app.reset_confirm = true;
        run_frame(&ctx, &mut app, 1140.0, 620.0, 0.4);
        run_frame(&ctx, &mut app, 900.0, 560.0, 0.5);
    }

    #[test]
    fn cloud_home_search_library_and_playlist_render() {
        use crate::accounts::{Link, Provider, RemotePlaylist, RemoteTrack};
        use crate::app::OpenCloudPlaylist;
        let ctx = Context::default();
        let mut app = PixelPlayer::headless(&ctx);
        app.finish_onboarding();
        app.accounts.soundcloud = Some(Link {
            session: "fake-session".into(),
            client_id: "fake-client".into(),
            user_id: "1".into(),
            user_name: "tester".into(),
            ..Default::default()
        });
        assert!(app.accounts.is_connected(Provider::SoundCloud));
        let track = |id: &str, title: &str| RemoteTrack {
            provider: Provider::SoundCloud,
            id: id.into(),
            title: title.into(),
            artist: "Artist".into(),
            duration_ms: 180_000,
            ..Default::default()
        };
        let playlist = RemotePlaylist {
            provider: Provider::SoundCloud,
            id: "pl1".into(),
            name: "Night Drive".into(),
            owner: "tester".into(),
            track_count: 2,
            ..Default::default()
        };
        app.cloud_sc.loaded = true;
        app.cloud_sc.playlists = vec![playlist.clone()];
        app.cloud_sc.likes = vec![track("t0", "Liked One")];
        assert_eq!(app.primary_cloud(), Some(Provider::SoundCloud));

        // Home: connected provider with no local folder shows the Play state, not Choose folder.
        app.page = Page::Home;
        run_frame(&ctx, &mut app, 1140.0, 620.0, 0.1);

        // Search: remote rows render above local results while typing.
        app.page = Page::Search;
        app.search_query = "lofi".into();
        app.search_remote.query = "lofi".into();
        app.search_remote.provider = Some(Provider::SoundCloud);
        app.search_remote.tracks = vec![track("t1", "Lofi Beat"), track("t2", "Rainy Tape")];
        run_frame(&ctx, &mut app, 1140.0, 620.0, 0.2);

        // Library → Cloud: provider sections, playlist grid, then playlist detail.
        app.page = Page::Library;
        app.lib_tab = crate::app::LibTab::Cloud;
        run_frame(&ctx, &mut app, 1140.0, 620.0, 0.3);
        app.open_cloud_playlist = Some(OpenCloudPlaylist {
            provider: Provider::SoundCloud,
            playlist,
            tracks: vec![track("t1", "Lofi Beat"), track("t2", "Rainy Tape")],
            loading: false,
            error: None,
        });
        run_frame(&ctx, &mut app, 1140.0, 620.0, 0.4);
        run_frame(&ctx, &mut app, 900.0, 560.0, 0.5);
    }

    #[test]
    #[ignore = "network: live SoundCloud album tracks open through the app"]
    fn live_album_tracks_open_through_app() {
        use crate::accounts::{Accounts, Provider};
        let acc = Accounts::load();
        let Some(link) = acc.link(Provider::SoundCloud).cloned() else { return; };
        let saves = crate::accounts::soundcloud_saves(&link).expect("saves");
        let Some(album) = saves.albums.first().cloned() else { println!("no album"); return; };
        let ctx = Context::default();
        let mut app = PixelPlayer::headless(&ctx);
        app.finish_onboarding();
        app.accounts = acc;
        app.page = Page::Library;
        app.open_cloud_playlist(&ctx, Provider::SoundCloud, album.clone(), false);
        let mut t = 0.0;
        for _ in 0..100 {
            t += 0.05;
            app.update_all(&ctx);
            run_frame(&ctx, &mut app, 1140.0, 620.0, t);
            if app.open_cloud_playlist.as_ref().is_some_and(|o| !o.loading) { break; }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let open = app.open_cloud_playlist.as_ref().unwrap();
        let incomplete = open.tracks.iter().filter(|t| t.title.is_empty() || t.artist.is_empty() || t.duration_ms == 0).count();
        println!("open: {} tracks, loading={} error={:?} incomplete={}", open.tracks.len(), open.loading, open.error, incomplete);
        for tr in open.tracks.iter().take(3) {
            println!("  {:?} | {:?} | {} | id={}", tr.title, tr.artist, tr.duration_ms, tr.id);
        }
        assert!(!open.tracks.is_empty(), "album returned no tracks");
        assert_eq!(incomplete, 0, "album tracks must all carry title, artist and duration (no Unknown Title stubs)");
    }

    #[test]
    fn soundcloud_saves_tabs_and_playlist_dialog_render() {
        use crate::accounts::{Link, Provider, RemotePlaylist, RemoteTrack, RemoteUser};
        use crate::app::{PlaylistDialogMode, SavesTab};
        let ctx = Context::default();
        let mut app = PixelPlayer::headless(&ctx);
        app.finish_onboarding();
        // Not connected: the page stays the local Library, no Saves sub-tabs.
        app.page = Page::Library;
        run_frame(&ctx, &mut app, 1140.0, 620.0, 0.05);
        assert!(!app.saves_active());

        app.accounts.soundcloud = Some(Link {
            session: "fake-session".into(),
            client_id: "fake-client".into(),
            user_id: "1".into(),
            user_name: "tester".into(),
            ..Default::default()
        });
        assert!(app.saves_active());
        let track = RemoteTrack {
            provider: Provider::SoundCloud,
            id: "t1".into(),
            title: "Deltarune - Find Her".into(),
            artist: "disastersly".into(),
            duration_ms: 76_916,
            ..Default::default()
        };
        let pl = |id: &str, name: &str, owned: bool, is_album: bool| RemotePlaylist {
            provider: Provider::SoundCloud,
            id: id.into(),
            name: name.into(),
            owner: if owned { "tester".into() } else { "Toby Fox".into() },
            track_count: 101,
            is_album,
            owned,
            ..Default::default()
        };
        app.cloud_sc.loaded = true;
        app.cloud_sc.likes = vec![track.clone()];
        app.cloud_sc.playlists = vec![pl("p1", "My mix", true, false), pl("p2", "Saved set", false, false)];
        app.cloud_sc.albums = vec![pl("a1", "UNDERTALE Soundtrack", false, true)];
        app.cloud_sc.following = vec![RemoteUser {
            id: "882474463".into(),
            name: "Toby Fox".into(),
            permalink_url: "https://soundcloud.com/tobyfox-music".into(),
            followers: 67_080,
            track_count: 406,
            ..Default::default()
        }];
        app.page = Page::Library;
        for (i, tab) in [SavesTab::Songs, SavesTab::Playlists, SavesTab::Albums, SavesTab::Following].into_iter().enumerate() {
            app.saves_tab = tab;
            app.open_cloud_playlist = None;
            run_frame(&ctx, &mut app, 1140.0, 620.0, 0.1 + i as f64 * 0.05);
        }
        // Empty states render too (no liked songs, no playlists, no albums, no following).
        app.cloud_sc.loaded = true;
        app.cloud_sc.likes.clear();
        app.cloud_sc.playlists.clear();
        app.cloud_sc.albums.clear();
        app.cloud_sc.following.clear();
        for (i, tab) in [SavesTab::Songs, SavesTab::Playlists, SavesTab::Albums, SavesTab::Following].into_iter().enumerate() {
            app.saves_tab = tab;
            run_frame(&ctx, &mut app, 900.0, 560.0, 0.4 + i as f64 * 0.05);
        }

        // New playlist modal.
        app.open_new_playlist_dialog();
        app.playlist_dialog.as_mut().unwrap().title = "Late night".into();
        assert!(matches!(app.playlist_dialog.as_ref().map(|d| &d.mode), Some(PlaylistDialogMode::New)));
        run_frame(&ctx, &mut app, 1140.0, 620.0, 0.7);
        // Add tracks modal on an owned playlist + owned detail view with the Add tracks button.
        let owned = pl("p1", "My mix", true, false);
        app.open_add_tracks_dialog(owned.clone());
        app.playlist_dialog.as_mut().unwrap().selected = vec!["t1".into()];
        run_frame(&ctx, &mut app, 1140.0, 620.0, 0.8);
        app.playlist_dialog = None;
        app.saves_tab = SavesTab::Playlists;
        app.open_cloud_playlist = Some(crate::app::OpenCloudPlaylist {
            provider: Provider::SoundCloud,
            playlist: owned,
            tracks: vec![track],
            loading: false,
            error: None,
        });
        run_frame(&ctx, &mut app, 1140.0, 620.0, 0.9);
        run_frame(&ctx, &mut app, 900.0, 560.0, 1.0);
    }
}
