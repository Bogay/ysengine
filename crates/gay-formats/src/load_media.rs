//! The loader for binary assets: PNG images, fonts and sounds. The other
//! half of load.rs (see there), behind the `media` feature so gay-server
//! (and its Workers build) doesn't need image, font or sound decoders. Sounds need
//! the `audio` feature too; web/engine leaves it off.
#![allow(clippy::disallowed_methods, reason = "the loader, where outside input is parsed")]

use crate::load::{Fuzzable, InputKind, LoadError};

/// A PNG decoded to RGBA pixels. The image crate's default limits stop a
/// small file that claims a huge size from taking all memory.
pub struct Png(pub image::RgbaImage);

impl Fuzzable for Png {
    const KINDS: &'static [InputKind] = &[InputKind::Image];
    type Input<'a> = &'a [u8];
    fn parse(bytes: &[u8]) -> Result<Png, LoadError> {
        check_palette(bytes)?;
        image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
            .map(|i| Png(i.to_rgba8()))
            .map_err(|e| LoadError(e.to_string()))
    }
}

/// Refuse a PNG whose palette ends within a colour: the png crate (0.18) panics on one. A JPEG passes.
fn check_palette(bytes: &[u8]) -> Result<(), LoadError> {
    let mut rest = bytes.strip_prefix(b"\x89PNG\r\n\x1a\n").unwrap_or_default();
    while let Some((len, after)) = rest.split_first_chunk::<4>() {
        let len = u32::from_be_bytes(*len) as usize;
        if after.starts_with(b"PLTE") && !len.is_multiple_of(3) {
            return Err(LoadError("the PNG's palette is damaged".into()));
        }
        // Past the name, the data and the checksum.
        rest = after.get(len.saturating_add(8)..).unwrap_or_default();
    }
    Ok(())
}

/// The most pixels (width times height) an `fs` read `as: alpha` decodes.
pub const MAX_ALPHA_PIXELS: u64 = 1 << 20;

/// An `fs` read `as: alpha` (load.rs `FsRead`): `{"data" {"size" [w h]
/// "alpha" rows}}`, the PNG's alpha, one string per row, one hex digit
/// (alpha over 16) per pixel. Its header's size is checked before decoding.
pub fn alpha_rows(bytes: &[u8], shown: &str) -> Result<serde_json::Value, LoadError> {
    let (w, h) = crate::load::png_size(bytes).ok_or_else(|| LoadError(format!("read {shown}: not a PNG image")))?;
    if u64::from(w) * u64::from(h) > MAX_ALPHA_PIXELS {
        return Err(LoadError(format!("read {shown}: {w}x{h} is too big to read as alpha (at most {MAX_ALPHA_PIXELS} pixels)")));
    }
    let Png(img) = crate::load::load::<Png>(bytes).map_err(|e| LoadError(format!("read {shown}: {}", e.0)))?;
    let hex = |alpha: u8| char::from_digit(u32::from(alpha >> 4), 16).unwrap_or('0');
    let rows: Vec<serde_json::Value> = img.rows().map(|r| serde_json::Value::String(r.map(|p| hex(p.0[3])).collect())).collect();
    Ok(serde_json::json!({ "data": { "size": [img.width(), img.height()], "alpha": rows } }))
}

/// An image fetched over http (`"as" "image"`): a PNG or a JPEG, told
/// apart by its first bytes, decoded to RGBA pixels within the same limits.
pub struct NetImage(pub image::RgbaImage);

impl Fuzzable for NetImage {
    const KINDS: &'static [InputKind] = &[InputKind::Image];
    type Input<'a> = &'a [u8];
    fn parse(bytes: &[u8]) -> Result<NetImage, LoadError> {
        let format = match image::guess_format(bytes) {
            Ok(f @ (image::ImageFormat::Png | image::ImageFormat::Jpeg)) => f,
            Ok(f) => return Err(LoadError(format!("{} images aren't drawn (PNG or JPEG)", f.extensions_str().first().unwrap_or(&"these")))),
            Err(_) => return Err(LoadError("not a PNG or JPEG image".into())),
        };
        check_palette(bytes)?;
        image::load_from_memory_with_format(bytes, format)
            .map(|i| NetImage(i.to_rgba8()))
            .map_err(|e| LoadError(e.to_string()))
    }
}

