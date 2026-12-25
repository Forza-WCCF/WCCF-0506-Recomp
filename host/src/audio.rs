//! Core audio to the default output device: a bounded ring (about 100 ms) filled by the core's audio callbacks on
//! the UI thread and drained by the cpal callback. Never blocks: full drops the oldest samples, empty plays silence.
//! The wall clock stays the master (the host paces `retro_run`, not the sound card).

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

static RING: Mutex<VecDeque<i16>> = Mutex::new(VecDeque::new());
/// Ring size in i16 samples (interleaved stereo); 0 while no stream runs, so pushes are dropped.
static CAP: AtomicU64 = AtomicU64::new(0);
static PUSHED: AtomicU64 = AtomicU64::new(0);
static UNDERRUNS: AtomicU64 = AtomicU64::new(0);

/// Interleaved stereo i16 from the core.
pub fn push(samples: &[i16]) {
    PUSHED.fetch_add(samples.len() as u64 / 2, Ordering::Relaxed);
    let cap = CAP.load(Ordering::Relaxed) as usize;
    if cap == 0 {
        return;
    }
    let mut ring = RING.lock().unwrap_or_else(|e| e.into_inner());
    push_bounded(&mut ring, samples, cap);
}

fn push_bounded(ring: &mut VecDeque<i16>, samples: &[i16], cap: usize) {
    let samples = &samples[samples.len().saturating_sub(cap)..];
    let over = (ring.len() + samples.len()).saturating_sub(cap);
    ring.drain(..over.min(ring.len()));
    ring.extend(samples);
}

/// Fills `out` from the ring; zero-fills what is missing and counts that callback as an underrun.
fn pull(out: &mut [f32]) {
    let mut ring = RING.lock().unwrap_or_else(|e| e.into_inner());
    let n = out.len().min(ring.len());
    for (o, s) in out.iter_mut().zip(ring.drain(..n)) {
        *o = f32::from(s) / 32768.0;
    }
    if n < out.len() {
        out[n..].fill(0.0);
        UNDERRUNS.fetch_add(1, Ordering::Relaxed);
    }
}

/// Opens the default output at `rate` Hz stereo f32. The stream plays until dropped.
pub fn start(rate: u32) -> Result<cpal::Stream, String> {
    let device = cpal::default_host()
        .default_output_device()
        .ok_or("no default audio output device")?;
    let range = device
        .supported_output_configs()
        .map_err(|e| e.to_string())?
        .find(|c| {
            c.channels() == 2
                && c.sample_format() == cpal::SampleFormat::F32
                && c.try_with_sample_rate(rate).is_some()
        })
        // shortcut: no resampler; a device without 44.1 kHz stereo f32 gets no audio. Add one if a PC needs it.
        .ok_or_else(|| format!("no stereo f32 output at {rate} Hz"))?;
    let config = range.try_with_sample_rate(rate).ok_or("rate")?.config();
    let stream = device
        .build_output_stream(
            config,
            |out: &mut [f32], _| pull(out),
            |e| crate::retro::log(&format!("audio error: {e}")),
            None,
        )
        .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    CAP.store(u64::from(rate) / 10 * 2, Ordering::Relaxed);
    Ok(stream)
}

/// `audio: pushed_fps=N underruns=U` since the last call, over `secs`.
pub fn summary(secs: f64) -> String {
    let pushed = PUSHED.swap(0, Ordering::Relaxed);
    let under = UNDERRUNS.swap(0, Ordering::Relaxed);
    format!(
        "audio: pushed_fps={:.0} underruns={under}",
        pushed as f64 / secs
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_drops_oldest_and_stays_bounded() {
        let mut ring = VecDeque::new();
        push_bounded(&mut ring, &[1, 2, 3, 4], 6);
        push_bounded(&mut ring, &[5, 6, 7, 8], 6);
        assert_eq!(ring, [3, 4, 5, 6, 7, 8]);
        push_bounded(&mut ring, &[0; 10], 6);
        assert_eq!(ring.len(), 6);
    }
}
