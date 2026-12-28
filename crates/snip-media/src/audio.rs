//! Audio output through cpal: one device stream that sums any number of decoders ("tracks"), with a
//! master volume and mute. The number of frames the device has consumed is the playback clock.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, StreamConfig};

/// A fixed-capacity single-producer ring of interleaved samples.
pub struct Ring {
    buf: Vec<f32>,
    mask: usize,
    write: usize,
    read: usize,
}

impl Ring {
    pub fn with_capacity(samples: usize) -> Self {
        let size = samples.max(2).next_power_of_two();
        Self { buf: vec![0.0; size], mask: size - 1, write: 0, read: 0 }
    }

    pub fn len(&self) -> usize {
        self.write.wrapping_sub(self.read)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn free(&self) -> usize {
        self.buf.len() - self.len()
    }

    pub fn push(&mut self, sample: f32) -> bool {
        if self.free() == 0 {
            return false;
        }
        self.buf[self.write & self.mask] = sample;
        self.write = self.write.wrapping_add(1);
        true
    }

    /// Copies up to `out.len()` samples out, filling the rest of `out` with zeros. Returns how many were copied.
    pub fn pop_into(&mut self, out: &mut [f32]) -> usize {
        let n = out.len().min(self.len());
        for slot in out.iter_mut().take(n) {
            *slot = self.buf[self.read & self.mask];
            self.read = self.read.wrapping_add(1);
        }
        out[n..].fill(0.0);
        n
    }

    pub fn clear(&mut self) {
        self.read = self.write;
    }
}

/// One decoder feeding the device. `finished` is set when its decoder ended.
pub struct Track {
    pub ring: Mutex<Ring>,
    pub finished: AtomicBool,
}

/// Everything the audio callback reads.
struct Mixer {
    tracks: Mutex<Vec<Arc<Track>>>,
    volume: Mutex<f32>,
    muted: AtomicBool,
    /// Frames the device has rendered since the stream started.
    consumed: AtomicU64,
}

/// The device stream. Dropping it stops audio.
pub struct AudioOutput {
    /// Kept alive: dropping the stream stops audio.
    #[allow(dead_code)]
    stream: cpal::Stream,
    mixer: Arc<Mixer>,
    pub sample_rate: u32,
    pub channels: u16,
    /// Frames consumed when the current playback started.
    origin: AtomicU64,
}

impl AudioOutput {
    /// Opens the default output device at its default configuration (f32 samples).
    pub fn open() -> Result<Self, String> {
        let host = cpal::default_host();
        let device = host.default_output_device().ok_or("No audio output device")?;
        let supported = device.default_output_config().map_err(|e| e.to_string())?;
        let sample_format = supported.sample_format();
        if sample_format != SampleFormat::F32 {
            return Err(format!("Unsupported output sample format {sample_format:?}"));
        }
        let config: StreamConfig = supported.clone().into();
        let channels = config.channels;
        let sample_rate = config.sample_rate;
        let mixer = Arc::new(Mixer { tracks: Mutex::new(Vec::new()), volume: Mutex::new(1.0), muted: AtomicBool::new(false), consumed: AtomicU64::new(0) });
        let m = mixer.clone();
        let stream = device
            .build_output_stream(
                config,
                move |data: &mut [f32], _| {
                    let tracks: Vec<Arc<Track>> = m.tracks.lock().map(|t| t.clone()).unwrap_or_default();
                    let mut rings: Vec<std::sync::MutexGuard<'_, Ring>> = tracks.iter().filter_map(|t| t.ring.lock().ok()).collect();
                    let volume = if m.muted.load(Ordering::Relaxed) { 0.0 } else { m.volume.lock().map(|v| *v).unwrap_or(1.0) };
                    let mut scratch = vec![0.0_f32; data.len()];
                    data.fill(0.0);
                    for ring in &mut rings {
                        let n = ring.pop_into(&mut scratch);
                        for (out, s) in data.iter_mut().zip(&scratch[..n]) {
                            *out += s;
                        }
                        scratch.fill(0.0);
                    }
                    if volume != 1.0 {
                        for s in data.iter_mut() {
                            *s *= volume;
                        }
                    }
                    m.consumed.fetch_add((data.len() / channels as usize) as u64, Ordering::Relaxed);
                },
                |_err| {},
                None,
            )
            .map_err(|e| e.to_string())?;
        stream.play().map_err(|e| e.to_string())?;
        Ok(Self { stream, mixer, sample_rate, channels, origin: AtomicU64::new(0) })
    }

    /// A new track that decodes to this device's sample rate and channel count.
    pub fn create_track(&self, capacity_seconds: f64) -> Arc<Track> {
        let track = Arc::new(Track { ring: Mutex::new(Ring::with_capacity((self.sample_rate as f64 * capacity_seconds) as usize * self.channels as usize)), finished: AtomicBool::new(false) });
        self.mixer.tracks.lock().expect("tracks").push(track.clone());
        track
    }

    /// Removes finished tracks (and any track the caller dropped its handle to).
    pub fn retain(&self, keep: impl Fn(&Arc<Track>) -> bool) {
        self.mixer.tracks.lock().expect("tracks").retain(|t| Arc::strong_count(t) > 1 && keep(t));
    }

    pub fn clear_tracks(&self) {
        self.mixer.tracks.lock().expect("tracks").clear();
    }

    pub fn set_volume(&self, volume: f32) {
        *self.mixer.volume.lock().expect("volume") = volume;
    }

    pub fn set_muted(&self, muted: bool) {
        self.mixer.muted.store(muted, Ordering::Relaxed);
    }

    /// Marks now as the start of playback, so that [`AudioOutput::position`] counts from zero.
    pub fn start_clock(&self) {
        self.origin.store(self.mixer.consumed.load(Ordering::Relaxed), Ordering::Relaxed);
    }

    /// Seconds of audio the device has played since the clock started.
    pub fn position(&self) -> f64 {
        let consumed = self.mixer.consumed.load(Ordering::Relaxed);
        consumed.saturating_sub(self.origin.load(Ordering::Relaxed)) as f64 / self.sample_rate as f64
    }

    /// Whether any track still has samples to play.
    pub fn is_drained(&self) -> bool {
        let tracks = self.mixer.tracks.lock().expect("tracks").clone();
        tracks.iter().all(|t| t.ring.lock().map(|r| r.is_empty()).unwrap_or(true))
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn channels(&self) -> u16 {
        self.channels
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_wraps() {
        let mut ring = Ring::with_capacity(3);
        assert_eq!(ring.free(), 4);
        assert!(ring.push(1.0));
        assert!(ring.push(2.0));
        assert!(ring.push(5.0));
        assert!(ring.push(7.0));
        assert!(!ring.push(9.0));
        let mut out = [0.0; 3];
        assert_eq!(ring.pop_into(&mut out), 3);
        assert_eq!(out, [1.0, 2.0, 5.0]);
        let mut out = [0.0; 1];
        assert_eq!(ring.pop_into(&mut out), 1);
        for i in 0..4 {
            assert!(ring.push(i as f32));
        }
        assert!(!ring.push(9.0));
        let mut out = [0.0; 4];
        assert_eq!(ring.pop_into(&mut out), 4);
        assert_eq!(out, [0.0, 1.0, 2.0, 3.0]);
    }
}