impl NetImage {
    /// Its width and height in pixels. (crates/gay-http/src/lib.rs asks only this, so
    /// gay-server, which decodes no images, can stand in its own NetImage.)
    pub fn size(&self) -> (u32, u32) {
        self.0.dimensions()
    }
}

mod picture;
pub use picture::*;

#[cfg(feature = "qr")]
mod qr_codes;
#[cfg(feature = "qr")]
pub use qr_codes::QrCodes;

/// A TTF or OTF font.
pub struct Font(pub ab_glyph::FontArc);

impl Fuzzable for Font {
    const KINDS: &'static [InputKind] = &[InputKind::Font];
    type Input<'a> = Vec<u8>;
    fn parse(bytes: Vec<u8>) -> Result<Font, LoadError> {
        ab_glyph::FontArc::try_from_vec(bytes).map(Font).map_err(|e| LoadError(e.to_string()))
    }
}

/// A font file again, for shaping (kerning, ligatures, scripts that join):
/// HarfRust reads the same bytes `Font` gives ab_glyph for drawing (#909).
/// Cheap to clone: the copies share the file.
pub struct ShapeFont(pub harfrust::Font);

impl Fuzzable for ShapeFont {
    const KINDS: &'static [InputKind] = &[InputKind::Font];
    type Input<'a> = Vec<u8>;
    fn parse(bytes: Vec<u8>) -> Result<ShapeFont, LoadError> {
        harfrust::Font::new(bytes, 0).map(ShapeFont).ok_or_else(|| LoadError("not a font HarfRust can shape".into()))
    }
}

/// One face of a font file: a TTF, an OTF or a collection (.ttc, .otc).
/// The CJK fonts a system has (the editor's `font-fallback`) often come as
/// collections, whose faces' order isn't documented, so a face can be named
/// by its family.
pub struct FontFace(pub ab_glyph::FontArc);

/// Which face of a collection `FontFace` loads.
#[derive(Clone, Copy, Debug)]
pub enum Face<'a> {
    /// The face at this index, from 0.
    Index(u32),
    /// The first face whose family (name 1) is this, else the first whose
    /// family starts with it ("PingFang TC Light"), else face 0.
    Family(&'a str),
}

/// Faces looked at for `Face::Family`: a collection's header can claim
/// billions.
const MAX_FACES: u32 = 64;

impl Fuzzable for FontFace {
    const KINDS: &'static [InputKind] = &[InputKind::Font];
    type Input<'a> = (Vec<u8>, Face<'a>);
    fn parse((bytes, face): (Vec<u8>, Face<'_>)) -> Result<FontFace, LoadError> {
        let index = match face {
            Face::Index(i) => i,
            Face::Family(name) => {
                let count = ttf_parser::fonts_in_collection(&bytes).unwrap_or(1).min(MAX_FACES);
                let families: Vec<Vec<String>> = (0..count)
                    .map(|i| {
                        let Ok(f) = ttf_parser::Face::parse(&bytes, i) else { return Vec::new() };
                        f.names().into_iter().filter(|n| n.name_id == ttf_parser::name_id::FAMILY).filter_map(|n| n.to_string()).collect()
                    })
                    .collect();
                let find = |hit: &dyn Fn(&str) -> bool| families.iter().position(|fs| fs.iter().any(|f| hit(f)));
                find(&|f| f == name).or_else(|| find(&|f| f.starts_with(name))).unwrap_or(0) as u32
            }
        };
        let mut font = ab_glyph::FontVec::try_from_vec_and_index(bytes, index).map_err(|e| LoadError(e.to_string()))?;
        // A variable font starts at its default weight, which is thin in Noto Sans CJK. Others have no such axis.
        ab_glyph::VariableFont::set_variation(&mut font, b"wght", 400.0);
        Ok(FontFace(ab_glyph::FontArc::new(font)))
    }
}

/// A sound (WAV, OGG or MP3), decoded as it plays.
#[cfg(feature = "audio")]
pub struct Sound<R: std::io::Read + std::io::Seek + Send + Sync + 'static>(pub rodio::Decoder<R>);

#[cfg(feature = "audio")]
impl<R: std::io::Read + std::io::Seek + Send + Sync + 'static> Fuzzable for Sound<R> {
    const KINDS: &'static [InputKind] = &[InputKind::Sound];
    type Input<'a> = R;
    fn parse(r: R) -> Result<Sound<R>, LoadError> {
        crate::load::catching("sound", || rodio::Decoder::new(r).map(Sound).map_err(|e| LoadError(e.to_string())))
    }
}

