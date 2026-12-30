//! Pictures that a player brings or that come with somebody's work: a photo cleaned for the game
//! (an `fs` read `as: picture`), and a made picture to draw (the `image-make` effect).

use super::{NetImage, check_palette};
use crate::load::{Fuzzable, InputKind, LoadError};
use image::codecs::png::{CompressionType, FilterType as Rows, PngEncoder};
use image::imageops::{FilterType, resize};
use image::{ColorType, DynamicImage, ImageDecoder, ImageEncoder, ImageFormat, ImageReader, Rgba, RgbaImage};
use serde_json::{Value, json};
use std::io::Cursor;

/// The largest file that is read as a picture: 16 MiB, a phone's largest photo.
pub const MAX_PICTURE_FILE: usize = 16 << 20;
/// The most pixels of one: a phone's photo has about 12 million.
pub const MAX_PICTURE_PIXELS: u64 = 1 << 25;
/// The longest side a cleaned picture may be asked to have: what WebGL2 always draws.
pub const MAX_PICTURE_SIDE: u32 = 2048;
/// The longest side it gets when the game asks for none.
pub const PICTURE_SIDE: u32 = 512;

/// The largest file and the longest side of an `image-make` effect's picture.
pub const MAX_MADE_FILE: usize = 8 << 20;
pub const MAX_MADE_SIDE: u32 = 4096;

/// The width and height of a PNG or JPEG, from its header.
pub fn image_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let r = ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    matches!(r.format(), Some(ImageFormat::Png | ImageFormat::Jpeg)).then(|| r.into_dimensions().ok())?
}

/// A player's PNG or JPEG written anew as a PNG of its pixels alone: without the place and time a
/// photo notes, upright, and no larger than asked. The file is 8 bits a channel, RGB or RGBA, with
/// no chunk but IHDR, IDAT and IEND: the one kind that a creation takes (creation.rs).
pub struct CleanPicture {
    pub png: Vec<u8>,
    pub size: (u32, u32),
}

impl Fuzzable for CleanPicture {
    const KINDS: &'static [InputKind] = &[InputKind::Image, InputKind::Fs];
    /// The file, and the longest side its picture may have.
    type Input<'a> = (&'a [u8], u32);
    fn parse((bytes, side): (&[u8], u32)) -> Result<CleanPicture, LoadError> {
        if bytes.len() > MAX_PICTURE_FILE {
            return Err(LoadError(format!("the picture's file is over {} MB", MAX_PICTURE_FILE >> 20)));
        }
        let Some((w, h)) = image_size(bytes) else { return Err(LoadError("not a PNG or JPEG image".into())) };
        if u64::from(w) * u64::from(h) > MAX_PICTURE_PIXELS {
            return Err(LoadError(format!("the picture is {w} x {h}, over {MAX_PICTURE_PIXELS} pixels")));
        }
        check_palette(bytes)?;
        let bad = |e: image::ImageError| LoadError(e.to_string());
        let mut decoder = ImageReader::new(Cursor::new(bytes)).with_guessed_format().map_err(|e| LoadError(e.to_string()))?.into_decoder().map_err(bad)?;
        // A photo's EXIF says which way is up. A damaged one says nothing.
        let up = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
        let img = DynamicImage::from_decoder(decoder).map_err(bad)?;
        // Made smaller before it is turned, as both make a copy.
        let to = fit((w, h), side.clamp(1, MAX_PICTURE_SIDE));
        let mut img = if img.color().has_alpha() { with_alpha(img.into_rgba8(), to) } else { shrunk(img.into_rgb8(), to).into() };
        img.apply_orientation(up);
        let mut png = Vec::new();
        let (size, color) = ((img.width(), img.height()), img.color());
        PngEncoder::new_with_quality(&mut png, CompressionType::Default, Rows::Adaptive).write_image(img.as_bytes(), size.0, size.1, color.into()).map_err(bad)?;
        debug_assert!(matches!(color, ColorType::Rgb8 | ColorType::Rgba8));
        Ok(CleanPicture { png, size })
    }
}

