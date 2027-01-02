// Application state and playback / queue logic.

use crate::accounts::{Accounts, Link, Provider, RemotePlaylist, RemoteTrack, RemoteUser};
use crate::audio::AudioEngine;
use crate::covers::{blob_texture, BlobShape, CoverLoader, CoverMsg, Thumb};
use crate::eq::{self, EqParams};
use crate::library::{probe_song, write_tags, TagEdit};
use crate::lyrics::{self, LyricsDoc};
use crate::model::{
    cache_path, session_pos_path, session_state_path, write_atomic, Library, Session, SessionPos,
    SessionState, Settings, Song,
};
use crate::palette::seed_from_thumb;
use crate::theme::Scheme;
use eframe::egui::{self, Context, TextureHandle, TextureOptions};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Home,
    Search,
    Library,
    NowPlaying,
    Lyrics,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LibTab {
    Songs,
    Albums,
    Artists,
    Cloud,
}

/// Sub-tabs of the SoundCloud Saves page (mirrors soundcloud.com/you/library).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SavesTab {
    Songs,
    Playlists,
    Albums,
    Following,
}

/// Section tiles on the Search page, shown as soon as a query has results.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum SearchSection {
    #[default]
    Songs,
    Albums,
    Playlists,
    Artists,
}

/// A SoundCloud like / follow change queued for the background sync worker. The UI applies the
/// change locally right away, then the worker sends the real write through the hidden WebView.
#[derive(Clone)]
pub enum ScSyncOp {
    TrackLike { track: RemoteTrack, liked: bool },
    PlaylistLike { playlist: RemotePlaylist, liked: bool },
    Follow { user: RemoteUser, following: bool },
}

/// One queued sync job: the write plus the account link captured when the user acted.
pub struct ScSyncJob {
    pub link: Link,
    pub op: ScSyncOp,
}

/// Outcome of a queued sync write, drained by `poll_cloud`.
pub struct ScSyncMsg {
    pub op: ScSyncOp,
    pub result: Result<(), String>,
}

/// Toast shown once SoundCloud accepts a queued like / follow write.
fn sync_done_text(op: &ScSyncOp) -> String {
    match op {
        ScSyncOp::TrackLike { liked: true, .. } => "Liked on SoundCloud · saved to Saves".to_owned(),
        ScSyncOp::TrackLike { liked: false, .. } => "Removed from your SoundCloud likes".to_owned(),
        ScSyncOp::PlaylistLike { playlist, liked: true } => {
            if playlist.is_album {
                format!("Album “{}” liked on SoundCloud", playlist.name)
            } else {
                format!("Playlist “{}” liked on SoundCloud", playlist.name)
            }
        }
        ScSyncOp::PlaylistLike { playlist, liked: false } => {
            if playlist.is_album {
                format!("Album “{}” removed from likes", playlist.name)
            } else {
                format!("Playlist “{}” removed from likes", playlist.name)
            }
        }
        ScSyncOp::Follow { user, following: true } => format!("Following {} on SoundCloud", user.name),
        ScSyncOp::Follow { user, following: false } => format!("Unfollowed {}", user.name),
    }
}

/// What the playlist dialog is doing: creating a new set, or appending tracks to one.
#[derive(Clone, Debug, PartialEq)]
pub enum PlaylistDialogMode {
    New,
    AddTo {
        playlist: RemotePlaylist,
    },
}

/// Modal state for "New playlist" / "Add tracks to playlist".
#[derive(Clone)]
pub struct PlaylistDialog {
    pub mode: PlaylistDialogMode,
    pub title: String,
    pub public: bool,
    /// Liked-track ids ticked in the track picker.
    pub selected: Vec<String>,
    pub busy: bool,
    pub error: Option<String>,
}

/// Result of a playlist write (create or add tracks), delivered from the worker thread.
pub struct PlaylistSaveMsg {
    pub seq: u64,
    pub kind: PlaylistSaveKind,
    pub result: Result<PlaylistSaveOutcome, String>,
}

#[derive(Clone)]
pub enum PlaylistSaveKind {
    New,
    AddTo { playlist: RemotePlaylist, added: usize },
}

#[derive(Clone)]
pub enum PlaylistSaveOutcome {
    Created(RemotePlaylist),
    Updated,
}

#[derive(Serialize, Deserialize)]
struct CacheFile {
    folder: String,
    songs: Vec<Song>,
}

/// How long Home's collage / placeholder motion runs after the tab or artwork changes.
pub const HOME_ANIM_SECS: f32 = 1.4;

pub struct CollageItem {
    pub tex: TextureHandle,
    pub cx: f32,
    pub cy: f32,
    pub size: f32,
}

pub struct Toast {
    pub text: String,
    pub until: f64,
}

pub struct MenuState {
    pub song: usize,
    pub x: f32,
    pub y: f32,
}

/// Runtime state of the welcome overlay / account connect flow (never persisted).
#[derive(Default)]
pub struct WelcomeState {
    /// Provider whose WebView sign-in window is open; the worker reports through the receiver.
    pub connecting: Option<(Provider, Receiver<Result<Link, String>>)>,
    /// Last connect error for a provider, shown in its card.
    pub error: Option<(Provider, String)>,
}

/// Per-provider cloud library (playlists, liked tracks, saved albums, followed artists) fetched
/// after connecting and at startup.
#[derive(Default)]
pub struct CloudLib {
    pub loading: bool,
    pub loaded: bool,
    pub error: Option<String>,
    pub playlists: Vec<RemotePlaylist>,
    pub likes: Vec<RemoteTrack>,
    /// Saved/owned albums (SoundCloud: Saves → Albums).
    pub albums: Vec<RemotePlaylist>,
    /// Followed artists (SoundCloud: Saves → Following).
    pub following: Vec<RemoteUser>,
    pub rx: Option<Receiver<Result<CloudPayload, String>>>,
}

/// One fetched cloud library snapshot.
#[derive(Default)]
pub struct CloudPayload {
    pub playlists: Vec<RemotePlaylist>,
    pub likes: Vec<RemoteTrack>,
    pub albums: Vec<RemotePlaylist>,
    pub following: Vec<RemoteUser>,
}

impl CloudLib {
    pub fn has_content(&self) -> bool {
        !self.playlists.is_empty() || !self.likes.is_empty() || !self.albums.is_empty()
    }
}

/// A cloud playlist or artist opened from the Cloud tab / Search / Saves (tracks are fetched on
/// demand). When `artist` is set the view lists that SoundCloud user's tracks instead of a set.
#[derive(Clone)]
pub struct OpenCloudPlaylist {
    pub provider: Provider,
    pub playlist: RemotePlaylist,
    pub artist: Option<RemoteUser>,
    pub tracks: Vec<RemoteTrack>,
    pub loading: bool,
    pub error: Option<String>,
}

/// Remote tracks queued for SoundCloud playback; each is downloaded to the stream cache on demand
/// and then played through the normal local-file engine.
#[derive(Clone)]
pub struct CloudQueue {
    pub provider: Provider,
    pub tracks: Vec<RemoteTrack>,
    pub pos: usize,
}

impl CloudQueue {
    pub fn current(&self) -> Option<&RemoteTrack> {
        self.tracks.get(self.pos)
    }
}

pub struct CloudPlayResult {
    seq: u64,
    track: RemoteTrack,
    result: Result<PathBuf, String>,
}

/// Transport command sent to the active Spotify device on a worker thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpotifyCtl {
    /// `paused = true` pauses the device, `false` resumes it.
    PlayPause(bool),
    Next,
    Seek(u64),
}

pub struct CloudPlaylistMsg {
    playlist_id: String,
    result: Result<Vec<RemoteTrack>, String>,
    seq: u64,
}

pub struct CloudSearchMsg {
    seq: u64,
    provider: Provider,
    result: Result<crate::accounts::SearchResults, String>,
}

/// In-app Search mirroring the provider's own search (SoundCloud `/search/{tracks,albums,playlists,users}`,
/// Spotify `/v1/search`), debounced and dispatched on a worker thread.
#[derive(Default)]
pub struct RemoteSearch {
    /// Last dispatched query.
    pub query: String,
    pub provider: Option<Provider>,
    pub loading: bool,
    pub error: Option<String>,
    pub tracks: Vec<RemoteTrack>,
    pub albums: Vec<RemotePlaylist>,
    pub playlists: Vec<RemotePlaylist>,
    pub artists: Vec<RemoteUser>,
    pub seq: u64,
    pub rx: Option<Receiver<CloudSearchMsg>>,
}

impl RemoteSearch {
    fn clear_results(&mut self) {
        self.tracks.clear();
        self.albums.clear();
        self.playlists.clear();
        self.artists.clear();
    }

    /// True when the stored results belong to `provider` and nothing from another one is shown.
    pub fn results_for(&self, provider: Option<Provider>) -> bool {
        provider.is_some() && self.provider == provider
    }
}

fn safe_id_str(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect()
}

fn shuffle_slice<T>(v: &mut [T], rng: &mut u64) {
    for i in (1..v.len()).rev() {
        let mut x = *rng;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        *rng = x;
        let j = (x as usize) % (i + 1);
        v.swap(i, j);
    }
}

/// Fetch a provider's library (blocking; runs on the cloud worker thread).
fn fetch_cloud_library(provider: Provider, link: &Link) -> Result<CloudPayload, String> {
    match provider {
        Provider::SoundCloud => {
            let saves = crate::accounts::soundcloud_saves(link)?;
            Ok(CloudPayload {
                playlists: saves.playlists,
                likes: saves.songs,
                albums: saves.albums,
                following: saves.following,
            })
        }
        Provider::Spotify => {
            let mut link = link.clone();
            let token = crate::accounts::spotify_token(&mut link)?;
            let playlists = crate::accounts::spotify_playlists(&token)?;
            let likes = crate::accounts::spotify_liked_tracks(&token).unwrap_or_default();
            Ok(CloudPayload {
                playlists,
                likes,
                ..Default::default()
            })
        }
    }
}

/// Open metadata editor modal; fields are edited as text and validated on save.
#[derive(Clone)]
pub struct EditorState {
    pub path: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub track: String,
    pub year: String,
    pub error: Option<String>,
}

pub struct PixelPlayer {
    pub page: Page,
    pub prev_page: Page,
    pub lib_tab: LibTab,
    /// Saves page sub-tab (SoundCloud connected).
    pub saves_tab: SavesTab,
    /// Active Search section tile (Songs / Albums / Playlists / Artists).
    pub search_section: SearchSection,
    /// Playlist create / add-tracks modal.
    pub playlist_dialog: Option<PlaylistDialog>,
    pub playlist_save_rx: Option<Receiver<PlaylistSaveMsg>>,
    pub playlist_save_seq: u64,
    pub lib: Library,
    pub scanning: bool,
    pub scan_rx: Option<Receiver<crate::library::ScanEvent>>,
    pub scan_found: usize,
    pub pending_restore: Option<String>,
    pub need_cache_save: bool,
    pub watch_rx: Option<Receiver<crate::library::WatchMsg>>,
    pub watch_stop: Option<Arc<AtomicBool>>,

    pub audio: Option<AudioEngine>,
    pub audio_err: Option<String>,
    pub now: Option<usize>,
    pub playing: bool,
    pub position: f64,
    pub duration: f64,
    pub queue: Vec<usize>,
    pub qpos: usize,
    pub shuffle: bool,
    pub repeat: u8,
    pub volume: f32,
    pub speed: f32,
    /// 1 -> 0 fade of the floating speed / volume readouts over 0.5 s after release.
    pub speed_fade: f32,
    pub speed_fade_last: f64,
    pub volume_fade: f32,
    pub volume_fade_last: f64,
    pub drag_pos: Option<f64>,
    pub fail_streak: u32,

    pub settings: Settings,
    pub favorites: HashSet<String>,

    pub scheme: Scheme,
    pub brand_scheme: Scheme,
    pub scheme_key: Option<String>,
    pub hue: f32,
    pub sat: f32,
    pub synced: bool,
    /// Bottom space reserved for the floating mini-player (set during layout).
    pub mini_reserve: f32,

    pub loader: CoverLoader,
    pub covers: HashMap<String, Option<TextureHandle>>,
    pub pending_full: HashSet<String>,
    pub thumbs: HashMap<String, Option<Thumb>>,
    pub pending_thumb: HashSet<String>,
    pub collage: Vec<CollageItem>,
    pub collage_key: String,
    /// Home collage motion (bob / breathe / orbit) runs only until this time, then settles.
    pub home_anim_until: f64,
    home_active: bool,
    /// Monotonic phase (seconds) driving Home collage motion; eases to a stop without rewinding.
    pub home_phase: f32,
    pub home_phase_last: f64,

    pub lyrics: Option<LyricsDoc>,
    pub lyrics_key: Option<String>,
    pub lyrics_scroll: f32,
    pub lyrics_scroll_init: bool,

    pub album_open: Option<usize>,
    pub artist_open: Option<usize>,
    pub menu: Option<MenuState>,
    pub menu_rect: Option<egui::Rect>,
    pub sort_menu: bool,
    pub sort_rect: Option<egui::Rect>,

    pub settings_open: bool,
    pub eq_open: bool,
    /// Inline "save preset" name field inside the equalizer panel.
    pub eq_save_open: bool,
    pub eq_save_name: String,
    pub editor: Option<EditorState>,
    pub search_query: String,
    pub search_focus: bool,
    pub toast: Option<Toast>,
    pub logo: Option<TextureHandle>,
    /// User-supplied speaker glyph, alpha mask tinted per-frame (white RGB, coverage in alpha).
    pub vol_icon: Option<TextureHandle>,
    /// Official Spotify / SoundCloud marks for the welcome overlay and account rows.
    pub brand_spotify: Option<TextureHandle>,
    pub brand_soundcloud: Option<TextureHandle>,

    /// True for the real app (reads/writes settings + session); false for headless tests.
    pub persistent: bool,
    /// A previous instance handed playback over: restore once the library scan finishes.
    pub pending_session: Option<Session>,
    pub session_saved_at: Instant,
    /// Set by the handoff watcher thread when a newer instance asks this one to quit.
    pub handoff: Arc<AtomicBool>,
    /// Animated nav indicator (active pill / hover stretch) shared across frames.
    pub nav_anim: crate::ui::topbar::NavAnim,
    /// Tab-switch transition: background glow morph + content slide/fade.
    pub scene: crate::ui::scene::SceneAnim,
    /// First-run welcome overlay state and the account connect worker handle.
    pub welcome: WelcomeState,
    /// Baked gradient + glow texture for the welcome overlay, rebuilt only on resize.
    pub welcome_bg: Option<crate::ui::welcome::Backdrop>,
    /// Linked Spotify / SoundCloud accounts plus stored developer keys.
    pub accounts: Accounts,
    /// Cloud library state per provider (playlists + liked tracks) and the Cloud tab view.
    pub cloud_sp: CloudLib,
    pub cloud_sc: CloudLib,
    pub open_cloud_playlist: Option<OpenCloudPlaylist>,
    pub open_cloud_rx: Option<Receiver<CloudPlaylistMsg>>,
    pub open_cloud_seq: u64,
    /// Start playing a playlist as soon as its tracks arrive.
    pub cloud_autoplay: bool,
    /// SoundCloud playback queue (tracks resolved/downloaded on demand).
    pub cloud_queue: Option<CloudQueue>,
    pub cloud_play_rx: Option<Receiver<CloudPlayResult>>,
    pub cloud_play_seq: u64,
    pub cloud_loading: bool,
    /// Background worker that serialises SoundCloud like / follow writes.
    pub sync_tx: Option<mpsc::Sender<ScSyncJob>>,
    pub sync_rx: Option<Receiver<ScSyncMsg>>,
    /// Remote search state for the Search page.
    pub search_remote: RemoteSearch,
    pub search_dirty: bool,
    pub search_last_query: String,
    pub search_changed_at: f64,
    /// Result channel for "play on Spotify" actions (toasted when it lands).
    pub spotify_rx: Option<Receiver<Result<String, String>>>,
    /// True while the active transport is the user's Spotify device (Web API playback).
    pub spotify_active: bool,
    /// In-flight Spotify transport command and its result channel.
    pub spotify_ctl_rx: Option<Receiver<Result<(), String>>>,
    pub spotify_ctl_pending: Option<SpotifyCtl>,
    /// Global media-key commands from `hotkeys::start` (None in headless tests).
    pub media_rx: Option<Receiver<crate::hotkeys::MediaCmd>>,
    /// "Reset to default" confirmation dialog is open.
    pub reset_confirm: bool,
    pub frame_time: f64,
    pub spin: f32,
    /// Wave phase (radians) of the wavy seek bars; advances only while playing so pause freezes it.
    pub wave_phase: f32,
    pub rng: u64,
    pub last_frame: Instant,
}

