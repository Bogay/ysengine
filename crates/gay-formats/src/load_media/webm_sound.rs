//! The Opus sound track inside a WebM file (#908): a video's own sound,
//! played like a sound file. [`WebmSound`] demuxes the track once; each play
//! is an [`OpusSource`] that decodes its packets as it plays, from any point.

use crate::load::{Fuzzable, InputKind, LoadError};
use opus_pure::OpusDecoder;
use rodio::source::{SeekError, Source};
use rodio::{ChannelCount, Sample, SampleRate};
use std::sync::Arc;
use std::time::Duration;

/// Opus always decodes at 48 kHz.
const RATE: u32 = 48_000;
/// The most samples (per channel) one Opus packet holds: 120 ms.
const MAX_FRAME: usize = 5_760;
/// How far before a start point decoding begins, so the decoder has settled
/// by then (RFC 7845's 80 ms preroll).
const PREROLL: u64 = 3_840;
/// The biggest WebM file whose sound is read (as the video plugin's limit).
pub const MAX_WEBM_SOUND_BYTES: usize = 1 << 30;

/// A WebM file's Opus track: its packets and where each starts.
pub struct WebmSound {
    pub channels: u16,
    /// Its length, from its start (after the encoder's delay).
    pub length: Duration,
    /// Samples (per channel, at 48 kHz) the encoder put before the sound.
    pre_skip: u64,
    /// The header's output gain, as a factor.
    gain: f32,
    /// Each packet's start (samples per channel at 48 kHz, on the file's own
    /// clock, as the video's pictures are), in order.
    packets: Vec<(u64, Vec<u8>)>,
}

impl Fuzzable for WebmSound {
    const KINDS: &'static [InputKind] = &[InputKind::Sound];
    type Input<'a> = &'a [u8];
    fn parse(bytes: &[u8]) -> Result<WebmSound, LoadError> {
        crate::load::catching("sound", || demux(bytes))
    }
}

/// The samples (per channel, at 48 kHz) an Opus packet decodes to, from its
/// table-of-contents byte (RFC 6716 3.1); 0 for one too short to say.
fn packet_samples(data: &[u8]) -> u64 {
    let Some(&toc) = data.first() else { return 0 };
    let config = toc >> 3;
    // Frame length in 1/400 s (2.5 ms), by mode.
    let quarter_ms: u64 = match config {
        0..=11 => [4, 8, 16, 24][usize::from(config % 4)],
        12..=15 => [4, 8][usize::from(config % 2)],
        _ => [1, 2, 4, 8][usize::from(config % 4)],
    };
    let frames = match toc & 3 {
        0 => 1,
        1 | 2 => 2,
        _ => data.get(1).map_or(0, |b| u64::from(b & 0x3f)),
    };
    (frames * quarter_ms * 120).min(MAX_FRAME as u64)
}

fn demux(bytes: &[u8]) -> Result<WebmSound, LoadError> {
    use matroska_demuxer::{Frame, MatroskaFile};
    if bytes.len() > MAX_WEBM_SOUND_BYTES {
        return Err(LoadError(format!("a WebM file's sound is read up to {MAX_WEBM_SOUND_BYTES} bytes, not {}", bytes.len())));
    }
    let err = |e: matroska_demuxer::DemuxError| LoadError(format!("not a WebM file: {e}"));
    let mut mkv = MatroskaFile::open(std::io::Cursor::new(bytes)).map_err(err)?;
    let track = super::opus_track(mkv.tracks())?;
    // Block timestamps count in the segment's timestamp scale (ns per unit).
    let scale = mkv.info().timestamp_scale().get() as f64 / 1e9;
    let duration = mkv.info().duration().map(|d| d * scale).filter(|d| d.is_finite() && *d >= 0.0);
    let mut packets: Vec<(u64, Vec<u8>)> = Vec::new();
    let mut frame = Frame::default();
    // Where the packet before ends: laced packets share their block's
    // timestamp, so each one after the first starts where the last ended.
    let mut last: Option<(u64, u64)> = None;
    while mkv.next_frame(&mut frame).map_err(err)? {
        if frame.track != track.number || frame.data.is_empty() {
            continue;
        }
        let mut at = (frame.timestamp as f64 * scale * f64::from(RATE)).round().max(0.0) as u64;
        if let Some((prev, end)) = last {
            if at == prev {
                at = end;
            }
        }
        let n = packet_samples(&frame.data);
        last = Some((at, at.saturating_add(n)));
        packets.push((at, std::mem::take(&mut frame.data)));
    }
    if packets.is_empty() {
        return Err(LoadError("the sound track has no packets".into()));
    }
    packets.sort_by_key(|p| p.0);
    // The sound's time 0 is the file's time 0 (as the pictures'), after the
    // encoder's delay: its last sample is the last packet's end, less that.
    let end = packets.iter().map(|p| p.0.saturating_add(packet_samples(&p.1))).max().unwrap_or(0);
    let heard = end.saturating_sub(track.pre_skip) as f64 / f64::from(RATE);
    // The container's duration trims the last packet's padding; one longer
    // than the packets (by more than a packet) says nothing of the sound.
    let length = duration.filter(|d| *d <= heard + 0.12).unwrap_or(heard).min(heard);
    Ok(WebmSound {
        channels: track.channels,
        length: Duration::from_secs_f64(length),
        pre_skip: track.pre_skip,
        gain: track.gain,
        packets,
    })
}

