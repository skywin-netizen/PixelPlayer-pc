// Application state and playback / queue logic.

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
use std::sync::mpsc::Receiver;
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
}

#[derive(Serialize, Deserialize)]
struct CacheFile {
    folder: String,
    songs: Vec<Song>,
}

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

    /// True for the real app (reads/writes settings + session); false for headless tests.
    pub persistent: bool,
    /// A previous instance handed playback over: restore once the library scan finishes.
    pub pending_session: Option<Session>,
    pub session_saved_at: Instant,
    /// Set by the handoff watcher thread when a newer instance asks this one to quit.
    pub handoff: Arc<AtomicBool>,
    pub frame_time: f64,
    pub spin: f32,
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
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9E3779B97F4A7C15)
            | 1;

        let mut app = Self {
            page: Page::Home,
            prev_page: Page::Home,
            lib_tab: LibTab::Songs,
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
            persistent,
            pending_session,
            session_saved_at: Instant::now(),
            handoff,
            frame_time: 0.0,
            spin: 0.0,
            rng: seed,
            last_frame: Instant::now(),
        };
        // Load the saved library from cache first (instant), then refresh it from disk.
        if persistent && app.settings.music_folder.is_some() {
            app.start_scan(ctx);
        }
        app
    }

    // ───────────────────────── scanning ─────────────────────────

    pub fn start_scan(&mut self, ctx: &Context) {
        let Some(folder) = self.settings.music_folder.clone() else { return };
        self.stop_watch();
        self.pending_restore = self.current_song().map(|s| s.path.clone());
        self.scanning = true;
        self.scan_found = 0;
        self.lib = Library::default();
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
                self.queue = (0..self.lib.songs.len()).collect();
                self.qpos = idx;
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
                songs: self.lib.songs.clone(),
            };
            if let Ok(s) = serde_json::to_string(&cache) {
                let _ = std::fs::write(cache_path(), s);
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
                        self.apply_scheme_for(&key);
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
                        }
                    }
                },
            }
        }
    }

    fn apply_scheme_for(&mut self, key: &str) {
        if let Some(Some(thumb)) = self.thumbs.get(key) {
            let (hue, sat) = seed_from_thumb(thumb);
            let sat = sat.max(0.28);
            self.scheme = Scheme::from_hue(hue, sat);
            self.hue = hue;
            self.sat = sat;
            self.scheme_key = Some(key.to_owned());
        }
    }

    fn update_scheme_for_current(&mut self) {
        let cover = self.current_song().and_then(|s| s.cover.clone());
        match cover {
            Some(key) => {
                if self.scheme_key.as_deref() == Some(key.as_str()) {
                    return;
                }
                match self.thumbs.get(&key) {
                    Some(Some(_)) => self.apply_scheme_for(&key),
                    Some(None) => {
                        self.scheme = self.brand_scheme;
                        self.scheme_key = None;
                        self.hue = 252.0;
                        self.sat = 0.70;
                    }
                    None => {
                        if self.pending_thumb.insert(key.clone()) {
                            self.loader.request_thumb(&key);
                        }
                    }
                }
            }
            None => {
                self.scheme = self.brand_scheme;
                self.scheme_key = None;
                self.hue = 252.0;
                self.sat = 0.70;
            }
        }
    }

    /// Build the home collage of organic-shaped covers (rebuilt when the track's cover set changes).
    fn update_collage(&mut self, ctx: &Context) {
        if self.page != Page::Home {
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
        (0..self.lib.songs.len()).collect()
    }

    /// Sorted view of all songs (Library → Songs).
    pub fn sorted_indices(&self) -> Vec<usize> {
        let mut v: Vec<usize> = (0..self.lib.songs.len()).collect();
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
        self.update_scheme_for_current();
        self.save_session();
    }

    pub fn toggle_play(&mut self, ctx: &Context) {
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

    pub fn seek_to(&mut self, _ctx: &Context, secs: f64) {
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
        self.favorites.contains(&song.path)
    }

    pub fn toggle_favorite(&mut self, song: &Song) {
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
        self.update_scheme_for_current();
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
        let (space, left, right, esc, up, down, ctrl_f) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::Space),
                i.key_pressed(egui::Key::ArrowLeft),
                i.key_pressed(egui::Key::ArrowRight),
                i.key_pressed(egui::Key::Escape),
                i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::ArrowDown),
                i.modifiers.command && i.key_pressed(egui::Key::F),
            )
        });
        let modal_open = self.settings_open || self.eq_open || self.editor.is_some();
        if ctrl_f && !modal_open {
            self.page = Page::Search;
            self.search_focus = true;
            return;
        }
        if esc {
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
        if space {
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
        if self.playing {
            self.spin = (self.spin + dt * 0.8) % std::f32::consts::TAU;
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
        self.update_scheme_for_current();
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
}
