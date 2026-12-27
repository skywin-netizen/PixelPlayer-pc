// Tag scanning for a single music folder. Pure Rust metadata via lofty.

use crate::model::{covers_dir, Song};
use lofty::prelude::*;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

pub const SUPPORTED_EXT: &[&str] = &["mp3", "flac", "wav", "ogg", "oga", "m4a", "aac"];

pub enum ScanEvent {
    Song(Song),
    Finished,
    Failed(String),
}

/// Incremental changes from the folder watcher.
pub enum WatchMsg {
    Upsert(Vec<Song>),
    Remove(Vec<String>),
}

/// Artist/title/track guessed from a file name.
pub struct NameGuess {
    pub artist: String,
    pub title: Option<String>,
    pub track: Option<u32>,
}

fn split_dash(s: &str) -> Option<(String, String)> {
    // "Artist - Title" and unicode dash variants (spaced or en/em dash unspaced).
    const SEPS: &[&str] = &[" - ", " – ", " — ", " ‒ ", " ― ", "–", "—", "‒", "―"];
    let mut best: Option<(usize, usize)> = None;
    for sep in SEPS {
        if let Some(pos) = s.find(sep) {
            let cand = (pos, sep.len());
            if best.map(|(p, _)| pos < p).unwrap_or(true) {
                best = Some(cand);
            }
        }
    }
    let (pos, len) = best?;
    let left = s[..pos].trim();
    let right = s[pos + len..].trim();
    if left.is_empty() || right.is_empty() {
        return None;
    }
    Some((left.to_owned(), right.to_owned()))
}

fn split_pipe(s: &str) -> Option<(String, String)> {
    let pos = s.find('|')?;
    let left = s[..pos].trim();
    let right = s[pos + 1..].trim();
    if left.is_empty() || right.is_empty() {
        return None;
    }
    Some((left.to_owned(), right.to_owned()))
}

fn split_bracket_prefix(s: &str) -> Option<(String, String)> {
    let open = s.chars().next()?;
    let close = match open {
        '[' => ']',
        '(' => ')',
        _ => return None,
    };
    let end = s[1..].find(close)? + 1;
    let artist = s[1..end].trim();
    let rest = s[end + 1..].trim_start_matches(|c: char| {
        c.is_whitespace() || matches!(c, '-' | '–' | '—' | ':' | '|' | '~' | '/' | '•')
    }).trim();
    if artist.is_empty() || rest.is_empty() {
        return None;
    }
    Some((artist.to_owned(), rest.to_owned()))
}

/// Strip a leading track number: `01. `, `01) `, `[01] `, `(01) `, `01 - `.
fn strip_track_prefix(s: &str) -> Option<(u32, String)> {
    let bytes = s.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    // bracketed number: [01] / (01)
    if matches!(bytes[0], b'[' | b'(') {
        let close = if bytes[0] == b'[' { b']' } else { b')' };
        if let Some(rel) = bytes[1..].iter().position(|&b| b == close) {
            let end = rel + 1;
            let digits = s[1..end].trim();
            if !digits.is_empty() && digits.len() <= 3 && digits.bytes().all(|b| b.is_ascii_digit()) {
                let n: u32 = digits.parse().ok()?;
                let rest = s[end + 1..].trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '.' | ')' | ':' | '-' | '–' | '—')).trim();
                if n > 0 && !rest.is_empty() {
                    return Some((n, rest.to_owned()));
                }
            }
        }
        return None;
    }
    let dlen = bytes.iter().take(4).take_while(|b| b.is_ascii_digit()).count();
    if dlen == 0 || dlen > 3 {
        return None;
    }
    let n: u32 = s[..dlen].parse().ok()?;
    if n == 0 {
        return None;
    }
    let tail = &s[dlen..];
    let rest = if let Some(r) = tail.strip_prefix('.').or_else(|| tail.strip_prefix(')')).or_else(|| tail.strip_prefix(':')) {
        r.trim()
    } else if let Some(r) = tail.strip_prefix(" - ").or_else(|| tail.strip_prefix(" – ")).or_else(|| tail.strip_prefix(" — ")) {
        r.trim()
    } else {
        return None;
    };
    if rest.is_empty() {
        return None;
    }
    Some((n, rest.to_owned()))
}

