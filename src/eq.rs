// 10-band graphic equalizer: peaking biquads + preamp wrapped around the decoded sample stream.
// The chain is rebuilt per track and re-reads its parameters through a shared version counter,
// so edits from the EQ panel apply live to the track that is already playing.

use rodio::source::SeekError as RodioSeekError;
use rodio::Source;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const BAND_COUNT: usize = 10;
pub const FREQS: [f32; BAND_COUNT] = [31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0];
pub const LABELS: [&str; BAND_COUNT] = ["31", "62", "125", "250", "500", "1k", "2k", "4k", "8k", "16k"];
pub const MAX_DB: f32 = 12.0;

/// Preset index stored in settings: 0..PRESETS.len()-1 = built-in, USER_PRESET_BASE + i = user
/// preset, CUSTOM_PRESET = hand-edited and not matching any saved preset.
pub const CUSTOM_PRESET: u8 = 255;
pub const USER_PRESET_BASE: u8 = 100;

/// A user-saved equalizer preset (name + preamp + all ten band gains).
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct UserPreset {
    pub name: String,
    #[serde(default)]
    pub preamp_db: f32,
    pub gains_db: [f32; BAND_COUNT],
}

pub struct EqPreset {
    pub name: &'static str,
    pub gains: [f32; BAND_COUNT],
}

pub const PRESETS: &[EqPreset] = &[
    EqPreset { name: "Flat", gains: [0.0; BAND_COUNT] },
    EqPreset { name: "Bass Boost", gains: [7.0, 6.0, 5.0, 3.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0] },
    EqPreset { name: "Bass Cut", gains: [-6.0, -5.0, -4.0, -2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0] },
    EqPreset { name: "Treble Boost", gains: [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 3.0, 5.0, 6.0, 7.0] },
    EqPreset { name: "Vocal Boost", gains: [-2.0, -2.0, -1.0, 1.0, 4.0, 5.0, 4.0, 3.0, 1.0, 0.0] },
    EqPreset { name: "Loudness", gains: [6.0, 5.0, 3.0, 0.0, -1.0, -1.0, 0.0, 2.0, 4.0, 5.0] },
    EqPreset { name: "Rock", gains: [5.0, 4.0, 2.0, -1.0, -2.0, 0.0, 2.0, 4.0, 5.0, 4.0] },
    EqPreset { name: "Pop", gains: [-1.0, 1.0, 3.0, 4.0, 3.0, 0.0, -1.0, -1.0, 1.0, 2.0] },
    EqPreset { name: "Electronic", gains: [5.0, 4.0, 1.0, 0.0, -1.0, 2.0, 3.0, 2.0, 4.0, 5.0] },
    EqPreset { name: "Hip-Hop", gains: [6.0, 5.0, 3.0, 1.0, 0.0, -1.0, 0.0, 1.0, 2.0, 3.0] },
    EqPreset { name: "Classical", gains: [4.0, 3.0, 2.0, 0.0, -1.0, -1.0, 0.0, 1.0, 2.0, 3.0] },
    EqPreset { name: "Night", gains: [-3.0, -2.0, 0.0, 2.0, 4.0, 4.0, 3.0, 2.0, 1.0, -1.0] },
    EqPreset { name: "Spoken", gains: [-4.0, -3.0, -1.0, 2.0, 5.0, 5.0, 3.0, 1.0, -1.0, -3.0] },
];

pub fn preset_name(index: u8) -> &'static str {
    PRESETS.get(index as usize).map(|p| p.name).unwrap_or("Custom")
}

/// Preset code for the i-th user preset.
pub fn user_preset_code(i: usize) -> u8 {
    USER_PRESET_BASE + i as u8
}

/// Index into `Settings::eq_user` when the stored code points at a user preset.
pub fn user_preset_index(code: u8) -> Option<usize> {
    if code >= USER_PRESET_BASE && code < CUSTOM_PRESET {
        Some((code - USER_PRESET_BASE) as usize)
    } else {
        None
    }
}

