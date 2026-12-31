// Playback engine: one rodio sink, one track at a time.
// Decoding is pure Rust (Symphonia: FLAC, MP3, AAC/M4A, Ogg Vorbis, WAV).

use crate::eq::{EqParams, EqShared, EqSource};
use rodio::source::SeekError as RodioSeekError;
use rodio::{OutputStream, OutputStreamHandle, Sink, Source};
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

pub struct AudioEngine {
    _stream: OutputStream,
    handle: OutputStreamHandle,
    sink: Sink,
    volume: f32,
    eq: Arc<EqShared>,
    speed: Arc<SpeedShared>,
}

impl AudioEngine {
    pub fn new(volume: f32, speed: f32) -> Result<Self, String> {
        let (stream, handle) =
            OutputStream::try_default().map_err(|e| format!("No audio output device: {e}"))?;
        let sink = Sink::try_new(&handle).map_err(|e| format!("Audio sink failed: {e}"))?;
        sink.set_volume(volume);
        sink.pause();
        Ok(Self {
            _stream: stream,
            handle,
            sink,
            volume,
            eq: Arc::new(EqShared::new(EqParams::default())),
            speed: Arc::new(SpeedShared::new(speed)),
        })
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
        self.sink.stop();
        self.speed.set_position(0.0);
        // A fresh sink after stop() guarantees clean seek state.
        self.sink = Sink::try_new(&self.handle).map_err(|e| format!("Audio sink failed: {e}"))?;
        self.sink.set_volume(self.volume);
        self.sink
            .append(SpeedSource::new(EqSource::new(source, self.eq.clone()), self.speed.clone()));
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
