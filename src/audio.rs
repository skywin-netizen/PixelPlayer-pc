// Playback engine: one rodio sink, one track at a time.
// Decoding is pure Rust (Symphonia: FLAC, MP3, AAC/M4A, Ogg Vorbis, WAV).

use crate::eq::{EqParams, EqShared, EqSource};
use rodio::source::SeekError as RodioSeekError;
use rodio::{OutputStream, OutputStreamHandle, Sink, Source};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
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
    frac -= 0.0001;
    if frac < 0.0 {
        seconds = seconds.saturating_sub(1);
        frac = 1.0 - frac;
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

        let total_duration = codec_params.time_base.zip(codec_params.n_frames).map(|(base, frames)| {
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

pub struct AudioEngine {
    _stream: OutputStream,
    handle: OutputStreamHandle,
    sink: Sink,
    volume: f32,
    eq: Arc<EqShared>,
}

impl AudioEngine {
    pub fn new(volume: f32) -> Result<Self, String> {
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
        })
    }

    /// Push new equalizer parameters; a track that is already playing picks them up live.
    pub fn set_eq(&self, params: EqParams) {
        self.eq.set(params);
    }

    /// Load a file and start playing. Returns decoded duration if the header provides one.
    pub fn play_file(&mut self, path: &Path) -> Result<Option<f64>, String> {
        let source = SymphoniaSource::open(path)?;
        let dur = source.total_duration().map(|d| d.as_secs_f64());
        self.sink.stop();
        // A fresh sink after stop() guarantees clean seek state.
        self.sink = Sink::try_new(&self.handle).map_err(|e| format!("Audio sink failed: {e}"))?;
        self.sink.set_volume(self.volume);
        self.sink.append(EqSource::new(source, self.eq.clone()));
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
    pub fn seek(&self, secs: f64) -> bool {
        if secs < 0.0 {
            return false;
        }
        self.sink.try_seek(Duration::from_secs_f64(secs)).is_ok()
    }
    pub fn position(&self) -> f64 {
        self.sink.get_pos().as_secs_f64()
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

        let mut eng = AudioEngine::new(0.0).expect("audio device available in test env");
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
}