/// Display name for any stored preset code (built-in, user-saved, or "Custom").
pub fn preset_label(code: u8, user: &[UserPreset]) -> String {
    if let Some(i) = user_preset_index(code) {
        if let Some(p) = user.get(i) {
            return p.name.clone();
        }
    } else if let Some(p) = PRESETS.get(code as usize) {
        return p.name.to_owned();
    }
    "Custom".to_owned()
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct EqParams {
    pub enabled: bool,
    pub preamp_db: f32,
    pub gains_db: [f32; BAND_COUNT],
}

impl Default for EqParams {
    fn default() -> Self {
        Self {
            enabled: false,
            preamp_db: 0.0,
            gains_db: [0.0; BAND_COUNT],
        }
    }
}

impl EqParams {
    pub fn is_flat(&self) -> bool {
        self.preamp_db.abs() < 0.05 && self.gains_db.iter().all(|g| g.abs() < 0.05)
    }
}

/// Shared handle between the UI thread (writer) and the audio source (reader).
pub struct EqShared {
    version: AtomicU64,
    params: Mutex<EqParams>,
}

impl EqShared {
    pub fn new(params: EqParams) -> Self {
        Self {
            version: AtomicU64::new(1),
            params: Mutex::new(params),
        }
    }
    pub fn set(&self, params: EqParams) {
        if let Ok(mut guard) = self.params.lock() {
            *guard = params;
        }
        self.version.fetch_add(1, Ordering::Release);
    }
    fn snapshot(&self) -> (u64, EqParams) {
        let version = self.version.load(Ordering::Acquire);
        let params = self.params.lock().map(|g| *g).unwrap_or_default();
        (version, params)
    }
}

#[derive(Clone, Copy, Default)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl Biquad {
    /// RBJ cookbook peaking EQ, normalised by a0.
    fn peaking(freq: f32, gain_db: f32, sample_rate: f32) -> Self {
        let q = 1.41f32;
        let f = freq.clamp(10.0, sample_rate * 0.45);
        let a = 10f32.powf(gain_db / 40.0);
        let w0 = std::f32::consts::TAU * f / sample_rate;
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / (2.0 * q);
        let a0 = 1.0 + alpha / a;
        Self {
            b0: (1.0 + alpha * a) / a0,
            b1: (-2.0 * cos) / a0,
            b2: (1.0 - alpha * a) / a0,
            a1: (-2.0 * cos) / a0,
            a2: (1.0 - alpha / a) / a0,
        }
    }

    #[inline]
    fn process(&self, x: f32, z1: &mut f32, z2: &mut f32) -> f32 {
        let y = self.b0 * x + *z1;
        *z1 = self.b1 * x - self.a1 * y + *z2;
        *z2 = self.b2 * x - self.a2 * y;
        y
    }
}

/// Filter stage for one decoded stream. When the EQ is off or flat it passes samples through
/// untouched; otherwise each channel runs its own state through every band.
pub struct EqSource<S: Source<Item = i16>> {
    inner: S,
    shared: Arc<EqShared>,
    version: u64,
    params: EqParams,
    channels: usize,
    ch: usize,
    filters: Vec<Biquad>,
    preamp: f32,
    state: Vec<[f32; 2]>,
    active: bool,
}

impl<S: Source<Item = i16>> EqSource<S> {
    pub fn new(inner: S, shared: Arc<EqShared>) -> Self {
        let channels = inner.channels().max(1) as usize;
        Self {
            inner,
            shared,
            version: 0,
            params: EqParams::default(),
            channels,
            ch: 0,
            filters: Vec::new(),
            preamp: 1.0,
            state: Vec::new(),
            active: false,
        }
    }

    fn rebuild(&mut self, sample_rate: u32) {
        self.filters.clear();
        self.state.clear();
        self.active = false;
        if !self.params.enabled {
            return;
        }
        let sr = sample_rate.max(1) as f32;
        for band in 0..BAND_COUNT {
            self.filters.push(Biquad::peaking(FREQS[band], self.params.gains_db[band], sr));
        }
        self.preamp = 10f32.powf(self.params.preamp_db / 20.0);
        self.state = vec![[0.0, 0.0]; BAND_COUNT * self.channels];
        self.active = !self.params.is_flat();
        self.ch = 0;
    }
}

impl<S: Source<Item = i16>> Iterator for EqSource<S> {
    type Item = i16;

