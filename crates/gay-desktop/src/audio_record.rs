//! Recording what a bus plays (`fs` writes of a sound,
//! crates/gay-core/src/game/record_sound.rs). A [`Tap`] sits on the bus in the
//! audio thread (crates/gay-desktop/src/audio_bus.rs) and keeps its samples; the
//! engine holds the [`Recording`], which gets them once the tap ends.

use crate::game::record_sound::Recorded;
use gay_formats::wav;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

/// The audio thread's end: gives what it has when it is dropped, so also when
/// its bus goes.
pub struct Tap {
    samples: Vec<i16>,
    channels: usize,
    full: usize,
    stop: Arc<AtomicBool>,
    done: Sender<Vec<i16>>,
}

/// The engine's end. Dropping it ends the tap.
pub struct Recording {
    stop: Arc<AtomicBool>,
    done: Receiver<Vec<i16>>,
    rate: u32,
    channels: usize,
}

/// Record up to `secs` seconds of a bus at `rate` with `channels` channels:
/// its left and right, or its only one.
pub fn start(rate: u32, channels: u16, secs: f64) -> (Tap, Recording) {
    let channels = usize::from(channels).min(2);
    let full = (secs * f64::from(rate)).round() as usize * channels;
    let stop = Arc::new(AtomicBool::new(false));
    let (tx, done) = channel();
    // All the room now: the audio thread doesn't wait for memory.
    let tap = Tap { samples: Vec::with_capacity(full), channels, full, stop: stop.clone(), done: tx };
    (tap, Recording { stop, done, rate, channels })
}

impl Tap {
    /// Keep a frame; false once it has all it wants, or was stopped.
    pub fn frame(&mut self, out: &[f64]) -> bool {
        if self.samples.len() < self.full && !self.stop.load(Ordering::Relaxed) {
            self.samples.extend(out.iter().take(self.channels).map(|x| wav::sample(*x)));
        }
        self.samples.len() < self.full && !self.stop.load(Ordering::Relaxed)
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        let _ = self.done.send(std::mem::take(&mut self.samples));
    }
}

impl Recording {
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    /// The file, once the tap has ended.
    pub fn recorded(&self) -> Option<Recorded> {
        let samples = self.done.try_recv().ok()?;
        let secs = (samples.len() / self.channels) as f64 / f64::from(self.rate);
        Some(Recorded { wav: wav::file(self.rate, self.channels as u16, &samples), secs })
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        self.stop();
    }
}
