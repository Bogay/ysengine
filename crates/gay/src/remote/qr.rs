//! The QR code of an address, for a phone's camera (the editor draws it).

use qrcodegen::{QrCode, QrCodeEcc};

/// Rows of a QR code as text for a terminal, two of them to a line, with the light border a camera
/// needs. A light module is drawn and a dark one left out, so it fits a dark background; cameras
/// read it the other way round too.
pub(crate) fn text(rows: &[&str]) -> String {
    const BORDER: isize = 2;
    let n = rows.len() as isize;
    let light = |x: isize, y: isize| !(0..n).contains(&y) || x < 0 || rows[y as usize].as_bytes().get(x as usize) != Some(&b'#');
    let line = |y: isize| {
        (-BORDER..n + BORDER)
            .map(|x| match (light(x, y), y + 1 >= n + BORDER || light(x, y + 1)) {
                (true, true) => '█',
                (true, false) => '▀',
                (false, true) => '▄',
                (false, false) => ' ',
            })
            .collect::<String>()
    };
    (-BORDER..n + BORDER).step_by(2).map(line).collect::<Vec<_>>().join("\n")
}

/// `text` as a QR code: one string per row, `#` for a dark module and `.`
/// for a light one, with no quiet zone (the drawing leaves one). Empty when
/// the text is too long for a QR code.
pub(super) fn rows(text: &str) -> Vec<String> {
    let Ok(q) = QrCode::encode_text(text, QrCodeEcc::Low) else { return Vec::new() };
    (0..q.size()).map(|y| (0..q.size()).map(|x| if q.get_module(x, y) { '#' } else { '.' }).collect()).collect()
}
