//! The loader for binary assets: PNG images, fonts and sounds. The other
//! half of src/load.rs (see there), kept apart so the relay
//! (relay/cloudflare), which includes load.rs, doesn't need image, font or
//! sound decoders. web/engine includes this file too, without the `audio`
//! feature.
#![allow(clippy::disallowed_methods)]
#![allow(dead_code)]

use crate::load::{Fuzzable, InputKind, LoadError};

/// A PNG decoded to RGBA pixels. The image crate's default limits stop a
/// small file that claims a huge size from taking all memory.
pub struct Png(pub image::RgbaImage);

impl Fuzzable for Png {
    const KINDS: &'static [InputKind] = &[InputKind::Image];
    type Input<'a> = &'a [u8];
    fn parse(bytes: &[u8]) -> Result<Png, LoadError> {
        image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
            .map(|i| Png(i.to_rgba8()))
            .map_err(|e| LoadError(e.to_string()))
    }
}

/// A TTF or OTF font.
pub struct Font(pub ab_glyph::FontArc);

impl Fuzzable for Font {
    const KINDS: &'static [InputKind] = &[InputKind::Font];
    type Input<'a> = Vec<u8>;
    fn parse(bytes: Vec<u8>) -> Result<Font, LoadError> {
        ab_glyph::FontArc::try_from_vec(bytes)
            .map(Font)
            .map_err(|e| LoadError(e.to_string()))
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
        crate::load::catching("sound", || {
            rodio::Decoder::new(r)
                .map(Sound)
                .map_err(|e| LoadError(e.to_string()))
        })
    }
}

/// A sound that starts over at its end (music).
#[cfg(feature = "audio")]
pub struct LoopedSound<R: std::io::Read + std::io::Seek + Send + Sync + 'static>(
    pub rodio::decoder::LoopedDecoder<R>,
);

#[cfg(feature = "audio")]
impl<R: std::io::Read + std::io::Seek + Send + Sync + 'static> Fuzzable for LoopedSound<R> {
    const KINDS: &'static [InputKind] = &[InputKind::Sound];
    type Input<'a> = R;
    fn parse(r: R) -> Result<LoopedSound<R>, LoadError> {
        crate::load::catching("sound", || {
            rodio::Decoder::new_looped(r)
                .map(LoopedSound)
                .map_err(|e| LoadError(e.to_string()))
        })
    }
}
