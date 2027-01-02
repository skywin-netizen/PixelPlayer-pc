// Playback engine: one rodio sink, one track at a time.
// Decoding is pure Rust (Symphonia: FLAC, MP3, AAC/M4A, Ogg Vorbis, WAV).

use crate::eq::{EqParams, EqShared, EqSource};
use rodio::cpal::traits::{DeviceTrait, HostTrait};
use rodio::source::SeekError as RodioSeekError;
use rodio::{OutputStream, OutputStreamHandle, Sink, Source, SupportedStreamConfig};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use symphonia::core::audio::{AudioBufferRef, SampleBuffer, SignalSpec};
use symphonia::core::codecs::{Decoder, DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::{FormatOptions, FormatReader, Packet, SeekMode, SeekTo, SeekedTo};
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use symphonia::core::units::{Duration as SymDuration, Time};

const MAX_DECODE_RETRIES: usize = 3;

/// A seekable file that reports its real length to Symphonia.
/// Rodio 0.19's own `Decoder::new` wraps files in a source with `byte_len() == None`, which makes
/// Symphonia's MP4 reader fail with `SeekError(Unseekable)` and rodio then panics in `unreachable!`.
struct FileSource {
    file: File,
    len: u64,
}

impl Read for FileSource {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.file.read(buf)
    }
}

impl Seek for FileSource {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        self.file.seek(pos)
    }
}

impl MediaSource for FileSource {
    fn is_seekable(&self) -> bool {
        true
    }
    fn byte_len(&self) -> Option<u64> {
        Some(self.len)
    }
}

fn make_buffer(decoded: AudioBufferRef<'_>, spec: &SignalSpec) -> SampleBuffer<i16> {
    let duration = SymDuration::from(decoded.capacity() as u64);
    let mut buffer = SampleBuffer::<i16>::new(duration, *spec);
    buffer.copy_interleaved_ref(decoded);
    buffer
}

/// Next packet of our audio track; `Ok(None)` at end of stream.
fn next_audio_packet(
    format: &mut dyn FormatReader,
    track_id: u32,
) -> Result<Option<Packet>, SymphoniaError> {
    loop {
        match format.next_packet() {
            Ok(p) if p.track_id() == track_id => return Ok(Some(p)),
            Ok(_) => continue,
            Err(SymphoniaError::IoError(_)) => return Ok(None),
            Err(e) => return Err(e),
        }
    }
}

fn seek_failed() -> RodioSeekError {
    RodioSeekError::NotSupported {
        underlying_source: "SymphoniaSource",
    }
}

fn skip_back_a_tiny_bit(Time { mut seconds, mut frac }: Time) -> Time {
    if seconds == 0 && frac < 0.0001 {
        // Never produce a negative fractional part: Symphonia asserts `0.0 <= frac < 1.0`.
        return Time::new(0, 0.0);
    }
    frac -= 0.0001;
    if frac < 0.0 {
        // Borrow from the seconds digit; `frac` is negative here, so add it to wrap into [0, 1).
        seconds = seconds.saturating_sub(1);
        frac = 1.0 + frac;
    }
    Time { seconds, frac }
}

/// Symphonia decoder exposed as a rodio `Source`. Content-probed, handles MP4/AAC as well as
/// MP3/FLAC/WAV/OGG, and returns errors instead of panicking on broken files.
struct SymphoniaSource {
    decoder: Box<dyn Decoder>,
    format: Box<dyn FormatReader>,
    track_id: u32,
    spec: SignalSpec,
    buffer: SampleBuffer<i16>,
    frame_offset: usize,
    total_duration: Option<Duration>,
}

/// Decode-only sanity check (first audio packet + full probe) for a file on disk.
pub fn probe_decode_ok(path: &Path) -> Result<(), String> {
    SymphoniaSource::open(path).map(|_| ())
}

/// Seek regression check: seek to each timestamp, then make sure audio keeps decoding (used for
/// the fragmented-MP4 stream cache, where Symphonia reports an unknown duration).
pub fn probe_seek_ok(path: &Path, targets_secs: &[f64]) -> Result<(), String> {
    let mut src = SymphoniaSource::open(path)?;
    for &t in targets_secs {
        src.try_seek(Duration::from_secs_f64(t))
            .map_err(|_| format!("seek to {t}s failed"))?;
        let mut decoded = 0usize;
        while decoded < 512 {
            match src.next() {
                Some(_) => decoded += 1,
                None => return Err(format!("no audio after seeking to {t}s")),
            }
        }
    }
    Ok(())
}

impl SymphoniaSource {
    fn open(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|e| format!("Cannot open file: {e}"))?;
        let len = file.metadata().map(|m| m.len()).unwrap_or(0);
        let mss = MediaSourceStream::new(Box::new(FileSource { file, len }), Default::default());