/// Five file-name patterns recognised when the artist tag is missing:
/// 1. `Artist - Title` (spaced hyphen)
/// 2. `Artist – Title` / `Artist — Title` (en/em dash, spaced or not)
/// 3. `Artist | Title`
/// 4. `[Artist] Title` / `(Artist) Title`
/// 5. `01. Artist - Title`, `01 - Artist - Title`, `01) Artist - Title`, `[01] Artist - Title`
pub fn guess_from_filename(stem: &str) -> Option<NameGuess> {
    let s = stem.trim();
    if s.is_empty() {
        return None;
    }
    // 5. Numbered files: strip the track number, then apply the separator rules to the rest.
    if let Some((num, rest)) = strip_track_prefix(s) {
        if let Some((a, t)) = split_dash(&rest).or_else(|| split_pipe(&rest)) {
            return Some(NameGuess { artist: a, title: Some(t), track: Some(num) });
        }
        // "01 - Title" has no artist field: do not mistake the number for an artist.
        return None;
    }
    // 4. Bracketed artist prefix.
    if let Some((a, t)) = split_bracket_prefix(s) {
        return Some(NameGuess { artist: a, title: Some(t), track: None });
    }
    // 3. Pipe separator.
    if let Some((a, t)) = split_pipe(s) {
        return Some(NameGuess { artist: a, title: Some(t), track: None });
    }
    // 1 + 2. Dash separators.
    if let Some((a, t)) = split_dash(s) {
        return Some(NameGuess { artist: a, title: Some(t), track: None });
    }
    None
}

/// File-name guess + alias-database cleanup. First the five separator patterns
/// (`Artist - Title`, dashes, pipes, brackets, numbered), then a known artist name glued to the
/// title (`T-Pain Buy U a Drank`, `pastel ghost iris`). The artist is canonicalized through the
/// nickname DB, so `p4stel gh0st - iris` becomes `Pastel Ghost` + `iris`.
pub fn guess_metadata(stem: &str) -> Option<NameGuess> {
    if let Some(mut g) = guess_from_filename(stem) {
        g.artist = crate::artists_db::resolve_artist_field(&g.artist);
        return Some(g);
    }
    let m = crate::artists_db::detect_in_title(stem)?;
    Some(NameGuess {
        artist: m.artist.to_owned(),
        title: Some(m.rest),
        track: None,
    })
}

/// Editable metadata written back into the audio file's tag.
#[derive(Clone, Default)]
pub struct TagEdit {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub track: Option<u32>,
    pub year: Option<u32>,
}

/// Partial tag update produced by automatic detection: only fields inferred or canonicalized
/// through the artist nickname database are written; album, year and cover stay untouched.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct TagFix {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album_artist: Option<String>,
    pub track: Option<u32>,
}

impl TagFix {
    pub fn is_empty(&self) -> bool {
        self.title.is_none() && self.artist.is_none() && self.album_artist.is_none() && self.track.is_none()
    }
}

/// Open the format's primary tag for editing (creating the native tag when the file has none):
/// ID3v2 for MP3/AAC, Vorbis comments for FLAC/OGG/Opus/Speex, ilst for MP4/M4A, RIFF INFO for
/// WAV/AIFF, APE for APE/Musepack/WavPack.
fn tag_for_edit(path: &Path) -> Result<(lofty::file::TaggedFile, lofty::tag::TagType), String> {
    use lofty::file::FileType;
    use lofty::tag::{Tag, TagType};

    let mut tagged = lofty::probe::Probe::open(path)
        .map_err(|e| format!("Cannot open file: {e}"))?
        .guess_file_type()
        .map_err(|e| format!("Cannot detect format: {e}"))?
        .read()
        .map_err(|e| format!("Cannot read tags: {e}"))?;

    let tag_type = if let Some(t) = tagged.primary_tag() {
        t.tag_type()
    } else {
        match tagged.file_type() {
            FileType::Mpeg | FileType::Aac => TagType::Id3v2,
            FileType::Flac | FileType::Vorbis | FileType::Opus | FileType::Speex => TagType::VorbisComments,
            FileType::Mp4 => TagType::Mp4Ilst,
            FileType::Wav | FileType::Aiff => TagType::RiffInfo,
            FileType::Ape | FileType::Mpc | FileType::WavPack => TagType::Ape,
            _ => TagType::Id3v2,
        }
    };
    if !tagged.supports_tag_type(tag_type) {
        return Err(format!("This file format does not support {tag_type:?} tags"));
    }
    if tagged.tag(tag_type).is_none() {
        tagged.insert_tag(Tag::new(tag_type));
    }
    if tagged.tag(tag_type).is_none() {
        return Err("Cannot create tag in this file".to_string());
    }
    Ok((tagged, tag_type))
}

