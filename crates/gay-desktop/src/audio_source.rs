//! Sound sources for the desktop mixer (crates/gay-desktop/src/audio.rs):
//! sounds decoded whole, and starting part-way through one.

use crate::load_media::Pcm;
use rodio::source::Source;
use rodio::{ChannelCount, Sample, SampleRate};
use std::sync::Arc;
use std::time::Duration;

/// A sound file kept after its first play.
#[derive(Clone)]
pub enum Kept {
    /// Decoded whole (a short one).
    Whole(Pcm),
    /// A long one's bytes, and its length where its format says it.
    Long(Arc<[u8]>, Option<Duration>),
    /// A WebM file's Opus track (a video's own sound), demuxed.
    #[cfg(feature = "video-sound")]
    Webm(Arc<crate::load_media::WebmSound>),
}

impl Kept {
    /// The sound file at `path` (its `bytes`), as kept for its plays: a
    /// short one decoded whole, a long one's bytes, a video's own sound.
    pub fn open(path: &std::path::Path, bytes: Arc<[u8]>) -> anyhow::Result<Kept> {
        if path.extension().is_some_and(|x| x == crate::audio_rules::WEBM) {
            return Kept::webm(&bytes);
        }
        Ok(match crate::load::load::<crate::load_media::SoundClip>(bytes.clone())? {
            crate::load_media::SoundClip::Whole(pcm) => Kept::Whole(pcm),
            crate::load_media::SoundClip::Long(len) => Kept::Long(bytes, len),
        })
    }

    /// A WebM file's Opus track, kept to play from (a build without the
    /// video sound has none).
    pub fn webm(bytes: &[u8]) -> anyhow::Result<Kept> {
        #[cfg(feature = "video-sound")]
        return Ok(Kept::Webm(Arc::new(crate::load::load::<crate::load_media::WebmSound>(bytes)?)));
        #[cfg(not(feature = "video-sound"))]
        {
            let _ = bytes;
            anyhow::bail!("this build plays no sound from WebM files (build with --features video)")
        }
    }
}

/// A sound decoded whole ([`Pcm`]), played from any point at once, once
/// or round and round.
pub struct PcmSource {
    pcm: Pcm,
    pos: usize,
    looping: bool,
}

impl PcmSource {
    /// `pcm` from `at` (round its length for one that loops; past its end,
    /// nothing, for one that doesn't).
    pub fn new(pcm: Pcm, looping: bool, at: Duration) -> PcmSource {
        let ch = usize::from(pcm.channels.max(1));
        let mut pos = (at.as_secs_f64() * f64::from(pcm.rate)) as usize * ch;
        let len = pcm.samples.len() - pcm.samples.len() % ch;
        if looping && len > 0 {
            pos %= len;
        }
        PcmSource { pcm, pos: pos.min(len), looping }
    }
}

impl Iterator for PcmSource {
    type Item = Sample;
    fn next(&mut self) -> Option<Sample> {
        // Whole frames only, so a loop keeps its channels in step.
        let ch = usize::from(self.pcm.channels.max(1));
        let len = self.pcm.samples.len() - self.pcm.samples.len() % ch;
        if self.pos >= len {
            if !self.looping || len == 0 {
                return None;
            }
            self.pos = 0;
        }
        self.pos += 1;
        Some(self.pcm.samples[self.pos - 1])
    }
}

impl Source for PcmSource {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> ChannelCount {
        ChannelCount::new(self.pcm.channels).unwrap_or(ChannelCount::new(1).expect("not 0"))
    }
    fn sample_rate(&self) -> SampleRate {
        SampleRate::new(self.pcm.rate).unwrap_or(SampleRate::new(44_100).expect("not 0"))
    }
    fn total_duration(&self) -> Option<Duration> {
        let frames = self.pcm.samples.len() / usize::from(self.pcm.channels.max(1));
        (!self.looping).then(|| Duration::from_secs_f64(frames as f64 / f64::from(self.pcm.rate.max(1))))
    }
    fn try_seek(&mut self, pos: Duration) -> Result<(), rodio::source::SeekError> {
        *self = PcmSource::new(self.pcm.clone(), self.looping, pos);
        Ok(())
    }
}

/// `src` from `at` on, read past sample by sample: a made sound, which is in
/// memory. A loop's `at` goes round its length first ([`round`]), so the
/// skip is never longer than one time through.
pub fn skip(src: impl Source + Send + 'static, at: Duration) -> Box<dyn Source + Send> {
    if at.is_zero() { Box::new(src) } else { Box::new(src.skip_duration(at)) }
}

/// `at` round a loop of length `len` (where known): never past its end.
pub fn round(at: Duration, len: Option<Duration>) -> Duration {
    match len {
        Some(len) if !len.is_zero() && at >= len => Duration::from_secs_f64(at.as_secs_f64() % len.as_secs_f64()),
        _ => at,
    }
}
