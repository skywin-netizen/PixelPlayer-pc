// Persistent settings, cache paths and library data model.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Clone, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub music_folder: Option<String>,
    #[serde(default = "default_volume")]
    pub volume: f32,
    #[serde(default)]
    pub shuffle: bool,
    /// 0 = off, 1 = all, 2 = one
    #[serde(default)]
    pub repeat: u8,
    #[serde(default)]
    pub favorites: Vec<String>,
    #[serde(default = "default_true")]
    pub lyrics_synced: bool,
    /// 0 = title, 1 = artist, 2 = album, 3 = duration
    #[serde(default)]
    pub sort: u8,
    /// Equalizer: on/off, preset index (255 = custom), preamp dB, per-band gain dB.
    #[serde(default)]
    pub eq_enabled: bool,
    #[serde(default)]
    pub eq_preset: u8,
    #[serde(default)]
    pub eq_preamp: f32,
    #[serde(default = "default_eq_bands")]
    pub eq_bands: [f32; crate::eq::BAND_COUNT],
    /// User-saved equalizer presets (settings.eq_preset >= USER_PRESET_BASE points here).
    #[serde(default)]
    pub eq_user: Vec<crate::eq::UserPreset>,
    /// Playback speed factor (0.6..=1.4, snapped to 0.1); pitch follows speed like a sped-up record.
    #[serde(default = "default_speed")]
    pub playback_speed: f32,
    /// First-run welcome flow finished (Folder / Spotify / SoundCloud chosen).
    /// Settings written before 0.1.7 do not have this field -> false, so upgraded installs see the
    /// welcome once; fresh installs and "Reset to default" land in the same state.
    #[serde(default)]
    pub onboarding_done: bool,
}

fn default_volume() -> f32 {
    0.8
}
fn default_true() -> bool {
    true
}
fn default_speed() -> f32 {
    1.0
}
fn default_eq_bands() -> [f32; crate::eq::BAND_COUNT] {
    [0.0; crate::eq::BAND_COUNT]
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            music_folder: None,
            volume: default_volume(),
            shuffle: false,
            repeat: 0,
            favorites: Vec::new(),
            lyrics_synced: true,
            sort: 0,
            eq_enabled: false,
            eq_preset: 0,
            eq_preamp: 0.0,
            eq_bands: default_eq_bands(),
            eq_user: Vec::new(),
            playback_speed: default_speed(),
            onboarding_done: false,
        }
    }
}

/// Session handoff between app instances: the old process keeps the last playback state on disk
/// so a freshly launched build can pick playback up exactly where the previous one stopped.
#[derive(Clone, Serialize, Deserialize, Default)]
pub struct SessionState {
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub queue: Vec<String>,
    #[serde(default)]
    pub qpos: usize,
    #[serde(default)]
    pub shuffle: bool,
    #[serde(default)]
    pub repeat: u8,
}

#[derive(Clone, Serialize, Deserialize, Default)]
pub struct SessionPos {
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub position: f64,
    #[serde(default)]
    pub playing: bool,
}

#[derive(Clone)]
pub struct Session {
    pub state: SessionState,
    pub pos: SessionPos,
}

impl Session {
    /// Path of the track that was loaded; the position record wins when it is newer/different.
    pub fn path(&self) -> Option<&str> {
        self.pos.path.as_deref().or(self.state.path.as_deref())
    }
    pub fn position(&self) -> f64 {
        if self.path() == self.pos.path.as_deref() {
            self.pos.position.max(0.0)
        } else {
            0.0
        }
    }
    pub fn playing(&self) -> bool {
        self.path() == self.pos.path.as_deref() && self.pos.playing
    }
    /// Read state + position files; `None` when neither exists (e.g. an older build that never wrote them).
    pub fn load() -> Option<Self> {
        let state = std::fs::read_to_string(session_state_path())
            .ok()
            .and_then(|s| serde_json::from_str::<SessionState>(&s).ok());
        let pos = std::fs::read_to_string(session_pos_path())
            .ok()
            .and_then(|s| serde_json::from_str::<SessionPos>(&s).ok());
        if state.is_none() && pos.is_none() {
            return None;
        }
        Some(Self {
            state: state.unwrap_or_default(),
            pos: pos.unwrap_or_default(),
        })
    }
}

