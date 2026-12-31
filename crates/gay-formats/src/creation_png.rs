//! The one kind of PNG that a creation holds: 8 bits a channel, RGB or RGBA, not interlaced, with
//! the chunks IHDR, IDAT and IEND and nothing else. So a shared file has no words, place, colour
//! profile or second picture beside the pixels, and a server that decodes no pictures can tell.
//! What cleans a player's picture writes this kind (load_media/picture.rs).

use flate2::{Crc, Decompress, FlushDecompress, Status};

/// A picture's size and packed rows, from its headers: the rows aren't unpacked yet.
pub(crate) struct Png<'a> {
    pub size: (u32, u32),
    channels: u64,
    rows: Vec<&'a [u8]>,
}

/// Read the headers and checksums of a picture's file.
pub(crate) fn read(bytes: &[u8]) -> Result<Png<'_>, String> {
    let Some(mut rest) = bytes.strip_prefix(b"\x89PNG\r\n\x1a\n") else { return Err("is not a PNG".into()) };
    let head = chunk(&mut rest)?;
    let ([b'I', b'H', b'D', b'R'], [w0, w1, w2, w3, h0, h1, h2, h3, bits, color, 0, 0, interlace]) = head else { return Err("doesn't start with a PNG's header".into()) };
    let size = (u32::from_be_bytes([*w0, *w1, *w2, *w3]), u32::from_be_bytes([*h0, *h1, *h2, *h3]));
    let channels = match (bits, color, interlace) {
        (8, 2, 0) => 3,
        (8, 6, 0) => 4,
        _ => return Err("is not a plain PNG: 8 bits a channel, RGB or RGBA, not interlaced".into()),
    };
    if size.0 == 0 || size.1 == 0 {
        return Err("has no pixels".into());
    }
    let mut rows = Vec::new();
    loop {
        match chunk(&mut rest)? {
            (b"IDAT", data) => rows.push(data),
            (b"IEND", []) if rest.is_empty() => return Ok(Png { size, channels, rows }),
            (b"IEND", _) => return Err("has something after its end".into()),
            (name, _) => return Err(format!("has more than pixels ({})", name.escape_ascii())),
        }
    }
}

/// Take the next chunk's name and data off `rest`.
fn chunk<'a>(rest: &mut &'a [u8]) -> Result<(&'a [u8; 4], &'a [u8]), String> {
    let cut = || "is cut short".to_string();
    let (len, after) = rest.split_first_chunk::<4>().ok_or_else(cut)?;
    let (name, after_name) = after.split_first_chunk::<4>().ok_or_else(cut)?;
    let (data, after_data) = after_name.split_at_checked(u32::from_be_bytes(*len) as usize).ok_or_else(cut)?;
    let (sum, after_sum) = after_data.split_first_chunk::<4>().ok_or_else(cut)?;
    let mut crc = Crc::new();
    crc.update(name);
    crc.update(data);
    if crc.sum() != u32::from_be_bytes(*sum) {
        return Err("has a wrong checksum".into());
    }
    *rest = after_sum;
    Ok((name, data))
}

impl Png<'_> {
    /// Unpack the rows, keeping none: they must fill the picture and end with their data. It stops
    /// as soon as there is more than the header says. The caller has checked that the size is within
    /// `MAX_PICTURE_SIDE`: a row's length must fit the browser's and the Workers' 32-bit `usize`.
    pub fn unpack(&self) -> Result<(), String> {
        let row = 1 + u64::from(self.size.0) * self.channels;
        let all = row * u64::from(self.size.1);
        let (mut z, mut ended, mut buf) = (Decompress::new(true), false, vec![0; 1 << 15]);
        for mut data in self.rows.iter().copied() {
            while !ended {
                let (before_in, before) = (z.total_in(), z.total_out());
                let status = z.decompress(data, &mut buf, FlushDecompress::None).map_err(|_| "has damaged pixels")?;
                ended = status == Status::StreamEnd;
                data = data.get((z.total_in() - before_in) as usize..).unwrap_or_default();
                let made = buf.get(..(z.total_out() - before) as usize).unwrap_or_default();
                if z.total_out() > all {
                    return Err("has more pixels than its size".into());
                }
                // Each row starts with the number of its filter.
                let first = (row - before % row) % row;
                if made.iter().skip(first as usize).step_by(row as usize).any(|f| *f > 4) {
                    return Err("has damaged pixels".into());
                }
                if data.is_empty() && made.len() < buf.len() {
                    break;
                }
                if made.is_empty() && z.total_in() == before_in {
                    return Err("has damaged pixels".into());
                }
            }
            if !data.is_empty() {
                return Err("has something after its pixels".into());
            }
        }
        if ended && z.total_out() == all { Ok(()) } else { Err("has fewer pixels than its size".into()) }
    }
}
