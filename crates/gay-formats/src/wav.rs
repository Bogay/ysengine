//! Sound as a 16-bit WAV file: what `gay movie` writes beside its frames, and
//! what an `fs` write of a bus's sound makes, on the desktop and in the
//! browser alike.

/// The 44 bytes before a 16-bit PCM WAV's samples.
pub fn header(rate: u32, channels: u16, frames: u64) -> Vec<u8> {
    let align = u32::from(channels) * 2;
    let data = u32::try_from(frames.saturating_mul(u64::from(align))).unwrap_or(u32::MAX).min(u32::MAX - 36);
    [
        b"RIFF".as_slice(),
        &(36 + data).to_le_bytes(),
        b"WAVEfmt ",
        &16u32.to_le_bytes(),
        &1u16.to_le_bytes(), // PCM
        &channels.to_le_bytes(),
        &rate.to_le_bytes(),
        &rate.saturating_mul(align).to_le_bytes(),
        &(channels * 2).to_le_bytes(),
        &16u16.to_le_bytes(),
        b"data",
        &data.to_le_bytes(),
    ]
    .concat()
}

/// A sample as the file holds it; over 1 it clips, as at the speakers.
pub fn sample(x: f64) -> i16 {
    (x.clamp(-1.0, 1.0) * 32767.0).round() as i16
}

/// The whole file, from interleaved samples.
pub fn file(rate: u32, channels: u16, samples: &[i16]) -> Vec<u8> {
    let mut out = header(rate, channels, (samples.len() / usize::from(channels.max(1))) as u64);
    out.reserve(samples.len() * 2);
    out.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_says_what_is_in_it() {
        let f = file(48_000, 2, &[sample(1.5), sample(-1.0), sample(0.5), 0]);
        assert_eq!(f.len(), 44 + 8);
        let u32_at = |i: usize| u32::from_le_bytes(f[i..i + 4].try_into().unwrap());
        let u16_at = |i: usize| u16::from_le_bytes(f[i..i + 2].try_into().unwrap());
        assert_eq!((&f[..4], u32_at(4), &f[8..16]), (b"RIFF".as_slice(), 44, b"WAVEfmt ".as_slice()));
        assert_eq!((u32_at(16), u16_at(20), u16_at(22), u32_at(24), u32_at(28), u16_at(32), u16_at(34)), (16, 1, 2, 48_000, 192_000, 4, 16));
        assert_eq!((&f[36..40], u32_at(40)), (b"data".as_slice(), 8));
        assert_eq!(f[44..], [255, 127, 1, 128, 0, 64, 0, 0], "clipped at 1, little-endian");
    }
}