        let mut hint = Hint::new();
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(&ext.to_ascii_lowercase());
        }
        let format_opts = FormatOptions {
            enable_gapless: true,
            ..Default::default()
        };
        let metadata_opts = MetadataOptions::default();
        let mut probed = symphonia::default::get_probe()
            .format(&hint, mss, &format_opts, &metadata_opts)
            .map_err(|e| format!("Unsupported audio: {e}"))?;

        // Prefer a track that actually has audio parameters (skips video tracks in MP4 files).
        let track_id = probed
            .format
            .tracks()
            .iter()
            .find(|t| t.codec_params.codec != CODEC_TYPE_NULL && t.codec_params.sample_rate.is_some())
            .or_else(|| {
                probed
                    .format
                    .tracks()
                    .iter()
                    .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
            })
            .map(|t| t.id)
            .ok_or_else(|| "No audio stream in file".to_string())?;
        let codec_params = probed
            .format
            .tracks()
            .iter()
            .find(|t| t.id == track_id)
            .map(|t| t.codec_params.clone())
            .ok_or_else(|| "No audio stream in file".to_string())?;
        let mut decoder = symphonia::default::get_codecs()
            .make(&codec_params, &DecoderOptions::default())
            .map_err(|e| format!("Unsupported audio codec: {e}"))?;

        // Fragmented MP4 (SoundCloud streams stitched from init + moof/mdat segments) has an empty
        // sample table in `moov`, so Symphonia reports `n_frames = 0`. Treat that as "unknown"
        // rather than a zero-length track, otherwise every seek looks like a seek past the end.
        let total_duration = codec_params
            .time_base
            .zip(codec_params.n_frames)
            .filter(|(base, frames)| base.numer > 0 && base.denom > 0 && *frames > 0)
            .map(|(base, frames)| {
                let t = base.calc_time(frames);
                Duration::from_secs_f64(t.seconds as f64 + t.frac.max(0.0))
            });

        // Decode the first audio buffer so format/decoder errors surface here, not in the mixer.
        let mut decode_errors = 0usize;
        let (spec, buffer) = loop {
            let packet = match next_audio_packet(&mut *probed.format, track_id) {
                Ok(Some(p)) => p,
                Ok(None) => return Err("No audio data in file".to_string()),
                Err(e) => return Err(format!("Audio read error: {e}")),
            };
            match decoder.decode(&packet) {
                Ok(decoded) => {
                    let spec = decoded.spec().clone();
                    let buffer = make_buffer(decoded, &spec);
                    break (spec, buffer);
                }
                Err(SymphoniaError::DecodeError(e)) => {
                    decode_errors += 1;
                    if decode_errors > MAX_DECODE_RETRIES {
                        return Err(format!("Audio decode error: {e}"));
                    }
                }
                Err(e) => return Err(format!("Audio decode error: {e}")),
            }
        };

        Ok(Self {
            decoder,
            format: probed.format,
            track_id,
            spec,
            buffer,
            frame_offset: 0,
            total_duration,
        })
    }

    fn decode_next(&mut self) -> bool {
        let mut decode_errors = 0usize;
        loop {
            let packet = match next_audio_packet(&mut *self.format, self.track_id) {
                Ok(Some(p)) => p,
                _ => return false,
            };
            match self.decoder.decode(&packet) {
                Ok(decoded) => {
                    let spec = decoded.spec().clone();
                    self.buffer = make_buffer(decoded, &spec);
                    self.spec = spec;
                    self.frame_offset = 0;
                    return true;
                }
                Err(SymphoniaError::DecodeError(_)) => {
                    decode_errors += 1;
                    if decode_errors > MAX_DECODE_RETRIES {
                        return false;
                    }
                }
                Err(_) => return false,
            }
        }
    }

    /// After a seek, drop decoded samples until the requested timestamp is reached.
    fn refine_position(&mut self, seek_res: SeekedTo) -> Result<(), RodioSeekError> {
        let mut samples_to_pass = seek_res.required_ts.saturating_sub(seek_res.actual_ts);
        let packet = loop {
            let candidate = match next_audio_packet(&mut *self.format, self.track_id) {
                Ok(Some(p)) => p,
                _ => return Err(seek_failed()),
            };
            if candidate.dur() > samples_to_pass {
                break candidate;
            }
            samples_to_pass -= candidate.dur();
        };

        let mut decoded = self.decoder.decode(&packet);
        let mut retries = 0;
        while decoded.is_err() {
            if retries >= MAX_DECODE_RETRIES {
                break;
            }
            retries += 1;
            let Ok(Some(next)) = next_audio_packet(&mut *self.format, self.track_id) else {
                return Err(seek_failed());
            };
            decoded = self.decoder.decode(&next);
        }
        let Ok(decoded) = decoded else {
            return Err(seek_failed());
        };
        let spec = decoded.spec().clone();
        self.buffer = make_buffer(decoded, &spec);
        self.spec = spec;
        self.frame_offset = samples_to_pass as usize * self.channels() as usize;
        Ok(())
    }
}

impl Iterator for SymphoniaSource {
    type Item = i16;

    fn next(&mut self) -> Option<i16> {
        if self.frame_offset >= self.buffer.len() && !self.decode_next() {
            return None;
        }
        let sample = *self.buffer.samples().get(self.frame_offset)?;
        self.frame_offset += 1;
        Some(sample)
    }
}

