//! The QR codes in a picture, for the qr native plugin (crates/gay-qr).

use super::NetImage;
use crate::load::{Fuzzable, InputKind, LoadError, catching};
use image::GrayImage;
use image::imageops::{FilterType, resize};

/// The most pixels of a picture that is looked at: a phone's photo has
/// about 12 million.
pub const MAX_PIXELS: u64 = 1 << 25;

/// Up to this many pixels a picture is looked at three and four times as large too, where
/// a code's squares are two or three pixels wide and a site has saved the
/// picture anew.
const SMALL: u64 = 1 << 21;

/// The texts of the QR codes in a PNG or JPEG, each once.
pub struct QrCodes(pub Vec<String>);

impl Fuzzable for QrCodes {
    const KINDS: &'static [InputKind] = &[InputKind::Qr];
    type Input<'a> = &'a [u8];
    fn parse(bytes: &[u8]) -> Result<QrCodes, LoadError> {
        let size = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok().and_then(|r| r.into_dimensions().ok());
        let Some((w, h)) = size else { return Err(LoadError("not a PNG or JPEG image".into())) };
        if u64::from(w) * u64::from(h) > MAX_PIXELS {
            return Err(LoadError(format!("{w}x{h} is too big to look for QR codes (at most {MAX_PIXELS} pixels)")));
        }
        let NetImage(img) = crate::load::load::<NetImage>(bytes)?;
        // What is see-through is on white, as a viewer shows it.
        let grey = GrayImage::from_fn(w, h, |x, y| {
            let [r, g, b, a] = img.get_pixel(x, y).0.map(u32::from);
            image::Luma([(((r * 77 + g * 150 + b * 29) >> 8) * a / 255 + 255 - a).min(255) as u8])
        });
        drop(img);
        QrCodes::in_grey(&grey)
    }
}

impl QrCodes {
    /// The codes of a grey picture: as it is, then larger or smaller if
    /// none is read.
    pub fn in_grey(grey: &GrayImage) -> Result<QrCodes, LoadError> {
        let (w, h) = grey.dimensions();
        let (found, mut seen) = read(grey)?;
        if !found.is_empty() || w < 21 || h < 21 {
            return Ok(QrCodes(found));
        }
        if u64::from(w) * u64::from(h) > SMALL {
            return Ok(QrCodes(read(&resize(grey, w / 2, h / 2, FilterType::Triangle))?.0));
        }
        // Of the enlargements tried on codes saved anew at 0.6 to 0.9 of their size, these two together read the most.
        for (times, filter) in [(3, FilterType::Triangle), (4, FilterType::CatmullRom)] {
            // The last look is only for a code that was seen but not read.
            if times == 4 && !seen {
                break;
            }
            let (found, any) = read(&resize(grey, w * times, h * times, filter))?;
            if !found.is_empty() {
                return Ok(QrCodes(found));
            }
            seen |= any;
        }
        Ok(QrCodes(Vec::new()))
    }
}

/// The texts of the codes in a picture, and whether there is anything that
/// looks like a code.
fn read(grey: &GrayImage) -> Result<(Vec<String>, bool), LoadError> {
    catching("QR code", || {
        let (w, h) = grey.dimensions();
        let (mut out, mut seen) = (Vec::new(), false);
        for code in quircs::Quirc::default().identify(w as usize, h as usize, grey.as_raw()) {
            seen = true;
            // One that is no text has nothing for a game, nor has one too damaged to read.
            if let Some(text) = code.ok().and_then(|c| c.decode().ok()).and_then(|d| String::from_utf8(d.payload).ok())
                && !out.contains(&text)
            {
                out.push(text);
            }
        }
        Ok((out, seen))
    })
}
