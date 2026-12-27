// Playback engine: one rodio sink, one track at a time.
// Decoding is pure Rust (Symphonia: FLAC, MP3, AAC/M4A, Ogg Vorbis, WAV).

use rodio::{Decoder, OutputStream, OutputStreamHandle, Sink, Source};
use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::time::Duration;

pub struct AudioEngine {
    _stream: OutputStream,
    handle: OutputStreamHandle,
    sink: Sink,
    volume: f32,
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
        })
    }

    /// Load a file and start playing. Returns decoded duration if the header provides one.
    pub fn play_file(&mut self, path: &Path) -> Result<Option<f64>, String> {
        let file = File::open(path).map_err(|e| format!("Cannot open file: {e}"))?;
        let decoder = Decoder::new(BufReader::new(file)).map_err(|e| format!("Unsupported audio: {e}"))?;
        let dur = decoder.total_duration().map(|d| d.as_secs_f64());
        self.sink.stop();
        // A fresh sink after stop() guarantees clean seek state.
        self.sink = Sink::try_new(&self.handle).map_err(|e| format!("Audio sink failed: {e}"))?;
        self.sink.set_volume(self.volume);
        self.sink.append(decoder);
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