impl Source for SymphoniaSource {
    fn current_frame_len(&self) -> Option<usize> {
        Some(self.buffer.samples().len())
    }
    fn channels(&self) -> u16 {
        self.spec.channels.count() as u16
    }
    fn sample_rate(&self) -> u32 {
        self.spec.rate
    }
    fn total_duration(&self) -> Option<Duration> {
        self.total_duration
    }
    fn try_seek(&mut self, pos: Duration) -> Result<(), RodioSeekError> {
        // Symphonia's MP4 seek asserts on a missing/zero time base and aborts the process in
        // release builds (`panic = "abort"`), so refuse the seek instead of risking it.
        let time_base_ok = self
            .format
            .tracks()
            .iter()
            .find(|t| t.id == self.track_id)
            .and_then(|t| t.codec_params.time_base)
            .is_some_and(|tb| tb.numer > 0 && tb.denom > 0);
        if !time_base_ok {
            return Err(seek_failed());
        }
        let seek_beyond_end = self
            .total_duration
            .is_some_and(|dur| dur.saturating_sub(pos).as_millis() < 1);
        let time: Time = if seek_beyond_end {
            let dur = self.total_duration.unwrap_or(Duration::ZERO);
            skip_back_a_tiny_bit(dur.as_secs_f64().into())
        } else {
            pos.as_secs_f64().into()
        };
        // Keep the next sample on the same channel boundary.
        let channels = self.channels().max(1) as usize;
        let to_skip = self.frame_offset % channels;
        let seek_res = self
            .format
            .seek(
                SeekMode::Accurate,
                SeekTo::Time {
                    time,
                    track_id: Some(self.track_id),
                },
            )
            .map_err(|_| seek_failed())?;
        self.refine_position(seek_res)?;
        self.frame_offset += to_skip;
        Ok(())
    }
}

pub const SPEED_MIN: f32 = 0.6;
pub const SPEED_MAX: f32 = 1.4;
pub const SPEED_STEP: f32 = 0.1;

/// Magnet a raw speed value to the 0.1 grid inside 0.6..=1.4 (0.76 -> 0.8, 0.91 -> 0.9).
pub fn snap_speed(v: f32) -> f32 {
    // Snap in integer tenths, then divide once, so the grid values land on the same f32
    // literals the rest of the app compares against (e.g. 9 / 10 == 0.9).
    let tenths = (v.clamp(SPEED_MIN, SPEED_MAX) * 10.0).round() / 10.0;
    tenths.clamp(SPEED_MIN, SPEED_MAX)
}

/// Slider position (0..1) -> snapped speed track position (0..1).
pub fn snap_speed_track(t: f32) -> f32 {
    (snap_speed(SPEED_MIN + t.clamp(0.0, 1.0) * (SPEED_MAX - SPEED_MIN)) - SPEED_MIN) / (SPEED_MAX - SPEED_MIN)
}

/// State shared between the UI thread (speed + reported track position) and the audio source.
pub struct SpeedShared {
    speed_bits: AtomicU32,
    pos_bits: AtomicU64,
}

impl SpeedShared {
    pub fn new(speed: f32) -> Self {
        Self {
            speed_bits: AtomicU32::new(speed.to_bits()),
            pos_bits: AtomicU64::new(0f64.to_bits()),
        }
    }
    pub fn speed(&self) -> f32 {
        f32::from_bits(self.speed_bits.load(Ordering::Relaxed))
    }
    pub fn set_speed(&self, speed: f32) {
        self.speed_bits.store(speed.to_bits(), Ordering::Relaxed);
    }
    /// Track position in seconds of the original (unscaled) recording.
    pub fn position(&self) -> f64 {
        f64::from_bits(self.pos_bits.load(Ordering::Relaxed))
    }
    fn set_position(&self, secs: f64) {
        self.pos_bits.store(secs.to_bits(), Ordering::Relaxed);
    }
}

/// Playback-speed stage: variable-rate resampler wrapped around the decoded i16 stream.
/// The pitch follows the speed (resampling, like a sped-up record). Reports position in original
/// track seconds so progress stays stable while the speed changes live. Speed 1.0x is a bit-exact
/// pass-through.
pub struct SpeedSource<S: Source<Item = i16>> {
    inner: S,
    shared: Arc<SpeedShared>,
    channels: usize,
    sample_rate: u32,
    cur: Vec<i16>,
    nxt: Vec<i16>,
    have_cur: bool,
    have_nxt: bool,
    /// Fractional offset into `cur` (0..1); fractional frame position within the current frame.
    cursor: f64,
    /// Index of `cur` in inner frames, relative to the last seek target.
    frame_idx: u64,
    /// Track position (seconds) of the last seek target.
    base_secs: f64,
    out_ch: usize,
    frame_out: Vec<i16>,
    eof: bool,
}

impl<S: Source<Item = i16>> SpeedSource<S> {
    pub fn new(inner: S, shared: Arc<SpeedShared>) -> Self {
        let channels = inner.channels().max(1) as usize;
        let sample_rate = inner.sample_rate().max(1);
        Self {
            inner,
            shared,
            channels,
            sample_rate,
            cur: vec![0; channels],
            nxt: vec![0; channels],
            have_cur: false,
            have_nxt: false,
            cursor: 0.0,
            frame_idx: 0,
            base_secs: 0.0,
            out_ch: 0,
            frame_out: vec![0; channels],
            eof: false,
        }
    }

    fn pull_frame(&mut self) -> Option<Vec<i16>> {
        if self.eof {
            return None;
        }
        let mut frame = Vec::with_capacity(self.channels);
        for _ in 0..self.channels {
            match self.inner.next() {
                Some(s) => frame.push(s),
                None => {
                    self.eof = true;
                    return None;
                }
            }
        }
        Some(frame)
    }