fn load_logo(ctx: &Context) -> Option<TextureHandle> {
    let bytes = include_bytes!("../assets/pixelplayer.png");
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (w, h) = (img.width() as usize, img.height() as usize);
    let color = egui::ColorImage::from_rgba_unmultiplied([w, h], img.as_raw());
    Some(ctx.load_texture("pp-logo", color, TextureOptions::LINEAR))
}

/// The reference volume glyph (solid flared speaker + three arcs), cropped to its ink box.
/// Kept as white RGB + coverage alpha so the UI can tint it with any palette colour.
fn load_vol_icon(ctx: &Context) -> Option<TextureHandle> {
    let bytes = include_bytes!("../assets/volume_ref.png");
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (w, h) = (img.width() as usize, img.height() as usize);
    let color = egui::ColorImage::from_rgba_unmultiplied([w, h], img.as_raw());
    Some(ctx.load_texture("pp-vol-icon", color, TextureOptions::LINEAR))
}

fn load_brand_tex(ctx: &Context, name: &str, bytes: &[u8]) -> Option<TextureHandle> {
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (w, h) = (img.width() as usize, img.height() as usize);
    let color = egui::ColorImage::from_rgba_unmultiplied([w, h], img.as_raw());
    let opts = TextureOptions {
        magnification: egui::TextureFilter::Linear,
        minification: egui::TextureFilter::Linear,
        wrap_mode: egui::TextureWrapMode::ClampToEdge,
        mipmap_mode: Some(egui::TextureFilter::Linear),
    };
    Some(ctx.load_texture(name, color, opts))
}

/// Paint the reference volume glyph tinted with `tint`, centred on `center`, sized by width `w`
/// (height follows the source aspect ratio).
pub fn paint_vol_icon(painter: &egui::Painter, tex: &TextureHandle, center: egui::Pos2, w: f32, tint: egui::Color32) {
    let aspect = tex.size()[1] as f32 / tex.size()[0] as f32;
    let rect = egui::Rect::from_center_size(center, egui::vec2(w, w * aspect));
    let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    painter.image(egui::TextureId::from(tex.id()), rect, uv, tint);
}

impl PixelPlayer {
    pub fn new(cc: &eframe::CreationContext<'_>, cli_folder: Option<PathBuf>, handoff: Arc<AtomicBool>) -> Self {
        Self::create(&cc.egui_ctx, cli_folder, true, handoff)
    }

    #[cfg(test)]
    pub fn headless(ctx: &Context) -> Self {
        Self::create(ctx, None, false, Arc::new(AtomicBool::new(false)))
    }

    fn create(ctx: &Context, cli_folder: Option<PathBuf>, persistent: bool, handoff: Arc<AtomicBool>) -> Self {
        crate::theme::install_fonts(ctx);
        crate::theme::install_style(ctx);

        let mut settings = if persistent { Settings::load() } else { Settings::default() };
        if let Some(f) = cli_folder {
            settings.music_folder = Some(f.to_string_lossy().to_string());
            if persistent {
                settings.save();
            }
        }
        let favorites: HashSet<String> = settings.favorites.iter().cloned().collect();
        let pending_session = if persistent { Session::load() } else { None };
        let _ = &pending_session;
        let brand_scheme = Scheme::brand();
        let audio = if persistent {
            AudioEngine::new(settings.volume, crate::audio::snap_speed(settings.playback_speed)).ok()
        } else {
            None
        };
        if let Some(e) = &audio {
            e.set_eq(EqParams {
                enabled: settings.eq_enabled,
                preamp_db: settings.eq_preamp,
                gains_db: settings.eq_bands,
            });
        }
        let audio_err = if persistent && audio.is_none() {
            Some("No audio output device found".to_owned())
        } else {
            None
        };

        let mut lib = Library::default();
        if let Some(folder) = &settings.music_folder {
            if let Ok(raw) = std::fs::read_to_string(cache_path()) {
                if let Ok(cache) = serde_json::from_str::<CacheFile>(&raw) {
                    if &cache.folder == folder {
                        lib.songs = cache.songs;
                        lib.rebuild();
                    }
                }
            }
        }

        let synced_default = settings.lyrics_synced;
        let accounts = if persistent { Accounts::load() } else { Accounts::default() };
        let brand_spotify = load_brand_tex(ctx, "pp-brand-spotify", include_bytes!("../assets/brand_spotify.png"));
        let brand_soundcloud = load_brand_tex(ctx, "pp-brand-soundcloud", include_bytes!("../assets/brand_soundcloud.png"));
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9E3779B97F4A7C15)
            | 1;

        // SoundCloud like / follow writes are serialised on one worker: each one drives the hidden
        // WebView, so they must not overlap, and optimistic UI state is reconciled from here.
        let (sync_tx, sync_rx) = {
            let (job_tx, job_rx) = mpsc::channel::<ScSyncJob>();
            let (msg_tx, msg_rx) = mpsc::channel::<ScSyncMsg>();
            let ctx_w = ctx.clone();
            let spawned = std::thread::Builder::new()
                .name("pp-sc-sync".into())
                .spawn(move || {
                    while let Ok(job) = job_rx.recv() {
                        let result = match &job.op {
                            ScSyncOp::TrackLike { track, liked } => {
                                crate::accounts::soundcloud_set_track_like(&job.link, &track.id, *liked)
                            }
                            ScSyncOp::PlaylistLike { playlist, liked } => {
                                crate::accounts::soundcloud_set_playlist_like(&job.link, &playlist.id, *liked)
                            }
                            ScSyncOp::Follow { user, following } => {
                                crate::accounts::soundcloud_set_follow(&job.link, &user.id, *following)
                            }
                        };
                        if msg_tx.send(ScSyncMsg { op: job.op, result }).is_err() {
                            break;
                        }
                        ctx_w.request_repaint();
                    }
                });
            match spawned {
                Ok(_) => (Some(job_tx), Some(msg_rx)),
                Err(_) => (None, None),
            }
        };