/// `size` made smaller, never larger, so that neither side is over `side`.
fn fit((w, h): (u32, u32), side: u32) -> (u32, u32) {
    let long = w.max(h);
    if long <= side {
        return (w, h);
    }
    let of = |n: u32| ((u64::from(n) * u64::from(side) + u64::from(long) / 2) / u64::from(long)).max(1) as u32;
    (of(w), of(h))
}

/// `img` at the size `to`, untouched when it has it: small pixel art stays sharp.
fn shrunk<P>(img: image::ImageBuffer<P, Vec<u8>>, to: (u32, u32)) -> image::ImageBuffer<P, Vec<u8>>
where
    P: image::Pixel<Subpixel = u8> + 'static,
{
    if img.dimensions() == to { img } else { resize(&img, to.0, to.1, FilterType::Triangle) }
}

/// [`shrunk`] for a picture with clear parts. What is under them, such as the part of a photo that
/// was rubbed out, neither stays in the file nor bleeds into the edges.
fn with_alpha(mut img: RgbaImage, to: (u32, u32)) -> DynamicImage {
    if img.dimensions() != to {
        for Rgba([r, g, b, a]) in img.pixels_mut() {
            for c in [r, g, b] {
                *c = ((u32::from(*c) * u32::from(*a) + 127) / 255) as u8;
            }
        }
        img = shrunk(img, to);
        for Rgba([r, g, b, a]) in img.pixels_mut() {
            for c in [r, g, b] {
                *c = (u32::from(*c) * 255 + u32::from(*a) / 2).checked_div(u32::from(*a)).unwrap_or(0).min(255) as u8;
            }
        }
    }
    let mut clear = false;
    for p in img.pixels_mut() {
        clear |= p.0[3] != 255;
        if p.0[3] == 0 {
            *p = Rgba([0; 4]);
        }
    }
    let img = DynamicImage::from(img);
    if clear { img } else { img.into_rgb8().into() }
}

/// An `fs` read `as: picture` (load.rs `FsRead`): `{"bytes" base64 "size" [w h]}`.
pub fn picture_read(bytes: &[u8], side: u32, shown: &str) -> Result<Value, LoadError> {
    use base64::Engine;
    let p = crate::load::load::<CleanPicture>((bytes, side)).map_err(|e| LoadError(format!("read {shown}: {}", e.0)))?;
    Ok(json!({ "bytes": base64::engine::general_purpose::STANDARD.encode(&p.png), "size": [p.size.0, p.size.1] }))
}

/// An `image-make` effect, `{"image-make" name "bytes" base64}`: a PNG or JPEG to draw by a name.
/// The errors go to the game's log, so they have none of its values.
pub struct ImageMake {
    pub name: String,
    pub image: RgbaImage,
}

impl Fuzzable for ImageMake {
    const KINDS: &'static [InputKind] = &[InputKind::Image];
    type Input<'a> = &'a Value;
    fn parse(e: &Value) -> Result<ImageMake, LoadError> {
        use base64::Engine;
        let bad = |why: String| LoadError(format!("image-make: {why}"));
        let name = match e.get("image-make").and_then(Value::as_str) {
            Some(n) if (1..=128).contains(&n.len()) => n.to_string(),
            _ => return Err(bad("wants a name of 1 to 128 bytes".into())),
        };
        let Some(text) = e.get("bytes").and_then(Value::as_str) else { return Err(bad("\"bytes\" should be a picture's file as base64".into())) };
        if text.len() / 4 * 3 > MAX_MADE_FILE + 3 {
            return Err(bad(format!("the picture's file is over {} MB", MAX_MADE_FILE >> 20)));
        }
        let bytes = base64::engine::general_purpose::STANDARD.decode(text).map_err(|_| bad("\"bytes\" isn't base64".into()))?;
        let Some((w, h)) = image_size(&bytes) else { return Err(bad("not a PNG or JPEG image".into())) };
        if w.max(h) > MAX_MADE_SIDE {
            return Err(bad(format!("the picture is {w} x {h}, more than {MAX_MADE_SIDE} a side")));
        }
        let NetImage(image) = crate::load::load::<NetImage>(&bytes).map_err(|e| bad(e.0))?;
        Ok(ImageMake { name, image })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;

    fn file(img: impl Into<DynamicImage>, f: ImageFormat) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        img.into().write_to(&mut out, f).unwrap();
        out.into_inner()
    }