fn save_tag_file(path: &Path, tagged: &lofty::file::TaggedFile) -> Result<(), String> {
    use lofty::config::WriteOptions;

    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .map_err(|e| format!("Cannot open file for writing: {e}"))?;
    tagged
        .save_to(&mut file, WriteOptions::default())
        .map_err(|e| format!("Cannot save tags: {e}"))?;
    Ok(())
}

/// Write the edited fields into the file's primary tag. Returns a readable error string on failure.
pub fn write_tags(path: &Path, edit: &TagEdit) -> Result<(), String> {
    use lofty::tag::{Accessor, ItemKey};

    let (mut tagged, tag_type) = tag_for_edit(path)?;
    let tag = tagged
        .tag_mut(tag_type)
        .ok_or_else(|| "Cannot open tag in this file".to_string())?;

    tag.set_title(edit.title.trim().to_owned());
    tag.set_artist(edit.artist.trim().to_owned());
    tag.set_album(edit.album.trim().to_owned());
    if edit.album_artist.trim().is_empty() {
        tag.remove_key(&ItemKey::AlbumArtist);
    } else {
        tag.insert_text(ItemKey::AlbumArtist, edit.album_artist.trim().to_owned());
    }
    match edit.track {
        Some(t) if t > 0 => tag.set_track(t),
        _ => tag.remove_track(),
    }
    match edit.year {
        Some(y) if y > 0 => tag.set_year(y),
        _ => tag.remove_year(),
    }
    save_tag_file(path, &tagged)
}

/// Apply only the fields that automatic detection corrected, leaving every other tag intact.
pub fn apply_tag_fix(path: &Path, fix: &TagFix) -> Result<(), String> {
    if fix.is_empty() {
        return Ok(());
    }
    use lofty::file::TaggedFileExt;
    use lofty::tag::{Accessor, ItemKey};

    let (mut tagged, tag_type) = tag_for_edit(path)?;
    let tag = tagged
        .tag_mut(tag_type)
        .ok_or_else(|| "Cannot open tag in this file".to_string())?;
    if let Some(t) = &fix.title {
        tag.set_title(t.clone());
    }
    if let Some(a) = &fix.artist {
        tag.set_artist(a.clone());
    }
    if let Some(a) = &fix.album_artist {
        tag.insert_text(ItemKey::AlbumArtist, a.clone());
    }
    if let Some(n) = fix.track {
        if n > 0 {
            tag.set_track(n);
        }
    }
    save_tag_file(path, &tagged)
}

