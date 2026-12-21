//! Sound sources for the desktop mixer (crates/gay-desktop/src/audio.rs):
//! decoded files made safe to mix, and starting part-way through one.

use rodio::source::Source;
use rodio::{ChannelCount, Sample, SampleRate};
use std::time::Duration;

/// A decoded file. rodio's Vorbis decoder says its first span is 0
/// samples long, which the converters and the mixer take for its end,
/// so an Ogg file played nothing: a span of 0 reads as one of unknown
/// length, the rest of the file.
pub struct Spans<S>(pub S);

impl<S: Source> Iterator for Spans<S> {
    type Item = Sample;
    fn next(&mut self) -> Option<Sample> {
        self.0.next()
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.0.size_hint()
    }
}

impl<S: Source> Source for Spans<S> {
    fn current_span_len(&self) -> Option<usize> {
        self.0.current_span_len().filter(|n| *n > 0)
    }
    fn channels(&self) -> ChannelCount {
        self.0.channels()
    }
    fn sample_rate(&self) -> SampleRate {
        self.0.sample_rate()
    }
    fn total_duration(&self) -> Option<Duration> {
        self.0.total_duration()
    }
    fn try_seek(&mut self, pos: Duration) -> Result<(), rodio::source::SeekError> {
        self.0.try_seek(pos)
    }
}

/// `src` from `at` on, read past sample by sample (where it can't seek). A
/// loop's `at` goes round its length first ([`round`]), so the skip is never
/// longer than one time through.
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
