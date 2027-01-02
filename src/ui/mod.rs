// Root drawing: chrome, page dispatch, overlays.

pub mod home;
pub mod library_page;
pub mod lyrics_page;
pub mod mini;
pub mod now_playing;
pub mod overlays;
pub mod scene;
pub mod search;
pub mod topbar;
pub mod welcome;

use crate::app::{Page, PixelPlayer};
use crate::covers::paint_cover_id;
use crate::widgets::*;
use eframe::egui::{self, pos2, vec2, Align2, Color32, Context, Rect, Ui};

/// Draw one of the three tab pages (Home / Search / Saves) inside its own child `Ui` so the
/// whole interior can be faded with `set_opacity` and shifted by `dy` during a tab switch.
/// Widgets keep stable ids per page; the outgoing page is drawn disabled so it ignores input.
fn draw_tab_page(
    app: &mut PixelPlayer,
    ui: &mut Ui,
    page: Page,
    rect: Rect,
    dy: f32,
    alpha: f32,
    interactive: bool,
) {
    if alpha <= 0.002 {
        return;
    }
    let saved = app.page;
    app.page = page;
    let shifted = rect.translate(vec2(0.0, dy));
    let mut builder = egui::UiBuilder::new()
        .max_rect(shifted)
        .id_salt(("pp-tab-page", page as u8));
    if !interactive {
        builder = builder.disabled();
    }
    let mut child = ui.new_child(builder);
    child.set_opacity(alpha);
    match page {
        Page::Home => app.draw_home(&mut child, shifted),
        Page::Search => app.draw_search(&mut child, shifted),
        Page::Library => app.draw_library(&mut child, shifted),
        _ => {}
    }
    // A widget inside the page may have navigated (Search tile -> Library). Only restore the
    // saved page when the draw did not change it, otherwise the navigation would be undone.
    if app.page == page {
        app.page = saved;
    }
}