/// Re-read one file from disk into a fresh `Song` (used after tag edits).
pub fn probe_song(path: &Path) -> Option<Song> {
    let covers = covers_dir();
    let mut folder_art = HashMap::new();
    read_song(path, &covers, &mut folder_art)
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

fn unknown_placeholder(v: &str) -> bool {
    let t = v.trim();
    t.eq_ignore_ascii_case("unknown")
        || t.eq_ignore_ascii_case("unknown artist")
        || t.eq_ignore_ascii_case("unknown album")
        || t.eq_ignore_ascii_case("unknown album artist")
}

fn read_song_inner(
    path: &Path,
    covers: &Path,
    folder_art: &mut HashMap<PathBuf, Option<String>>,
) -> Option<(Song, Option<TagFix>)> {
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

    let raw_title = title.clone();
    let raw_artist = artist.clone();
    let raw_album_artist = album_artist.clone();
    let raw_track = track;

    // Placeholders count as missing; they are replaced only when the DB detects an artist.
    if artist.as_deref().map(unknown_placeholder).unwrap_or(false) {
        artist = None;
    }
    if album_artist.as_deref().map(unknown_placeholder).unwrap_or(false) {
        album_artist = None;
    }

    // File-name guess: five separator patterns, then a known nick glued to the title.
    let stem_guess = guess_metadata(&stem);
    let guess_known = stem_guess
        .as_ref()
        .map(|g| crate::artists_db::resolve_artist(&g.artist).is_some())
        .unwrap_or(false);

    let mut artist_from_db = false;
    let mut title_from_db = false;
    let mut artist_from_guess = false;
    let mut title_from_guess = false;
    let mut track_from_guess = false;
    let mut artist_escaped = false;
    let mut artist_recognized = false;

    // ── artist tag: canonicalize aliases/collaborations, or split an embedded "Artist - Title"
    if let Some(a) = artist.clone() {
        let canon = crate::artists_db::resolve_artist_field(&a);
        if canon != a.trim() {
            artist = Some(canon);
            artist_from_db = true;
            artist_recognized = true;
        } else if let Some(m) = crate::artists_db::detect_in_title(&a) {
            let title_matches = title
                .as_deref()
                .map(|t| crate::artists_db::same_key(t, &m.rest))
                .unwrap_or(true);
            if title_matches {
                artist = Some(m.artist.to_owned());
                artist_from_db = true;
                artist_recognized = true;
                artist_escaped = true;
                title_from_db = true;
                title = Some(m.rest);
            }
        }
    }

    // ── swapped tags: title holds a known nick, artist holds the song title; filename agrees
    if !artist_recognized {
        if let (Some(a), Some(t)) = (artist.clone(), title.clone()) {
            if let Some(canon) = crate::artists_db::resolve_artist(&t) {
                if let Some(g) = &stem_guess {
                    let guessed_artist = crate::artists_db::resolve_artist(&g.artist);
                    let title_agrees = g
                        .title
                        .as_deref()
                        .map(|gt| crate::artists_db::same_key(gt, &a))
                        .unwrap_or(false);
                    if guessed_artist == Some(canon) && title_agrees {
                        artist = Some(canon.to_owned());
                        title = g.title.clone();
                        artist_from_db = true;
                        title_from_db = true;
                        artist_escaped = true;
                        artist_recognized = true;
                    }
                }
            }
        }
    }

    // ── no artist: a known nick prefix in the title tag wins, then the filename patterns
    if artist.is_none() {
        if let Some(t) = title.clone() {
            if let Some(m) = crate::artists_db::detect_in_title(&t) {
                title = Some(m.rest);
                title_from_db = true;
                artist = Some(m.artist.to_owned());
                artist_from_db = true;
                artist_recognized = true;
            }
        }
        if artist.is_none() {
            if let Some(g) = &stem_guess {
                artist = Some(g.artist.clone());
                artist_from_guess = true;
                artist_recognized = guess_known;
            }
        }
    }
    let _ = artist_recognized;

    // ── title tag repeats the artist name (with or without a dash), or is only the artist name
    if let (Some(a), Some(t)) = (artist.clone(), title.clone()) {
        let mut rest = crate::artists_db::strip_known_prefix(&t, &a);
        if rest.is_none() {
            if let Some((first, _)) = a.split_once(',') {
                rest = crate::artists_db::strip_known_prefix(&t, first.trim());
            }
        }
        if let Some(rest) = rest {
            title = Some(rest);
            title_from_db = true;
        } else if crate::artists_db::same_key(&t, &a) {
            // Title is only the nick; the filename (artist - title) holds the real song title.
            if let Some(g) = &stem_guess {
                if let (Some(gt), Some(ga)) = (g.title.as_deref(), crate::artists_db::resolve_artist(&g.artist)) {
                    if ga == crate::artists_db::resolve_artist(&a).unwrap_or(a.as_str()) {
                        title = Some(gt.to_owned());
                        title_from_guess = true;
                    }
                }
            }
        }
    }

    // ── album artist: canonicalize separately; mirror the artist when it held the same string
    if let Some(aa) = album_artist.clone() {
        let canon = crate::artists_db::resolve_artist_field(&aa);
        if canon != aa.trim() {
            album_artist = Some(canon);
        } else if artist_escaped {
            if let (Some(ra), Some(ar)) = (raw_artist.as_deref(), artist.as_deref()) {
                if crate::artists_db::same_key(&aa, ra) {
                    album_artist = Some(ar.to_owned());
                }
            }
        }
    }

    // ── fallbacks: title from the filename guess then stem; track from a numbered filename
    if title.is_none() {
        if let Some(gt) = stem_guess.as_ref().and_then(|g| g.title.as_ref()) {
            title = Some(gt.clone());
            title_from_guess = true;
        }
    }
    if title.is_none() {
        title = Some(stem.clone());
    }
    if track.is_none() {
        if let Some(t) = stem_guess.as_ref().and_then(|g| g.track) {
            track = Some(t);
            track_from_guess = true;
        }
    }

    let artist_final = artist.unwrap_or_else(|| "Unknown Artist".into());
    let title_final = title.unwrap_or_else(|| stem.clone());

    // ── decide what to write back into the file tag (only DB-backed corrections)
    let mut fix = TagFix::default();
    if (artist_from_db || (artist_from_guess && guess_known)) && raw_artist.as_deref() != Some(artist_final.as_str()) {
        fix.artist = Some(artist_final.clone());
    }
    if (title_from_db || (title_from_guess && guess_known)) && raw_title.as_deref() != Some(title_final.as_str()) {
        fix.title = Some(title_final.clone());
    }
    if let Some(aa) = &album_artist {
        if raw_album_artist.as_deref() != Some(aa.as_str()) {
            fix.album_artist = Some(aa.clone());
        }
    }
    if raw_track.is_none() && track_from_guess {
        if let Some(t) = track {
            fix.track = Some(t);
        }
    }
    let fix_opt = if fix.is_empty() { None } else { Some(fix) };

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
            return Some((
                Song {
                    path: path.to_string_lossy().to_string(),
                    title: title_final.clone(),
                artist: artist_final.clone(),
                album: album.unwrap_or_else(|| "Unknown Album".into()),
                album_artist: album_artist.unwrap_or_else(|| artist_final.clone()),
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
                },
                fix_opt,
            ));
        }
    }

    let song = Song {
        path: path.to_string_lossy().to_string(),
        title: title_final,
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
    };
    Some((song, fix_opt))
}