/// One play of a [`WebmSound`]: decoded a packet at a time as it plays.
pub struct OpusSource {
    sound: Arc<WebmSound>,
    looping: bool,
    decoder: Option<OpusDecoder>,
    /// The next packet to decode.
    next: usize,
    /// The packet decoded last, and how far into it the play is.
    buf: Vec<f32>,
    pos: usize,
    /// Samples of silence before the first packet (a track that starts
    /// after the file does).
    silence: u64,
    /// Samples still to drop before the play is heard (to its start point).
    drop: u64,
    /// Samples left until the sound's end.
    left: u64,
}

impl OpusSource {
    /// `sound` from `at` (a loop round its length), decoding from a little
    /// before so it is settled there.
    pub fn new(sound: Arc<WebmSound>, looping: bool, at: Duration) -> OpusSource {
        let len = sound.length.as_secs_f64();
        let at = if looping && len > 0.0 { at.as_secs_f64() % len } else { at.as_secs_f64() };
        let mut s =
            OpusSource { sound, looping, decoder: None, next: 0, buf: Vec::new(), pos: 0, silence: 0, drop: 0, left: 0 };
        s.start(at);
        s
    }

    /// Start (again) `at` seconds into the sound.
    fn start(&mut self, at: f64) {
        let ch = u64::from(self.sound.channels);
        let at = (at.max(0.0) * f64::from(RATE)) as u64;
        let total = (self.sound.length.as_secs_f64() * f64::from(RATE)) as u64;
        // Where `at` is on the packets' clock, where decoding starts (the
        // packet at or before the preroll), and what comes before it.
        let target = at.saturating_add(self.sound.pre_skip);
        let from = target.saturating_sub(PREROLL);
        let next = self.sound.packets.partition_point(|p| p.0 <= from).saturating_sub(1);
        let begin = self.sound.packets.get(next).map_or(0, |p| p.0);
        self.next = next;
        self.silence = begin.saturating_sub(target).saturating_mul(ch);
        self.drop = target.saturating_sub(begin).saturating_mul(ch);
        self.decoder = OpusDecoder::new(RATE as i32, usize::from(self.sound.channels)).ok();
        self.buf.clear();
        self.pos = 0;
        self.left = total.saturating_sub(at).saturating_mul(ch);
    }

    /// Decode the next packet into `buf`; false at the end. A packet the
    /// decoder can't read is heard as silence of its length.
    fn refill(&mut self) -> bool {
        let Some((_, data)) = self.sound.packets.get(self.next) else { return false };
        let Some(d) = self.decoder.as_mut() else { return false };
        self.next += 1;
        let ch = usize::from(self.sound.channels);
        self.buf.resize(MAX_FRAME * ch, 0.0);
        let out = &mut self.buf;
        let n = crate::load::catching("sound", || d.decode(data, MAX_FRAME, out).map_err(|e| LoadError(e.to_string())));
        let n = n.unwrap_or_else(|_| {
            out_silence(&mut self.buf);
            packet_samples(data) as usize
        });
        self.buf.truncate(n.min(MAX_FRAME) * ch);
        let gain = self.sound.gain;
        if gain != 1.0 {
            self.buf.iter_mut().for_each(|s| *s *= gain);
        }
        self.pos = 0;
        true
    }
}

fn out_silence(buf: &mut [f32]) {
    buf.iter_mut().for_each(|s| *s = 0.0);
}

impl Iterator for OpusSource {
    type Item = Sample;
    fn next(&mut self) -> Option<Sample> {
        // Round a loop at most once a call, so a track that decodes to
        // nothing can't spin.
        let mut restarted = false;
        loop {
            let ended = self.left == 0 || (self.silence == 0 && self.pos >= self.buf.len() && !self.refill());
            if ended {
                if !self.looping || restarted || self.sound.length.is_zero() {
                    return None;
                }
                restarted = true;
                self.start(0.0);
                continue;
            }
            let s = if self.silence > 0 {
                self.silence -= 1;
                0.0
            } else {
                if self.pos >= self.buf.len() {
                    continue;
                }
                self.pos += 1;
                let s = self.buf[self.pos - 1];
                if self.drop > 0 {
                    self.drop -= 1;
                    continue;
                }
                s
            };
            self.left -= 1;
            return Some(s);
        }
    }
}