    fn clean(bytes: &[u8], side: u32) -> (CleanPicture, DynamicImage) {
        let p = crate::load::load::<CleanPicture>((bytes, side)).unwrap();
        let img = image::load_from_memory(&p.png).unwrap();
        assert_eq!((img.width(), img.height()), p.size);
        (p, img)
    }

    fn chunks(png: &[u8]) -> Vec<String> {
        let (mut at, mut out) = (8, Vec::new());
        while at < png.len() {
            let n = u32::from_be_bytes(png[at..at + 4].try_into().unwrap()) as usize;
            out.push(String::from_utf8(png[at + 4..at + 8].to_vec()).unwrap());
            at += n + 12;
        }
        out.dedup();
        out
    }

    /// A JPEG with an EXIF block that says "turn it a quarter" and names a place.
    fn photo() -> Vec<u8> {
        let img = image::RgbImage::from_fn(40, 20, |x, _| if x < 20 { image::Rgb([250, 0, 0]) } else { image::Rgb([0, 0, 250]) });
        let jpg = file(img, ImageFormat::Jpeg);
        let mut exif = b"Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0".to_vec();
        exif.extend(b"25.0330N 121.5654E");
        let mut out = jpg[..2].to_vec();
        out.extend([0xff, 0xe1]);
        out.extend((exif.len() as u16 + 2).to_be_bytes());
        out.extend(exif);
        out.extend(&jpg[2..]);
        out
    }

    #[test]
    fn a_photo_stands_upright_without_its_place() {
        let bytes = photo();
        assert!(bytes.windows(8).any(|w| w == b"25.0330N"));
        let (p, img) = clean(&bytes, 512);
        assert_eq!(p.size, (20, 40), "turned");
        let img = img.into_rgb8();
        assert!(img.get_pixel(10, 5).0[0] > 200 && img.get_pixel(10, 35).0[2] > 200, "what was left is on top");
        assert_eq!(chunks(&p.png), ["IHDR", "IDAT", "IEND"]);
        assert!(!p.png.windows(8).any(|w| w == b"25.0330N"));
        assert_eq!(clean(&p.png, 512).0.png, p.png, "a clean picture stays the same");
    }

    #[test]
    fn a_picture_is_made_smaller_and_never_larger() {
        let img = image::RgbImage::from_fn(300, 100, |x, y| image::Rgb([(x % 251) as u8, y as u8, 9]));
        let bytes = file(img.clone(), ImageFormat::Png);
        assert_eq!(clean(&bytes, 30).0.size, (30, 10));
        assert_eq!(clean(&bytes, 1).0.size, (1, 1));
        assert_eq!(clean(&bytes, 300).1.into_rgb8(), img, "the same pixels");
        assert_eq!(clean(&bytes, 0).0.size, (1, 1));
        let deep = image::ImageBuffer::from_pixel(3, 2, image::LumaA([65535u16, 32896]));
        assert_eq!(clean(&file(DynamicImage::ImageLumaA16(deep), ImageFormat::Png), 9).1, DynamicImage::from(RgbaImage::from_pixel(3, 2, Rgba([255, 255, 255, 128]))));
    }