/// A sound that starts over at its end (music).
#[cfg(feature = "audio")]
pub struct LoopedSound<R: std::io::Read + std::io::Seek + Send + Sync + 'static>(pub rodio::decoder::LoopedDecoder<R>);

#[cfg(feature = "audio")]
impl<R: std::io::Read + std::io::Seek + Send + Sync + 'static> Fuzzable for LoopedSound<R> {
    const KINDS: &'static [InputKind] = &[InputKind::Sound];
    type Input<'a> = R;
    fn parse(r: R) -> Result<LoopedSound<R>, LoadError> {
        crate::load::catching("sound", || {
            rodio::Decoder::new_looped(r).map(LoopedSound).map_err(|e| LoadError(e.to_string()))
        })
    }
}

/// A WebM file's Opus sound track (#908), as both a video and its sound
/// read it: the first sound track, Opus, mono or stereo (mapping family 0).
#[cfg(any(feature = "video", feature = "video-sound"))]
#[cfg_attr(not(feature = "video-sound"), allow(dead_code, reason = "video alone reads only some of the fields"))]
struct OpusTrack {
    number: u64,
    channels: u16,
    /// Samples (per channel, at 48 kHz) the encoder put before the sound.
    pre_skip: u64,
    /// The header's output gain, as a factor.
    gain: f32,
}

#[cfg(any(feature = "video", feature = "video-sound"))]
fn opus_track(tracks: &[matroska_demuxer::TrackEntry]) -> Result<OpusTrack, LoadError> {
    let track = tracks
        .iter()
        .find(|t| t.track_type() == matroska_demuxer::TrackType::Audio)
        .ok_or_else(|| LoadError("the file has no sound track".into()))?;
    if track.codec_id() != "A_OPUS" {
        return Err(LoadError(format!("only Opus sound is played from a WebM file, not {}", track.codec_id())));
    }
    // OpusHead (RFC 7845 5.1): "OpusHead", version, channels, pre-skip
    // (LE u16), rate (LE u32), output gain (LE i16, Q7.8 dB), mapping family.
    let head = track.codec_private().unwrap_or_default();
    let Some(&[_, channels, skip0, skip1, _, _, _, _, gain0, gain1, mapping]) =
        head.strip_prefix(b"OpusHead").and_then(|h| h.first_chunk::<11>()).filter(|h| h[0] >> 4 == 0)
    else {
        return Err(LoadError("the Opus track has no OpusHead this engine reads".into()));
    };
    let channels = u16::from(channels);
    if !(1..=2).contains(&channels) || mapping != 0 {
        return Err(LoadError(format!("only mono or stereo Opus is played, not {channels} channels (mapping {mapping})")));
    }
    let q = i16::from_le_bytes([gain0, gain1]);
    Ok(OpusTrack {
        number: track.track_number().get(),
        channels,
        pre_skip: u64::from(u16::from_le_bytes([skip0, skip1])),
        gain: 10f32.powf(f32::from(q) / 5120.0),
    })
}

#[cfg(feature = "video-sound")]
mod webm_sound;
#[cfg(feature = "video-sound")]
pub use webm_sound::{MAX_WEBM_SOUND_BYTES, OpusSource, WebmSound};

#[cfg(feature = "audio")]
pub use sound_clip::{Pcm, SoundAt, SoundClip, Spans, WHOLE_SECS};

/// Sounds the desktop mixer keeps decoded, or opens part-way through
/// (a sound's `from`, crates/gay-formats/src/audio_rules.rs).
#[cfg(feature = "audio")]
mod sound_clip {
    use crate::load::{Fuzzable, InputKind, LoadError};
    use rodio::decoder::DecoderBuilder;
    use rodio::source::{SeekError, Source};
    use rodio::{ChannelCount, Sample, SampleRate};
    use std::io::Cursor;
    use std::sync::Arc;
    use std::time::Duration;

    /// The longest sound file decoded whole and kept (seconds): a short one
    /// then plays again at once, from anywhere. A longer one is decoded as it
    /// plays, from its bytes, each time. Decoding one whole takes about 1.3
    /// ms a second of sound, on the first play, so the cap keeps that short.
    pub const WHOLE_SECS: f64 = 10.0;