impl Source for OpusSource {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> ChannelCount {
        ChannelCount::new(self.sound.channels).unwrap_or(ChannelCount::new(1).expect("not 0"))
    }
    fn sample_rate(&self) -> SampleRate {
        SampleRate::new(RATE).expect("not 0")
    }
    fn total_duration(&self) -> Option<Duration> {
        (!self.looping).then_some(self.sound.length)
    }
    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        let len = self.sound.length.as_secs_f64();
        let at = if self.looping && len > 0.0 { pos.as_secs_f64() % len } else { pos.as_secs_f64() };
        self.start(at);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::load;

    /// tests/sound/clicks-opus.webm: 4 s of stereo Opus, a click each second.
    fn clicks() -> Arc<WebmSound> {
        let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/sound/clicks-opus.webm")).unwrap();
        Arc::new(load::<WebmSound>(&bytes).unwrap())
    }

    /// The seconds at which `src` (stereo, 48 kHz) clicks, in its first `secs`.
    fn click_times(src: OpusSource, secs: f64) -> Vec<f64> {
        let n = (secs * 48_000.0) as usize * 2;
        let mut times: Vec<f64> = Vec::new();
        for (i, s) in src.take(n).enumerate() {
            let t = (i / 2) as f64 / 48_000.0;
            if s.abs() > 0.4 && times.last().is_none_or(|l| t - l > 0.5) {
                times.push(t);
            }
        }
        times
    }

    fn near(got: &[f64], want: &[f64]) -> bool {
        got.len() == want.len() && got.iter().zip(want).all(|(g, w)| (g - w).abs() < 0.005)
    }

    #[test]
    fn the_track_plays_from_its_start_and_from_part_way() {
        let s = clicks();
        assert_eq!(s.channels, 2);
        assert!((s.length.as_secs_f64() - 4.0).abs() < 0.03, "{:?}", s.length);
        let all: Vec<f32> = OpusSource::new(s.clone(), false, Duration::ZERO).collect();
        assert!((all.len() as f64 / 96_000.0 - 4.0).abs() < 0.03, "{} samples", all.len());
        let t = click_times(OpusSource::new(s.clone(), false, Duration::ZERO), 4.0);
        assert!(near(&t, &[0.0, 1.0, 2.0, 3.0]), "{t:?}");
        let t = click_times(OpusSource::new(s.clone(), false, Duration::from_secs_f64(1.25)), 4.0);
        assert!(near(&t, &[0.75, 1.75]), "from 1.25: {t:?}");
        // A loop goes round its length (the file's, which counts the
        // encoder's padding at the end too), and round again.
        let len = s.length.as_secs_f64();
        let start = 9.5 % len;
        let mut want: Vec<f64> = (0..3)
            .flat_map(|round| (0..4).map(move |c| f64::from(c) - start + f64::from(round) * len))
            .filter(|t| (0.0..6.0).contains(t))
            .collect();
        want.sort_by(f64::total_cmp);
        let t = click_times(OpusSource::new(s.clone(), true, Duration::from_secs_f64(9.5)), 6.0);
        assert!(near(&t, &want), "a loop from 9.5 round {len}: {t:?}, want {want:?}");
        // Past its end, nothing.
        assert_eq!(OpusSource::new(s, false, Duration::from_secs(5)).count(), 0);
    }

    #[test]
    fn a_track_that_starts_late_starts_late() {
        // The same clicks, a second after the file starts (as the pictures
        // would count it): a second of silence, then the clicks.
        let s = clicks();
        let late = Arc::new(WebmSound {
            channels: s.channels,
            length: s.length + Duration::from_secs(1),
            pre_skip: s.pre_skip,
            gain: s.gain,
            packets: s.packets.iter().map(|(at, d)| (at + 48_000, d.clone())).collect(),
        });
        let t = click_times(OpusSource::new(late.clone(), false, Duration::ZERO), 5.0);
        assert!(near(&t, &[1.0, 2.0, 3.0, 4.0]), "{t:?}");
        let t = click_times(OpusSource::new(late.clone(), false, Duration::from_secs_f64(0.5)), 5.0);
        assert!(near(&t, &[0.5, 1.5, 2.5, 3.5]), "from 0.5: {t:?}");
        // From far past any length, nothing (and no overflow).
        assert_eq!(OpusSource::new(late, false, Duration::MAX).count(), 0);
    }

    #[test]
    fn a_packet_says_how_long_it_is() {
        // CELT 20 ms (config 31), one frame; SILK 60 ms, two frames; code 3
        // with 3 frames of 10 ms; and nothing.
        assert_eq!(packet_samples(&[31 << 3]), 960);
        assert_eq!(packet_samples(&[(3 << 3) | 1]), 5_760);
        assert_eq!(packet_samples(&[(30 << 3) | 3, 3]), 1_440);
        assert_eq!(packet_samples(&[]), 0);
    }

    #[test]
    fn files_without_an_opus_track_are_said() {
        let video = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/video/steps.webm")).unwrap();
        assert!(load::<WebmSound>(&video).is_err_and(|e| e.0.contains("no sound track")));
        assert!(load::<WebmSound>(b"not a webm").is_err());
    }
}