        let mut app = Self {
            page: Page::Home,
            prev_page: Page::Home,
            lib_tab: LibTab::Songs,
            saves_tab: SavesTab::Songs,
            search_section: SearchSection::Songs,
            playlist_dialog: None,
            playlist_save_rx: None,
            playlist_save_seq: 0,
            lib,
            scanning: false,
            scan_rx: None,
            scan_found: 0,
            pending_restore: None,
            need_cache_save: false,
            watch_rx: None,
            watch_stop: None,
            audio,
            audio_err,
            now: None,
            playing: false,
            position: 0.0,
            duration: 0.0,
            queue: Vec::new(),
            qpos: 0,
            shuffle: settings.shuffle,
            repeat: settings.repeat.min(2),
            volume: settings.volume,
            speed: crate::audio::snap_speed(settings.playback_speed),
            speed_fade: 0.0,
            speed_fade_last: 0.0,
            volume_fade: 0.0,
            volume_fade_last: 0.0,
            drag_pos: None,
            fail_streak: 0,
            settings,
            favorites,
            scheme: brand_scheme,
            brand_scheme,
            scheme_key: None,
            hue: 252.0,
            sat: 0.70,
            synced: synced_default,
            mini_reserve: 0.0,
            loader: CoverLoader::new(ctx.clone()),
            covers: HashMap::new(),
            pending_full: HashSet::new(),
            thumbs: HashMap::new(),
            pending_thumb: HashSet::new(),
            collage: Vec::new(),
            collage_key: String::new(),
            home_anim_until: 0.0,
            home_active: false,
            home_phase: 0.0,
            home_phase_last: 0.0,
            lyrics: None,
            lyrics_key: None,
            lyrics_scroll: 0.0,
            lyrics_scroll_init: false,
            album_open: None,
            artist_open: None,
            menu: None,
            menu_rect: None,
            sort_menu: false,
            sort_rect: None,
            settings_open: false,
            eq_open: false,
            eq_save_open: false,
            eq_save_name: String::new(),
            editor: None,
            search_query: String::new(),
            search_focus: false,
            toast: None,
            logo: load_logo(ctx),
            vol_icon: load_vol_icon(ctx),
            brand_spotify,
            brand_soundcloud,
            persistent,
            pending_session,
            session_saved_at: Instant::now(),
            handoff,
            nav_anim: crate::ui::topbar::NavAnim::default(),
            scene: crate::ui::scene::SceneAnim::default(),
            welcome: WelcomeState::default(),
            welcome_bg: None,
            accounts,
            cloud_sp: CloudLib::default(),
            cloud_sc: CloudLib::default(),
            open_cloud_playlist: None,
            open_cloud_rx: None,
            open_cloud_seq: 0,
            cloud_autoplay: false,
            cloud_queue: None,
            cloud_play_rx: None,
            cloud_play_seq: 0,
            cloud_loading: false,
            sync_tx,
            sync_rx,
            search_remote: RemoteSearch::default(),
            search_dirty: false,
            search_last_query: String::new(),
            search_changed_at: 0.0,
            spotify_rx: None,
            spotify_active: false,
            spotify_ctl_rx: None,
            spotify_ctl_pending: None,
            media_rx: None,
            reset_confirm: false,
            frame_time: 0.0,
            spin: 0.0,
            wave_phase: 0.0,
            rng: seed,
            last_frame: Instant::now(),
        };
        // Load the saved library from cache first (instant), then refresh it from disk.
        if persistent && app.settings.music_folder.is_some() {
            app.start_scan(ctx);
        }
        // Linked cloud accounts load their playlists + likes right away.
        if persistent {
            for p in [Provider::SoundCloud, Provider::Spotify] {
                if app.accounts.is_connected(p) {
                    app.load_cloud_library(ctx, p);
                }
            }
        }
        // Linked accounts already made the welcome flow's choice: skip the first-run screen.
        app.skip_welcome_when_account_linked();
        app
    }

    /// A signed-in provider means the user already completed the welcome choice, so the
    /// first-run overlay is skipped automatically on every later start.
    pub fn skip_welcome_when_account_linked(&mut self) {
        if !self.welcome_due() {
            return;
        }
        if [Provider::Spotify, Provider::SoundCloud]
            .iter()
            .any(|&p| self.accounts.is_connected(p))
        {
            self.settings.onboarding_done = true;
            if self.persistent {
                self.settings.save();
            }
        }
    }

    // ───────────────────────── scanning ─────────────────────────

    pub fn start_scan(&mut self, ctx: &Context) {
        let Some(folder) = self.settings.music_folder.clone() else { return };
        self.stop_watch();
        self.pending_restore = self.current_song().map(|s| s.path.clone());
        self.scanning = true;
        self.scan_found = 0;
        // Keep cloud stream-cache entries alive across rescans (the current cloud track lives there).
        let cloud: Vec<Song> = self.lib.songs.iter().filter(|s| s.cloud).cloned().collect();
        self.lib = Library::default();
        self.lib.songs = cloud;
        self.album_open = None;
        self.artist_open = None;
        self.collage.clear();
        self.collage_key.clear();
        self.need_cache_save = false;
        self.scan_rx = Some(crate::library::spawn_scan(PathBuf::from(folder), ctx.clone()));
    }

    pub fn set_music_folder(&mut self, ctx: &Context, folder: PathBuf) {
        self.settings.music_folder = Some(folder.to_string_lossy().to_string());
        self.settings.save();
        self.start_scan(ctx);
    }

    // ───────────────────────── cloud accounts (SoundCloud / Spotify) ─────────────────────────

    pub fn cloud(&self, p: Provider) -> &CloudLib {
        match p {
            Provider::Spotify => &self.cloud_sp,
            Provider::SoundCloud => &self.cloud_sc,
        }
    }

    pub fn cloud_mut(&mut self, p: Provider) -> &mut CloudLib {
        match p {
            Provider::Spotify => &mut self.cloud_sp,
            Provider::SoundCloud => &mut self.cloud_sc,
        }
    }

    /// Tracks that live in the local folder (cloud stream-cache entries are not counted).
    pub fn local_song_count(&self) -> usize {
        self.lib.songs.iter().filter(|s| !s.cloud).count()
    }

    /// Provider driving Search and the primary Play action: SoundCloud when linked, else Spotify.
    pub fn primary_cloud(&self) -> Option<Provider> {
        [Provider::SoundCloud, Provider::Spotify]
            .into_iter()
            .find(|p| self.accounts.is_connected(*p))
    }

    pub fn cloud_any(&self) -> bool {
        self.primary_cloud().is_some()
    }

    /// True when SoundCloud is linked: the top-level Library tab becomes the SoundCloud Saves page.
    pub fn saves_active(&self) -> bool {
        self.accounts.is_connected(Provider::SoundCloud)
    }

    /// Start a fresh library fetch, discarding any in-flight one so the result reflects a just-made
    /// change (e.g. a newly created playlist).
    pub fn reload_cloud_library(&mut self, ctx: &Context, provider: Provider) {
        {
            let lib = self.cloud_mut(provider);
            lib.rx = None;
            lib.loading = false;
            lib.loaded = false;
        }
        self.load_cloud_library(ctx, provider);
    }

    /// Open the "New playlist" modal with an empty title and no tracks ticked.
    pub fn open_new_playlist_dialog(&mut self) {
        self.playlist_dialog = Some(PlaylistDialog {
            mode: PlaylistDialogMode::New,
            title: String::new(),
            public: false,
            selected: Vec::new(),
            busy: false,
            error: None,
        });
    }

    /// Open the "Add tracks" modal for a playlist the user owns.
    pub fn open_add_tracks_dialog(&mut self, playlist: RemotePlaylist) {
        self.playlist_dialog = Some(PlaylistDialog {
            mode: PlaylistDialogMode::AddTo { playlist },
            title: String::new(),
            public: false,
            selected: Vec::new(),
            busy: false,
            error: None,
        });
    }

    /// Send the playlist modal's request to the worker: create a new set, or append the ticked
    /// liked tracks to the existing one. Both writes go through the hidden WebView.
    pub fn submit_playlist_dialog(&mut self, ctx: &Context) {
        let Some(dlg) = self.playlist_dialog.clone() else { return };
        if dlg.busy {
            return;
        }
        let Some(link) = self.accounts.link(Provider::SoundCloud).cloned() else {
            if let Some(d) = self.playlist_dialog.as_mut() {
                d.error = Some("SoundCloud is not connected".to_owned());
            }
            return;
        };
        let (kind, title, public, selected) = match &dlg.mode {
            PlaylistDialogMode::New => {
                let title = dlg.title.trim().to_owned();
                if title.is_empty() {
                    if let Some(d) = self.playlist_dialog.as_mut() {
                        d.error = Some("Give the playlist a title".to_owned());
                    }
                    return;
                }
                (PlaylistSaveKind::New, title, dlg.public, dlg.selected.clone())
            }
            PlaylistDialogMode::AddTo { playlist } => {
                if dlg.selected.is_empty() {
                    if let Some(d) = self.playlist_dialog.as_mut() {
                        d.error = Some("Select at least one track".to_owned());
                    }
                    return;
                }
                (
                    PlaylistSaveKind::AddTo {
                        playlist: playlist.clone(),
                        added: dlg.selected.len(),
                    },
                    String::new(),
                    false,
                    dlg.selected.clone(),
                )
            }
        };
        if let Some(d) = self.playlist_dialog.as_mut() {
            d.busy = true;
            d.error = None;
        }
        self.playlist_save_seq += 1;
        let seq = self.playlist_save_seq;
        let (tx, rx) = mpsc::channel();
        let ctx2 = ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("pp-playlist-save".into())
            .spawn(move || {
                let result = match &kind {
                    PlaylistSaveKind::New => {
                        crate::accounts::soundcloud_create_playlist(&link, &title, public, &selected)
                            .map(PlaylistSaveOutcome::Created)
                    }
                    PlaylistSaveKind::AddTo { playlist, .. } => {
                        crate::accounts::soundcloud_add_playlist_tracks(&link, &playlist.id, &selected)
                            .map(|_| PlaylistSaveOutcome::Updated)
                    }
                };
                let _ = tx.send(PlaylistSaveMsg { seq, kind, result });
                ctx2.request_repaint();
            });
        match spawned {
            Ok(_) => self.playlist_save_rx = Some(rx),
            Err(e) => {
                if let Some(d) = self.playlist_dialog.as_mut() {
                    d.busy = false;
                    d.error = Some(format!("could not start the playlist worker: {e}"));
                }
            }
        }
    }

    /// Fetch playlists + liked tracks for a linked provider on a worker thread.
    pub fn load_cloud_library(&mut self, ctx: &Context, provider: Provider) {
        let Some(link) = self.accounts.link(provider).cloned() else { return };
        if self.cloud(provider).loading {
            return;
        }
        {
            let lib = self.cloud_mut(provider);
            lib.loading = true;
            lib.error = None;
        }
        let (tx, rx) = mpsc::channel();
        let ctx2 = ctx.clone();
        let spawned = std::thread::Builder::new()
            .name(format!("pp-cloud-{}", provider.id()))
            .spawn(move || {
                let result = fetch_cloud_library(provider, &link);
                let _ = tx.send(result);
                ctx2.request_repaint();
            });
        match spawned {
            Ok(_) => self.cloud_mut(provider).rx = Some(rx),
            Err(e) => {
                let lib = self.cloud_mut(provider);
                lib.loading = false;
                lib.error = Some(format!("could not start the cloud worker: {e}"));
            }
        }
    }

    fn reset_remote_search(&mut self) {
        self.search_remote.seq += 1;
        self.search_remote.query.clear();
        self.search_remote.provider = None;
        self.search_remote.loading = false;
        self.search_remote.error = None;
        self.search_remote.clear_results();
        self.search_remote.rx = None;
    }

    fn dispatch_remote_search(&mut self, ctx: &Context, query: &str) {
        self.search_dirty = false;
        let Some(provider) = self.primary_cloud() else { return };
        let Some(link) = self.accounts.link(provider).cloned() else { return };
        let prev_provider = self.search_remote.provider;
        let stale_query = self.search_remote.query != query;
        self.search_remote.seq += 1;
        let seq = self.search_remote.seq;
        self.search_remote.query = query.to_owned();
        self.search_remote.provider = Some(provider);
        self.search_remote.loading = true;
        self.search_remote.error = None;
        if stale_query || prev_provider != Some(provider) {
            self.search_remote.clear_results();
        }
        let (tx, rx) = mpsc::channel();
        let ctx2 = ctx.clone();
        let q = query.to_owned();
        let spawned = std::thread::Builder::new()
            .name("pp-search".into())
            .spawn(move || {
                let result = match provider {
                    Provider::SoundCloud => crate::accounts::soundcloud_search_all(&link, &q, 30),
                    Provider::Spotify => {
                        let mut link = link;
                        crate::accounts::spotify_token(&mut link)
                            .and_then(|t| crate::accounts::spotify_search(&t, &q, 20))
                    }
                };
                let _ = tx.send(CloudSearchMsg { seq, provider, result });
                ctx2.request_repaint();
            });
        match spawned {
            Ok(_) => self.search_remote.rx = Some(rx),
            Err(e) => {
                self.search_remote.loading = false;
                self.search_remote.error = Some(format!("could not start the search worker: {e}"));
            }
        }
    }

    /// Open a cloud playlist / album detail and start fetching its tracks.
    pub fn open_cloud_playlist(&mut self, ctx: &Context, provider: Provider, playlist: RemotePlaylist, autoplay: bool) {
        self.cloud_autoplay = autoplay;
        self.open_cloud_playlist = Some(OpenCloudPlaylist {
            provider,
            playlist: playlist.clone(),
            artist: None,
            tracks: Vec::new(),
            loading: true,
            error: None,
        });
        self.spawn_open_cloud_playlist(ctx, provider, &playlist.id);
    }

    /// Open a SoundCloud artist's uploads in the same detail frame as a playlist. Reached from
    /// Search → Artists (and its Follow button is mirrored there).
    pub fn open_cloud_artist(&mut self, ctx: &Context, user: RemoteUser) {
        let mut sub = user
            .permalink_url
            .trim_start_matches("https://")
            .trim_start_matches("http://")
            .trim_start_matches("soundcloud.com/")
            .trim_end_matches('/')
            .to_owned();
        if sub.is_empty() {
            sub = "SoundCloud artist".to_owned();
        }
        let playlist = RemotePlaylist {
            provider: Provider::SoundCloud,
            id: user.id.clone(),
            name: user.name.clone(),
            owner: sub,
            track_count: user.track_count,
            artwork: user.avatar.clone(),
            uri: user.permalink_url.clone(),
            is_album: false,
            owned: false,
        };
        self.cloud_autoplay = false;
        self.open_cloud_playlist = Some(OpenCloudPlaylist {
            provider: Provider::SoundCloud,
            playlist: playlist.clone(),
            artist: Some(user),
            tracks: Vec::new(),
            loading: true,
            error: None,
        });
        self.spawn_open_cloud_playlist(ctx, Provider::SoundCloud, &playlist.id);
    }

    /// Open a playlist / album found in Search: jump to the Saves page detail when SoundCloud is
    /// linked (Saves replaces the local Library), otherwise fall back to Library → Cloud.
    pub fn open_remote_playlist(&mut self, ctx: &Context, provider: Provider, playlist: RemotePlaylist) {
        self.album_open = None;
        self.artist_open = None;
        self.sort_menu = false;
        self.menu = None;
        // Opened from Search: stay on Search and show the detail there. Nothing is saved or liked
        // by merely opening an album / playlist, so it must not jump into Saves.
        if self.page == Page::Search {
            self.open_cloud_playlist(ctx, provider, playlist, false);
            return;
        }
        if provider == Provider::SoundCloud && self.saves_active() {
            self.page = Page::Library;
            self.saves_tab = if playlist.is_album { SavesTab::Albums } else { SavesTab::Playlists };
        } else {
            self.lib_tab = LibTab::Cloud;
            self.page = Page::Library;
            self.saves_tab = if playlist.is_album { SavesTab::Albums } else { SavesTab::Playlists };
        }
        self.open_cloud_playlist(ctx, provider, playlist, false);
    }

    fn spawn_open_cloud_playlist(&mut self, ctx: &Context, provider: Provider, playlist_id: &str) {
        let Some(link) = self.accounts.link(provider).cloned() else {
            if let Some(open) = self.open_cloud_playlist.as_mut() {
                open.loading = false;
                open.error = Some(format!("{} is not connected", provider.label()));
            }
            return;
        };
        self.open_cloud_seq += 1;
        let seq = self.open_cloud_seq;
        let pid = playlist_id.to_owned();
        let artist = self.open_cloud_playlist.as_ref().and_then(|o| o.artist.clone()).map(|u| u.id);
        let (tx, rx) = mpsc::channel();
        let ctx2 = ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("pp-playlist".into())
            .spawn({
                let pid = pid.clone();
                move || {
                    let call_id = pid.clone();
                    let result = match provider {
                        Provider::SoundCloud => match &artist {
                            Some(uid) => crate::accounts::soundcloud_user_tracks(&link, uid),
                            None => crate::accounts::soundcloud_playlist_tracks(&link, &call_id),
                        },
                        Provider::Spotify => {
                            let mut link = link;
                            crate::accounts::spotify_token(&mut link)
                                .and_then(|t| crate::accounts::spotify_playlist_tracks(&t, &call_id))
                        }
                    };
                    let _ = tx.send(CloudPlaylistMsg {
                        playlist_id: pid,
                        result,
                        seq,
                    });
                    ctx2.request_repaint();
                }
            });
        match spawned {
            Ok(_) => self.open_cloud_rx = Some(rx),
            Err(e) => {
                if let Some(open) = self.open_cloud_playlist.as_mut() {
                    open.loading = false;
                    open.error = Some(format!("could not start the playlist worker: {e}"));
                }
            }
        }
    }

    /// Insert (or refresh) the Song entry backing a cloud track so the existing player UI can show
    /// and play it. Cloud entries are flagged with `cloud = true` and stay out of the folder lists.
    fn inject_cloud_song(&mut self, track: &RemoteTrack, path: &str) -> usize {
        let ext = Path::new(path)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_uppercase();
        let artist = if track.artist.trim().is_empty() {
            "Unknown Artist".to_owned()
        } else {
            track.artist.clone()
        };
        let album = if track.album.trim().is_empty() {
            if track.provider == Provider::SoundCloud {
                "SoundCloud".to_owned()
            } else {
                "Spotify".to_owned()
            }
        } else {
            track.album.clone()
        };
        let song = Song {
            path: path.to_owned(),
            title: if track.title.trim().is_empty() {
                "Unknown Title".to_owned()
            } else {
                track.title.clone()
            },
            artist: artist.clone(),
            album,
            album_artist: artist,
            duration: track.duration_ms as f64 / 1000.0,
            ext,
            cover: track.artwork.clone(),
            cloud: true,
            ..Default::default()
        };
        // Match the same track across its placeholder / cached-file names: `sc-<id>.pending|m4a|mp3`.
        let stem = format!("sc-{}.", safe_id_str(&track.id));
        let same_file = |p: &str| {
            std::path::Path::new(p)
                .file_name()
                .and_then(|f| f.to_str())
                .map(|f| f.starts_with(&stem))
                .unwrap_or(false)
        };
        if let Some(i) = self
            .lib
            .songs
            .iter()
            .position(|s| s.path == path || (s.cloud && same_file(&s.path)))
        {
            self.lib.songs[i] = song;
            return i;
        }
        self.lib.songs.push(song);
        self.lib.songs.len() - 1
    }

    /// Start downloading (or reuse the cached file of) the cloud queue's current track.
    fn start_cloud_pos(&mut self, ctx: &Context) {
        let Some(cq) = self.cloud_queue.clone() else { return };
        let Some(track) = cq.tracks.get(cq.pos).cloned() else { return };
        if cq.provider != Provider::SoundCloud {
            return;
        }
        let Some(link) = self.accounts.link(Provider::SoundCloud).cloned() else {
            self.toast("SoundCloud is not connected");
            return;
        };
        self.cloud_play_seq += 1;
        let seq = self.cloud_play_seq;
        self.cloud_loading = false;
        self.cloud_play_rx = None;
        if let Some(e) = &self.audio {
            e.stop();
        }
        let cache = crate::accounts::stream_cache_dir();
        if let Some(path) = crate::accounts::soundcloud_cached_path(&cache, &track.id) {
            let p = path.to_string_lossy().to_string();
            let idx = self.inject_cloud_song(&track, &p);
            self.now = Some(idx);
            self.position = 0.0;
            self.duration = track.duration_ms as f64 / 1000.0;
            self.play_index(ctx, idx);
            return;
        }
        // Show the track right away (cover, title) while the stream caches; playback starts when
        // the download lands.
        let placeholder = cache.join(format!("sc-{}.pending", safe_id_str(&track.id)));
        let idx = self.inject_cloud_song(&track, &placeholder.to_string_lossy());
        self.now = Some(idx);
        self.playing = false;
        self.position = 0.0;
        self.duration = track.duration_ms as f64 / 1000.0;
        self.drag_pos = None;
        self.cloud_loading = true;
        self.update_scheme_for_current(ctx);
        self.toast(format!("Loading “{}”…", track.title));
        let (tx, rx) = mpsc::channel();
        let ctx2 = ctx.clone();
        let spawned = std::thread::Builder::new().name("pp-sc-stream".into()).spawn(move || {
            let result = crate::accounts::soundcloud_download(&link, &track.id, &cache);
            let _ = tx.send(CloudPlayResult { seq, track, result });
            ctx2.request_repaint();
        });
        match spawned {
            Ok(_) => self.cloud_play_rx = Some(rx),
            Err(e) => {
                self.cloud_loading = false;
                self.toast(format!("could not start the download worker: {e}"));
            }
        }
    }

    /// Play a list of cloud tracks from `idx`. SoundCloud tracks are queued and streamed through
    /// the local cache; Spotify tracks are handed to the user's active Spotify device.
    pub fn play_cloud_tracks(&mut self, ctx: &Context, provider: Provider, tracks: Vec<RemoteTrack>, idx: usize) {
        if tracks.is_empty() || idx >= tracks.len() {
            return;
        }
        if provider == Provider::Spotify {
            self.spotify_play_tracks(ctx, &tracks, idx);
            return;
        }
        let mut tracks = tracks;
        let pos = if self.shuffle {
            let cur = tracks[idx].clone();
            let mut rest: Vec<RemoteTrack> = tracks
                .into_iter()
                .enumerate()
                .filter(|(i, _)| *i != idx)
                .map(|(_, t)| t)
                .collect();
            shuffle_slice(&mut rest, &mut self.rng);
            let mut q = Vec::with_capacity(rest.len() + 1);
            q.push(cur);
            q.extend(rest);
            tracks = q;
            0
        } else {
            idx
        };
        self.spotify_active = false;
        self.cloud_queue = Some(CloudQueue { provider, tracks, pos });
        self.fail_streak = 0;
        self.start_cloud_pos(ctx);
    }

    /// Hand Spotify track URIs to the active Spotify device (Premium required by Spotify).
    pub fn spotify_play_tracks(&mut self, ctx: &Context, tracks: &[RemoteTrack], start: usize) {
        let uris: Vec<String> = tracks
            .iter()
            .skip(start)
            .map(|t| t.uri.clone())
            .filter(|u| !u.is_empty())
            .collect();
        if uris.is_empty() {
            return;
        }
        let Some(link) = self.accounts.link(Provider::Spotify).cloned() else {
            self.toast("Spotify is not connected");
            return;
        };
        let count = uris.len();
        let (tx, rx) = mpsc::channel();
        let ctx2 = ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("pp-spotify-play".into())
            .spawn(move || {
                let mut link = link;
                let res = crate::accounts::spotify_token(&mut link)
                    .and_then(|t| crate::accounts::spotify_play(&t, &uris))
                    .map(|_| "Playing on Spotify".to_owned());
                let _ = tx.send(res);
                ctx2.request_repaint();
            });
        match spawned {
            Ok(_) => {
                self.spotify_rx = Some(rx);
                self.spotify_active = true;
                self.playing = false;
                self.toast(format!(
                    "Sending {} track{} to Spotify…",
                    count,
                    if count == 1 { "" } else { "s" }
                ));
            }
            Err(e) => {
                self.spotify_active = false;
                self.toast(format!("Spotify: {e}"));
            }
        }
    }

    /// Run a Spotify transport command off the UI thread; the result is toasted in
    /// `update_all`. While one is in flight additional commands are ignored.
    fn spotify_control(&mut self, ctx: &Context, op: SpotifyCtl) {
        if self.spotify_ctl_rx.is_some() {
            return;
        }
        let Some(link) = self.accounts.link(Provider::Spotify).cloned() else {
            if let SpotifyCtl::PlayPause(paused) = op {
                // Roll the optimistic `playing` flip back.
                self.playing = paused;
            }
            self.toast("Spotify is not connected");
            return;
        };
        let (tx, rx) = mpsc::channel();
        let ctx2 = ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("pp-spotify-ctl".into())
            .spawn(move || {
                let mut link = link;
                let res = crate::accounts::spotify_token(&mut link).and_then(|t| match op {
                    SpotifyCtl::PlayPause(paused) => crate::accounts::spotify_set_paused(&t, paused),
                    SpotifyCtl::Next => crate::accounts::spotify_next(&t),
                    SpotifyCtl::Seek(ms) => crate::accounts::spotify_seek(&t, ms),
                });
                let _ = tx.send(res);
                ctx2.request_repaint();
            });
        match spawned {
            Ok(_) => {
                self.spotify_ctl_rx = Some(rx);
                self.spotify_ctl_pending = Some(op);
            }
            Err(e) => {
                if let SpotifyCtl::PlayPause(paused) = op {
                    self.playing = paused;
                }
                self.toast(format!("Spotify: {e}"));
            }
        }
    }

    /// Home Play / Shuffle when the app runs on a cloud account (no local folder): plays liked
    /// tracks, or the first playlist, or nudges the user to Search when the account is empty.
    pub fn cloud_primary_action(&mut self, ctx: &Context, shuffle: bool) {
        if self.cloud_loading {
            return;
        }
        if !shuffle && self.cloud_queue.is_some() {
            self.toggle_play(ctx);
            return;
        }
        let Some(p) = self.primary_cloud() else { return };
        if self.cloud(p).loading && !self.cloud(p).loaded {
            self.toast(format!("Still loading your {} library…", p.label()));
            return;
        }
        if shuffle && !self.shuffle {
            self.shuffle = true;
            self.settings.shuffle = true;
            self.settings.save();
        }
        let mut tracks = self.cloud(p).likes.clone();
        let first_playlist = self
            .cloud(p)
            .playlists
            .first()
            .cloned()
            .map(|pl| (pl, SavesTab::Playlists))
            .or_else(|| self.cloud(p).albums.first().cloned().map(|pl| (pl, SavesTab::Albums)));
        if tracks.is_empty() {
            if let Some((pl, tab)) = first_playlist {
                self.open_cloud_playlist(ctx, p, pl, true);
                self.page = Page::Library;
                self.saves_tab = tab;
                self.lib_tab = LibTab::Cloud;
                self.album_open = None;
                self.artist_open = None;
                return;
            }
            self.toast(format!("Search {} to find tracks to play", p.label()));
            self.page = Page::Search;
            self.search_focus = true;
            return;
        }
        if shuffle {
            shuffle_slice(&mut tracks, &mut self.rng);
        }
        self.play_cloud_tracks(ctx, p, tracks, 0);
    }

    fn poll_cloud(&mut self, ctx: &Context) {
        // 1) per-provider library loads
        for provider in [Provider::SoundCloud, Provider::Spotify] {
            let mut outcome: Option<Result<CloudPayload, String>> = None;
            let mut orphaned = false;
            if let Some(rx) = &self.cloud(provider).rx {
                match rx.try_recv() {
                    Ok(r) => outcome = Some(r),
                    Err(mpsc::TryRecvError::Empty) => {}
                    Err(mpsc::TryRecvError::Disconnected) => orphaned = true,
                }
            }
            if let Some(res) = outcome {
                let lib = self.cloud_mut(provider);
                lib.rx = None;
                lib.loading = false;
                match res {
                    Ok(payload) => {
                        lib.playlists = payload.playlists;
                        lib.likes = payload.likes;
                        lib.albums = payload.albums;
                        lib.following = payload.following;
                        lib.loaded = true;
                        lib.error = None;
                    }
                    Err(e) => lib.error = Some(e),
                }
            } else if orphaned {
                let lib = self.cloud_mut(provider);
                lib.rx = None;
                lib.loading = false;
                lib.error = Some("Cloud library request was interrupted".to_owned());
            }
        }

        // 2) open playlist track list
        let mut pl_msg: Option<CloudPlaylistMsg> = None;
        let mut pl_gone = false;
        if let Some(rx) = &self.open_cloud_rx {
            match rx.try_recv() {
                Ok(m) => pl_msg = Some(m),
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => pl_gone = true,
            }
        }
        if let Some(m) = pl_msg {
            let current = self
                .open_cloud_playlist
                .as_ref()
                .map(|o| (o.playlist.id.clone(), o.provider, o.loading));
            if let Some((id, provider, loading)) = current {
                if loading && id == m.playlist_id && m.seq == self.open_cloud_seq {
                    self.open_cloud_rx = None;
                    let autoplay = self.cloud_autoplay;
                    match m.result {
                        Ok(tracks) => {
                            let has_tracks = !tracks.is_empty();
                            if let Some(open) = self.open_cloud_playlist.as_mut() {
                                open.tracks = tracks;
                                open.loading = false;
                                open.error = if has_tracks {
                                    None
                                } else {
                                    Some("This playlist has no playable tracks".to_owned())
                                };
                            }
                            if autoplay {
                                self.cloud_autoplay = false;
                                if has_tracks {
                                    let tracks = self.open_cloud_playlist.as_ref().map(|o| o.tracks.clone()).unwrap_or_default();
                                    self.play_cloud_tracks(ctx, provider, tracks, 0);
                                }
                            }
                        }
                        Err(e) => {
                            self.cloud_autoplay = false;
                            if let Some(open) = self.open_cloud_playlist.as_mut() {
                                open.loading = false;
                                open.error = Some(e);
                            }
                        }
                    }
                }
            }
        } else if pl_gone && self.open_cloud_playlist.as_ref().is_some_and(|o| o.loading) {
            self.open_cloud_rx = None;
            self.cloud_autoplay = false;
            if let Some(open) = self.open_cloud_playlist.as_mut() {
                open.loading = false;
                open.error = Some("Playlist request was interrupted".to_owned());
            }
        }

        // 2b) playlist create / add-tracks writes
        let mut save_msg: Option<PlaylistSaveMsg> = None;
        let mut save_gone = false;
        if let Some(rx) = &self.playlist_save_rx {
            match rx.try_recv() {
                Ok(m) => save_msg = Some(m),
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => save_gone = true,
            }
        }
        if let Some(m) = save_msg {
            if m.seq == self.playlist_save_seq {
                self.playlist_save_rx = None;
                match m.result {
                    Ok(outcome) => {
                        self.playlist_dialog = None;
                        match (m.kind, outcome) {
                            (PlaylistSaveKind::New, PlaylistSaveOutcome::Created(pl)) => {
                                self.saves_tab = SavesTab::Playlists;
                                self.page = Page::Library;
                                self.album_open = None;
                                self.artist_open = None;
                                self.toast(format!("Created playlist “{}”", pl.name));
                                self.open_cloud_playlist(ctx, Provider::SoundCloud, pl, false);
                            }
                            (PlaylistSaveKind::AddTo { playlist, added }, _) => {
                                self.toast(format!(
                                    "Added {} track{} to “{}”",
                                    added,
                                    if added == 1 { "" } else { "s" },
                                    playlist.name
                                ));
                                let still_open = self
                                    .open_cloud_playlist
                                    .as_ref()
                                    .is_some_and(|o| o.provider == Provider::SoundCloud && o.playlist.id == playlist.id);
                                if still_open {
                                    if let Some(open) = self.open_cloud_playlist.as_mut() {
                                        open.playlist.track_count = open.playlist.track_count.saturating_add(added as u32);
                                        open.loading = true;
                                        open.error = None;
                                    }
                                    self.spawn_open_cloud_playlist(ctx, Provider::SoundCloud, &playlist.id);
                                }
                            }
                            _ => {}
                        }
                        self.reload_cloud_library(ctx, Provider::SoundCloud);
                    }
                    Err(e) => {
                        if let Some(d) = self.playlist_dialog.as_mut() {
                            d.busy = false;
                            d.error = Some(e);
                        }
                    }
                }
            }
        } else if save_gone && self.playlist_dialog.as_ref().is_some_and(|d| d.busy) {
            self.playlist_save_rx = None;
            if let Some(d) = self.playlist_dialog.as_mut() {
                d.busy = false;
                d.error = Some("Playlist request was interrupted".to_owned());
            }
        }

        // 3) remote search results
        let mut search_msg: Option<CloudSearchMsg> = None;
        let mut search_gone = false;
        if let Some(rx) = &self.search_remote.rx {
            match rx.try_recv() {
                Ok(m) => search_msg = Some(m),
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => search_gone = true,
            }
        }
        if let Some(m) = search_msg {
            if m.seq == self.search_remote.seq && self.search_remote.provider == Some(m.provider) {
                self.search_remote.rx = None;
                self.search_remote.loading = false;
                match m.result {
                    Ok(res) => {
                        self.search_remote.tracks = res.tracks;
                        self.search_remote.albums = res.albums;
                        self.search_remote.playlists = res.playlists;
                        self.search_remote.artists = res.artists;
                        self.search_remote.error = None;
                    }
                    Err(e) => {
                        self.search_remote.clear_results();
                        self.search_remote.error = Some(e);
                    }
                }
            }
        } else if search_gone && self.search_remote.loading {
            self.search_remote.rx = None;
            self.search_remote.loading = false;
            self.search_remote.error = Some("Search request was interrupted".to_owned());
        }

        // 4) debounced search dispatch
        let q = self.search_last_query.trim().to_owned();
        if self.search_dirty {
            if q.is_empty() {
                self.search_dirty = false;
                self.reset_remote_search();
            } else if self.frame_time - self.search_changed_at >= 0.30 {
                self.dispatch_remote_search(ctx, &q);
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(60));
            }
        }

        // 5) SoundCloud track download → play
        let mut play_msg: Option<CloudPlayResult> = None;
        let mut play_gone = false;
        if let Some(rx) = &self.cloud_play_rx {
            match rx.try_recv() {
                Ok(m) => play_msg = Some(m),
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => play_gone = true,
            }
        }
        if let Some(m) = play_msg {
            if m.seq == self.cloud_play_seq {
                self.cloud_play_rx = None;
                self.cloud_loading = false;
                match m.result {
                    Ok(path) => {
                        let p = path.to_string_lossy().to_string();
                        let idx = self.inject_cloud_song(&m.track, &p);
                        self.now = Some(idx);
                        self.position = 0.0;
                        self.play_index(ctx, idx);
                    }
                    Err(e) => {
                        self.playing = false;
                        self.toast(format!("Can't play “{}”: {}", m.track.title, e));
                    }
                }
            }
        } else if play_gone && self.cloud_loading {
            self.cloud_play_rx = None;
            self.cloud_loading = false;
            self.playing = false;
            self.toast("SoundCloud download was interrupted");
        }

        // 6) Spotify "play on device" results
        let mut sp_res: Option<Result<String, String>> = None;
        let mut sp_gone = false;
        if let Some(rx) = &self.spotify_rx {
            match rx.try_recv() {
                Ok(r) => sp_res = Some(r),
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => sp_gone = true,
            }
        }
        if let Some(res) = sp_res {
            self.spotify_rx = None;
            match res {
                Ok(msg) => {
                    // Spotify is now the active transport: drop local/cloud playback.
                    if let Some(e) = &self.audio {
                        e.stop();
                    }
                    self.spotify_active = true;
                    self.playing = true;
                    self.cloud_queue = None;
                    self.cloud_loading = false;
                    self.cloud_play_seq += 1;
                    self.cloud_play_rx = None;
                    self.toast(msg);
                }
                Err(e) => {
                    self.spotify_active = false;
                    self.playing = false;
                    self.toast(format!("Spotify: {e}"));
                }
            }
        } else if sp_gone {
            self.spotify_rx = None;
        }

        // 6b) Spotify transport control results (pause/resume, next, seek)
        let mut ctl_res: Option<Result<(), String>> = None;
        let mut ctl_gone = false;
        if let Some(rx) = &self.spotify_ctl_rx {
            match rx.try_recv() {
                Ok(r) => ctl_res = Some(r),
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => ctl_gone = true,
            }
        }
        if let Some(res) = ctl_res {
            self.spotify_ctl_rx = None;
            let op = self.spotify_ctl_pending.take();
            if let Err(e) = res {
                // A failed pause/resume puts `playing` back where it was.
                if let Some(SpotifyCtl::PlayPause(paused)) = op {
                    self.playing = paused;
                }
                self.toast(format!("Spotify: {e}"));
            }
        } else if ctl_gone {
            self.spotify_ctl_rx = None;
            self.spotify_ctl_pending = None;
        }

        // 7) SoundCloud like / follow writes: confirm with a toast, or roll the optimistic state back
        loop {
            let msg = match self.sync_rx.as_ref().map(|rx| rx.try_recv()) {
                Some(Ok(m)) => m,
                Some(Err(mpsc::TryRecvError::Empty)) | None => break,
                Some(Err(mpsc::TryRecvError::Disconnected)) => {
                    self.sync_rx = None;
                    self.sync_tx = None;
                    break;
                }
            };
            match msg.result {
                Ok(()) => {
                    let text = sync_done_text(&msg.op);
                    self.toast(text);
                }
                Err(e) => {
                    self.apply_sc_sync(&msg.op, false);
                    self.toast(format!("SoundCloud: {e}"));
                }
            }
        }
    }

    fn poll_scan(&mut self, ctx: &Context) {
        let mut events = Vec::new();
        if let Some(rx) = &self.scan_rx {
            while let Ok(ev) = rx.try_recv() {
                events.push(ev);
                if events.len() > 512 {
                    break;
                }
            }
        }
        for ev in events {
            match ev {
                crate::library::ScanEvent::Song(song) => {
                    self.lib.songs.push(song);
                    self.scan_found += 1;
                }
                crate::library::ScanEvent::Failed(msg) => {
                    self.scanning = false;
                    self.scan_rx = None;
                    self.toast(msg);
                }
                crate::library::ScanEvent::Finished => {
                    self.scanning = false;
                    self.scan_rx = None;
                    self.finish_scan(ctx);
                }
            }
        }
    }

    fn finish_scan(&mut self, ctx: &Context) {
        self.lib.rebuild();
        if let Some(path) = self.pending_restore.take() {
            if let Some(idx) = self.lib.index_of_path(&path) {
                self.now = Some(idx);
                self.queue = self.all_indices();
                self.qpos = self.queue.iter().position(|&i| i == idx).unwrap_or(0);
            } else {
                self.now = None;
                self.queue.clear();
                self.qpos = 0;
            }
        }
        if let Some(sess) = self.pending_session.take() {
            self.restore_session(ctx, sess);
        }
        self.need_cache_save = true;
        self.start_watch(ctx);
    }

    /// Resume the playback state written by the previous instance (handoff): same track, queue,
    /// position and pause state, with the saved speed / EQ / volume already in the engine.
    fn restore_session(&mut self, ctx: &Context, sess: Session) {
        let Some(track) = sess.path().map(|p| p.to_owned()) else { return };
        let Some(cur_idx) = self.lib.index_of_path(&track) else { return };
        let mut queue: Vec<usize> = Vec::new();
        for p in &sess.state.queue {
            if let Some(i) = self.lib.index_of_path(p) {
                if !queue.contains(&i) {
                    queue.push(i);
                }
            }
        }
        let qpos = queue.iter().position(|&i| i == cur_idx).unwrap_or_else(|| {
            queue.push(cur_idx);
            queue.len() - 1
        });
        self.queue = queue;
        self.qpos = qpos;
        let pos = sess.position();
        let was_playing = sess.playing();
        self.play_index(ctx, cur_idx);
        if pos > 0.5 {
            self.seek_to(ctx, pos);
        }
        if !was_playing && self.playing {
            if let Some(e) = &self.audio {
                e.pause();
            }
            self.playing = false;
            self.position = pos;
        }
        self.save_session();
    }

    /// Persist state + position atomically so a freshly launched build can pick playback up.
    pub fn save_session(&mut self) {
        if !self.persistent {
            return;
        }
        let path = self.current_song().map(|s| s.path.clone());
        let queue: Vec<String> = self
            .queue
            .iter()
            .filter_map(|&i| self.lib.songs.get(i).map(|s| s.path.clone()))
            .collect();
        let state = SessionState { path: path.clone(), queue, qpos: self.qpos, shuffle: self.shuffle, repeat: self.repeat };
        let pos = SessionPos { path, position: self.position, playing: self.playing && self.audio.is_some() };
        if let Ok(raw) = serde_json::to_string(&state) {
            write_atomic(&session_state_path(), &raw);
        }
        if let Ok(raw) = serde_json::to_string(&pos) {
            write_atomic(&session_pos_path(), &raw);
        }
        self.session_saved_at = Instant::now();
    }

    /// True when the first-run welcome flow is due: a fresh install, an install upgraded from a
    /// pre-0.1.7 build (the flag did not exist yet), or after "Reset to default".
    pub fn welcome_due(&self) -> bool {
        !self.settings.onboarding_done
    }

    /// Mark the welcome flow as completed (source chosen: Folder, Spotify or SoundCloud, and the
    /// folder picked / account connected). Persisted so it stays closed until settings are reset.
    pub fn finish_onboarding(&mut self) {
        self.settings.onboarding_done = true;
        self.welcome.connecting = None;
        self.welcome.error = None;
        if self.persistent {
            self.settings.save();
        }
    }

    /// Welcome → "Choose folder": pick a folder, adopt it, close the welcome flow and start scanning.
    pub fn choose_folder_and_finish(&mut self, ctx: &Context) {
        let picked = rfd::FileDialog::new()
            .set_title("Choose your music folder")
            .pick_folder();
        let Some(dir) = picked else { return };
        self.settings.music_folder = Some(dir.to_string_lossy().to_string());
        self.finish_onboarding();
        self.start_scan(ctx);
    }

    /// One-click connect: open the provider's sign-in page in an embedded WebView window. Once
    /// the user signs in, the worker captures the session cookie, verifies it and reports the
    /// linked account through the receiver polled by `poll_connect`.
    pub fn connect_provider(&mut self, provider: Provider) {
        if self.welcome.connecting.is_some() {
            return;
        }
        self.welcome.error = None;
        let stale_session = self.accounts.link(provider).map(|l| l.session.clone());
        match crate::accounts::start_connect(provider, stale_session) {
            Ok(rx) => self.welcome.connecting = Some((provider, rx)),
            Err(e) => self.report_connect_error(provider, e),
        }
    }

    /// Show a connect error where the user is looking: inside the welcome overlay while it is due,
    /// otherwise as a toast over Settings.
    fn report_connect_error(&mut self, provider: Provider, msg: String) {
        if self.welcome_due() {
            self.welcome.error = Some((provider, msg));
        } else {
            self.toast(format!("{}: {}", provider.label(), msg));
        }
    }

    /// Disconnect a provider from Settings and forget its tokens on disk.
    pub fn disconnect_provider(&mut self, provider: Provider) {
        self.accounts.disconnect(provider);
        if self.persistent {
            self.accounts.save();
            // Forget the provider's web session too: the persistent WebView worker wipes its
            // cookies in the shared profile, so a later sign-in starts logged out.
            std::thread::spawn(move || {
                let _ = crate::web_login::clear_provider_cookies(provider);
            });
        }
        if self.welcome.error.as_ref().is_some_and(|(p, _)| *p == provider) {
            self.welcome.error = None;
        }
        // Drop the provider's cloud library, open playlist and pending stream work.
        let lib = self.cloud_mut(provider);
        *lib = CloudLib::default();
        if provider == Provider::SoundCloud {
            // Back to the local Library page; drop any Saves-only modal state.
            self.saves_tab = SavesTab::Songs;
            self.playlist_dialog = None;
            self.playlist_save_rx = None;
            self.playlist_save_seq += 1;
            if self.lib_tab == LibTab::Cloud {
                self.lib_tab = LibTab::Songs;
            }
        }
        if self.open_cloud_playlist.as_ref().is_some_and(|o| o.provider == provider) {
            self.open_cloud_playlist = None;
            self.open_cloud_rx = None;
            self.cloud_autoplay = false;
        }
        if self.cloud_queue.as_ref().is_some_and(|q| q.provider == provider) {
            self.cloud_queue = None;
            self.cloud_play_seq += 1;
            self.cloud_play_rx = None;
            self.cloud_loading = false;
        }
        if provider == Provider::Spotify {
            self.spotify_active = false;
            self.spotify_rx = None;
            self.spotify_ctl_rx = None;
            self.spotify_ctl_pending = None;
        }
        if self.search_remote.provider == Some(provider) {
            self.reset_remote_search();
        }
        self.toast(format!("Disconnected from {}", provider.label()));
    }

    /// Drain the connect worker: on success store the link, close the welcome flow and toast;
    /// on failure surface the message.
    fn poll_connect(&mut self, ctx: &Context) {
        let Some((provider, rx)) = &self.welcome.connecting else { return };
        let provider = *provider;
        match rx.try_recv() {
            Ok(Ok(link)) => {
                self.welcome.connecting = None;
                *self.accounts.link_mut(provider) = Some(link.clone());
                if self.persistent {
                    self.accounts.save();
                }
                let who = if link.user_name.trim().is_empty() {
                    provider.label().to_owned()
                } else {
                    format!("{} · {}", provider.label(), link.user_name.trim())
                };
                self.finish_onboarding();
                // Pull the account's playlists + likes right away so the app lands in a usable state.
                self.cloud_mut(provider).loaded = false;
                self.load_cloud_library(ctx, provider);
                self.toast(format!("Connected to {who} · loading your library…"));
            }
            Ok(Err(e)) => {
                self.welcome.connecting = None;
                self.report_connect_error(provider, e);
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.welcome.connecting = None;
                self.report_connect_error(provider, "Authorization was interrupted".to_owned());
            }
        }
    }

    /// "Reset to default": everything a fresh install has, except the user's saved equalizer
    /// presets (`eq_user`), which are kept. Settings, favourites, library cache, saved session,
    /// account links and stream cache are dropped, playback stops and the welcome flow becomes
    /// due again. Callers show the welcome screen right after this returns.
    pub fn reset_to_default(&mut self, ctx: &Context) {
        self.stop_watch();
        self.scan_rx = None;
        self.scanning = false;
        self.scan_found = 0;
        self.pending_restore = None;

        if let Some(e) = &mut self.audio {
            e.stop();
            e.set_eq(EqParams {
                enabled: false,
                preamp_db: 0.0,
                gains_db: [0.0; crate::eq::BAND_COUNT],
            });
            e.set_speed(1.0);
            e.set_volume(0.8);
        }
        self.now = None;
        self.playing = false;
        self.position = 0.0;
        self.duration = 0.0;
        self.queue.clear();
        self.qpos = 0;
        self.drag_pos = None;
        self.fail_streak = 0;
        self.speed = 1.0;
        self.volume = 0.8;

        // Keep the user's saved equalizer presets across a reset so the first-run screen can be
        // shown again without losing them; the active EQ state itself returns to defaults.
        let eq_user = std::mem::take(&mut self.settings.eq_user);
        self.settings = Settings::default();
        self.settings.eq_user = eq_user;
        self.favorites.clear();
        self.shuffle = false;
        self.repeat = 0;
        self.synced = self.settings.lyrics_synced;
        self.settings_open = false;
        self.eq_open = false;
        self.eq_save_open = false;
        self.eq_save_name.clear();
        self.editor = None;
        self.menu = None;
        self.sort_menu = false;
        self.album_open = None;
        self.artist_open = None;
        self.search_query.clear();
        self.search_focus = false;
        self.welcome = WelcomeState::default();
        self.welcome_bg = None;
        self.reset_confirm = false;
        self.accounts = Accounts::default();
        self.cloud_sp = CloudLib::default();
        self.cloud_sc = CloudLib::default();
        self.open_cloud_playlist = None;
        self.open_cloud_rx = None;
        self.cloud_autoplay = false;
        self.cloud_queue = None;
        self.cloud_play_rx = None;
        self.cloud_loading = false;
        self.cloud_play_seq += 1;
        self.open_cloud_seq += 1;
        self.saves_tab = SavesTab::Songs;
        self.search_section = SearchSection::Songs;
        self.playlist_dialog = None;
        self.playlist_save_rx = None;
        self.playlist_save_seq += 1;
        self.search_remote = RemoteSearch::default();
        self.search_dirty = false;
        self.search_last_query.clear();
        self.spotify_rx = None;
        self.spotify_active = false;
        self.spotify_ctl_rx = None;
        self.spotify_ctl_pending = None;

        self.lib = Library::default();
        self.covers.clear();
        self.pending_full.clear();
        self.thumbs.clear();
        self.pending_thumb.clear();
        self.collage.clear();
        self.collage_key.clear();
        self.lyrics = None;
        self.lyrics_key = None;
        self.lyrics_scroll = 0.0;
        self.lyrics_scroll_init = false;
        self.page = Page::Home;
        self.prev_page = Page::Home;
        self.lib_tab = LibTab::Songs;
        self.scheme = self.brand_scheme;
        self.scheme_key = None;
        self.hue = 252.0;
        self.sat = 0.70;
        crate::theme::apply_selection_style(ctx, &self.scheme);

        if self.persistent {
            for p in [cache_path(), session_state_path(), session_pos_path()] {
                let _ = std::fs::remove_file(p);
            }
            let _ = std::fs::remove_dir_all(crate::accounts::stream_cache_dir());
            crate::accounts::reset_accounts();
            self.settings.save();
        }
    }

    fn stop_watch(&mut self) {
        if let Some(flag) = self.watch_stop.take() {
            flag.store(true, Ordering::Relaxed);
        }
        self.watch_rx = None;
    }

    fn start_watch(&mut self, ctx: &Context) {
        self.stop_watch();
        let Some(folder) = self.settings.music_folder.clone() else { return };
        let known = self
            .lib
            .songs
            .iter()
            .map(|s| (s.path.clone(), s.size, s.modified))
            .collect();
        let stop = Arc::new(AtomicBool::new(false));
        let rx = crate::library::spawn_watch(PathBuf::from(folder), known, stop.clone(), ctx.clone());
        self.watch_stop = Some(stop);
        self.watch_rx = Some(rx);
    }

    /// Apply incremental folder-watch changes without a full rescan or UI reset.
    fn poll_watch(&mut self, _ctx: &Context) {
        let mut msgs = Vec::new();
        if let Some(rx) = &self.watch_rx {
            while let Ok(m) = rx.try_recv() {
                msgs.push(m);
                if msgs.len() >= 128 {
                    break;
                }
            }
        }
        if msgs.is_empty() {
            return;
        }
        let cur_path = self.current_song().map(|s| s.path.clone());
        let queue_paths: Vec<String> = self
            .queue
            .iter()
            .filter_map(|&i| self.lib.songs.get(i).map(|s| s.path.clone()))
            .collect();
        let qpos_path = self
            .queue
            .get(self.qpos)
            .and_then(|&i| self.lib.songs.get(i))
            .map(|s| s.path.clone());
        let album_key = self
            .album_open
            .and_then(|i| self.lib.albums.get(i))
            .map(|a| (a.artist.to_lowercase(), a.title.to_lowercase()));
        let artist_key = self
            .artist_open
            .and_then(|i| self.lib.artists.get(i))
            .map(|a| a.name.to_lowercase());

        let mut changed = false;
        for m in msgs {
            match m {
                crate::library::WatchMsg::Upsert(songs) => {
                    for song in songs {
                        if let Some(existing) = self.lib.songs.iter_mut().find(|s| s.path == song.path) {
                            *existing = song;
                        } else {
                            self.lib.songs.push(song);
                        }
                        changed = true;
                    }
                }
                crate::library::WatchMsg::Remove(paths) => {
                    for p in paths {
                        let before = self.lib.songs.len();
                        self.lib.songs.retain(|s| s.path != p);
                        if self.lib.songs.len() != before {
                            changed = true;
                        }
                    }
                }
            }
        }
        if !changed {
            return;
        }
        self.lib.rebuild();
        self.menu = None;
        self.album_open = album_key.and_then(|(ar, ti)| {
            self.lib
                .albums
                .iter()
                .position(|a| a.artist.to_lowercase() == ar && a.title.to_lowercase() == ti)
        });
        self.artist_open = artist_key.and_then(|n| {
            self.lib
                .artists
                .iter()
                .position(|a| a.name.to_lowercase() == n)
        });

        // Keep playback and queue aimed at the same files after re-sorting / removals.
        if let Some(p) = &cur_path {
            self.now = self.lib.index_of_path(p);
            if self.now.is_none() {
                // The playing file was removed from the folder: stop cleanly.
                if let Some(e) = &self.audio {
                    e.stop();
                }
                self.playing = false;
                self.position = 0.0;
                self.duration = 0.0;
                self.drag_pos = None;
                self.fail_streak = 0;
            }
        }
        let mut new_queue: Vec<usize> = Vec::with_capacity(queue_paths.len());
        for p in &queue_paths {
            if let Some(i) = self.lib.index_of_path(p) {
                new_queue.push(i);
            }
        }
        self.qpos = qpos_path
            .as_deref()
            .and_then(|p| new_queue.iter().position(|&i| self.lib.songs[i].path == p))
            .unwrap_or(0);
        self.queue = new_queue;
        self.need_cache_save = true;
    }

    fn save_cache(&mut self) {
        if let Some(folder) = &self.settings.music_folder {
            let cache = CacheFile {
                folder: folder.clone(),
                songs: self.lib.songs.iter().filter(|s| !s.cloud).cloned().collect(),
            };
            if let Ok(s) = serde_json::to_string(&cache) {
                write_atomic(&cache_path(), &s);
            }
        }
    }

    // ───────────────────────── covers / palette ─────────────────────────

    pub fn cover_tex(&mut self, key: &Option<String>) -> Option<egui::TextureId> {
        let key = key.as_ref()?;
        if let Some(t) = self.covers.get(key) {
            return t.as_ref().map(|h| h.id());
        }
        if self.pending_full.insert(key.clone()) {
            self.loader.request_full(key);
        }
        None
    }

    fn poll_covers(&mut self, ctx: &Context) {
        let mut msgs = Vec::new();
        while let Ok(m) = self.loader.rx.try_recv() {
            msgs.push(m);
        }
        for m in msgs {
            match m {
                CoverMsg::Full { key, rgba, w, h } => {
                    self.pending_full.remove(&key);
                    let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
                    let tex = ctx.load_texture(format!("cover-{key}"), img, TextureOptions::LINEAR);
                    self.covers.insert(key, Some(tex));
                }
                CoverMsg::Thumb { key, thumb } => {
                    self.pending_thumb.remove(&key);
                    self.thumbs.insert(key.clone(), Some(thumb));
                    let cur_cover = self.current_song().and_then(|s| s.cover.clone());
                    if cur_cover.as_deref() == Some(key.as_str()) && self.scheme_key.as_deref() != Some(key.as_str()) {
                        self.apply_scheme_for(ctx, &key);
                    }
                }
                CoverMsg::Failed { key, kind } => match kind {
                    crate::covers::CoverKind::Full => {
                        self.pending_full.remove(&key);
                        self.covers.insert(key, None);
                    }
                    crate::covers::CoverKind::Thumb => {
                        self.pending_thumb.remove(&key);
                        self.thumbs.insert(key.clone(), None);
                        let cur_cover = self.current_song().and_then(|s| s.cover.clone());
                        if cur_cover.as_deref() == Some(key.as_str()) {
                            self.scheme = self.brand_scheme;
                            self.scheme_key = None;
                            self.hue = 252.0;
                            self.sat = 0.70;
                            crate::theme::apply_selection_style(ctx, &self.scheme);
                        }
                    }
                },
            }
        }
    }

    fn apply_scheme_for(&mut self, ctx: &Context, key: &str) {
        if let Some(Some(thumb)) = self.thumbs.get(key) {
            let (hue, sat) = seed_from_thumb(thumb);
            let sat = sat.max(0.28);
            self.scheme = Scheme::from_hue(hue, sat);
            self.hue = hue;
            self.sat = sat;
            self.scheme_key = Some(key.to_owned());
            crate::theme::apply_selection_style(ctx, &self.scheme);
        }
    }

    fn update_scheme_for_current(&mut self, ctx: &Context) {
        let cover = self.current_song().and_then(|s| s.cover.clone());
        match cover {
            Some(key) => {
                if self.scheme_key.as_deref() == Some(key.as_str()) {
                    return;
                }
                match self.thumbs.get(&key) {
                    Some(Some(_)) => self.apply_scheme_for(ctx, &key),
                    Some(None) => {
                        if self.scheme_key.is_some() || self.hue != 252.0 || self.sat != 0.70 {
                            self.scheme = self.brand_scheme;
                            self.scheme_key = None;
                            self.hue = 252.0;
                            self.sat = 0.70;
                            crate::theme::apply_selection_style(ctx, &self.scheme);
                        }
                    }
                    None => {
                        if self.pending_thumb.insert(key.clone()) {
                            self.loader.request_thumb(&key);
                        }
                    }
                }
            }
            None => {
                if self.scheme_key.is_some() || self.hue != 252.0 || self.sat != 0.70 {
                    self.scheme = self.brand_scheme;
                    self.scheme_key = None;
                    self.hue = 252.0;
                    self.sat = 0.70;
                    crate::theme::apply_selection_style(ctx, &self.scheme);
                }
            }
        }
    }

    /// Build the home collage of organic-shaped covers (rebuilt when the track's cover set changes).
    fn update_collage(&mut self, ctx: &Context) {
        if self.page != Page::Home || self.welcome_due() {
            return;
        }
        // Candidate covers: current track first, then distinct covers across the library.
        let mut candidates: Vec<String> = Vec::new();
        let mut seen = HashSet::new();
        let cur_cov = self.now.and_then(|i| self.lib.songs.get(i)).and_then(|s| s.cover.clone());
        if let Some(c) = cur_cov {
            if seen.insert(c.clone()) {
                candidates.push(c);
            }
        }
        let len = self.lib.songs.len();
        if len > 0 {
            // deterministic spread across the library
            let stride = (len / 9).max(1);
            let mut i = (self.now.unwrap_or(0) + stride) % len;
            for _ in 0..len.min(60) {
                if candidates.len() >= 8 {
                    break;
                }
                if let Some(c) = &self.lib.songs[i].cover {
                    if seen.insert(c.clone()) {
                        candidates.push(c.clone());
                    }
                }
                i = (i + stride.max(1)) % len;
            }
        }
        let mut ready: Vec<(String, Thumb)> = Vec::new();
        for c in candidates {
            if ready.len() >= 5 {
                break;
            }
            match self.thumbs.get(&c) {
                Some(Some(t)) => ready.push((c, t.clone())),
                Some(None) => {}
                None => {
                    if self.pending_thumb.insert(c.clone()) {
                        self.loader.request_thumb(&c);
                    }
                }
            }
        }
        let sig: String = ready.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>().join("|");
        if sig == self.collage_key && (sig.is_empty() || !self.collage.is_empty()) {
            return;
        }
        // Slots: big centre, left, right, bottom-left, bottom-right.
        const SLOTS: [(f32, f32, f32); 5] = [
            (0.500, 0.460, 0.600),
            (0.115, 0.255, 0.175),
            (0.878, 0.585, 0.220),
            (0.230, 0.870, 0.240),
            (0.770, 0.875, 0.255),
        ];
        const ORDER_FOR_COUNT: [[usize; 5]; 6] = [
            [0, 0, 0, 0, 0],
            [0, 0, 0, 0, 0],
            [0, 2, 0, 0, 0],
            [0, 1, 2, 0, 0],
            [0, 1, 2, 4, 0],
            [0, 1, 2, 3, 4],
        ];
        let count = ready.len().min(5);
        let mut collage = Vec::new();
        if count > 0 {
            let slots = ORDER_FOR_COUNT[count];
            for (n, (key, thumb)) in ready.iter().take(count).enumerate() {
                let slot_idx = slots[n];
                let (cx, cy, size) = SLOTS[slot_idx];
                let (shape, rot) = match slot_idx {
                    0 => (BlobShape::Droplet, -16.0),
                    1 => (BlobShape::Circle, 0.0),
                    2 => (BlobShape::Pebble, 18.0),
                    3 => (BlobShape::Squircle, -13.0),
                    _ => (BlobShape::Pebble, 24.0),
                };
                let out = if slot_idx == 0 { 420 } else { 260 };
                let tex = blob_texture(ctx, thumb, out, shape, rot, &format!("blob-{key}-{slot_idx}"));
                collage.push(CollageItem { tex, cx, cy, size });
            }
        }
        self.collage = collage;
        self.collage_key = sig;
        self.home_anim_until = ctx.input(|i| i.time) + HOME_ANIM_SECS as f64;
    }

    /// True while the Home collage intro is still settling (drives the extra repaint budget).
    pub fn home_animating(&self, now: f64) -> bool {
        self.page == Page::Home && (now < self.home_anim_until || self.scanning)
    }

    // ───────────────────────── playback ─────────────────────────

    pub fn current_song(&self) -> Option<&Song> {
        self.now.and_then(|i| self.lib.songs.get(i))
    }

    fn next_rand(&mut self) -> u64 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng = x;
        x
    }

    fn shuffle_indices(&mut self, v: &mut [usize]) {
        for i in (1..v.len()).rev() {
            let j = (self.next_rand() as usize) % (i + 1);
            v.swap(i, j);
        }
    }

    pub fn all_indices(&self) -> Vec<usize> {
        (0..self.lib.songs.len())
            .filter(|&i| !self.lib.songs[i].cloud)
            .collect()
    }

    /// Sorted view of all songs (Library → Songs).
    pub fn sorted_indices(&self) -> Vec<usize> {
        let mut v: Vec<usize> = (0..self.lib.songs.len())
            .filter(|&i| !self.lib.songs[i].cloud)
            .collect();
        let songs = &self.lib.songs;
        match self.settings.sort {
            1 => v.sort_by(|&a, &b| {
                (songs[a].artist.to_lowercase(), songs[a].title.to_lowercase())
                    .cmp(&(songs[b].artist.to_lowercase(), songs[b].title.to_lowercase()))
            }),
            2 => v.sort_by(|&a, &b| {
                (songs[a].album.to_lowercase(), songs[a].disc_track()).cmp(&(songs[b].album.to_lowercase(), songs[b].disc_track()))
            }),
            3 => v.sort_by(|&a, &b| songs[b].duration.partial_cmp(&songs[a].duration).unwrap_or(std::cmp::Ordering::Equal)),
            _ => v.sort_by(|&a, &b| {
                (songs[a].title.to_lowercase(), songs[a].artist.to_lowercase())
                    .cmp(&(songs[b].title.to_lowercase(), songs[b].artist.to_lowercase()))
            }),
        }
        v
    }

    /// Play `order[idx]`, using `order` as the queue.
    pub fn play_from(&mut self, ctx: &Context, order: Vec<usize>, idx: usize) {
        if order.is_empty() || idx >= order.len() {
            return;
        }
        let current = order[idx];
        // Local playback takes over from any cloud queue / Spotify session.
        self.spotify_active = false;
        self.cloud_queue = None;
        self.cloud_play_seq += 1;
        self.cloud_play_rx = None;
        self.cloud_loading = false;
        if self.shuffle {
            let mut rest: Vec<usize> = order.into_iter().enumerate().filter(|(i, _)| *i != idx).map(|(_, v)| v).collect();
            self.shuffle_indices(&mut rest);
            self.queue = Vec::with_capacity(rest.len() + 1);
            self.queue.push(current);
            self.queue.extend(rest);
            self.qpos = 0;
        } else {
            self.queue = order;
            self.qpos = idx;
        }
        self.fail_streak = 0;
        self.start_queue_pos(ctx);
    }

    pub fn play_all(&mut self, ctx: &Context, shuffled: bool) {
        let mut order = self.all_indices();
        if order.is_empty() {
            return;
        }
        if shuffled && !self.shuffle {
            self.shuffle_indices(&mut order);
            // play in the shuffled order without permanently flipping the shuffle mode
            let was = self.shuffle;
            self.shuffle = false;
            self.play_from(ctx, order, 0);
            self.shuffle = was;
            // when shuffle mode is on the queue already got shuffled above; force queue exactly as ordered
            if was {
                // play_from with shuffle=true re-shuffled the tail; acceptable
            }
        } else if shuffled {
            self.shuffle_indices(&mut order);
            self.play_from(ctx, order, 0);
        } else {
            self.play_from(ctx, order, 0);
        }
    }

    fn start_queue_pos(&mut self, ctx: &Context) {
        let Some(&idx) = self.queue.get(self.qpos) else { return };
        self.play_index(ctx, idx);
    }

    pub fn play_index(&mut self, ctx: &Context, idx: usize) {
        let Some(song) = self.lib.songs.get(idx).cloned() else { return };
        self.spotify_active = false;
        self.now = Some(idx);
        self.position = 0.0;
        self.duration = song.duration.max(0.0);
        self.drag_pos = None;
        self.lyrics = None;
        self.lyrics_key = None;
        self.lyrics_scroll = 0.0;
        self.lyrics_scroll_init = false;
        let path = PathBuf::from(&song.path);
        match &mut self.audio {
            Some(engine) => match engine.play_file(&path) {
                Ok(dur) => {
                    if let Some(d) = dur {
                        if d > 0.0 {
                            self.duration = d;
                        }
                    }
                    self.playing = true;
                    self.audio_err = None;
                }
                Err(e) => {
                    self.playing = false;
                    self.fail_streak += 1;
                    self.toast(format!("Can't play “{}”: {}", song.title, e));
                }
            },
            None => {
                self.playing = false;
                self.toast("No audio output device");
            }
        }
        self.update_scheme_for_current(ctx);
        self.save_session();
    }

    pub fn toggle_play(&mut self, ctx: &Context) {
        // Spotify owns the transport: pause / resume on the active Spotify device.
        if self.spotify_active {
            let was_playing = self.playing;
            self.playing = !was_playing;
            self.spotify_control(ctx, SpotifyCtl::PlayPause(was_playing));
            self.save_session();
            return;
        }
        // Cloud queue active on a cloud track: pause / resume, or replay through the stream cache.
        if let Some(idx) = self.now {
            let is_cloud = self.lib.songs.get(idx).map(|s| s.cloud).unwrap_or(false);
            if is_cloud && self.cloud_queue.is_some() {
                if self.cloud_loading {
                    return;
                }
                let finished = self.audio.as_ref().map(|e| e.finished()).unwrap_or(true);
                if self.playing {
                    if let Some(e) = &self.audio {
                        e.pause();
                    }
                    self.playing = false;
                } else if finished {
                    self.start_cloud_pos(ctx);
                    return;
                } else {
                    if let Some(e) = &self.audio {
                        e.resume();
                    }
                    self.playing = true;
                }
                self.save_session();
                return;
            }
        }
        let Some(idx) = self.now else {
            // nothing loaded yet: start the library
            let order = self.all_indices();
            if order.is_empty() {
                return;
            }
            if self.shuffle {
                let mut order = order;
                self.shuffle_indices(&mut order);
                self.play_from(ctx, order, 0);
            } else {
                self.play_from(ctx, order, 0);
            }
            return;
        };
        let finished = self.audio.as_ref().map(|e| e.finished()).unwrap_or(true);
        if finished && !self.playing {
            // replay from the start of this track
            self.play_index(ctx, idx);
            return;
        }
        if self.playing {
            if let Some(e) = &self.audio {
                e.pause();
            }
            self.playing = false;
        } else {
            if let Some(e) = &self.audio {
                e.resume();
            }
            self.playing = true;
        }
        self.save_session();
    }

    pub fn next_track(&mut self, ctx: &Context, auto: bool) {
        // Spotify owns the transport: skip on the active device (repeat-one replays the track).
        if self.spotify_active {
            if auto && self.repeat == 2 {
                self.seek_to(ctx, 0.0);
            } else {
                self.spotify_control(ctx, SpotifyCtl::Next);
            }
            return;
        }
        // Cloud queue (SoundCloud): advance through downloaded tracks.
        if let Some(cq) = &mut self.cloud_queue {
            if cq.tracks.is_empty() {
                return;
            }
            if auto && self.repeat == 2 {
                self.start_cloud_pos(ctx);
                return;
            }
            if cq.pos + 1 < cq.tracks.len() {
                cq.pos += 1;
                self.start_cloud_pos(ctx);
            } else if self.repeat == 1 || !auto {
                cq.pos = 0;
                self.start_cloud_pos(ctx);
            } else {
                self.playing = false;
                self.position = self.duration;
                if let Some(e) = &self.audio {
                    e.pause();
                }
            }
            return;
        }
        if self.queue.is_empty() {
            return;
        }
        if auto && self.repeat == 2 {
            self.start_queue_pos(ctx);
            return;
        }
        if self.qpos + 1 < self.queue.len() {
            self.qpos += 1;
            self.start_queue_pos(ctx);
        } else if self.repeat == 1 || !auto {
            // wrap (repeat all, or manual next at the end)
            if self.shuffle && auto {
                let mut tail: Vec<usize> = self.all_indices();
                self.shuffle_indices(&mut tail);
                if let Some(cur) = self.now {
                    tail.retain(|&x| x != cur);
                }
                self.queue = tail;
            }
            if self.queue.is_empty() {
                return;
            }
            self.qpos = 0;
            self.start_queue_pos(ctx);
        } else {
            // end of queue, repeat off: stop at end of current track
            self.playing = false;
            self.position = self.duration;
            if let Some(e) = &self.audio {
                e.pause();
            }
        }
    }

    pub fn prev_track(&mut self, ctx: &Context) {
        if self.spotify_active {
            self.seek_to(ctx, 0.0);
            return;
        }
        if let Some(cq) = &mut self.cloud_queue {
            if cq.tracks.is_empty() || self.position > 3.0 {
                self.seek_to(ctx, 0.0);
                return;
            }
            if cq.pos > 0 {
                cq.pos -= 1;
            } else {
                cq.pos = cq.tracks.len().saturating_sub(1);
            }
            self.start_cloud_pos(ctx);
            return;
        }
        if self.position > 3.0 || self.queue.is_empty() {
            self.seek_to(ctx, 0.0);
            return;
        }
        if self.qpos > 0 {
            self.qpos -= 1;
        } else {
            self.qpos = self.queue.len().saturating_sub(1);
        }
        self.start_queue_pos(ctx);
    }

    pub fn seek_to(&mut self, ctx: &Context, secs: f64) {
        if self.spotify_active {
            // Remote duration is not tracked locally; only clamp when it is known.
            let upper = if self.duration > 0.0 { self.duration } else { secs.max(0.0) };
            let pos = secs.clamp(0.0, upper);
            self.position = pos;
            self.spotify_control(ctx, SpotifyCtl::Seek((pos * 1000.0).round() as u64));
            self.save_session();
            return;
        }
        let pos = secs.clamp(0.0, self.duration.max(0.0));
        if let Some(e) = &self.audio {
            if e.seek(pos) {
                self.position = pos;
            }
        }
        self.save_session();
    }

    pub fn seek_delta(&mut self, ctx: &Context, delta: f64) {
        let base = self.drag_pos.unwrap_or(self.position);
        self.seek_to(ctx, base + delta);
    }

    pub fn toggle_shuffle(&mut self, ctx: &Context) {
        self.shuffle = !self.shuffle;
        self.settings.shuffle = self.shuffle;
        self.settings.save();
        if let Some(cq) = &mut self.cloud_queue {
            if self.shuffle {
                if cq.pos < cq.tracks.len() {
                    let cur = cq.tracks.remove(cq.pos);
                    shuffle_slice(&mut cq.tracks, &mut self.rng);
                    cq.tracks.insert(0, cur);
                    cq.pos = 0;
                }
            }
            let _ = ctx;
            return;
        }
        if self.now.is_some() {
            if self.shuffle {
                let cur = self.queue.get(self.qpos).copied();
                let mut tail: Vec<usize> = self.all_indices();
                if let Some(c) = cur {
                    tail.retain(|&x| x != c);
                }
                self.shuffle_indices(&mut tail);
                self.queue.clear();
                if let Some(c) = cur {
                    self.queue.push(c);
                }
                self.queue.extend(tail);
                self.qpos = 0;
            } else {
                let cur = self.now.unwrap_or(0);
                self.queue = self.all_indices();
                self.qpos = self.queue.iter().position(|&x| x == cur).unwrap_or(0);
            }
        }
        let _ = ctx;
        self.save_session();
    }

    pub fn cycle_repeat(&mut self, ctx: &Context) {
        self.repeat = (self.repeat + 1) % 3;
        self.settings.repeat = self.repeat;
        self.settings.save();
        let _ = ctx;
        self.save_session();
    }

    pub fn is_favorite(&self, song: &Song) -> bool {
        if song.cloud {
            // Stream-cache entries mirror the SoundCloud like, not the folder favourites list.
            return self
                .cloud_track_for_song(song)
                .map(|t| self.is_track_liked(&t))
                .unwrap_or(false);
        }
        self.favorites.contains(&song.path)
    }

    pub fn toggle_favorite(&mut self, song: &Song) {
        if song.cloud {
            if let Some(track) = self.cloud_track_for_song(song) {
                self.toggle_track_like(&track);
            }
            return;
        }
        if self.favorites.contains(&song.path) {
            self.favorites.remove(&song.path);
        } else {
            self.favorites.insert(song.path.clone());
        }
        let mut v: Vec<String> = self.favorites.iter().cloned().collect();
        v.sort();
        self.settings.favorites = v;
        self.settings.save();
    }

    /// The SoundCloud track behind a stream-cache `Song` (matches `sc-<id>.pending|m4a|mp3`).
    fn cloud_track_for_song(&self, song: &Song) -> Option<RemoteTrack> {
        if !song.cloud {
            return None;
        }
        let cq = self.cloud_queue.as_ref()?;
        if cq.provider != Provider::SoundCloud {
            return None;
        }
        let cur = cq.current()?;
        let stem = format!("sc-{}.", safe_id_str(&cur.id));
        let matches = std::path::Path::new(&song.path)
            .file_name()
            .and_then(|f| f.to_str())
            .map(|f| f.starts_with(&stem))
            .unwrap_or(false);
        matches.then(|| cur.clone())
    }

    // ───────────────────── SoundCloud like / follow sync ─────────────────────

    pub fn is_track_liked(&self, track: &RemoteTrack) -> bool {
        self.cloud(track.provider).likes.iter().any(|t| t.id == track.id)
    }

    /// A liked playlist / album is any SoundCloud set in the library that the user does not own.
    pub fn is_playlist_liked(&self, pl: &RemotePlaylist) -> bool {
        if pl.provider != Provider::SoundCloud {
            return false;
        }
        let lib = self.cloud(Provider::SoundCloud);
        lib.playlists
            .iter()
            .chain(lib.albums.iter())
            .any(|p| p.id == pl.id && !p.owned)
    }

    pub fn is_following(&self, user_id: &str) -> bool {
        self.cloud(Provider::SoundCloud).following.iter().any(|u| u.id == user_id)
    }

    fn set_track_liked_local(&mut self, track: &RemoteTrack, liked: bool) {
        let lib = self.cloud_mut(track.provider);
        if liked {
            if !lib.likes.iter().any(|t| t.id == track.id) {
                lib.likes.insert(0, track.clone());
            }
        } else {
            lib.likes.retain(|t| t.id != track.id);
        }
    }

    fn set_playlist_liked_local(&mut self, pl: &RemotePlaylist, liked: bool) {
        let lib = self.cloud_mut(Provider::SoundCloud);
        let list = if pl.is_album { &mut lib.albums } else { &mut lib.playlists };
        if liked {
            if !list.iter().any(|p| p.id == pl.id) {
                let mut copy = pl.clone();
                copy.owned = false;
                // Own sets lead the merged list; freshly liked sets slot in right after them.
                let at = list.iter().take_while(|x| x.owned).count();
                list.insert(at.min(list.len()), copy);
            }
        } else {
            // Unlike never drops a set the user owns (it was never a like).
            list.retain(|p| p.id != pl.id || p.owned);
        }
    }

    fn set_following_local(&mut self, user: &RemoteUser, following: bool) {
        let lib = self.cloud_mut(Provider::SoundCloud);
        if following {
            if !lib.following.iter().any(|u| u.id == user.id) {
                lib.following.insert(0, user.clone());
            }
        } else {
            lib.following.retain(|u| u.id != user.id);
        }
    }

    /// Apply (or, with `on == false`, roll back) one queued sync op on the local cloud state.
    fn apply_sc_sync(&mut self, op: &ScSyncOp, on: bool) {
        match op {
            ScSyncOp::TrackLike { track, liked } => {
                self.set_track_liked_local(track, if on { *liked } else { !*liked });
            }
            ScSyncOp::PlaylistLike { playlist, liked } => {
                self.set_playlist_liked_local(playlist, if on { *liked } else { !*liked });
            }
            ScSyncOp::Follow { user, following } => {
                self.set_following_local(user, if on { *following } else { !*following });
            }
        }
    }

    fn enqueue_sync(&mut self, op: ScSyncOp) -> bool {
        let Some(link) = self.accounts.link(Provider::SoundCloud).cloned() else {
            self.toast("SoundCloud is not connected");
            return false;
        };
        let Some(tx) = &self.sync_tx else {
            self.toast("SoundCloud sync worker is not running");
            return false;
        };
        if tx.send(ScSyncJob { link, op }).is_err() {
            self.toast("SoundCloud sync worker is not running");
            return false;
        }
        true
    }

    /// Heart on a remote track (player heart, Saves rows, Search rows, playlist tracks).
    pub fn toggle_track_like(&mut self, track: &RemoteTrack) {
        if track.provider != Provider::SoundCloud || track.id.trim().is_empty() {
            return;
        }
        let liked = !self.is_track_liked(track);
        self.set_track_liked_local(track, liked);
        if !self.enqueue_sync(ScSyncOp::TrackLike { track: track.clone(), liked }) {
            self.set_track_liked_local(track, !liked);
        }
    }

    /// Like / unlike a SoundCloud playlist or album (same endpoint on SoundCloud's side).
    pub fn toggle_playlist_like(&mut self, pl: &RemotePlaylist) {
        if pl.provider != Provider::SoundCloud || pl.id.trim().is_empty() {
            return;
        }
        let liked = !self.is_playlist_liked(pl);
        self.set_playlist_liked_local(pl, liked);
        if !self.enqueue_sync(ScSyncOp::PlaylistLike { playlist: pl.clone(), liked }) {
            self.set_playlist_liked_local(pl, !liked);
        }
    }

    /// Follow / unfollow a SoundCloud artist.
    pub fn toggle_follow(&mut self, user: &RemoteUser) {
        if user.id.trim().is_empty() {
            return;
        }
        let following = !self.is_following(&user.id);
        self.set_following_local(user, following);
        if !self.enqueue_sync(ScSyncOp::Follow { user: user.clone(), following }) {
            self.set_following_local(user, !following);
        }
    }

    pub fn set_volume(&mut self, v: f32) {
        self.volume = v.clamp(0.0, 1.0);
        if let Some(e) = &mut self.audio {
            e.set_volume(self.volume);
        }
    }

    pub fn set_volume_and_save(&mut self, v: f32) {
        self.set_volume(v);
        self.settings.volume = self.volume;
        self.settings.save();
    }

    /// Set the playback speed (snapped to 0.6..=1.4 in 0.1 steps); takes effect live.
    pub fn set_speed(&mut self, v: f32) {
        let v = crate::audio::snap_speed(v);
        if (v - self.speed).abs() < 1e-4 {
            return;
        }
        self.speed = v;
        self.settings.playback_speed = v;
        if let Some(e) = &self.audio {
            e.set_speed(v);
        }
    }

    fn poll_audio(&mut self, ctx: &Context) {
        if !self.playing {
            return;
        }
        let Some(e) = &self.audio else {
            self.playing = false;
            return;
        };
        let pos = e.position();
        let ended = e.finished() || (self.duration > 0.5 && pos >= self.duration + 0.25);
        self.position = pos;
        if self.persistent && self.session_saved_at.elapsed().as_millis() >= 700 {
            self.save_session();
        }
        if ended {
            if self.fail_streak >= 5 {
                self.playing = false;
                self.fail_streak = 0;
                self.toast("Playback stopped: too many files failed to play");
                return;
            }
            self.next_track(ctx, true);
        }
    }

    // ───────────────────────── navigation ─────────────────────────

    pub fn open_now_playing(&mut self) {
        if matches!(self.page, Page::Home | Page::Search | Page::Library) {
            self.prev_page = self.page;
        }
        self.page = Page::NowPlaying;
    }

    pub fn back_from_now_playing(&mut self) {
        self.page = self.prev_page;
    }

    pub fn open_lyrics(&mut self) {
        let path = self.current_song().map(|s| s.path.clone());
        if let Some(p) = path {
            if self.lyrics_key.as_deref() != Some(p.as_str()) {
                self.lyrics = lyrics::load_for(Path::new(&p));
                self.lyrics_key = Some(p);
                self.lyrics_scroll_init = false;
                self.lyrics_scroll = 0.0;
            }
        }
        self.page = Page::Lyrics;
    }

    pub fn toast(&mut self, msg: impl Into<String>) {
        self.toast = Some(Toast {
            text: msg.into(),
            until: self.frame_time + 4.5,
        });
    }

    pub fn pick_folder(&mut self, ctx: &Context) {
        if let Some(dir) = rfd::FileDialog::new().set_title("Choose your music folder").pick_folder() {
            self.settings_open = false;
            self.set_music_folder(ctx, dir);
        }
    }

    // ───────────────────────── equalizer ─────────────────────────

    pub fn eq_params(&self) -> EqParams {
        EqParams {
            enabled: self.settings.eq_enabled,
            preamp_db: self.settings.eq_preamp,
            gains_db: self.settings.eq_bands,
        }
    }

    /// Push the current EQ settings into the audio engine (takes effect live on the playing track).
    pub fn push_eq(&mut self) {
        let params = self.eq_params();
        if let Some(e) = &self.audio {
            e.set_eq(params);
        }
    }

    pub fn toggle_eq_enabled(&mut self) {
        self.settings.eq_enabled = !self.settings.eq_enabled;
        self.push_eq();
        self.settings.save();
    }

    pub fn eq_set_preset(&mut self, idx: usize) {
        if let Some(p) = eq::PRESETS.get(idx) {
            self.settings.eq_preset = idx as u8;
            self.settings.eq_bands = p.gains;
            self.settings.eq_preamp = 0.0;
            self.settings.eq_enabled = true;
            self.push_eq();
            self.settings.save();
        }
    }

    pub fn eq_set_band(&mut self, band: usize, db: f32) {
        if band < eq::BAND_COUNT {
            self.settings.eq_bands[band] = db.clamp(-eq::MAX_DB, eq::MAX_DB);
            self.settings.eq_preset = eq::CUSTOM_PRESET;
            self.push_eq();
        }
    }

    pub fn eq_set_preamp(&mut self, db: f32) {
        self.settings.eq_preamp = db.clamp(-eq::MAX_DB, eq::MAX_DB);
        self.settings.eq_preset = eq::CUSTOM_PRESET;
        self.push_eq();
    }

    /// Persist EQ state after a drag ends (called on pointer release by the EQ panel).
    pub fn eq_save(&mut self) {
        self.settings.save();
    }

    /// Index into `settings.eq_user` when the active preset is a user preset.
    pub fn eq_active_user(&self) -> Option<usize> {
        eq::user_preset_index(self.settings.eq_preset).filter(|&i| i < self.settings.eq_user.len())
    }

    /// Save the current preamp + ten bands as a named user preset and select it.
    /// Returns the index of the stored preset. An existing preset with the same name is overwritten.
    pub fn eq_save_user_preset(&mut self, name: &str) -> Option<usize> {
        let name = name.trim();
        let name = if name.is_empty() {
            format!("My preset {}", self.settings.eq_user.len() + 1)
        } else {
            name.chars().take(28).collect::<String>()
        };
        let preset = eq::UserPreset {
            name: name.clone(),
            preamp_db: self.settings.eq_preamp,
            gains_db: self.settings.eq_bands,
        };
        let idx = if let Some(i) = self.settings.eq_user.iter().position(|p| p.name.eq_ignore_ascii_case(&name)) {
            self.settings.eq_user[i] = preset;
            i
        } else {
            if self.settings.eq_user.len() >= 60 {
                self.toast("Preset limit reached (60)");
                return None;
            }
            self.settings.eq_user.push(preset);
            self.settings.eq_user.len() - 1
        };
        self.settings.eq_preset = eq::user_preset_code(idx);
        self.settings.eq_enabled = true;
        self.push_eq();
        self.settings.save();
        self.toast(format!("Preset “{name}” saved"));
        Some(idx)
    }

    pub fn eq_apply_user_preset(&mut self, i: usize) {
        let Some(p) = self.settings.eq_user.get(i).cloned() else { return };
        self.settings.eq_preset = eq::user_preset_code(i);
        self.settings.eq_bands = p.gains_db;
        self.settings.eq_preamp = p.preamp_db;
        self.settings.eq_enabled = true;
        self.push_eq();
        self.settings.save();
    }

    pub fn eq_delete_user_preset(&mut self, i: usize) {
        if i >= self.settings.eq_user.len() {
            return;
        }
        let active = self.settings.eq_preset;
        let was_active = eq::user_preset_index(active) == Some(i);
        self.settings.eq_user.remove(i);
        if was_active {
            self.settings.eq_preset = eq::CUSTOM_PRESET;
        } else if let Some(a) = eq::user_preset_index(active) {
            if a > i {
                self.settings.eq_preset = eq::user_preset_code(a - 1);
            }
        }
        self.settings.save();
        self.toast("Preset deleted");
    }

    pub fn eq_status_text(&self) -> String {
        let name = eq::preset_label(self.settings.eq_preset, &self.settings.eq_user);
        if self.settings.eq_enabled {
            if self.settings.eq_preset == 0 {
                "On · Flat".to_owned()
            } else {
                format!("On · {name}")
            }
        } else if self.settings.eq_preset == 0 || self.settings.eq_preset == eq::CUSTOM_PRESET {
            "Off".to_owned()
        } else {
            format!("Off · {name}")
        }
    }

    // ───────────────────────── metadata editor ─────────────────────────

    pub fn open_editor(&mut self, idx: usize) {
        let Some(song) = self.lib.songs.get(idx) else { return };
        if song.cloud {
            self.menu = None;
            self.toast("Cloud tracks have no local tags to edit");
            return;
        }
        let unknown = |v: &str, what: &str| {
            if v.eq_ignore_ascii_case(what) || v.eq_ignore_ascii_case("unknown") {
                String::new()
            } else {
                v.to_owned()
            }
        };
        self.editor = Some(EditorState {
            path: song.path.clone(),
            title: unknown(&song.title, "unknown title"),
            artist: unknown(&song.artist, "unknown artist"),
            album: unknown(&song.album, "unknown album"),
            album_artist: unknown(&song.album_artist, "unknown artist"),
            track: song.track.map(|t| t.to_string()).unwrap_or_default(),
            year: song.year.map(|y| y.to_string()).unwrap_or_default(),
            error: None,
        });
        self.menu = None;
        self.sort_menu = false;
    }

    fn editor_fail(&mut self, msg: String) {
        if let Some(ed) = self.editor.as_mut() {
            ed.error = Some(msg);
        }
    }

    /// Validate the editor fields, write them into the file tag, then reload that track.
    pub fn save_editor(&mut self, ctx: &Context) {
        let Some(ed) = self.editor.clone() else { return };
        let edited_path = ed.path.clone();
        let title = ed.title.trim().to_owned();
        if title.is_empty() {
            self.editor_fail("Title cannot be empty".into());
            return;
        }
        let track = match ed.track.trim() {
            "" => None,
            t => match t.parse::<u32>() {
                Ok(n) if n >= 1 && n <= 999 => Some(n),
                _ => {
                    self.editor_fail("Track must be a number from 1 to 999".into());
                    return;
                }
            },
        };
        let year = match ed.year.trim() {
            "" => None,
            y => match y.parse::<u32>() {
                Ok(n) if n >= 1 && n <= 9999 => Some(n),
                _ => {
                    self.editor_fail("Year must be a number like 2024".into());
                    return;
                }
            },
        };
        let edit = TagEdit {
            title,
            artist: ed.artist.trim().to_owned(),
            album: ed.album.trim().to_owned(),
            album_artist: ed.album_artist.trim().to_owned(),
            track,
            year,
        };
        let path = PathBuf::from(&ed.path);
        if let Err(e) = write_tags(&path, &edit) {
            self.editor_fail(e.clone());
            self.toast(format!("Couldn't save tags: {e}"));
            return;
        }

        // Remember where playback / open album / artist views point, then re-key them after rebuild.
        let cur_path = self.current_song().map(|s| s.path.clone());
        let queue_paths: Vec<String> = self
            .queue
            .iter()
            .filter_map(|&i| self.lib.songs.get(i).map(|s| s.path.clone()))
            .collect();
        let qpos_path = self
            .queue
            .get(self.qpos)
            .and_then(|&i| self.lib.songs.get(i))
            .map(|s| s.path.clone());
        let album_key = self
            .album_open
            .and_then(|i| self.lib.albums.get(i))
            .map(|a| (a.artist.to_lowercase(), a.title.to_lowercase()));
        let artist_key = self
            .artist_open
            .and_then(|i| self.lib.artists.get(i))
            .map(|a| a.name.to_lowercase());

        let Some(fresh) = probe_song(&path) else {
            self.editor_fail("Tags were saved, but the file could not be re-read".into());
            return;
        };
        if let Some(existing) = self.lib.songs.iter_mut().find(|s| s.path == fresh.path) {
            *existing = fresh;
        } else {
            self.lib.songs.push(fresh);
        }
        self.lib.rebuild();
        if let Some(p) = &cur_path {
            self.now = self.lib.index_of_path(p);
        }
        let mut new_queue: Vec<usize> = Vec::with_capacity(queue_paths.len());
        for p in &queue_paths {
            if let Some(i) = self.lib.index_of_path(p) {
                new_queue.push(i);
            }
        }
        self.qpos = qpos_path
            .as_deref()
            .and_then(|p| new_queue.iter().position(|&i| self.lib.songs[i].path == p))
            .unwrap_or(0);
        self.queue = new_queue;
        self.album_open = album_key.and_then(|(ar, ti)| {
            self.lib
                .albums
                .iter()
                .position(|a| a.artist.to_lowercase() == ar && a.title.to_lowercase() == ti)
        });
        self.artist_open = artist_key.and_then(|n| {
            self.lib
                .artists
                .iter()
                .position(|a| a.name.to_lowercase() == n)
        });
        self.need_cache_save = true;
        self.editor = None;
        self.update_scheme_for_current(ctx);
        // A tag rewrite can shift the audio data inside the file; restart the decoder for the
        // edited track if it is the one currently playing, keeping the playback position.
        let edited_is_current = self
            .now
            .and_then(|i| self.lib.songs.get(i))
            .map(|s| s.path == edited_path)
            .unwrap_or(false);
        if edited_is_current && self.playing {
            let resume_at = self.position;
            if let Some(idx) = self.now {
                self.play_index(ctx, idx);
                if self.playing && resume_at > 0.25 {
                    self.seek_to(ctx, resume_at);
                }
            }
        }
        self.toast("Metadata saved");
    }

    // ───────────────────────── frame ─────────────────────────

    fn handle_keys(&mut self, ctx: &Context) {
        let typing = ctx.wants_keyboard_input();
        let (space, left, right, esc, up, down, ctrl_f, f6, f7, f8) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::Space),
                i.key_pressed(egui::Key::ArrowLeft),
                i.key_pressed(egui::Key::ArrowRight),
                i.key_pressed(egui::Key::Escape),
                i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::ArrowDown),
                i.modifiers.command && i.key_pressed(egui::Key::F),
                // Local fallback when the keyboard (or OS) delivers plain F6/F7/F8.
                i.key_pressed(egui::Key::F6),
                i.key_pressed(egui::Key::F7),
                i.key_pressed(egui::Key::F8),
            )
        });
        let modal_open = self.settings_open
            || self.eq_open
            || self.editor.is_some()
            || self.welcome_due()
            || self.reset_confirm;
        if ctrl_f && !modal_open {
            self.page = Page::Search;
            self.search_focus = true;
            return;
        }
        if esc {
            if self.reset_confirm {
                self.reset_confirm = false;
                return;
            }
            if self.welcome_due() {
                return; // the welcome overlay has its own "Skip for now"
            }
            if self.editor.is_some() {
                self.editor = None;
                return;
            }
            if self.eq_open {
                self.eq_open = false;
                return;
            }
            if self.settings_open {
                self.settings_open = false;
                return;
            }
            if self.menu.is_some() {
                self.menu = None;
                return;
            }
            if self.sort_menu {
                self.sort_menu = false;
                return;
            }
            match self.page {
                Page::Lyrics => self.page = Page::NowPlaying,
                Page::NowPlaying => self.back_from_now_playing(),
                Page::Library => {
                    if self.album_open.is_some() || self.artist_open.is_some() {
                        self.album_open = None;
                        self.artist_open = None;
                    } else {
                        self.page = Page::Home;
                    }
                }
                Page::Search => {
                    if !self.search_query.is_empty() {
                        self.search_query.clear();
                    } else {
                        ctx.memory_mut(|m| m.surrender_focus(egui::Id::new("pp-search")));
                        self.page = Page::Home;
                    }
                }
                Page::Home => {}
            }
            return;
        }
        if typing || modal_open {
            return;
        }
        if f6 {
            self.seek_to(ctx, 0.0);
        } else if f7 {
            self.toggle_play(ctx);
        } else if f8 {
            self.next_track(ctx, false);
        } else if space {
            self.toggle_play(ctx);
        } else if left {
            self.seek_delta(ctx, -5.0);
        } else if right {
            self.seek_delta(ctx, 5.0);
        } else if up && !matches!(self.page, Page::Lyrics) {
            // Up/Down nudge volume
            self.set_volume_and_save(self.volume + 0.05);
            ctx.request_repaint();
        } else if down && !matches!(self.page, Page::Lyrics) {
            self.set_volume_and_save(self.volume - 0.05);
            ctx.request_repaint();
        }
    }

    pub fn update_all(&mut self, ctx: &Context) {
        let now_time = ctx.input(|i| i.time);
        let dt = (now_time - self.frame_time).clamp(0.0, 0.1) as f32;
        self.frame_time = now_time;
        // Global media keys (and Fn+F6/F7/F8 delivered as media keys) run even when a modal is
        // open or the window is unfocused/minimised.
        if let Some(rx) = &self.media_rx {
            let mut cmds = Vec::new();
            while let Ok(cmd) = rx.try_recv() {
                cmds.push(cmd);
            }
            for cmd in cmds {
                match cmd {
                    crate::hotkeys::MediaCmd::RestartTrack => self.seek_to(ctx, 0.0),
                    crate::hotkeys::MediaCmd::TogglePlay => self.toggle_play(ctx),
                    crate::hotkeys::MediaCmd::NextTrack => self.next_track(ctx, false),
                }
            }
        }
        if self.page == Page::Home {
            if !self.home_active {
                self.home_active = true;
                self.home_anim_until = now_time + HOME_ANIM_SECS as f64;
            }
        } else {
            self.home_active = false;
        }
        if self.playing {
            self.spin = (self.spin + dt * 0.8) % std::f32::consts::TAU;
            self.wave_phase = (self.wave_phase + dt * 2.0) % (std::f32::consts::TAU * 256.0);
        }
        self.last_frame = Instant::now();
        if self.handoff.swap(false, Ordering::SeqCst) {
            // A freshly launched build asked us to step aside: flush state and close.
            self.save_session();
            self.settings.volume = self.volume;
            self.settings.playback_speed = self.speed;
            self.settings.save();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        self.poll_scan(ctx);
        self.poll_watch(ctx);
        self.poll_covers(ctx);
        self.poll_audio(ctx);
        self.poll_connect(ctx);
        self.poll_cloud(ctx);
        self.update_scheme_for_current(ctx);
        self.handle_keys(ctx);
        self.update_collage(ctx);
        if self.need_cache_save {
            self.need_cache_save = false;
            self.save_cache();
        }
        if let Some(t) = &self.toast {
            if self.frame_time > t.until {
                self.toast = None;
            }
        }
    }
}