    /// Interleaved samples, `channels` to a frame, `rate` frames a second.
    #[derive(Clone)]
    pub struct Pcm {
        pub samples: Arc<[Sample]>,
        pub channels: u16,
        pub rate: u32,
    }

    /// A sound file: decoded whole (one [`WHOLE_SECS`] long or less), or a
    /// longer one's length, where its format says it.
    pub enum SoundClip {
        Whole(Pcm),
        Long(Option<Duration>),
    }

    fn decoder(bytes: Arc<[u8]>) -> DecoderBuilder<Cursor<Arc<[u8]>>> {
        // With its length in bytes, an Ogg file can say how long it is and
        // seek back as well as on. Only Ogg: an MP3 with no Xing header would
        // guess its length from its first frame and be cut there.
        let len = bytes.len() as u64;
        let ogg = bytes.starts_with(b"OggS");
        let b = DecoderBuilder::new().with_data(Cursor::new(bytes)).with_seekable(true);
        if ogg { b.with_byte_len(len) } else { b }
    }

    impl Fuzzable for SoundClip {
        const KINDS: &'static [InputKind] = &[InputKind::Sound];
        type Input<'a> = Arc<[u8]>;
        fn parse(bytes: Arc<[u8]>) -> Result<SoundClip, LoadError> {
            crate::load::catching("sound", || {
                let d = Spans(decoder(bytes).build().map_err(|e| LoadError(e.to_string()))?);
                let len = d.total_duration();
                if len.is_some_and(|l| l.as_secs_f64() > WHOLE_SECS) {
                    return Ok(SoundClip::Long(len));
                }
                let (channels, rate) = (d.channels().get(), d.sample_rate().get());
                let most = (WHOLE_SECS * f64::from(rate)) as usize * usize::from(channels);
                let mut samples: Vec<Sample> = Vec::with_capacity(len.map_or(0, |l| (l.as_secs_f64() * f64::from(rate)) as usize * usize::from(channels)).min(most));
                samples.extend(d.take(most + 1));
                if samples.len() > most {
                    return Ok(SoundClip::Long(len));
                }
                Ok(SoundClip::Whole(Pcm { samples: samples.into(), channels, rate }))
            })
        }
    }

    /// A long sound file opened `at` into it (as one that loops, which then
    /// goes round to its start), decoded as it plays. An Ogg Vorbis file's
    /// seek lands half a block late (about 21 ms at 48 kHz); MP3 and WAV are
    /// exact.
    pub struct SoundAt(pub Box<dyn Source + Send>);

    impl Fuzzable for SoundAt {
        const KINDS: &'static [InputKind] = &[InputKind::Sound];
        type Input<'a> = (Arc<[u8]>, Duration, bool);
        fn parse((bytes, at, looping): (Arc<[u8]>, Duration, bool)) -> Result<SoundAt, LoadError> {
            crate::load::catching("sound", || {
                let err = |e: &dyn std::fmt::Display| LoadError(e.to_string());
                let seek = |e: SeekError| LoadError(format!("can't start {:.2} s in: {e}", at.as_secs_f64()));
                Ok(SoundAt(if looping {
                    let mut d = Spans(decoder(bytes).build_looped().map_err(|e| err(&e))?);
                    if !at.is_zero() {
                        d.try_seek(at).map_err(seek)?;
                    }
                    Box::new(d)
                } else {
                    let mut d = Spans(decoder(bytes).build().map_err(|e| err(&e))?);
                    if !at.is_zero() {
                        d.try_seek(at).map_err(seek)?;
                    }
                    Box::new(d)
                }))
            })
        }
    }

    /// A decoded file. rodio's Vorbis decoder (and an MP3's with its start
    /// trimmed) says its first span is 0 samples long, which the converters
    /// and the mixer take for its end, so such a file played nothing: a span
    /// of 0 reads as one of unknown length, the rest of the file.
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
        fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
            self.0.try_seek(pos)
        }
    }
}

#[cfg(feature = "video")]
pub use video::{Av1, MAX_VIDEO_BYTES, MAX_VIDEO_SIDE, Packet, Picture, Video};