    fn next(&mut self) -> Option<i16> {
        let current = self.shared.version.load(Ordering::Acquire);
        if current != self.version {
            let (version, params) = self.shared.snapshot();
            self.version = version;
            if params != self.params {
                self.params = params;
                let sr = self.inner.sample_rate().max(1);
                self.rebuild(sr);
            }
        }
        let sample = self.inner.next()?;
        let ch = self.ch;
        self.ch = (ch + 1) % self.channels;
        if !self.active {
            return Some(sample);
        }
        let mut y = sample as f32 / 32768.0 * self.preamp;
        for band in 0..BAND_COUNT {
            let [z1, z2] = &mut self.state[band * self.channels + ch];
            y = self.filters[band].process(y, z1, z2);
        }
        Some((y.clamp(-1.0, 1.0) * 32767.0) as i16)
    }
}

impl<S: Source<Item = i16>> Source for EqSource<S> {
    fn current_frame_len(&self) -> Option<usize> {
        self.inner.current_frame_len()
    }
    fn channels(&self) -> u16 {
        self.inner.channels()
    }
    fn sample_rate(&self) -> u32 {
        self.inner.sample_rate()
    }
    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }
    fn try_seek(&mut self, pos: Duration) -> Result<(), RodioSeekError> {
        self.inner.try_seek(pos)?;
        for st in &mut self.state {
            *st = [0.0, 0.0];
        }
        self.ch = 0;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mono sine generator that stands in for the decoder.
    #[derive(Clone)]
    struct Sine {
        freq: f32,
        rate: u32,
        pos: u32,
        len: u32,
    }

    impl Iterator for Sine {
        type Item = i16;
        fn next(&mut self) -> Option<i16> {
            if self.pos >= self.len {
                return None;
            }
            let t = self.pos as f32 / self.rate as f32;
            self.pos += 1;
            Some(((t * self.freq * std::f32::consts::TAU).sin() * 4000.0) as i16)
        }
    }

    impl Source for Sine {
        fn current_frame_len(&self) -> Option<usize> {
            None
        }
        fn channels(&self) -> u16 {
            1
        }
        fn sample_rate(&self) -> u32 {
            self.rate
        }
        fn total_duration(&self) -> Option<Duration> {
            None
        }
    }

    fn rms(v: &[i16]) -> f64 {
        let sum: f64 = v.iter().skip(4000).map(|&s| (s as f64) * (s as f64)).sum();
        (sum / (v.len() - 4000) as f64).sqrt()
    }

    #[test]
    fn disabled_eq_is_bit_exact() {
        let shared = Arc::new(EqShared::new(EqParams::default()));
        let src = Sine { freq: 1000.0, rate: 44100, pos: 0, len: 8000 };
        let reference: Vec<i16> = src.clone().collect();
        let out: Vec<i16> = EqSource::new(src, shared).collect();
        assert_eq!(reference, out);
    }

    #[test]
    fn boost_at_one_khz_raises_level_and_live_update_applies() {
        let params = EqParams {
            enabled: true,
            preamp_db: 0.0,
            gains_db: [0.0, 0.0, 0.0, 0.0, 0.0, 12.0, 0.0, 0.0, 0.0, 0.0],
        };
        let shared = Arc::new(EqShared::new(params));
        let src = Sine { freq: 1000.0, rate: 44100, pos: 0, len: 16000 };
        let reference: Vec<i16> = src.clone().collect();
        let out: Vec<i16> = EqSource::new(src, shared.clone()).collect();
        let gain = rms(&out) / rms(&reference);
        assert!(gain > 3.5, "expected ~4x gain at 1 kHz, got {gain}");
        assert!(gain < 4.5, "expected ~4x gain at 1 kHz, got {gain}");

        // Switching the EQ off through the shared handle returns to the dry signal mid-stream.
        let shared = Arc::new(EqShared::new(params));
        let mut eq = EqSource::new(
            Sine { freq: 1000.0, rate: 44100, pos: 0, len: 16000 },
            shared.clone(),
        );
        let first: Vec<i16> = (&mut eq).take(8000).collect();
        assert!(rms(&first) / rms(&reference[..8000]) > 3.5);
        shared.set(EqParams::default());
        let second: Vec<i16> = (&mut eq).take(8000).collect();
        let dry: Vec<i16> = Sine { freq: 1000.0, rate: 44100, pos: 8000, len: 16000 }.collect();
        assert_eq!(second, dry);
    }

    #[test]
    fn preset_table_is_complete() {
        assert_eq!(PRESETS[0].name, "Flat");
        assert!(PRESETS.len() >= 10);
        for p in PRESETS {
            assert!(p.gains.iter().all(|g| g.abs() <= MAX_DB));
        }
    }
}
