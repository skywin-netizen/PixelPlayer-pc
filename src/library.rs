// Tag scanning for a single music folder. Pure Rust metadata via lofty.

use crate::model::{covers_dir, Song};
use lofty::prelude::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::UNIX_EPOCH;

pub const SUPPORTED_EXT: &[&str] = &["mp3", "flac", "wav", "ogg", "oga", "m4a", "aac"];

pub enum ScanEvent {
    Song(Song),
    Finished,
    Failed(String),
}

pub fn hash_bytes(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{:016x}", h)
}

fn store_cover(bytes: &[u8], covers: &Path) -> Option<String> {
    if bytes.len() < 64 {
        return None;
    }
    let key = hash_bytes(bytes);
    let path = covers.join(&key);
    if !path.exists() {
        std::fs::write(&path, bytes).ok()?;
    }
    Some(key)
}

fn non_empty(s: Option<std::borrow::Cow<'_, str>>) -> Option<String> {
    s.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty())
}

fn read_song(path: &Path, covers: &Path, folder_art: &mut HashMap<PathBuf, Option<String>>) -> Option<Song> {
    // Content first: mislabeled containers (an MP4/AAC file named .mp3, etc.) must still parse.
    let probe = lofty::probe::Probe::open(path).ok()?.guess_file_type().ok()?;
    let tagged = probe.read().ok()?;
    let props = tagged.properties();
    let tag = tagged.primary_tag().or_else(|| tagged.first_tag());

    let meta = std::fs::metadata(path).ok()?;
    let size = meta.len();
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_uppercase())
        .unwrap_or_default();

    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Unknown")
        .to_owned();

    let mut cover: Option<String> = None;
    let mut title = None;
    let mut artist = None;
    let mut album = None;
    let mut album_artist = None;
    let mut track = None;
    let mut year = None;

    if let Some(t) = tag {
        title = non_empty(t.title());
        artist = non_empty(t.artist());
        album = non_empty(t.album());
        album_artist = non_empty(t.get_string(&lofty::tag::ItemKey::AlbumArtist).map(|s| s.into()));
        track = t.track();
        year = t.year();
        if let Some(pic) = t.pictures().first() {
            cover = store_cover(pic.data(), covers);
        }
    }

    if cover.is_none() {
        let dir = path.parent().unwrap_or(Path::new(".")).to_path_buf();
        let cached = folder_art.entry(dir.clone()).or_insert_with(|| {
            let mut found = None;
            if let Ok(rd) = std::fs::read_dir(&dir) {
                let mut names: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
                names.sort();
                'outer: for want in ["cover", "folder", "front", "artwork", "album"] {
                    for p in &names {
                        let is_img = p
                            .extension()
                            .and_then(|e| e.to_str())
                            .map(|e| matches!(e.to_ascii_lowercase().as_str(), "jpg" | "jpeg" | "png" | "webp" | "bmp"))
                            .unwrap_or(false);
                        let stem_ok = p
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .map(|s| s.eq_ignore_ascii_case(want))
                            .unwrap_or(false);
                        if is_img && stem_ok {
                            if let Ok(bytes) = std::fs::read(p) {
                                found = store_cover(&bytes, covers);
                            }
                            break 'outer;
                        }
                    }
                }
            }
            found
        });
        cover = cached.clone();
    }

    let duration = props.duration().as_secs_f64();
    let sample_rate = props.sample_rate();
    let bit_depth = props.bit_depth();
    let mut bitrate = props.audio_bitrate();
    if bitrate.is_none() && duration > 0.0 {
        bitrate = Some(((size as f64 * 8.0) / duration / 1000.0).round() as u32);
    }
    if duration <= 0.0 && path.extension().map(|e| e.eq_ignore_ascii_case("wav")).unwrap_or(false) {
        // Header-less WAV fallback: estimate from PCM size
        let bytes_per_sec = sample_rate.unwrap_or(44100) as f64 * (bit_depth.unwrap_or(16) as f64 / 8.0);
        if bytes_per_sec > 0.0 {
            return Some(Song {
                path: path.to_string_lossy().to_string(),
                title: title.unwrap_or(stem),
                artist: artist.unwrap_or_else(|| "Unknown Artist".into()),
                album: album.unwrap_or_else(|| "Unknown Album".into()),
                album_artist: album_artist.unwrap_or_default(),
                track,
                year,
                duration: size as f64 / bytes_per_sec,
                sample_rate,
                bit_depth,
                bitrate,
                ext,
                cover,
                size,
                modified,
            });
        }
    }

    let artist_final = artist.unwrap_or_else(|| "Unknown Artist".into());
    Some(Song {
        path: path.to_string_lossy().to_string(),
        title: title.unwrap_or(stem),
        artist: artist_final.clone(),
        album: album.unwrap_or_else(|| "Unknown Album".into()),
        album_artist: album_artist.unwrap_or(artist_final),
        track,
        year,
        duration,
        sample_rate,
        bit_depth,
        bitrate,
        ext,
        cover,
        size,
        modified,
    })
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    if depth > 16 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_dir() {
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                if name.starts_with('.') || name.eq_ignore_ascii_case("$RECYCLE.BIN") || name.eq_ignore_ascii_case("System Volume Information") {
                    continue;
                }
            }
            walk(&path, out, depth + 1);
        } else if ft.is_file() {
            let is_audio = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| SUPPORTED_EXT.contains(&e.to_ascii_lowercase().as_str()))
                .unwrap_or(false);
            if is_audio {
                out.push(path);
            }
        }
    }
}

/// Blocking scan — used by tests and by the background thread.
pub fn scan_folder(folder: &Path) -> Vec<Song> {
    let covers = covers_dir();
    let mut files = Vec::new();
    walk(folder, &mut files, 0);
    files.sort();
    let mut folder_art = HashMap::new();
    files.iter().filter_map(|p| read_song(p, &covers, &mut folder_art)).collect()
}

pub fn spawn_scan(folder: PathBuf, ctx: eframe::egui::Context) -> Receiver<ScanEvent> {
    let (tx, rx): (Sender<ScanEvent>, _) = channel();
    std::thread::spawn(move || {
        if !folder.is_dir() {
            let _ = tx.send(ScanEvent::Failed(format!("Folder not found: {}", folder.display())));
            ctx.request_repaint();
            return;
        }
        let covers = covers_dir();
        let mut files = Vec::new();
        walk(&folder, &mut files, 0);
        files.sort();
        let mut folder_art = HashMap::new();
        let mut found = 0usize;
        for (i, p) in files.iter().enumerate() {
            if let Some(song) = read_song(p, &covers, &mut folder_art) {
                found += 1;
                if tx.send(ScanEvent::Song(song)).is_err() {
                    return;
                }
            }
            if i % 8 == 0 {
                ctx.request_repaint();
            }
        }
        let _ = found;
        let _ = tx.send(ScanEvent::Finished);
        ctx.request_repaint();
    });
    rx
}