    fn ensure(&mut self) {
        if !self.have_cur {
            if let Some(f) = self.pull_frame() {
                self.cur = f;
                self.have_cur = true;
            }
        }
        if self.have_cur && !self.have_nxt {
            if let Some(f) = self.pull_frame() {
                self.nxt = f;
                self.have_nxt = true;
            }
        }
    }

    fn rotate(&mut self) {
        self.frame_idx += 1;
        if self.have_nxt {
            std::mem::swap(&mut self.cur, &mut self.nxt);
            self.have_cur = true;
            self.have_nxt = false;
            if let Some(f) = self.pull_frame() {
                self.nxt = f;
                self.have_nxt = true;
            }
        } else {
            self.have_cur = false;
        }
    }

    fn fill_frame(&mut self) -> bool {
        self.ensure();
        if !self.have_cur {
            return false;
        }
        let speed = self.shared.speed().clamp(0.25, 4.0) as f64;
        if (speed - 1.0).abs() < 1e-6 {
            // unity: exact copy, one frame per frame
            self.frame_out.copy_from_slice(&self.cur);
            self.shared.set_position(self.base_secs + self.frame_idx as f64 / self.sample_rate as f64);
            self.cursor = 0.0;
            self.rotate();
            return true;
        }
        let frac = self.cursor;
        if frac <= 0.0 || !self.have_nxt {
            self.frame_out.copy_from_slice(&self.cur);
        } else {
            for c in 0..self.channels {
                let a = self.cur[c] as f64;
                let b = self.nxt[c] as f64;
                let v = a + (b - a) * frac;
                self.frame_out[c] = v.round().clamp(i16::MIN as f64, i16::MAX as f64) as i16;
            }
        }
        self.shared.set_position(self.base_secs + (self.frame_idx as f64 + self.cursor) / self.sample_rate as f64);
        self.cursor += speed;
        while self.cursor >= 1.0 {
            if !self.have_nxt {
                // past the final frame: stream ends
                self.cursor = 0.0;
                self.have_cur = false;
                self.frame_idx += 1;
                self.shared.set_position(self.base_secs + self.frame_idx as f64 / self.sample_rate as f64);
                break;
            }
            self.cursor -= 1.0;
            self.rotate();
        }
        true
    }
}

impl<S: Source<Item = i16>> Iterator for SpeedSource<S> {
    type Item = i16;
    fn next(&mut self) -> Option<i16> {
        if self.out_ch == 0 && !self.fill_frame() {
            return None;
        }
        let s = self.frame_out[self.out_ch];
        self.out_ch += 1;
        if self.out_ch >= self.channels {
            self.out_ch = 0;
        }
        Some(s)
    }
}

impl<S: Source<Item = i16>> Source for SpeedSource<S> {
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
        // `pos` is in output (wall-clock) seconds of this stage; the caller divides by the speed.
        let track = pos.as_secs_f64() * self.shared.speed().max(0.05) as f64;
        self.inner.try_seek(Duration::from_secs_f64(track))?;
        self.cur.fill(0);
        self.nxt.fill(0);
        self.have_cur = false;
        self.have_nxt = false;
        self.cursor = 0.0;
        self.frame_idx = 0;
        self.out_ch = 0;
        self.eof = false;
        self.base_secs = track;
        self.shared.set_position(track);
        Ok(())
    }
}

/// Positions of one decoded sample inside a standard speaker layout.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Spk {
    Fl,
    Fr,
    Fc,
    Lfe,
    Bl,
    Br,
    Sl,
    Sr,
    Bc,
    Extra,
}

fn speaker_layout(ch: usize) -> Vec<Spk> {
    match ch {
        1 => vec![Spk::Fc],
        2 => vec![Spk::Fl, Spk::Fr],
        3 => vec![Spk::Fl, Spk::Fr, Spk::Fc],
        4 => vec![Spk::Fl, Spk::Fr, Spk::Bl, Spk::Br],
        5 => vec![Spk::Fl, Spk::Fr, Spk::Fc, Spk::Bl, Spk::Br],
        6 => vec![Spk::Fl, Spk::Fr, Spk::Fc, Spk::Lfe, Spk::Bl, Spk::Br],
        7 => vec![Spk::Fl, Spk::Fr, Spk::Fc, Spk::Lfe, Spk::Bl, Spk::Br, Spk::Bc],
        8 => vec![Spk::Fl, Spk::Fr, Spk::Fc, Spk::Lfe, Spk::Bl, Spk::Br, Spk::Sl, Spk::Sr],
        n => {
            let mut v = vec![Spk::Fl, Spk::Fr];
            v.extend(std::iter::repeat(Spk::Extra).take(n.saturating_sub(2)));
            v.truncate(n);
            v
        }
    }
}