    #[test]
    fn nothing_stays_under_clear_pixels() {
        let img = RgbaImage::from_fn(8, 8, |x, _| if x < 4 { Rgba([0, 200, 0, 255]) } else { Rgba([255, 0, 0, 0]) });
        let bytes = file(img, ImageFormat::Png);
        for side in [8, 4, 3] {
            let img = clean(&bytes, side).1.into_rgba8();
            assert!(img.pixels().all(|p| p.0[0] == 0), "no red at {side}");
            assert!(img.pixels().all(|p| p.0[3] == 0 || p.0[1].abs_diff(200) < 3), "the edge keeps its green at {side}: {img:?}");
        }
        let full = clean(&file(RgbaImage::from_pixel(2, 2, Rgba([1, 2, 3, 255])), ImageFormat::Png), 9).1;
        assert_eq!(full.color(), ColorType::Rgb8);
    }

    /// A PNG's header alone, of the size said, with its checksum.
    fn claims(w: u32, h: u32) -> Vec<u8> {
        let mut png = file(image::RgbImage::new(1, 1), ImageFormat::Png);
        png[16..20].copy_from_slice(&w.to_be_bytes());
        png[20..24].copy_from_slice(&h.to_be_bytes());
        let mut crc = flate2::Crc::new();
        crc.update(&png[12..29]);
        png[29..33].copy_from_slice(&crc.sum().to_be_bytes());
        png
    }

    #[test]
    fn a_palette_that_ends_within_a_colour_is_refused() {
        let of = |colours: &[u8]| {
            let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
            for (name, data) in [(b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 3, 0, 0, 0][..]), (b"PLTE", colours), (b"IDAT", &[120, 156, 99, 96, 0, 0, 0, 2, 0, 1]), (b"IEND", b"")] {
                let mut crc = flate2::Crc::new();
                crc.update(name);
                crc.update(data);
                png.extend((data.len() as u32).to_be_bytes().iter().chain(name).chain(data).chain(&crc.sum().to_be_bytes()));
            }
            png
        };
        assert_eq!(clean(&of(&[1, 2, 3, 4, 5, 6]), 9).1.into_rgb8().get_pixel(0, 0).0, [1, 2, 3]);
        for n in [4, 5, 7, 767] {
            let png = of(&vec![7; n]);
            assert!(crate::load::load::<CleanPicture>((&png, 9)).err().unwrap().0.contains("palette"), "{n}");
            assert!(crate::load::load::<NetImage>(&png).is_err() && crate::load::load::<super::super::Png>(&png).is_err(), "{n}");
        }
    }

    #[test]
    fn what_is_too_large_is_refused_from_its_header() {
        let no = |b: &[u8]| crate::load::load::<CleanPicture>((b, 9)).err().unwrap().0;
        assert!(no(&claims(8193, 4096)).contains("pixels"));
        assert!(!no(&claims(8192, 4096)).contains("pixels"), "only cut short");
        assert!(no(&vec![0; MAX_PICTURE_FILE + 1]).contains("MB"));
        assert!(no(b"GIF89a....").contains("PNG or JPEG"));
        assert!(no(b"").contains("PNG or JPEG"));
        let make = |b: &[u8]| {
            let e = json!({"image-make": "a", "bytes": base64::engine::general_purpose::STANDARD.encode(b)});
            crate::load::load::<ImageMake>(&e).map(|m| m.image.dimensions()).map_err(|e| e.0)
        };
        assert!(make(&claims(4097, 1)).unwrap_err().contains("a side"));
        assert_eq!(make(&photo()), Ok((40, 20)));
        for (e, says) in [
            (json!({"image-make": ""}), "name"),
            (json!({"image-make": 7, "bytes": ""}), "name"),
            (json!({"image-make": "a"}), "base64"),
            (json!({"image-make": "a", "bytes": "secret words"}), "isn't base64"),
            (json!({"image-make": "a", "bytes": "AAAA".repeat(MAX_MADE_FILE / 3 + 2)}), "MB"),
        ] {
            let got = crate::load::load::<ImageMake>(&e).err().unwrap().0;
            assert!(got.contains(says) && !got.contains("secret"), "{got}");
        }
    }
}