/// Read a track without touching the file.
fn read_song(path: &Path, covers: &Path, folder_art: &mut HashMap<PathBuf, Option<String>>) -> Option<Song> {
    read_song_inner(path, covers, folder_art).map(|(song, _)| song)
}

/// Read a track and write DB-detected corrections (artist/title split, canonical spelling,
/// track from a numbered filename) into its tag. Returns the corrected song with the file's
/// post-write size/stamp so the folder watcher does not report its own rewrite as a change.
pub fn read_and_fix_song(
    path: &Path,
    covers: &Path,
    folder_art: &mut HashMap<PathBuf, Option<String>>,
) -> Option<Song> {
    let (mut song, fix) = read_song_inner(path, covers, folder_art)?;
    if let Some(fix) = fix {
        if apply_tag_fix(path, &fix).is_ok() {
            if let Ok(meta) = std::fs::metadata(path) {
                song.size = meta.len();
                if let Ok(m) = meta.modified() {
                    if let Ok(d) = m.duration_since(UNIX_EPOCH) {
                        song.modified = d.as_secs();
                    }
                }
            }
        }
    }
    Some(song)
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
    files.iter().filter_map(|p| read_and_fix_song(p, &covers, &mut folder_art)).collect()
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
            if let Some(song) = read_and_fix_song(p, &covers, &mut folder_art) {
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

fn stamp_map(folder: &Path) -> BTreeMap<PathBuf, (u64, u64)> {
    let mut files = Vec::new();
    walk(folder, &mut files, 0);
    let mut map = BTreeMap::new();
    for p in files {
        if let Ok(m) = std::fs::metadata(&p) {
            let modified = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0);
            map.insert(p, (m.len(), modified));
        }
    }
    map
}

/// Cheap polling folder watcher (extension checks only, no tag parsing until something changes).
/// Polls twice a second, waits until the folder snapshot is stable for one full tick (so files
/// still being copied are not read half-written), then reads only the added/modified tracks and
/// reports removed ones. Failed reads stay out of the known snapshot and are retried.
pub fn spawn_watch(
    folder: PathBuf,
    known: Vec<(String, u64, u64)>,
    stop: Arc<AtomicBool>,
    ctx: eframe::egui::Context,
) -> Receiver<WatchMsg> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let mut known: BTreeMap<PathBuf, (u64, u64)> = known
            .into_iter()
            .map(|(p, size, modified)| (PathBuf::from(p), (size, modified)))
            .collect();
        let mut last_seen: Option<BTreeMap<PathBuf, (u64, u64)>> = None;
        let covers = covers_dir();
        while !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(500));
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let mut cur = stamp_map(&folder);
            let stable = last_seen.as_ref().map(|prev| *prev == cur).unwrap_or(false);
            last_seen = Some(cur.clone());
            if !stable || cur == known {
                continue;
            }
            let removed: Vec<String> = known
                .keys()
                .filter(|p| !cur.contains_key(*p))
                .map(|p| p.to_string_lossy().to_string())
                .collect();
            let changed: Vec<PathBuf> = cur
                .iter()
                .filter(|(p, st)| known.get(*p) != Some(*st))
                .map(|(p, _)| p.clone())
                .collect();
            let mut songs = Vec::new();
            let mut folder_art = HashMap::new();
            for p in &changed {
                // Unreadable files are recorded in `known` with their stamp so a broken file is
                // not re-probed every tick; touching/copying it again changes the stamp -> retry.
                if let Some(s) = read_and_fix_song(p, &covers, &mut folder_art) {
                    // A tag rewrite moves the file's stamp; record the post-write stamp right away
                    // so the watcher's next tick does not treat its own edit as an external change.
                    known.insert(p.clone(), (s.size, s.modified));
                    cur.insert(p.clone(), (s.size, s.modified));
                    songs.push(s);
                }
            }
            if !removed.is_empty() && tx.send(WatchMsg::Remove(removed)).is_err() {
                break;
            }
            if !songs.is_empty() && tx.send(WatchMsg::Upsert(songs)).is_err() {
                break;
            }
            known = cur;
            ctx.request_repaint();
        }
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guess(s: &str) -> Option<(String, Option<String>, Option<u32>)> {
        guess_from_filename(s).map(|g| (g.artist, g.title, g.track))
    }

    #[test]
    fn guesses_artist_from_five_filename_patterns() {
        // 1. spaced hyphen
        assert_eq!(guess("Linkin Park - Numb"), Some(("Linkin Park".into(), Some("Numb".into()), None)));
        assert_eq!(guess("Jay-Z - Empire State of Mind"), Some(("Jay-Z".into(), Some("Empire State of Mind".into()), None)));
        // 2. en / em dash
        assert_eq!(guess("Daft Punk – Instant Crush"), Some(("Daft Punk".into(), Some("Instant Crush".into()), None)));
        assert_eq!(guess("Nirvana — Lithium"), Some(("Nirvana".into(), Some("Lithium".into()), None)));
        assert_eq!(guess("Queen—Bohemian Rhapsody"), Some(("Queen".into(), Some("Bohemian Rhapsody".into()), None)));
        // 3. pipe
        assert_eq!(guess("The Weeknd | Blinding Lights"), Some(("The Weeknd".into(), Some("Blinding Lights".into()), None)));
        // 4. brackets
        assert_eq!(guess("[Eminem] Lose Yourself"), Some(("Eminem".into(), Some("Lose Yourself".into()), None)));
        assert_eq!(guess("(Muse) Hysteria"), Some(("Muse".into(), Some("Hysteria".into()), None)));
        // 5. numbered
        assert_eq!(guess("01. Radiohead - Creep"), Some(("Radiohead".into(), Some("Creep".into()), Some(1))));
        assert_eq!(guess("07 - System of a Down - Chop Suey!"), Some(("System of a Down".into(), Some("Chop Suey!".into()), Some(7))));
        assert_eq!(guess("12) Tool - Schism"), Some(("Tool".into(), Some("Schism".into()), Some(12))));
        // no artist pattern
        assert_eq!(guess("T-Pain Buy U a Drank"), None);
        assert_eq!(guess("just a title"), None);
        assert_eq!(guess("01 - Just a title"), None);
    }

    fn write_wav(path: &Path) {
        let sr: u32 = 8000;
        let data_len: u32 = sr; // 8000 bytes: 4000 samples mono 16-bit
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
    fn guess_metadata_uses_alias_db_and_title_prefix() {
        let g = guess_metadata("p4stel gh0st - iris").unwrap();
        assert_eq!(g.artist, "Pastel Ghost");
        assert_eq!(g.title.as_deref(), Some("iris"));
        let g = guess_metadata("TV GIRL - not allowed").unwrap();
        assert_eq!(g.artist, "TV Girl");
        assert_eq!(g.title.as_deref(), Some("not allowed"));
        let g = guess_metadata("T-Pain Buy U a Drank").unwrap();
        assert_eq!(g.artist, "T-Pain");
        assert_eq!(g.title.as_deref(), Some("Buy U a Drank"));
        let g = guess_metadata("lumi_athena | go tell aunt rhody").unwrap();
        assert_eq!(g.artist, "Lumi Athena");
        assert_eq!(g.title.as_deref(), Some("go tell aunt rhody"));
        assert!(guess_metadata("just a title").is_none());
    }

    #[test]
    fn auto_fix_detects_artist_vs_title_and_writes_tags() {
        let dir = std::env::temp_dir().join(format!("ppc_autofix_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let covers = covers_dir();
        let mut art = HashMap::new();

        // 1. No tags; known nick glued to the title in the filename.
        let p1 = dir.join("T-Pain Buy U a Drank.wav");
        write_wav(&p1);
        let s = read_and_fix_song(&p1, &covers, &mut art).unwrap();
        assert_eq!(s.artist, "T-Pain");
        assert_eq!(s.title, "Buy U a Drank");
        // Tags are now inside the file: rename it (no filename hint) and read raw tags.
        let p1b = dir.join("renamed.wav");
        std::fs::rename(&p1, &p1b).unwrap();
        let raw = probe_song(&p1b).unwrap();
        assert_eq!(raw.artist, "T-Pain");
        assert_eq!(raw.title, "Buy U a Drank");
        // A second pass finds nothing to fix and does not touch the file.
        let m1 = std::fs::metadata(&p1b).unwrap().modified().unwrap();
        let again = read_and_fix_song(&p1b, &covers, &mut art).unwrap();
        assert_eq!(again.artist, "T-Pain");
        assert_eq!(again.title, "Buy U a Drank");
        assert_eq!(m1, std::fs::metadata(&p1b).unwrap().modified().unwrap());

        // 2. Title tag holds "artist | title", artist tag is a placeholder; album/year survive.
        let p2 = dir.join("track 7.wav");
        write_wav(&p2);
        write_tags(
            &p2,
            &TagEdit {
                title: "lumi athena | go tell aunt rhody".into(),
                artist: "Unknown Artist".into(),
                album: "Album Y".into(),
                album_artist: "lumi athena".into(),
                track: Some(7),
                year: Some(2023),
            },
        )
        .unwrap();
        let s = read_and_fix_song(&p2, &covers, &mut art).unwrap();
        assert_eq!(s.artist, "Lumi Athena");
        assert_eq!(s.title, "go tell aunt rhody");
        assert_eq!(s.album, "Album Y");
        assert_eq!(s.album_artist, "Lumi Athena");
        assert_eq!(s.track, Some(7));
        assert_eq!(s.year, Some(2023));
        let p2b = dir.join("other.wav");
        std::fs::rename(&p2, &p2b).unwrap();
        let raw = probe_song(&p2b).unwrap();
        assert_eq!(raw.artist, "Lumi Athena");
        assert_eq!(raw.title, "go tell aunt rhody");
        assert_eq!(raw.album, "Album Y");
        assert_eq!(raw.album_artist, "Lumi Athena");

        // 3. The artist field itself holds "Artist - Title" and the title is empty.
        let p3 = dir.join("unknown.wav");
        write_wav(&p3);
        write_tags(
            &p3,
            &TagEdit { title: String::new(), artist: "T-Pain - Buy U a Drank".into(), ..Default::default() },
        )
        .unwrap();
        let s = read_and_fix_song(&p3, &covers, &mut art).unwrap();
        assert_eq!(s.artist, "T-Pain");
        assert_eq!(s.title, "Buy U a Drank");
        let p3b = dir.join("other3.wav");
        std::fs::rename(&p3, &p3b).unwrap();
        let raw = probe_song(&p3b).unwrap();
        assert_eq!(raw.artist, "T-Pain");
        assert_eq!(raw.title, "Buy U a Drank");

        // 4. Swapped tags (title = nick, artist = song title) confirmed by the filename.
        let p4 = dir.join("T-Pain - Buy U a Drank.wav");
        write_wav(&p4);
        write_tags(
            &p4,
            &TagEdit { title: "T-Pain".into(), artist: "Buy U a Drank".into(), ..Default::default() },
        )
        .unwrap();
        let s = read_and_fix_song(&p4, &covers, &mut art).unwrap();
        assert_eq!(s.artist, "T-Pain");
        assert_eq!(s.title, "Buy U a Drank");
        let p4b = dir.join("other4.wav");
        std::fs::rename(&p4, &p4b).unwrap();
        let raw = probe_song(&p4b).unwrap();
        assert_eq!(raw.artist, "T-Pain");
        assert_eq!(raw.title, "Buy U a Drank");

        // 5. Alias artist tag + title repeating the artist with a dash.
        let p5 = dir.join("x.wav");
        write_wav(&p5);
        write_tags(
            &p5,
            &TagEdit { title: "Pastel Ghost - iris".into(), artist: "pastel_ghost".into(), ..Default::default() },
        )
        .unwrap();
        let s = read_and_fix_song(&p5, &covers, &mut art).unwrap();
        assert_eq!(s.artist, "Pastel Ghost");
        assert_eq!(s.title, "iris");
        let p5b = dir.join("y.wav");
        std::fs::rename(&p5, &p5b).unwrap();
        let raw = probe_song(&p5b).unwrap();
        assert_eq!(raw.artist, "Pastel Ghost");
        assert_eq!(raw.title, "iris");

        // 6. Unrecognized artist from the filename is shown as a hint but never written.
        let p6 = dir.join("Local Band - Local Song.wav");
        write_wav(&p6);
        let s = read_and_fix_song(&p6, &covers, &mut art).unwrap();
        assert_eq!(s.artist, "Local Band");
        assert_eq!(s.title, "Local Song");
        let p6b = dir.join("z.wav");
        std::fs::rename(&p6, &p6b).unwrap();
        let raw = probe_song(&p6b).unwrap();
        assert_eq!(raw.artist, "Unknown Artist");
        assert_eq!(raw.title, "z");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_tags_roundtrip() {
        let dir = std::env::temp_dir().join(format!("ppc_tags_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tag test.wav");
        write_wav(&path);
        let edit = TagEdit {
            title: "New Title".into(),
            artist: "Lumi Athena".into(),
            album: "Album X".into(),
            album_artist: "Lumi Athena".into(),
            track: Some(3),
            year: Some(2024),
        };
        write_tags(&path, &edit).expect("wav tags should be writable");
        let song = probe_song(&path).expect("edited file should still decode");
        assert_eq!(song.title, "New Title");
        assert_eq!(song.artist, "Lumi Athena");
        assert_eq!(song.album, "Album X");
        assert_eq!(song.track, Some(3));
        assert_eq!(song.year, Some(2024));
        // Second write overwrites instead of duplicating.
        let edit2 = TagEdit { title: "Second".into(), artist: "p4stel gh0st".into(), ..Default::default() };
        write_tags(&path, &edit2).expect("second write");
        let song = probe_song(&path).unwrap();
        assert_eq!(song.title, "Second");
        assert_eq!(song.artist, "Pastel Ghost");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn watcher_reports_added_and_removed_tracks() {
        let dir = std::env::temp_dir().join(format!("ppc_watch_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let rx = spawn_watch(dir.clone(), Vec::new(), stop.clone(), eframe::egui::Context::default());
        std::thread::sleep(Duration::from_millis(700));
        let path = dir.join("Test Artist - Test Song.wav");
        write_wav(&path);
        let pstr = path.to_string_lossy().to_string();
        let deadline = std::time::Instant::now() + Duration::from_secs(8);
        let mut added: Option<Song> = None;
        while std::time::Instant::now() < deadline && added.is_none() {
            if let Ok(WatchMsg::Upsert(songs)) = rx.recv_timeout(Duration::from_millis(250)) {
                added = songs.into_iter().find(|s| s.path == pstr);
            }
        }
        let song = added.expect("added track should be reported");
        assert_eq!(song.artist, "Test Artist");
        assert_eq!(song.title, "Test Song");

        std::fs::remove_file(&path).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(8);
        let mut removed = false;
        while std::time::Instant::now() < deadline && !removed {
            if let Ok(WatchMsg::Remove(paths)) = rx.recv_timeout(Duration::from_millis(250)) {
                removed = paths.iter().any(|p| p == &pstr);
            }
        }
        stop.store(true, Ordering::Relaxed);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(removed, "removed track should be reported");
    }
}