/// AV1 video in WebM (#908): [`Video`] demuxes a file into its packets, and
/// [`Av1`] decodes them into RGBA pictures. The video native plugin
/// (crates/gay-video) plays them; nothing else may open the demuxer or the
/// decoder (clippy.toml).
#[cfg(feature = "video")]
mod video {
    use crate::load::{Fuzzable, InputKind, LoadError};
    use rav1d::include::dav1d::data::Dav1dData;
    use rav1d::include::dav1d::dav1d::{Dav1dContext, Dav1dSettings};
    use rav1d::include::dav1d::headers::{self as hdr, Dav1dSequenceHeader};
    use rav1d::include::dav1d::picture::Dav1dPicture;
    // The C-style entry points (dav1d_open, dav1d_send_data...), at the crate root since rav1d 1.1.1.
    use ::rav1d as dav1d;
    use std::mem::MaybeUninit;
    use std::ptr::NonNull;

    /// The largest video file read, in bytes: the whole file is kept in memory.
    pub const MAX_VIDEO_BYTES: usize = 1 << 30;
    /// The widest or tallest picture decoded.
    pub const MAX_VIDEO_SIDE: u32 = 8192;
    /// dav1d's "try again" answer: -EAGAIN on every platform it supports.
    const EAGAIN: i32 = -11;

    /// One packet of the video track: a temporal unit, shown at `time` seconds.
    #[derive(Debug, Clone)]
    pub struct Packet {
        pub time: f64,
        /// A keyframe: decoding can start here.
        pub key: bool,
        pub data: Vec<u8>,
    }

    /// A WebM file's AV1 track, demuxed: its size, its length in seconds
    /// and its packets in order.
    #[derive(Debug, Clone)]
    pub struct Video {
        pub width: u32,
        pub height: u32,
        pub length: f64,
        pub packets: Vec<Packet>,
        /// It has an Opus sound track (which the mixer plays, [`crate::load_media`]'s WebmSound).
        pub sound: bool,
    }

    impl Fuzzable for Video {
        const KINDS: &'static [InputKind] = &[InputKind::Video];
        type Input<'a> = &'a [u8];
        fn parse(bytes: &[u8]) -> Result<Video, LoadError> {
            if bytes.len() > MAX_VIDEO_BYTES {
                return Err(LoadError(format!("a video is at most {} MB", MAX_VIDEO_BYTES >> 20)));
            }
            crate::load::catching("video", || demux(bytes))
        }
    }

    fn demux(bytes: &[u8]) -> Result<Video, LoadError> {
        use matroska_demuxer::{Frame, MatroskaFile, TrackType};
        let err = |e: matroska_demuxer::DemuxError| LoadError(format!("not a WebM video: {e}"));
        let mut mkv = MatroskaFile::open(std::io::Cursor::new(bytes)).map_err(err)?;
        let track = mkv
            .tracks()
            .iter()
            .find(|t| t.track_type() == TrackType::Video)
            .ok_or_else(|| LoadError("the file has no video track".into()))?;
        if track.codec_id() != "V_AV1" {
            return Err(LoadError(format!("only AV1 video is played, not {}", track.codec_id())));
        }
        let size = track.video().map(|v| (v.pixel_width().get(), v.pixel_height().get())).unwrap_or((0, 0));
        let side = u64::from(MAX_VIDEO_SIDE);
        if size.0 == 0 || size.1 == 0 || size.0 > side || size.1 > side {
            return Err(LoadError(format!("a video is at most {MAX_VIDEO_SIDE} pixels a side, not {}x{}", size.0, size.1)));
        }
        let number = track.track_number().get();
        // Whether its own sound plays: the same test the sound itself makes.
        let sound = super::opus_track(mkv.tracks()).is_ok();
        let frame_secs = track.default_duration().map(|d| d.get() as f64 / 1e9);
        // Block timestamps count in the segment's timestamp scale (nanoseconds per unit).
        let scale = mkv.info().timestamp_scale().get() as f64 / 1e9;
        let duration = mkv.info().duration().map(|d| d * scale);
        let mut packets: Vec<Packet> = Vec::new();
        let mut frame = Frame::default();
        while mkv.next_frame(&mut frame).map_err(err)? {
            if frame.track != number || frame.data.is_empty() {
                continue;
            }
            let time = frame.timestamp as f64 * scale;
            // Simple blocks say whether they are keyframes; a block group
            // doesn't, so only the first packet counts as one there.
            let key = frame.is_keyframe.unwrap_or(packets.is_empty());
            packets.push(Packet { time, key, data: std::mem::take(&mut frame.data) });
        }
        if packets.is_empty() {
            return Err(LoadError("the video track has no frames".into()));
        }
        packets.sort_by(|a, b| a.time.total_cmp(&b.time));
        // Decoding has to start somewhere.
        if let Some(first) = packets.first_mut() {
            first.key = true;
        }
        let last = packets.last().map_or(0.0, |p| p.time + frame_secs.unwrap_or(0.0));
        let length = duration.filter(|d| d.is_finite()).unwrap_or(0.0).max(last);
        Ok(Video { width: size.0 as u32, height: size.1 as u32, length, packets, sound })
    }