/// Per-source-channel routing table: `routes[src]` lists `(dst_channel, gain)`.
fn speaker_routes(src: &[Spk], dst: &[Spk]) -> Vec<Vec<(usize, f32)>> {
    const HALF: f32 = 0.707_106_78;
    let mut routes = vec![Vec::new(); src.len()];
    let pos = |k: Spk| dst.iter().position(|&d| d == k);
    let add = |routes: &mut Vec<Vec<(usize, f32)>>, si: usize, kind: Spk, gain: f32| {
        if let Some(di) = pos(kind) {
            routes[si].push((di, gain));
        }
    };
    if src.len() == 1 {
        // Mono goes to both front speakers unchanged, like a dual-mono record.
        add(&mut routes, 0, Spk::Fl, 1.0);
        add(&mut routes, 0, Spk::Fr, 1.0);
        if routes[0].is_empty() && !dst.is_empty() {
            routes[0].push((0, 1.0));
        }
        return routes;
    }
    let has_back = src.contains(&Spk::Bl) || src.contains(&Spk::Br);
    let has_side = src.contains(&Spk::Sl) || src.contains(&Spk::Sr);
    // 7.1 folds two surround pairs into stereo at a lower per-pair gain than 5.1.
    let surround = if has_back && has_side { 0.5 } else { HALF };
    for (si, &kind) in src.iter().enumerate() {
        match kind {
            Spk::Fl | Spk::Fr => add(&mut routes, si, kind, 1.0),
            Spk::Fc => {
                if pos(Spk::Fc).is_some() {
                    add(&mut routes, si, Spk::Fc, 1.0);
                } else {
                    add(&mut routes, si, Spk::Fl, HALF);
                    add(&mut routes, si, Spk::Fr, HALF);
                }
            }
            Spk::Lfe => add(&mut routes, si, Spk::Lfe, 1.0),
            Spk::Bl | Spk::Sl => {
                if pos(kind).is_some() {
                    add(&mut routes, si, kind, 1.0);
                } else if kind == Spk::Sl && pos(Spk::Bl).is_some() {
                    add(&mut routes, si, Spk::Bl, HALF);
                } else if kind == Spk::Bl && pos(Spk::Sl).is_some() {
                    add(&mut routes, si, Spk::Sl, HALF);
                } else {
                    add(&mut routes, si, Spk::Fl, surround);
                }
            }
            Spk::Br | Spk::Sr => {
                if pos(kind).is_some() {
                    add(&mut routes, si, kind, 1.0);
                } else if kind == Spk::Sr && pos(Spk::Br).is_some() {
                    add(&mut routes, si, Spk::Br, HALF);
                } else if kind == Spk::Br && pos(Spk::Sr).is_some() {
                    add(&mut routes, si, Spk::Sr, HALF);
                } else {
                    add(&mut routes, si, Spk::Fr, surround);
                }
            }
            Spk::Bc => {
                if pos(Spk::Bc).is_some() {
                    add(&mut routes, si, Spk::Bc, 1.0);
                } else if pos(Spk::Bl).is_some() && pos(Spk::Br).is_some() {
                    add(&mut routes, si, Spk::Bl, HALF);
                    add(&mut routes, si, Spk::Br, HALF);
                } else {
                    add(&mut routes, si, Spk::Fl, 0.5);
                    add(&mut routes, si, Spk::Fr, 0.5);
                }
            }
            Spk::Extra => {}
        }
        if routes[si].is_empty() && kind == Spk::Extra && dst.len() <= 2 && !dst.is_empty() {
            // Unknown channel on a stereo device: fold it into the front pair. Known channels
            // with no slot on the target (LFE on stereo, centre on 1.0) are intentionally dropped.
            let g = 0.5;
            routes[si].push((0, g));
            if dst.len() > 1 {
                routes[si].push((1, g));
            }
        }
    }
    routes
}

/// Maps decoded frames from the file's channel layout to the output device's layout:
/// untouched when counts match, padded when the device has more speakers, folded down with
/// -3 dB centre/surround weights (LFE dropped) when the device is stereo or has fewer speakers.
struct SpeakerMix<S: Source<Item = i16>> {
    inner: S,
    src_ch: usize,
    dst_ch: usize,
    routes: Vec<Vec<(usize, f32)>>,
    frame_in: Vec<i16>,
    acc: Vec<f32>,
    frame_out: Vec<i16>,
    out_pos: usize,
}

impl<S: Source<Item = i16>> SpeakerMix<S> {
    fn new(inner: S, dst_ch: usize) -> Self {
        let src_ch = inner.channels().max(1) as usize;
        let dst_ch = dst_ch.max(1);
        let routes = if src_ch == dst_ch {
            (0..dst_ch).map(|i| vec![(i, 1.0)]).collect()
        } else {
            speaker_routes(&speaker_layout(src_ch), &speaker_layout(dst_ch))
        };
        Self {
            inner,
            src_ch,
            dst_ch,
            routes,
            frame_in: vec![0; src_ch],
            acc: vec![0.0; dst_ch],
            frame_out: vec![0; dst_ch],
            out_pos: dst_ch,
        }
    }
}

impl<S: Source<Item = i16>> Iterator for SpeakerMix<S> {
    type Item = i16;

