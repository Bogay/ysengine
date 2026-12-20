//! The loader for binary assets: PNG images, fonts and sounds. The other
//! half of load.rs (see there), behind the `media` feature so gay-server
//! (and its Workers build) doesn't need image, font or sound decoders. Sounds need
//! the `audio` feature too; web/engine leaves it off.
#![allow(clippy::disallowed_methods)]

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
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let rows: Vec<serde_json::Value> = img.rows().map(|r| serde_json::Value::String(r.map(|p| HEX[usize::from(p[3] >> 4)] as char).collect())).collect();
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

/// A TTF or OTF font.
pub struct Font(pub ab_glyph::FontArc);

impl Fuzzable for Font {
    const KINDS: &'static [InputKind] = &[InputKind::Font];
    type Input<'a> = Vec<u8>;
    fn parse(bytes: Vec<u8>) -> Result<Font, LoadError> {
        ab_glyph::FontArc::try_from_vec(bytes).map(Font).map_err(|e| LoadError(e.to_string()))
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
        ab_glyph::FontVec::try_from_vec_and_index(bytes, index)
            .map(|f| FontFace(ab_glyph::FontArc::new(f)))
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