    /// One decoded picture, as RGBA rows, and the index of its packet in
    /// [`Video::packets`].
    #[derive(Clone, PartialEq)]
    pub struct Picture {
        pub packet: usize,
        pub width: u32,
        pub height: u32,
        pub rgba: Vec<u8>,
    }

    impl std::fmt::Debug for Picture {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "Picture({} {}x{})", self.packet, self.width, self.height)
        }
    }

    /// An AV1 decoder (rav1d): packets in, pictures out, in the order shown.
    pub struct Av1 {
        ctx: Option<Dav1dContext>,
    }

    // SAFETY: a dav1d context may be used from any thread, one call at a time;
    // `&mut self` on every method makes the calls one at a time.
    unsafe impl Send for Av1 {}

    impl Av1 {
        /// A decoder using up to `threads` threads (0: as many as the machine has).
        pub fn new(threads: u32) -> Result<Av1, LoadError> {
            let mut s = MaybeUninit::<Dav1dSettings>::uninit();
            // SAFETY: dav1d_default_settings writes every field of `s`.
            let mut s = unsafe {
                dav1d::dav1d_default_settings(NonNull::from(&mut s).cast());
                s.assume_init()
            };
            s.n_threads = threads.min(64) as i32;
            s.frame_size_limit = MAX_VIDEO_SIDE * MAX_VIDEO_SIDE;
            let mut ctx: Option<Dav1dContext> = None;
            // SAFETY: both pointers are to live locals; `s` was filled above.
            let r = unsafe { dav1d::dav1d_open(NonNull::new(&mut ctx), NonNull::new(&mut s)) };
            match (r.0, ctx) {
                (0, Some(c)) => Ok(Av1 { ctx: Some(c) }),
                (e, _) => Err(LoadError(format!("the AV1 decoder didn't start ({e})"))),
            }
        }

        /// Decode packet number `index`: the pictures that came out go to
        /// `out` (none, one or, when it caught up, more).
        pub fn decode(&mut self, index: usize, packet: &Packet, out: &mut Vec<Picture>) -> Result<(), LoadError> {
            crate::load::catching("video", || self.send(index, packet, out))
        }

        fn send(&mut self, index: usize, packet: &Packet, out: &mut Vec<Picture>) -> Result<(), LoadError> {
            let mut data: Dav1dData = Dav1dData::default();
            // SAFETY: dav1d_data_create gives `data` a buffer of the packet's size.
            let buf = unsafe { dav1d::dav1d_data_create(NonNull::new(&mut data), packet.data.len()) };
            if buf.is_null() {
                return Err(LoadError("the AV1 decoder ran out of memory".into()));
            }
            // SAFETY: `buf` has room for the packet's bytes, and they don't overlap.
            unsafe { std::ptr::copy_nonoverlapping(packet.data.as_ptr(), buf, packet.data.len()) };
            data.m.timestamp = index as i64;
            let result = loop {
                // SAFETY: the context is open, and `data` is a live, filled Dav1dData.
                let r = unsafe { dav1d::dav1d_send_data(self.ctx, NonNull::new(&mut data)) }.0;
                if r != 0 && r != EAGAIN {
                    break Err(LoadError(format!("bad AV1 data in packet {index} ({r})")));
                }
                if let Err(e) = self.take(out) {
                    break Err(e);
                }
                if data.sz == 0 {
                    break Ok(());
                }
            };
            if data.sz != 0 {
                // SAFETY: `data` still holds the buffer dav1d_data_create made.
                unsafe { dav1d::dav1d_data_unref(NonNull::new(&mut data)) };
            }
            result
        }

        /// The pictures still inside the decoder, at the end of the video.
        pub fn drain(&mut self, out: &mut Vec<Picture>) -> Result<(), LoadError> {
            crate::load::catching("video", || self.take(out))
        }

        /// Forget everything sent so far, to start again at a keyframe (a seek).
        pub fn flush(&mut self) {
            if let Some(ctx) = self.ctx {
                // SAFETY: the context is open.
                unsafe { dav1d::dav1d_flush(ctx) };
            }
        }

        /// Every picture that is ready.
        fn take(&mut self, out: &mut Vec<Picture>) -> Result<(), LoadError> {
            loop {
                let mut pic = Dav1dPicture::default();
                // SAFETY: the context is open, and `pic` is a picture to write to.
                let r = unsafe { dav1d::dav1d_get_picture(self.ctx, NonNull::new(&mut pic)) }.0;
                if r == EAGAIN {
                    return Ok(());
                }
                if r != 0 {
                    return Err(LoadError(format!("the AV1 decoder failed ({r})")));
                }
                let pic = Held(pic);
                out.push(rgba(&pic.0));
            }
        }
    }

    /// A picture from dav1d_get_picture, let go when dropped (even by a panic).
    struct Held(Dav1dPicture);

    impl Drop for Held {
        fn drop(&mut self) {
            // SAFETY: the picture came from dav1d_get_picture and is let go once, here.
            unsafe { dav1d::dav1d_picture_unref(NonNull::new(&mut self.0)) };
        }
    }

    impl Drop for Av1 {
        fn drop(&mut self) {
            // SAFETY: the context came from dav1d_open and is closed once.
            unsafe { dav1d::dav1d_close(NonNull::new(&mut self.ctx)) };
        }
    }

    /// The colour matrix of a picture: Kr and Kb of its Y'CbCr, and whether it
    /// uses the full range of values (else 16-235 for luma).
    fn matrix(seq: Option<&Dav1dSequenceHeader>) -> (f32, f32, bool) {
        let Some(s) = seq else { return (0.2126, 0.0722, false) };
        let (kr, kb) = match s.mtrx {
            hdr::DAV1D_MC_BT470BG | hdr::DAV1D_MC_BT601 => (0.299, 0.114),
            hdr::DAV1D_MC_FCC => (0.30, 0.11),
            hdr::DAV1D_MC_SMPTE240 => (0.212, 0.087),
            hdr::DAV1D_MC_BT2020_NCL | hdr::DAV1D_MC_BT2020_CL => (0.2627, 0.0593),
            _ => (0.2126, 0.0722),
        };
        (kr, kb, s.color_range != 0)
    }

    /// A decoded picture as RGBA, whatever its layout (4:0:0, 4:2:0, 4:2:2 or
    /// 4:4:4) and depth (8, 10 or 12 bits).
    fn rgba(pic: &Dav1dPicture) -> Picture {
        let (w, h) = (pic.p.w.max(0) as usize, pic.p.h.max(0) as usize);
        let packet = pic.m.timestamp.max(0) as usize;
        let mut out = vec![255u8; w * h * 4];
        // SAFETY: a picture from dav1d_get_picture has its sequence header.
        let seq = pic.seq_hdr.map(|p| unsafe { p.as_ref() });
        let (kr, kb, full) = matrix(seq);
        let shift = (pic.p.bpc - 8).clamp(0, 8) as u32;
        let (sx, sy) = match pic.p.layout {
            hdr::DAV1D_PIXEL_LAYOUT_I420 => (1, 1),
            hdr::DAV1D_PIXEL_LAYOUT_I422 => (1, 0),
            _ => (0, 0),
        };
        let gray = pic.p.layout == hdr::DAV1D_PIXEL_LAYOUT_I400;
        // Fixed point, 1 << 16: luma and chroma scales, then the four chroma terms.
        let (ys, cs) = if full { (1.0, 1.0) } else { (255.0 / 219.0, 255.0 / 224.0) };
        let k = |f: f32| (f * 65536.0).round() as i32;
        let kg = 1.0 - kr - kb;
        let (yk, rv, gu, gv, bu) = (k(ys), k(2.0 * (1.0 - kr) * cs), k(-2.0 * kb * (1.0 - kb) / kg * cs), k(-2.0 * kr * (1.0 - kr) / kg * cs), k(2.0 * (1.0 - kb) * cs));
        let yoff = if full { 0 } else { 16 };
        let wide = pic.p.bpc > 8;
        let (ystride, cstride) = (pic.stride[0], pic.stride[1]);
        let sample = |plane: usize, stride: isize, x: usize, y: usize| -> i32 {
            let Some(base) = pic.data.get(plane).copied().flatten() else { return 128 };
            // SAFETY: (x, y) is inside the plane, whose rows are `stride` bytes apart.
            unsafe {
                if wide {
                    let p = (base.as_ptr() as *const u8).offset(y as isize * stride) as *const u16;
                    i32::from(*p.add(x)) >> shift
                } else {
                    i32::from(*(base.as_ptr() as *const u8).offset(y as isize * stride).add(x))
                }
            }
        };
        let clamp = |v: i32| ((v + 32768) >> 16).clamp(0, 255) as u8;
        // At least 1: `chunks_exact_mut` takes no 0, and a picture without width has no pixels.
        for (y, row) in out.chunks_exact_mut((w * 4).max(1)).enumerate() {
            for (x, px) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let l = (sample(0, ystride, x, y) - yoff) * yk;
                let (u, v) = if gray { (0, 0) } else { (sample(1, cstride, x >> sx, y >> sy) - 128, sample(2, cstride, x >> sx, y >> sy) - 128) };
                *px = [clamp(l + rv * v), clamp(l + gu * u + gv * v), clamp(l + bu * u), 255];
            }
        }
        Picture { packet, width: w as u32, height: h as u32, rgba: out }
    }
}