    fn next(&mut self) -> Option<i16> {
        if self.out_pos >= self.dst_ch {
            for slot in self.frame_in.iter_mut() {
                *slot = self.inner.next()?;
            }
            self.acc.fill(0.0);
            for (si, &sample) in self.frame_in.iter().enumerate() {
                if sample == 0 {
                    continue;
                }
                let v = sample as f32;
                for &(di, gain) in &self.routes[si] {
                    self.acc[di] += v * gain;
                }
            }
            for (di, &a) in self.acc.iter().enumerate() {
                self.frame_out[di] = a.round().clamp(i16::MIN as f32, i16::MAX as f32) as i16;
            }
            self.out_pos = 0;
        }
        let sample = self.frame_out[self.out_pos];
        self.out_pos += 1;
        Some(sample)
    }
}

impl<S: Source<Item = i16>> Source for SpeakerMix<S> {
    fn current_frame_len(&self) -> Option<usize> {
        // Keep reported chunks frame-aligned for the target layout so rodio's channel
        // converter never restarts mid-frame when it splits the stream into buffers.
        let frames_samples = match self.inner.current_frame_len() {
            Some(n) if n >= self.src_ch => (n / self.src_ch) * self.dst_ch,
            _ => 4096 * self.dst_ch,
        };
        Some(frames_samples)
    }
    fn channels(&self) -> u16 {
        self.dst_ch as u16
    }
    fn sample_rate(&self) -> u32 {
        self.inner.sample_rate()
    }
    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }
    fn try_seek(&mut self, pos: Duration) -> Result<(), RodioSeekError> {
        self.inner.try_seek(pos)?;
        self.out_pos = self.dst_ch;
        Ok(())
    }
}

/// Opens the default output device in its highest supported channel layout (2.0, 5.1, 7.1 …).
/// When the device only exposes stereo, `SpeakerMix` handles the fold-down instead of rodio.
fn open_output_stream() -> Result<(OutputStream, OutputStreamHandle, u16), String> {
    let host = rodio::cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or_else(|| "No audio output device found".to_owned())?;
    let default_cfg = device.default_output_config().ok();
    let default_rate = default_cfg.as_ref().map(|c| c.sample_rate().0).unwrap_or(48_000);
    let default_channels = default_cfg.as_ref().map(|c| c.channels()).unwrap_or(2);

    let mut candidates: Vec<(u16, u32, bool, SupportedStreamConfig)> = Vec::new();
    let mut push = |cfg: SupportedStreamConfig, is_default: bool| {
        let ch = cfg.channels();
        let rate = cfg.sample_rate().0;
        if ch < 2 || ch > 16 {
            return;
        }
        if candidates.iter().any(|(c, r, _, _)| *c == ch && *r == rate) {
            return;
        }
        candidates.push((ch, rate, is_default, cfg));
    };
    if let Some(cfg) = default_cfg.clone() {
        push(cfg, true);
    }
    if let Ok(ranges) = device.supported_output_configs() {
        for range in ranges {
            let min = range.min_sample_rate().0;
            let max = range.max_sample_rate().0;
            let rate = if min <= 48_000 && 48_000 <= max {
                48_000
            } else if min <= 44_100 && 44_100 <= max {
                44_100
            } else {
                max
            };
            push(range.with_sample_rate(rodio::cpal::SampleRate(rate)), false);
        }
    }
    let rate_rank = |r: u32, is_default: bool| -> u8 {
        if is_default || r == default_rate {
            0
        } else if r == 48_000 {
            1
        } else if r == 44_100 {
            2
        } else {
            3
        }
    };
    candidates.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| rate_rank(a.1, a.2).cmp(&rate_rank(b.1, b.2)))
    });
    for (ch, _, _, cfg) in candidates {
        if let Ok((stream, handle)) = OutputStream::try_from_device_config(&device, cfg) {
            return Ok((stream, handle, ch));
        }
    }
    let (stream, handle) = OutputStream::try_default().map_err(|e| format!("No audio output device: {e}"))?;
    Ok((stream, handle, default_channels))
}

pub struct AudioEngine {
    _stream: OutputStream,
    handle: OutputStreamHandle,
    sink: Sink,
    output_channels: u16,
    volume: f32,
    eq: Arc<EqShared>,
    speed: Arc<SpeedShared>,
}

impl AudioEngine {
    pub fn new(volume: f32, speed: f32) -> Result<Self, String> {
        let (stream, handle, output_channels) = open_output_stream()?;
        let sink = Sink::try_new(&handle).map_err(|e| format!("Audio sink failed: {e}"))?;
        sink.set_volume(volume);
        sink.pause();
        Ok(Self {
            _stream: stream,
            handle,
            sink,
            output_channels,
            volume,
            eq: Arc::new(EqShared::new(EqParams::default())),
            speed: Arc::new(SpeedShared::new(speed)),
        })
    }

    /// Channel count the mixer runs at (2 for stereo devices, 6 for 5.1, 8 for 7.1 …).
    pub fn output_channels(&self) -> u16 {
        self.output_channels
    }

    /// Push new equalizer parameters; a track that is already playing picks them up live.
    pub fn set_eq(&self, params: EqParams) {
        self.eq.set(params);
    }

    /// Change playback speed live (pitch follows speed).
    pub fn set_speed(&self, speed: f32) {
        self.speed.set_speed(speed);
    }
    pub fn speed(&self) -> f32 {
        self.speed.speed()
    }