pub fn draw(app: &mut PixelPlayer, ctx: &Context) {
    let page = app.page;
    let scheme = app.scheme;
    let now = ctx.input(|i| i.time);
    app.scene.observe(page, now, &app.scheme);

    let chrome = matches!(page, Page::Home | Page::Search | Page::Library);
    let trans = app.scene.active();
    // Backdrop: the usual two-stop gradient, with per-tab states; on a tab switch both stops
    // and the base fill morph toward the new tab's state over 1 s.
    let target_look = scene::BgLook::for_tab(page, &scheme);
    let look = if trans {
        scene::BgLook::blend(
            &app.scene.from_look,
            &target_look,
            scene::ease_bg(app.scene.bg_progress(now)),
        )
    } else {
        target_look
    };
    let bg = look.base;
    let from_page = app.scene.from();
    let from_alpha = app.scene.from_alpha;
    let from_dy = app.scene.from_dy;
    let content_t = scene::ease_content(app.scene.content_progress(now));
    let out_fade_t = scene::ease_content(app.scene.out_fade_progress(now));
    let in_fade_t = scene::ease_content(app.scene.in_fade_progress(now));

    egui::CentralPanel::default()
        .frame(egui::Frame::none().fill(bg))
        .show(ctx, |ui| {
            let full = ui.max_rect();
            gradient_rect(ui.painter(), full, look.top, look.bottom);
            let w = full.width();
            let h = full.height();
            let pad = ((w - 1240.0) / 2.0).max(32.0);
            let topbar = Rect::from_min_max(pos2(pad, 16.0), pos2(w - pad, 74.0));
            let show_mini = chrome && app.now.is_some();
            let mini_w = (w - 64.0).min(920.0);
            let mini_h = mini::MINI_H;
            let mini_rect = Rect::from_min_size(pos2((w - mini_w) / 2.0, h - 22.0 - mini_h), vec2(mini_w, mini_h));
            let content_bottom = h - 20.0;
            app.mini_reserve = if show_mini { mini_h + 28.0 } else { 0.0 };
            let content = Rect::from_min_max(pos2(pad, topbar.bottom() + 10.0), pos2(w - pad, content_bottom));

            match page {
                Page::Home | Page::Search | Page::Library => {
                    topbar::draw(app, ui, topbar);
                    if trans {
                        // Outgoing interior slides down and fades out in ~0.167 s (2× faster);
                        // incoming rises from below, starts appearing 0.16 s later and fades in
                        // over ~0.333 s. The slide itself still runs 0.5 s.
                        let out_alpha = from_alpha * (1.0 - out_fade_t);
                        let out_dy = from_dy + (scene::CONTENT_SLIDE - from_dy) * content_t;
                        draw_tab_page(app, ui, from_page, content, out_dy, out_alpha, false);
                        draw_tab_page(app, ui, page, content, scene::CONTENT_SLIDE * (1.0 - content_t), in_fade_t, true);
                    } else {
                        draw_tab_page(app, ui, page, content, 0.0, 1.0, true);
                    }
                }
                Page::NowPlaying => app.draw_now_playing(ui, full),
                Page::Lyrics => app.draw_lyrics(ui, full, bg),
            }
            if show_mini {
                app.draw_mini(ui, mini_rect);
            }
        });
    overlays::draw(app, ctx);

    app.scene.tick(now);
    if app.scene.active() {
        ctx.request_repaint();
    }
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
        app.settings.eq_user.push(crate::eq::UserPreset {
            name: "My preset".into(),
            preamp_db: 1.5,
            gains_db: [1.0; crate::eq::BAND_COUNT],
        });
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
        assert_eq!(app.settings.eq_preset, 0);
        assert_eq!(app.settings.eq_user.len(), 1, "custom EQ presets survive reset");
        assert_eq!(app.settings.eq_user[0].name, "My preset");
        assert!(app.settings.favorites.is_empty());
        assert!(app.favorites.is_empty());
        assert!(!app.shuffle && app.repeat == 0);
        assert!(app.lib.songs.is_empty() && app.lib.albums.is_empty());
        assert!(app.now.is_none() && !app.playing && app.queue.is_empty());
        assert!(!app.settings_open && !app.eq_open);
        assert_eq!(app.page, Page::Home);
    }

    #[test]
    fn linked_account_skips_the_welcome_screen() {
        use crate::accounts::{Link, Provider};
        let ctx = Context::default();
        let mut app = PixelPlayer::headless(&ctx);
        assert!(app.welcome_due(), "fresh state still needs the welcome flow");
        app.accounts.spotify = Some(Link { session: "session".into(), ..Default::default() });
        app.skip_welcome_when_account_linked();
        assert!(!app.welcome_due(), "a linked account counts as the welcome choice");
        assert!(app.settings.onboarding_done);

        let mut app = PixelPlayer::headless(&ctx);
        assert!(app.welcome_due());
        app.accounts.soundcloud = Some(Link { session: "session".into(), ..Default::default() });
        app.skip_welcome_when_account_linked();
        assert!(!app.welcome_due());
        let _ = Provider::Spotify;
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

        // Search: remote rows render above local results while typing, and each section tile opens
        // its own list (songs, albums, playlists, artists).
        app.page = Page::Search;
        app.search_query = "lofi".into();
        app.search_remote.query = "lofi".into();
        app.search_remote.provider = Some(Provider::SoundCloud);
        app.search_remote.tracks = vec![track("t1", "Lofi Beat"), track("t2", "Rainy Tape")];
        app.search_remote.albums = vec![RemotePlaylist {
            provider: Provider::SoundCloud,
            id: "al1".into(),
            name: "Lofi Album".into(),
            owner: "Artist".into(),
            track_count: 9,
            is_album: true,
            ..Default::default()
        }];
        app.search_remote.playlists = vec![RemotePlaylist {
            provider: Provider::SoundCloud,
            id: "pl9".into(),
            name: "Lofi Mix".into(),
            owner: "Curator".into(),
            track_count: 23,
            ..Default::default()
        }];
        app.search_remote.artists = vec![crate::accounts::RemoteUser {
            id: "u1".into(),
            name: "Toby Fox".into(),
            permalink_url: "https://soundcloud.com/tobyfox-music".into(),
            followers: 67_080,
            track_count: 406,
            ..Default::default()
        }];
        for (i, sec) in [
            crate::app::SearchSection::Songs,
            crate::app::SearchSection::Albums,
            crate::app::SearchSection::Playlists,
            crate::app::SearchSection::Artists,
        ]
        .into_iter()
        .enumerate()
        {
            app.search_section = sec;
            run_frame(&ctx, &mut app, 1140.0, 620.0, 0.15 + i as f64 * 0.01);
            run_frame(&ctx, &mut app, 900.0, 560.0, 0.16 + i as f64 * 0.01);
        }

        // Library → Cloud: provider sections, playlist grid, then playlist detail.
        app.page = Page::Library;
        app.lib_tab = crate::app::LibTab::Cloud;
        run_frame(&ctx, &mut app, 1140.0, 620.0, 0.3);
        app.open_cloud_playlist = Some(OpenCloudPlaylist {
            provider: Provider::SoundCloud,
            playlist,
            artist: None,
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
        let toby = RemoteUser {
            id: "882474463".into(),
            name: "Toby Fox".into(),
            permalink_url: "https://soundcloud.com/tobyfox-music".into(),
            followers: 67_080,
            track_count: 406,
            ..Default::default()
        };
        app.cloud_sc.following = vec![toby.clone()];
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
            artist: None,
            tracks: vec![track.clone()],
            loading: false,
            error: None,
        });
        run_frame(&ctx, &mut app, 1140.0, 620.0, 0.9);
        run_frame(&ctx, &mut app, 900.0, 560.0, 1.0);
        // Someone else's playlist: detail header shows the Like pill instead of Add tracks.
        app.open_cloud_playlist = Some(crate::app::OpenCloudPlaylist {
            provider: Provider::SoundCloud,
            playlist: pl("p2", "Saved set", false, false),
            artist: None,
            tracks: vec![track.clone()],
            loading: false,
            error: None,
        });
        run_frame(&ctx, &mut app, 1140.0, 620.0, 1.1);
        // Artist detail opened from Search → Artists / Saves → Following.
        app.open_cloud_playlist = Some(crate::app::OpenCloudPlaylist {
            provider: Provider::SoundCloud,
            playlist: RemotePlaylist {
                provider: Provider::SoundCloud,
                id: toby.id.clone(),
                name: toby.name.clone(),
                owner: "soundcloud.com/tobyfox-music".into(),
                track_count: 406,
                ..Default::default()
            },
            artist: Some(toby),
            tracks: vec![track],
            loading: false,
            error: None,
        });
        run_frame(&ctx, &mut app, 1140.0, 620.0, 1.2);
        run_frame(&ctx, &mut app, 900.0, 560.0, 1.3);
    }

    #[test]
    fn tab_switch_transition_draws_both_pages_and_settles() {
        let ctx = Context::default();
        let mut app = PixelPlayer::headless(&ctx);
        app.finish_onboarding();
        for (w, h) in [(1140.0, 620.0), (900.0, 560.0)] {
            app.page = Page::Home;
            run_frame(&ctx, &mut app, w, h, 0.0);
            assert!(!app.scene.active(), "first frame only seeds the scene");
            // Home -> Search: transition starts on the next drawn frame.
            app.page = Page::Search;
            run_frame(&ctx, &mut app, w, h, 0.1);
            assert!(app.scene.active());
            assert_eq!(app.scene.from(), Page::Home);
            // Mid-switch: outgoing fading/sliding, incoming rising (both pages drawn).
            run_frame(&ctx, &mut app, w, h, 0.35);
            assert!(app.scene.active());
            // Content done at +0.5 s, background keeps morphing until +1.0 s.
            run_frame(&ctx, &mut app, w, h, 0.65);
            assert!(app.scene.active());
            run_frame(&ctx, &mut app, w, h, 1.2);
            assert!(!app.scene.active(), "background morph ends after 1 s");
            // Search -> Saves -> interrupted by Home mid-switch.
            app.page = Page::Library;
            run_frame(&ctx, &mut app, w, h, 1.3);
            assert!(app.scene.active());
            run_frame(&ctx, &mut app, w, h, 1.45);
            app.page = Page::Home;
            run_frame(&ctx, &mut app, w, h, 1.6);
            assert!(app.scene.active());
            assert_eq!(app.scene.from(), Page::Library);
            assert_eq!(app.scene.to(), Page::Home);
            run_frame(&ctx, &mut app, w, h, 1.85);
            run_frame(&ctx, &mut app, w, h, 2.3);
            run_frame(&ctx, &mut app, w, h, 2.7);
            assert!(!app.scene.active(), "interrupted switch still settles within 1 s");
            // Leaving the tabs to Now Playing snaps without a transition.
            app.page = Page::NowPlaying;
            run_frame(&ctx, &mut app, w, h, 2.8);
            assert!(!app.scene.active());
            app.page = Page::Home;
            run_frame(&ctx, &mut app, w, h, 2.9);
            assert!(!app.scene.active());
        }
    }

    fn pointer_frame(ctx: &Context, app: &mut PixelPlayer, w: f32, h: f32, time: f64, events: Vec<egui::Event>) {
        let mut raw = egui::RawInput::default();
        raw.screen_rect = Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(w, h)));
        raw.time = Some(time);
        raw.events = events;
        let _ = ctx.run(raw, |ctx| draw(app, ctx));
    }

    #[test]
    fn search_playlist_click_opens_detail_in_place() {
        use crate::accounts::{Link, Provider, RemotePlaylist};
        use crate::app::{SavesTab, SearchSection};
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
        app.cloud_sc.loaded = true;
        app.page = Page::Search;
        app.search_query = "lofi".into();
        app.search_remote.query = "lofi".into();
        app.search_remote.provider = Some(Provider::SoundCloud);
        app.search_remote.playlists = vec![RemotePlaylist {
            provider: Provider::SoundCloud,
            id: "pl9".into(),
            name: "Lofi Mix".into(),
            owner: "Curator".into(),
            track_count: 23,
            ..Default::default()
        }];
        app.search_section = SearchSection::Playlists;
        let (w, h) = (1140.0f32, 620.0f32);
        run_frame(&ctx, &mut app, w, h, 0.0);
        let title_h = ctx.fonts(|f| f.layout_no_wrap("Search".to_owned(), font_black(50.0), Color32::WHITE)).size().y;
        let pad = ((w - 1240.0) / 2.0).max(32.0);
        // content top (84) + title + gap + field (56) + gap + tiles (78 + 14)
        let content_top: f32 = 84.0 + title_h + 12.0 + 56.0 + 16.0 + 78.0 + 14.0;
        let click = egui::pos2(pad + 60.0, content_top + 34.0 + 60.0);
        pointer_frame(
            &ctx,
            &mut app,
            w,
            h,
            0.1,
            vec![
                egui::Event::PointerMoved(click),
                egui::Event::PointerButton { pos: click, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() },
            ],
        );
        pointer_frame(
            &ctx,
            &mut app,
            w,
            h,
            0.12,
            vec![egui::Event::PointerButton { pos: click, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() }],
        );
        assert_eq!(app.page, Page::Search, "opening a Search playlist stays on Search, not Saves");
        assert_eq!(app.saves_tab, SavesTab::Songs, "Saves tab state is untouched");
        let open = app.open_cloud_playlist.as_ref().expect("playlist detail must open");
        assert_eq!(open.playlist.id, "pl9");
        // The detail frame renders on Search, and Back returns to the results.
        run_frame(&ctx, &mut app, w, h, 0.2);
        run_frame(&ctx, &mut app, w, h, 0.6);
        assert_eq!(app.page, Page::Search);
    }

    #[test]
    fn mini_wave_seek_is_draggable() {
        let ctx = Context::default();
        let mut app = PixelPlayer::headless(&ctx);
        app.finish_onboarding();
        app.lib.songs.push(crate::model::Song {
            path: "C:/music/nowhere/test - track.mp3".into(),
            title: "Test Track".into(),
            artist: "Unknown Artist".into(),
            ..Default::default()
        });
        app.lib.rebuild();
        app.page = Page::Home;
        app.now = Some(0);
        app.duration = 100.0;
        app.position = 0.0;
        let (w, h) = (1140.0f32, 620.0f32);
        run_frame(&ctx, &mut app, w, h, 0.0);
        let mini_w = (w - 64.0).min(920.0);
        let left = (w - mini_w) / 2.0;
        let top = h - 22.0 - super::mini::MINI_H;
        let wave_left = left + 22.0;
        let wave_w = mini_w - 44.0;
        let wave_top = top + super::mini::MINI_H - super::mini::MINI_BOTTOM_INSET - super::mini::MINI_WAVE_H;
        let p = egui::pos2(wave_left + wave_w * 0.5, wave_top + super::mini::MINI_WAVE_H * 0.5);
        pointer_frame(
            &ctx,
            &mut app,
            w,
            h,
            0.1,
            vec![
                egui::Event::PointerMoved(p),
                egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() },
            ],
        );
        let d = app.drag_pos.expect("pressing the mini seek bar must start a scrub");
        assert!((d - 50.0).abs() < 1.0, "drag fraction maps onto the track duration, got {d}");
        pointer_frame(
            &ctx,
            &mut app,
            w,
            h,
            0.12,
            vec![egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() }],
        );
        assert!(app.drag_pos.is_none(), "releasing commits the scrub");
    }
}
