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

/// File-name guess + alias-database cleanup. Upload noise is removed first (`(Official Video)`,
/// `[Lyrics]`, `prod. by ...`, leading track numbers), then the DB decides which side of a
/// separator is the artist: `Artist - Title`, `Title - Artist` (`iris - pastel ghost` ->
/// Pastel Ghost + `iris`), dashes, pipes, brackets, numbered files, and a known nick glued to
/// the title (`T-Pain Buy U a Drank`, `pastel ghost iris`).
pub fn guess_metadata(stem: &str) -> Option<NameGuess> {
    use crate::artists_db as db;
    let raw = stem.trim();
    if raw.is_empty() {
        return None;
    }
    let (track, body_raw) = match strip_track_prefix(raw) {
        Some((n, rest)) => (Some(n), rest),
        None => (None, raw.to_owned()),
    };
    let cleaned = db::clean_title(&body_raw);
    let body = if cleaned.is_empty() { body_raw.trim().to_owned() } else { cleaned };
    if let Some(m) = db::detect_artist_in_title(&body) {
        return Some(NameGuess {
            artist: m.artist,
            title: Some(m.title),
            track,
        });
    }
    // Unknown artist: keep the structural pattern as a display hint (never written unless the
    // DB recognizes the artist).
    let g = guess_from_filename(&body)?;
    let artist = db::resolve_artist_field(&g.artist);
    let title = g.title.as_deref().map(db::clean_title).filter(|t| !t.is_empty());
    Some(NameGuess {
        artist,
        title,
        track: track.or(g.track),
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

    use crate::artists_db as db;

    // File-name hint: DB-aware orientation of separators, upload noise removed.
    let stem_guess = guess_metadata(&stem);
    let hint_artist: Option<String> = stem_guess.as_ref().and_then(|g| {
        let (canon, any) = db::resolve_artist_field_checked(&g.artist);
        if any {
            Some(canon)
        } else {
            None
        }
    });

    let mut title = title;
    let mut artist = artist;
    let mut album_artist = album_artist;

    let mut artist_db = false; // final artist is backed by the DB
    let mut title_db = false; // final title came from DB detection / known file-name guess
    let mut title_noise = false; // title lost upload noise
    let mut track_from_guess = false;
    let mut meta_known: Option<String> = None;

    // ── 1. artist tag: canonicalize aliases and collaborations
    if let Some(a) = artist.clone() {
        let (canon, any) = db::resolve_artist_field_checked(&a);
        if any {
            meta_known = Some(canon.clone());
            if canon != a.trim() {
                artist = Some(canon);
                artist_db = true;
            }
        }
    }
    if let Some(aa) = album_artist.clone() {
        let (canon, any) = db::resolve_artist_field_checked(&aa);
        if any && canon != aa.trim() {
            album_artist = Some(canon);
        }
    }

    // ── 2. artist tag itself holds "Artist - Title" / "Title - Artist"
    if meta_known.is_none() {
        if let Some(a) = artist.clone() {
            if let Some(m) = db::detect_artist_in_title(&a) {
                let title_ok = match &title {
                    None => true,
                    Some(t) => db::same_key(&db::clean_title(t), &m.title),
                };
                if title_ok {
                    artist = Some(m.artist.clone());
                    meta_known = Some(m.artist.clone());
                    artist_db = true;
                    if title.is_none() {
                        title = Some(m.title);
                        title_db = true;
                    }
                }
            }
        }
    }

    // ── 3. swapped tags: the title is only a known artist nick, the artist tag is the song title
    if meta_known.is_none() {
        if let Some(t) = title.clone() {
            let t_clean = db::clean_title(&t);
            let (t_canon, t_any) = db::resolve_artist_field_checked(&t_clean);
            if t_any {
                let raw_artist_clean = artist
                    .as_deref()
                    .map(db::clean_title)
                    .unwrap_or_default();
                let stem_title = stem_guess.as_ref().and_then(|g| g.title.clone());
                let stem_backed = hint_artist.as_deref() == Some(t_canon.as_str()) && stem_title.is_some();
                let new_title = if !raw_artist_clean.is_empty() {
                    Some(raw_artist_clean)
                } else if stem_backed {
                    stem_title
                } else {
                    None
                };
                if let Some(nt) = new_title {
                    if !nt.is_empty() && !db::same_key(&nt, &t_canon) {
                        artist = Some(t_canon.clone());
                        title = Some(nt);
                        meta_known = Some(t_canon);
                        artist_db = true;
                        title_db = true;
                    }
                }
            }
        }
    }

    // ── 4. title: clean upload noise, find the artist occurrence, reconcile with the tag artist
    let raw_title_clean = title.as_deref().map(|t| {
        let c = db::clean_title(t);
        if c.is_empty() {
            t.trim().to_owned()
        } else {
            c
        }
    });
    let title_detect = title.as_deref().and_then(db::detect_artist_in_title);
    if let Some(t) = title.clone() {
        if let Some(d) = title_detect {
            let meta_matches = meta_known
                .as_deref()
                .map(|m| db::field_has_artist(m, &d.artist) || db::field_has_artist(&d.artist, m))
                .unwrap_or(false);
            if meta_matches {
                // The title and the tags name the same artist: drop the artist from the title.
                if d.title != t.trim() {
                    title = Some(d.title);
                    title_db = true;
                }
            } else if meta_known.is_none() {
                // Tag artist is missing or not in the DB (uploader / junk): trust the title.
                artist = Some(d.artist.clone());
                meta_known = Some(d.artist);
                title = Some(d.title);
                artist_db = true;
                title_db = true;
            } else {
                // The tag names a different known artist than the title. The title artist wins and
                // the metadata artist is replaced, unless the file name itself backs the tag
                // (`TV Girl - something` with title `Pastel Ghost - iris` keeps TV Girl).
                let hint_matches_title = hint_artist
                    .as_deref()
                    .map(|h| db::same_key(h, &d.artist))
                    .unwrap_or(false);
                let hint_matches_meta = hint_artist
                    .as_deref()
                    .map(|h| db::field_has_artist(meta_known.as_deref().unwrap_or(""), h))
                    .unwrap_or(false);
                if hint_matches_meta && !hint_matches_title {
                    let cleaned = raw_title_clean.clone().unwrap_or_else(|| t.trim().to_owned());
                    if !cleaned.is_empty() && cleaned != t.trim() {
                        title = Some(cleaned);
                        title_noise = true;
                    }
                } else {
                    artist = Some(d.artist.clone());
                    meta_known = Some(d.artist);
                    title = Some(d.title);
                    artist_db = true;
                    title_db = true;
                }
            }
        } else {
            let cleaned = raw_title_clean.clone().unwrap_or_else(|| t.trim().to_owned());
            if !cleaned.is_empty() && cleaned != t.trim() {
                title = Some(cleaned);
                title_noise = true;
            }
        }
    }

    // ── 5. still no DB-recognized artist: a known artist from the file name fills / replaces it
    if meta_known.is_none() {
        if let Some(h) = hint_artist.clone() {
            let artist_missing = artist.is_none();
            let corroborated = match (&title, stem_guess.as_ref().and_then(|g| g.title.as_ref())) {
                (None, _) => true,
                (Some(t), Some(gt)) => db::same_key(&db::clean_title(t), gt),
                _ => false,
            };
            if artist_missing || title.is_none() || corroborated {
                artist = Some(h.clone());
                meta_known = Some(h);
                artist_db = true;
                if title.is_none() {
                    if let Some(gt) = stem_guess.as_ref().and_then(|g| g.title.clone()) {
                        title = Some(gt);
                        title_db = true;
                    }
                }
            }
        }
    }

    // ── 6. title is only the artist name, or missing: song title comes from the file name
    if let Some(a) = artist.clone() {
        if let Some(t) = title.clone() {
            if db::same_key(&db::clean_title(&t), &a) {
                if let Some(gt) = stem_guess.as_ref().and_then(|g| g.title.clone()) {
                    let same_artist = hint_artist
                        .as_deref()
                        .map(|h| db::field_has_artist(&a, h))
                        .unwrap_or(false);
                    if same_artist && !db::same_key(&gt, &t) {
                        title = Some(gt);
                        title_db = true;
                    }
                }
            }
        }
    }
    if title.is_none() {
        if let Some(gt) = stem_guess.as_ref().and_then(|g| g.title.clone()) {
            let known_guess = hint_artist.is_some();
            title = Some(gt);
            if known_guess {
                title_db = true;
            }
        }
    }
    if track.is_none() {
        if let Some(t) = stem_guess.as_ref().and_then(|g| g.track) {
            track = Some(t);
            track_from_guess = true;
        }
    }

    // Unknown-artist file-name hints are shown but never written.
    let artist_display = match &artist {
        Some(a) => a.clone(),
        None => stem_guess
            .as_ref()
            .map(|g| g.artist.clone())
            .unwrap_or_else(|| "Unknown Artist".into()),
    };
    let title_final = title.unwrap_or_else(|| stem.clone());

    // Album artist mirrors the artist when it repeated the old artist tag (e.g. uploader junk).
    if let (Some(aa_raw), Some(ra), Some(ar)) = (raw_album_artist.as_deref(), raw_artist.as_deref(), artist.as_deref()) {
        if artist_db && db::same_key(aa_raw, ra) && album_artist.as_deref() != Some(ar) {
            album_artist = Some(ar.to_owned());
        }
    }

    // ── decide what to write back into the file tag (only DB-backed corrections + noise cleanup)
    let mut fix = TagFix::default();
    if artist_db {
        if let Some(a) = &artist {
            if raw_artist.as_deref().map(|s| s.trim()) != Some(a.as_str()) {
                fix.artist = Some(a.clone());
            }
        }
    }
    if (title_db || title_noise) && raw_title.as_deref().map(|s| s.trim()) != Some(title_final.as_str()) {
        fix.title = Some(title_final.clone());
    }
    if let Some(aa) = &album_artist {
        if raw_album_artist.as_deref().map(|s| s.trim()) != Some(aa.as_str()) {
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
                    artist: artist_display.clone(),
                    album: album.unwrap_or_else(|| "Unknown Album".into()),
                    album_artist: album_artist.unwrap_or_else(|| artist_display.clone()),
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
                    cloud: false,
                },
                fix_opt,
            ));
        }
    }

    let song = Song {
        path: path.to_string_lossy().to_string(),
        title: title_final,
        artist: artist_display.clone(),
        album: album.unwrap_or_else(|| "Unknown Album".into()),
        album_artist: album_artist.unwrap_or(artist_display),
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
        cloud: false,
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

    fn raw_title_artist_aa(path: &Path) -> (Option<String>, Option<String>, Option<String>) {
        use lofty::file::TaggedFileExt;
        use lofty::tag::{Accessor, ItemKey};
        let tagged = lofty::probe::Probe::open(path).unwrap().guess_file_type().unwrap().read().unwrap();
        let tag = tagged.primary_tag().or_else(|| tagged.first_tag()).expect("tag");
        (
            tag.title().map(|s| s.to_string()),
            tag.artist().map(|s| s.to_string()),
            tag.get_string(&ItemKey::AlbumArtist).map(|s| s.to_string()),
        )
    }

    #[test]
    fn auto_fix_cleans_noise_uses_title_artist_and_swap() {
        let dir = std::env::temp_dir().join(format!("ppc_autofix2_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let covers = covers_dir();
        let mut art = HashMap::new();

        // a) YouTube-style tags: uploader as artist, "title - artist (sped up)" in the title.
        let p = dir.join("dark beach - pastel ghost (sped up).wav");
        write_wav(&p);
        write_tags(
            &p,
            &TagEdit {
                title: "dark beach - pastel ghost (sped up)".into(),
                artist: "celestexx1020".into(),
                album: "dark beach - pastel ghost (sped up)".into(),
                album_artist: "celestexx1020".into(),
                track: None,
                year: Some(2023),
            },
        )
        .unwrap();
        let s = read_and_fix_song(&p, &covers, &mut art).unwrap();
        assert_eq!(s.artist, "Pastel Ghost");
        assert_eq!(s.title, "dark beach (sped up)");
        assert_eq!(s.album_artist, "Pastel Ghost");
        assert_eq!(s.album, "dark beach - pastel ghost (sped up)"); // album untouched
        assert_eq!(s.year, Some(2023));
        let renamed = dir.join("a.wav");
        std::fs::rename(&p, &renamed).unwrap();
        let (rt, ra, _) = raw_title_artist_aa(&renamed);
        assert_eq!(rt.as_deref(), Some("dark beach (sped up)"));
        assert_eq!(ra.as_deref(), Some("Pastel Ghost"));

        // b) No tags at all; file name is "Title - Artist".
        let b = dir.join("iris - pastel ghost.wav");
        write_wav(&b);
        let s = read_and_fix_song(&b, &covers, &mut art).unwrap();
        assert_eq!(s.artist, "Pastel Ghost");
        assert_eq!(s.title, "iris");
        let rb = dir.join("b.wav");
        std::fs::rename(&b, &rb).unwrap();
        let (rt, ra, _) = raw_title_artist_aa(&rb);
        assert_eq!(rt.as_deref(), Some("iris"));
        assert_eq!(ra.as_deref(), Some("Pastel Ghost"));

        // c) Same artist in title and tags (alias spelling) + upload noise: strip from title.
        let c = dir.join("track c.wav");
        write_wav(&c);
        write_tags(
            &c,
            &TagEdit {
                title: "tv girl - not allowed (Official Video) [HD]".into(),
                artist: "tvgirl".into(),
                album: "Who Really Cares".into(),
                album_artist: "tvgirl".into(),
                track: None,
                year: None,
            },
        )
        .unwrap();
        let s = read_and_fix_song(&c, &covers, &mut art).unwrap();
        assert_eq!(s.artist, "TV Girl");
        assert_eq!(s.title, "not allowed");
        assert_eq!(s.album_artist, "TV Girl");
        assert_eq!(s.album, "Who Really Cares");
        let rc = dir.join("c.wav");
        std::fs::rename(&c, &rc).unwrap();
        let (rt, ra, _) = raw_title_artist_aa(&rc);
        assert_eq!(rt.as_deref(), Some("not allowed"));
        assert_eq!(ra.as_deref(), Some("TV Girl"));

        // d) Wrong known artist tag; the title and the file name both name the real artist.
        let d = dir.join("Pastel Ghost - iris.wav");
        write_wav(&d);
        write_tags(
            &d,
            &TagEdit { title: "Pastel Ghost - iris".into(), artist: "TV Girl".into(), ..Default::default() },
        )
        .unwrap();
        let s = read_and_fix_song(&d, &covers, &mut art).unwrap();
        assert_eq!(s.artist, "Pastel Ghost");
        assert_eq!(s.title, "iris");
        let rd = dir.join("d.wav");
        std::fs::rename(&d, &rd).unwrap();
        let (rt, ra, _) = raw_title_artist_aa(&rd);
        assert_eq!(rt.as_deref(), Some("iris"));
        assert_eq!(ra.as_deref(), Some("Pastel Ghost"));

        // e) Unknown uploader artist, plain title, file name confirms the real artist.
        let e = dir.join("T-Pain - Buy U a Drank.wav");
        write_wav(&e);
        write_tags(
            &e,
            &TagEdit {
                title: "Buy U a Drank".into(),
                artist: "SomeUploader".into(),
                album: "Epiphany".into(),
                album_artist: "SomeUploader".into(),
                track: Some(4),
                year: Some(2007),
            },
        )
        .unwrap();
        let s = read_and_fix_song(&e, &covers, &mut art).unwrap();
        assert_eq!(s.artist, "T-Pain");
        assert_eq!(s.title, "Buy U a Drank");
        assert_eq!(s.album_artist, "T-Pain");
        assert_eq!(s.album, "Epiphany");
        assert_eq!(s.track, Some(4));
        let re = dir.join("e.wav");
        std::fs::rename(&e, &re).unwrap();
        let (_, ra, _) = raw_title_artist_aa(&re);
        assert_eq!(ra.as_deref(), Some("T-Pain"));

        // f) Swapped tags: the title is only the artist nick, the artist tag holds the song title.
        let f = dir.join("track f.wav");
        write_wav(&f);
        write_tags(
            &f,
            &TagEdit { title: "Pastel Ghost".into(), artist: "iris".into(), ..Default::default() },
        )
        .unwrap();
        let s = read_and_fix_song(&f, &covers, &mut art).unwrap();
        assert_eq!(s.artist, "Pastel Ghost");
        assert_eq!(s.title, "iris");
        let rf = dir.join("f.wav");
        std::fs::rename(&f, &rf).unwrap();
        let (rt, ra, _) = raw_title_artist_aa(&rf);
        assert_eq!(rt.as_deref(), Some("iris"));
        assert_eq!(ra.as_deref(), Some("Pastel Ghost"));

        // g) Unknown artist stays untouched, but upload noise is cleaned from the title.
        let g = dir.join("track g.wav");
        write_wav(&g);
        write_tags(
            &g,
            &TagEdit {
                title: "Local Song (Official Audio) [HD]".into(),
                artist: "Local Band".into(),
                album: "Local Album".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let s = read_and_fix_song(&g, &covers, &mut art).unwrap();
        assert_eq!(s.artist, "Local Band");
        assert_eq!(s.title, "Local Song");
        let rg = dir.join("g.wav");
        std::fs::rename(&g, &rg).unwrap();
        let (rt, ra, _) = raw_title_artist_aa(&rg);
        assert_eq!(rt.as_deref(), Some("Local Song"));
        assert_eq!(ra.as_deref(), Some("Local Band"));

        // i) Wrong known artist tag, no file-name hint: the title artist replaces the tag artist
        //    and is removed from the title.
        let i = dir.join("track i.wav");
        write_wav(&i);
        write_tags(
            &i,
            &TagEdit {
                title: "Pastel Ghost - iris (Official Audio)".into(),
                artist: "TV Girl".into(),
                album_artist: "TV Girl".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let s = read_and_fix_song(&i, &covers, &mut art).unwrap();
        assert_eq!(s.artist, "Pastel Ghost");
        assert_eq!(s.title, "iris");
        assert_eq!(s.album_artist, "Pastel Ghost");
        let ri = dir.join("i.wav");
        std::fs::rename(&i, &ri).unwrap();
        // WAV tags here are RIFF INFO, which has no Album Artist field; the artist itself round-trips.
        let (rt, ra, _) = raw_title_artist_aa(&ri);
        assert_eq!(rt.as_deref(), Some("iris"));
        assert_eq!(ra.as_deref(), Some("Pastel Ghost"));

        // j) Known tag artist backed by the file name: a different known artist in the title does
        //    not replace it; only upload noise is removed from the title.
        let j = dir.join("TV Girl - not allowed.wav");
        write_wav(&j);
        write_tags(
            &j,
            &TagEdit {
                title: "dark beach - pastel ghost (sped up) (Official Audio)".into(),
                artist: "TV Girl".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let s = read_and_fix_song(&j, &covers, &mut art).unwrap();
        assert_eq!(s.artist, "TV Girl");
        assert_eq!(s.title, "dark beach - pastel ghost (sped up)");
        // The file name still backs the tag artist, so the file keeps its name.
        let (rt, ra, _) = raw_title_artist_aa(&j);
        assert_eq!(rt.as_deref(), Some("dark beach - pastel ghost (sped up)"));
        assert_eq!(ra.as_deref(), Some("TV Girl"));

        // h) Second pass over corrected files changes nothing.
        for p in [&renamed, &rb, &rc, &rd, &re, &rf, &rg, &ri, &j] {
            let m1 = std::fs::metadata(p).unwrap().modified().unwrap();
            let s1 = read_and_fix_song(p, &covers, &mut art).unwrap();
            let m2 = std::fs::metadata(p).unwrap().modified().unwrap();
            assert_eq!(m1, m2, "second pass rewrote {}", p.display());
            assert_eq!(s1.artist, read_and_fix_song(p, &covers, &mut art).unwrap().artist);
        }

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