pub fn session_state_path() -> PathBuf {
    data_dir().join("session.json")
}
pub fn session_pos_path() -> PathBuf {
    data_dir().join("session_pos.json")
}

/// Write-then-rename so a process that reads mid-write never sees a truncated file.
pub fn write_atomic(path: &std::path::Path, data: &str) {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    if std::fs::write(&tmp, data).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join("PixelPlayerPC");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn settings_path() -> PathBuf {
    data_dir().join("settings.json")
}
pub fn cache_path() -> PathBuf {
    data_dir().join("library.json")
}
pub fn covers_dir() -> PathBuf {
    let d = data_dir().join("covers");
    let _ = std::fs::create_dir_all(&d);
    d
}

impl Settings {
    pub fn load() -> Self {
        std::fs::read_to_string(settings_path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }
    pub fn save(&self) {
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(settings_path(), s);
        }
    }
}

#[derive(Clone, Serialize, Deserialize, Default)]
pub struct Song {
    pub path: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    #[serde(default)]
    pub track: Option<u32>,
    #[serde(default)]
    pub year: Option<u32>,
    #[serde(default)]
    pub duration: f64,
    #[serde(default)]
    pub sample_rate: Option<u32>,
    #[serde(default)]
    pub bit_depth: Option<u8>,
    #[serde(default)]
    pub bitrate: Option<u32>,
    #[serde(default)]
    pub ext: String,
    #[serde(default)]
    pub cover: Option<String>,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub modified: u64,
    /// True for stream-cache entries injected for SoundCloud playback: never persisted to
    /// library.json and hidden from the local folder tabs.
    #[serde(default)]
    pub cloud: bool,
}

impl Song {
    /// "44.1 kHz • 941 kbps • FLAC"
    pub fn quality_chip(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if let Some(sr) = self.sample_rate {
            let khz = sr as f64 / 1000.0;
            if (khz.fract()).abs() < 0.001 {
                parts.push(format!("{:.0} kHz", khz));
            } else {
                parts.push(format!("{:.1} kHz", khz));
            }
        }
        if let Some(br) = self.bitrate {
            parts.push(format!("{} kbps", br));
        }
        if let Some(bd) = self.bit_depth {
            if bd > 0 {
                parts.push(format!("{}-bit", bd));
            }
        }
        if !self.ext.is_empty() {
            parts.push(self.ext.clone());
        }
        parts.join(" • ")
    }
}

#[derive(Clone)]
pub struct Album {
    pub title: String,
    pub artist: String,
    pub cover: Option<String>,
    pub year: Option<u32>,
    /// indices into Library::songs
    pub songs: Vec<usize>,
}

#[derive(Clone)]
pub struct Artist {
    pub name: String,
    pub cover: Option<String>,
    pub song_count: usize,
    pub album_count: usize,
}

#[derive(Clone, Default)]
pub struct Library {
    pub songs: Vec<Song>,
    pub albums: Vec<Album>,
    pub artists: Vec<Artist>,
}

impl Library {
    pub fn rebuild(&mut self) {
        self.songs.sort_by(|a, b| {
            let ka = (a.title.to_lowercase(), a.artist.to_lowercase());
            let kb = (b.title.to_lowercase(), b.artist.to_lowercase());
            ka.cmp(&kb)
        });

        // albums keyed by (artist, album)
        let mut album_map: BTreeMap<(String, String), Album> = BTreeMap::new();
        let mut artist_map: BTreeMap<String, (Option<String>, usize, Vec<String>)> = BTreeMap::new();
        for (i, s) in self.songs.iter().enumerate() {
            // Cloud stream-cache entries are playback-only: they never show up in Albums/Artists.
            if s.cloud {
                continue;
            }
            let album_artist = if s.album_artist.is_empty() {
                s.artist.clone()
            } else {
                s.album_artist.clone()
            };
            let key = (album_artist.to_lowercase(), s.album.to_lowercase());
            let e = album_map.entry(key).or_insert_with(|| Album {
                title: s.album.clone(),
                artist: album_artist.clone(),
                cover: s.cover.clone(),
                year: s.year,
                songs: Vec::new(),
            });
            if e.cover.is_none() {
                e.cover = s.cover.clone();
            }
            if e.year.is_none() {
                e.year = s.year;
            }
            e.songs.push(i);

            let ae = artist_map
                .entry(s.artist.clone())
                .or_insert_with(|| (None, 0, Vec::new()));
            if ae.0.is_none() {
                ae.0 = s.cover.clone();
            }
            ae.1 += 1;
            let alb = s.album.to_lowercase();
            if !ae.2.contains(&alb) {
                ae.2.push(alb);
            }
        }
        let mut albums: Vec<Album> = album_map.into_values().collect();
        for a in &mut albums {
            a.songs.sort_by(|&x, &y| {
                let sx = &self.songs[x];
                let sy = &self.songs[y];
                (sx.track.unwrap_or(u32::MAX), sx.title.to_lowercase())
                    .cmp(&(sy.track.unwrap_or(u32::MAX), sy.title.to_lowercase()))
            });
        }
        albums.sort_by(|a, b| {
            (a.title.to_lowercase(), a.artist.to_lowercase())
                .cmp(&(b.title.to_lowercase(), b.artist.to_lowercase()))
        });
        self.albums = albums;

        let mut artists: Vec<Artist> = artist_map
            .into_iter()
            .map(|(name, (cover, song_count, albums))| Artist {
                name,
                cover,
                song_count,
                album_count: albums.len(),
            })
            .collect();
        artists.sort_by_key(|a| a.name.to_lowercase());
        self.artists = artists;
    }

    pub fn index_of_path(&self, path: &str) -> Option<usize> {
        self.songs.iter().position(|s| s.path == path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quality_chip_formats() {
        let s = Song {
            sample_rate: Some(44100),
            bitrate: Some(941),
            bit_depth: Some(16),
            ext: "FLAC".into(),
            ..Default::default()
        };
        assert_eq!(s.quality_chip(), "44.1 kHz • 941 kbps • 16-bit • FLAC");
    }

    #[test]
    fn onboarding_flag_defaults_off_for_fresh_and_pre_017_settings() {
        // Fresh install.
        assert!(!Settings::default().onboarding_done);
        // Settings written by 0.1.6: no onboarding_done field at all -> welcome is due once.
        let legacy = r#"{
            "music_folder": "C:\\Users\\skywin\\Music",
            "volume": 1.0, "shuffle": false, "repeat": 1, "favorites": ["a"],
            "lyrics_synced": true, "sort": 0, "eq_enabled": true, "eq_preset": 100,
            "eq_preamp": 0.0, "eq_bands": [1.5,2.5,2.5,1.0,4.0,3.0,4.0,3.0,2.5,1.0],
            "eq_user": [{"name": "bobble-pop", "preamp_db": 0.0, "gains_db": [1.5,2.5,2.5,1.0,4.0,3.0,4.0,3.0,2.5,1.0]}],
            "playback_speed": 1.1
        }"#;
        let s: Settings = serde_json::from_str(legacy).unwrap();
        assert!(!s.onboarding_done, "upgrading from 0.1.6 shows the welcome");
        assert_eq!(s.music_folder.as_deref(), Some("C:\\Users\\skywin\\Music"));
        // Completed onboarding survives a save/load roundtrip.
        let mut done = s.clone();
        done.onboarding_done = true;
        let json = serde_json::to_string(&done).unwrap();
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert!(back.onboarding_done);
        // "Reset to default" builds Settings::default() -> onboarding is due again.
        assert!(!Settings::default().onboarding_done);
    }
}
