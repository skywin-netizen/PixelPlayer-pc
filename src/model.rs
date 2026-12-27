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
}

fn default_volume() -> f32 {
    0.8
}
fn default_true() -> bool {
    true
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
        }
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
}