    /// Load a file and start playing. Returns decoded duration if the header provides one.
    pub fn play_file(&mut self, path: &Path) -> Result<Option<f64>, String> {
        let source = SymphoniaSource::open(path)?;
        let dur = source.total_duration().map(|d| d.as_secs_f64());
        let mixed = SpeakerMix::new(source, self.output_channels as usize);
        self.sink.stop();
        self.speed.set_position(0.0);
        // A fresh sink after stop() guarantees clean seek state.
        self.sink = Sink::try_new(&self.handle).map_err(|e| format!("Audio sink failed: {e}"))?;
        self.sink.set_volume(self.volume);
        self.sink
            .append(SpeedSource::new(EqSource::new(mixed, self.eq.clone()), self.speed.clone()));
        self.sink.play();
        Ok(dur)
    }

    pub fn pause(&self) {
        self.sink.pause();
    }
    pub fn resume(&self) {
        self.sink.play();
    }
    pub fn set_volume(&mut self, v: f32) {
        self.volume = v.clamp(0.0, 1.5);
        self.sink.set_volume(self.volume);
    }
    pub fn volume(&self) -> f32 {
        self.volume
    }
    /// Seek to a position in original track seconds.
    pub fn seek(&self, secs: f64) -> bool {
        if secs < 0.0 {
            return false;
        }
        let out_secs = secs / self.speed.speed().max(0.05) as f64;
        self.sink.try_seek(Duration::from_secs_f64(out_secs)).is_ok()
    }
    pub fn position(&self) -> f64 {
        self.speed.position()
    }
    pub fn finished(&self) -> bool {
        self.sink.empty()
    }
    pub fn stop(&self) {
        self.sink.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rodio::buffer::SamplesBuffer;

    fn mixed(frames: &[i16], src_ch: u16, dst_ch: u16) -> Vec<i16> {
        let src = SamplesBuffer::new(src_ch, 48_000, frames.to_vec());
        SpeakerMix::new(src, dst_ch as usize).collect()
    }

    #[test]
    fn speaker_mix_keeps_surround_layout_native_and_pads_to_7_1() {
        let frame = [100i16, 200, 300, 400, 500, 600];
        assert_eq!(mixed(&frame, 6, 6), frame, "5.1 stays 5.1");
        assert_eq!(
            mixed(&frame, 6, 8),
            vec![100, 200, 300, 400, 500, 600, 0, 0],
            "5.1 on a 7.1 device keeps every speaker, sides silent"
        );
    }

    #[test]
    fn speaker_mix_downmixes_5_1_to_stereo_without_dropping_centre_and_rears() {
        let frame = [1000i16, 2000, 3000, 4000, 5000, 6000];
        let out = mixed(&frame, 6, 2);
        let l = 1000.0 + 3000.0 * 0.70710678 + 5000.0 * 0.70710678;
        let r = 2000.0 + 3000.0 * 0.70710678 + 6000.0 * 0.70710678;
        assert_eq!(out.len(), 2);
        assert!((out[0] as f32 - l).abs() <= 1.5, "left {l}, got {}", out[0]);
        assert!((out[1] as f32 - r).abs() <= 1.5, "right {r}, got {}", out[1]);
    }

    #[test]
    fn speaker_mix_folds_7_1_sides_into_5_1_backs() {
        let frame = [100i16, 200, 300, 400, 500, 600, 700, 800];
        let out = mixed(&frame, 8, 6);
        assert_eq!(&out[..4], &[100, 200, 300, 400]);
        assert!((out[4] as f32 - (500.0 + 700.0 * 0.70710678)).abs() <= 1.5);
        assert!((out[5] as f32 - (600.0 + 800.0 * 0.70710678)).abs() <= 1.5);
    }

    #[test]
    fn speaker_mix_quad_to_surround_keeps_rears_in_rear_slots() {
        let frame = [10i16, 20, 30, 40];
        assert_eq!(mixed(&frame, 4, 6), vec![10, 20, 0, 0, 30, 40]);
        assert_eq!(mixed(&[10i16, 20], 2, 6), vec![10, 20, 0, 0, 0, 0]);
        // 5.1 on a stereo device drops LFE but keeps every other speaker in the fold-down.
        let out = mixed(&[1000, 2000, 0, 4000, 0, 0], 6, 2);
        assert_eq!(out, vec![1000, 2000]);
    }

    #[test]
    fn speaker_mix_mono_and_report_frame_alignment() {
        assert_eq!(mixed(&[1234i16], 1, 2), vec![1234, 1234]);
        let src = SamplesBuffer::new(6, 48_000, vec![0i16; 6 * 100]);
        let mix = SpeakerMix::new(src, 2);
        assert_eq!(mix.channels(), 2);
        assert_eq!(mix.count(), 200);
    }

    struct Chunked {
        inner: SamplesBuffer<i16>,
    }

    impl Iterator for Chunked {
        type Item = i16;
        fn next(&mut self) -> Option<i16> {
            self.inner.next()
        }
    }

    impl Source for Chunked {
        fn current_frame_len(&self) -> Option<usize> {
            Some(600)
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
    }

    #[test]
    fn speaker_mix_current_frame_len_scales_to_destination_layout() {
        let src = Chunked { inner: SamplesBuffer::new(6, 48_000, vec![0i16; 6 * 100]) };
        let mix = SpeakerMix::new(src, 2);
        assert_eq!(mix.current_frame_len(), Some(200));
        let src = Chunked { inner: SamplesBuffer::new(6, 48_000, vec![0i16; 6 * 100]) };
        let mix = SpeakerMix::new(src, 8);
        assert_eq!(mix.current_frame_len(), Some(800));
    }

    #[test]
    fn engine_plays_wav_and_position_advances() {
        // 1 second 440 Hz mono 16-bit WAV written to temp
        let dir = std::env::temp_dir().join("ppc_test_audio");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tone.wav");
        let sr: u32 = 44100;
        let n = sr;
        let mut data = Vec::with_capacity(44 + (n * 2) as usize);
        let data_len = n * 2;
        data.extend_from_slice(b"RIFF");
        data.extend_from_slice(&(36 + data_len).to_le_bytes());
        data.extend_from_slice(b"WAVEfmt ");
        data.extend_from_slice(&16u32.to_le_bytes());
        data.extend_from_slice(&1u16.to_le_bytes());
        data.extend_from_slice(&1u16.to_le_bytes());
        data.extend_from_slice(&sr.to_le_bytes());
        data.extend_from_slice(&(sr * 2).to_le_bytes());
        data.extend_from_slice(&2u16.to_le_bytes());
        data.extend_from_slice(&16u16.to_le_bytes());
        data.extend_from_slice(b"data");
        data.extend_from_slice(&data_len.to_le_bytes());
        for i in 0..n {
            let v = ((i as f32 / sr as f32 * 440.0 * std::f32::consts::TAU).sin() * 8000.0) as i16;
            data.extend_from_slice(&v.to_le_bytes());
        }
        std::fs::write(&path, &data).unwrap();

        let mut eng = AudioEngine::new(0.0, 1.0).expect("audio device available in test env");
        eng.play_file(&path).expect("wav decodes");
        std::thread::sleep(Duration::from_millis(350));
        let pos = eng.position();
        assert!(pos > 0.15, "position should advance, got {pos}");
        eng.pause();
        let p1 = eng.position();
        std::thread::sleep(Duration::from_millis(150));
        let p2 = eng.position();
        assert!((p2 - p1).abs() < 0.08, "paused position must hold: {p1} -> {p2}");
        eng.stop();
    }

    #[test]
    fn speed_snaps_to_tenth_grid() {
        assert_eq!(snap_speed(0.76), 0.8);
        assert_eq!(snap_speed(0.91), 0.9);
        assert_eq!(snap_speed(0.3), SPEED_MIN);
        assert_eq!(snap_speed(9.0), SPEED_MAX);
        assert_eq!(snap_speed(1.04), 1.0);
        assert_eq!(snap_speed(1.05), 1.1);
    }

    #[test]
    fn speed_track_maps_endpoints_and_centre() {
        assert!((snap_speed_track(0.0) - 0.0).abs() < 1e-5);
        assert!((snap_speed_track(1.0) - 1.0).abs() < 1e-5);
        assert!((snap_speed_track(0.5) - 0.5).abs() < 1e-5);
        // 0.76 raw -> snapped 0.8 -> (0.8-0.6)/0.8 = 0.25
        assert!((snap_speed_track(0.2) - 0.25).abs() < 1e-5);
    }

    #[test]
    fn skip_back_at_zero_never_goes_negative() {
        // Regression: a zero-length track used to turn "seek to 0" into frac = -0.0001, which
        // tripped a Symphonia assert and aborted the app in release.
        let t = skip_back_a_tiny_bit(Time::new(0, 0.0));
        assert!(t.frac >= 0.0 && t.frac < 1.0 && t.seconds == 0);
        let t = skip_back_a_tiny_bit(Time::new(0, 0.00005));
        assert!(t.frac >= 0.0 && t.seconds == 0);
        let t = skip_back_a_tiny_bit(Time::new(2, 0.0));
        assert_eq!((t.seconds, t.frac < 1.0), (1, true));
    }

    #[test]
    fn wav_seek_and_continue_decoding() {
        let dir = std::env::temp_dir().join("ppc_test_seek");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tone.wav");
        let sr: u32 = 44100;
        let n = sr * 3;
        let mut data = Vec::with_capacity(44 + (n * 2) as usize);
        let data_len = n * 2;
        data.extend_from_slice(b"RIFF");
        data.extend_from_slice(&(36 + data_len).to_le_bytes());
        data.extend_from_slice(b"WAVEfmt ");
        data.extend_from_slice(&16u32.to_le_bytes());
        data.extend_from_slice(&1u16.to_le_bytes());
        data.extend_from_slice(&1u16.to_le_bytes());
        data.extend_from_slice(&sr.to_le_bytes());
        data.extend_from_slice(&(sr * 2).to_le_bytes());
        data.extend_from_slice(&2u16.to_le_bytes());
        data.extend_from_slice(&16u16.to_le_bytes());
        data.extend_from_slice(b"data");
        data.extend_from_slice(&data_len.to_le_bytes());
        for i in 0..n {
            let v = ((i as f32 / sr as f32 * 440.0 * std::f32::consts::TAU).sin() * 8000.0) as i16;
            data.extend_from_slice(&v.to_le_bytes());
        }
        std::fs::write(&path, &data).unwrap();
        probe_seek_ok(&path, &[0.0, 1.5, 0.0, 2.9]).expect("wav seeks cleanly");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
