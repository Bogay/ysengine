//! The QR code of an address, for a phone's camera (the editor draws it).

use qrcodegen::{QrCode, QrCodeEcc};

/// `text` as a QR code: one string per row, `#` for a dark module and `.`
/// for a light one, with no quiet zone (the drawing leaves one). Empty when
/// the text is too long for a QR code.
pub(super) fn rows(text: &str) -> Vec<String> {
    let Ok(q) = QrCode::encode_text(text, QrCodeEcc::Low) else { return Vec::new() };
    (0..q.size()).map(|y| (0..q.size()).map(|x| if q.get_module(x, y) { '#' } else { '.' }).collect()).collect()
}