#[cfg(all(test, feature = "video"))]
mod video_tests {
    use super::{Av1, Picture, Video};
    use crate::load::load;

    /// tests/video/steps.webm: 64x48, 2 s at 10 fps, a keyframe every 5
    /// frames; frame n is grey with luma 16 + 20n (mod 220).
    fn steps() -> Video {
        let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/video/steps.webm")).unwrap();
        load::<Video>(&bytes).unwrap()
    }

    #[test]
    fn a_webm_demuxes_into_its_packets() {
        let v = steps();
        assert_eq!((v.width, v.height), (64, 48));
        assert!((v.length - 2.0).abs() < 1e-6, "{}", v.length);
        assert_eq!(v.packets.len(), 20);
        let keys: Vec<usize> = v.packets.iter().enumerate().filter(|(_, p)| p.key).map(|(i, _)| i).collect();
        assert_eq!(keys, vec![0, 5, 10, 15]);
        assert!((v.packets[7].time - 0.7).abs() < 1e-9);
    }

    fn decode_all(v: &Video, from: usize) -> Vec<Picture> {
        let mut dec = Av1::new(1).unwrap();
        let mut out = Vec::new();
        for (i, p) in v.packets.iter().enumerate().skip(from) {
            dec.decode(i, p, &mut out).unwrap();
        }
        dec.drain(&mut out).unwrap();
        out
    }