impl Song {
    fn disc_track(&self) -> u32 {
        self.track.unwrap_or(u32::MAX)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_wav(path: &Path) {
        let sr: u32 = 8000;
        let data_len: u32 = sr;
        let mut d = Vec::with_capacity(44 + data_len as usize);
        d.extend_from_slice(b"RIFF");
        d.extend_from_slice(&(36 + data_len).to_le_bytes());
        d.extend_from_slice(b"WAVEfmt ");
        d.extend_from_slice(&16u32.to_le_bytes());
        d.extend_from_slice(&1u16.to_le_bytes());
        d.extend_from_slice(&1u16.to_le_bytes());
        d.extend_from_slice(&sr.to_le_bytes());
        d.extend_from_slice(&(sr * 2).to_le_bytes());
        d.extend_from_slice(&2u16.to_le_bytes());
        d.extend_from_slice(&16u16.to_le_bytes());
        d.extend_from_slice(b"data");
        d.extend_from_slice(&data_len.to_le_bytes());
        d.resize(44 + data_len as usize, 0);
        std::fs::write(path, d).unwrap();
    }

    #[test]
    fn editor_validates_and_writes_metadata_back() {
        let dir = std::env::temp_dir().join(format!("ppc_editor_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("plain track.wav");
        write_wav(&path);
        let ctx = eframe::egui::Context::default();
        let mut app = PixelPlayer::headless(&ctx);
        let song = crate::library::probe_song(&path).expect("temp wav scans");
        app.lib.songs.push(song);
        app.lib.rebuild();
        app.now = Some(0);

        app.open_editor(0);
        {
            let ed = app.editor.as_mut().unwrap();
            ed.title = "Edited Title".into();
            ed.artist = "pastel_ghost".into();
            ed.album = "Edited Album".into();
            ed.album_artist = String::new();
            ed.track = "abc".into();
            ed.year = "2023".into();
        }
        app.save_editor(&ctx);
        // Invalid track keeps the editor open with an error and leaves the file untouched.
        assert!(app.editor.is_some());
        assert!(app.editor.as_ref().unwrap().error.as_deref().unwrap_or("").contains("Track"));
        assert_eq!(crate::library::probe_song(&path).unwrap().title, "plain track");

        app.editor.as_mut().unwrap().track = "7".into();
        app.save_editor(&ctx);
        assert!(app.editor.is_none(), "save should close the editor");
        assert_eq!(app.toast.as_ref().map(|t| t.text.as_str()), Some("Metadata saved"));
        let idx = app.now.unwrap();
        let s = &app.lib.songs[idx];
        assert_eq!(s.title, "Edited Title");
        assert_eq!(s.artist, "Pastel Ghost");
        assert_eq!(s.album, "Edited Album");
        assert_eq!(s.album_artist, "Pastel Ghost");
        assert_eq!(s.track, Some(7));
        assert_eq!(s.year, Some(2023));
        // Persisted in the file as well.
        let reread = crate::library::probe_song(&path).unwrap();
        assert_eq!(reread.title, "Edited Title");
        assert_eq!(reread.artist, "Pastel Ghost");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sc_sync_optimistic_state_rolls_back_and_keeps_owned_playlists() {
        let ctx = eframe::egui::Context::default();
        let mut app = PixelPlayer::headless(&ctx);
        let track = RemoteTrack {
            provider: Provider::SoundCloud,
            id: "t1".into(),
            title: "T".into(),
            ..Default::default()
        };
        let set = |id: &str, owned: bool, is_album: bool| RemotePlaylist {
            provider: Provider::SoundCloud,
            id: id.into(),
            name: id.into(),
            owned,
            is_album,
            ..Default::default()
        };
        let user = RemoteUser { id: "u1".into(), name: "Artist".into(), ..Default::default() };
        let op = ScSyncOp::TrackLike { track: track.clone(), liked: true };
        app.apply_sc_sync(&op, true);
        assert!(app.is_track_liked(&track));
        app.apply_sc_sync(&op, false);
        assert!(!app.is_track_liked(&track));
        // Duplicate likes never double-insert.
        app.apply_sc_sync(&op, true);
        app.apply_sc_sync(&op, true);
        assert_eq!(app.cloud_sc.likes.iter().filter(|t| t.id == "t1").count(), 1);

        // Owned playlists stay put; liked ones slot in after the owned block.
        let owned = set("own", true, false);
        let liked = set("pl", false, false);
        let album = set("al", false, true);
        app.cloud_sc.playlists.push(owned.clone());
        app.apply_sc_sync(&ScSyncOp::PlaylistLike { playlist: owned.clone(), liked: false }, true);
        assert!(app.cloud_sc.playlists.iter().any(|p| p.id == "own" && p.owned));
        assert!(!app.is_playlist_liked(&owned));
        app.apply_sc_sync(&ScSyncOp::PlaylistLike { playlist: liked.clone(), liked: true }, true);
        assert_eq!(app.cloud_sc.playlists.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), vec!["own", "pl"]);
        assert!(app.is_playlist_liked(&liked));
        app.apply_sc_sync(&ScSyncOp::PlaylistLike { playlist: liked.clone(), liked: false }, true);
        assert_eq!(app.cloud_sc.playlists.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), vec!["own"]);
        // Albums share the playlist-like endpoint and live in their own list.
        app.apply_sc_sync(&ScSyncOp::PlaylistLike { playlist: album.clone(), liked: true }, true);
        assert!(app.cloud_sc.albums.iter().any(|p| p.id == "al" && !p.owned));
        assert!(app.is_playlist_liked(&album));
        app.apply_sc_sync(&ScSyncOp::PlaylistLike { playlist: album.clone(), liked: false }, true);
        assert!(app.cloud_sc.albums.is_empty());

        let follow = ScSyncOp::Follow { user: user.clone(), following: true };
        app.apply_sc_sync(&follow, true);
        assert!(app.is_following("u1"));
        app.apply_sc_sync(&follow, false);
        assert!(!app.is_following("u1"));
        app.apply_sc_sync(&follow, true);
        app.apply_sc_sync(&follow, true);
        assert_eq!(app.cloud_sc.following.iter().filter(|u| u.id == "u1").count(), 1);

        // Remote search results are scoped to the provider that produced them.
        let mut rs = RemoteSearch::default();
        assert!(!rs.results_for(None));
        rs.provider = Some(Provider::SoundCloud);
        assert!(rs.results_for(Some(Provider::SoundCloud)));
        assert!(!rs.results_for(Some(Provider::Spotify)));
    }
}