    #[test]
    fn every_packet_decodes_to_its_picture() {
        let v = steps();
        let pics = decode_all(&v, 0);
        assert_eq!(pics.iter().map(|p| p.packet).collect::<Vec<_>>(), (0..20).collect::<Vec<_>>());
        for p in &pics {
            assert_eq!((p.width, p.height, p.rgba.len()), (64, 48, 64 * 48 * 4));
            let luma = 16 + (p.packet as i32 * 20) % 220;
            let want = ((luma - 16) as f32 * 255.0 / 219.0).round() as i32;
            let mid = &p.rgba[(24 * 64 + 32) * 4..][..4];
            for c in &mid[..3] {
                assert!((i32::from(*c) - want).abs() <= 8, "packet {}: {:?}, want about {want}", p.packet, mid);
            }
            assert_eq!(mid[3], 255);
        }
    }

    #[test]
    fn decoding_from_a_keyframe_gives_the_same_pictures() {
        let v = steps();
        let all = decode_all(&v, 0);
        let mut dec = Av1::new(2).unwrap();
        let mut out = Vec::new();
        // A seek: two packets in, flush, start again at keyframe 10.
        dec.decode(0, &v.packets[0], &mut out).unwrap();
        dec.decode(1, &v.packets[1], &mut out).unwrap();
        dec.flush();
        out.clear();
        for i in 10..20 {
            dec.decode(i, &v.packets[i], &mut out).unwrap();
        }
        dec.drain(&mut out).unwrap();
        assert_eq!(out, all[10..]);
    }

    #[test]
    fn not_a_video_is_an_error() {
        for bad in [&b""[..], b"\x1a\x45\xdf\xa3 not really", b"RIFF....WAVE"] {
            assert!(load::<Video>(bad).is_err());
        }
    }
}
