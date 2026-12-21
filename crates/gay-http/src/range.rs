//! A 206's `Content-Range` header, for a game package fetched in parts, and
//! the checks that every part is of the same package.

/// `bytes first-last/size`: `(first, last, size)`, none for anything else
/// (a `*` for the size, a range past the end).
pub fn content_range(header: &str) -> Option<(u64, u64, u64)> {
    let (range, size) = header.trim().strip_prefix("bytes ")?.split_once('/')?;
    let (a, b) = range.split_once('-')?;
    let num = |s: &str| s.trim().parse::<u64>().ok();
    let (a, b, size) = (num(a)?, num(b)?, num(size)?);
    (a <= b && b < size).then_some((a, b, size))
}

/// What the parts of one package fetched so far said about it: its size and
/// its ETag, from the first answer (natively.rs `Ranges`; web/game-packs.js
/// RangeSource checks the same).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Package {
    pub size: Option<u64>,
    /// A strong ETag of the first answer, to send as If-Range.
    pub etag: Option<String>,
}

impl Package {
    /// Check one answer (`status`, its `Content-Range` and `ETag` headers):
    /// the range it holds `(first, last, size)`. An error says why the
    /// update can't go on (and the package is downloaded whole).
    pub fn answer(&mut self, status: u16, range: Option<&str>, etag: Option<&str>) -> Result<(u64, u64, u64), String> {
        if status != 206 {
            // 200 to If-Range, or 412 from a server that took If-Range as a precondition.
            if self.etag.is_some() && (status == 200 || status == 412) {
                return Err(format!("the package changed on the server while its parts were fetched ({status} to If-Range)"));
            }
            return Err(format!("the server answered {status}, not 206 (it doesn't do ranges)"));
        }
        let got = range.and_then(content_range).ok_or("no usable Content-Range")?;
        match self.size {
            Some(size) if size != got.2 => return Err(format!("the package was {size} bytes, now {}: it changed on the server", got.2)),
            Some(_) => {}
            None => {
                self.size = Some(got.2);
                // A weak tag can't be If-Range's.
                self.etag = etag.map(str::trim).filter(|t| !t.is_empty() && !t.starts_with("W/")).map(str::to_string);
            }
        }
        Ok(got)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_part_is_of_the_package_the_first_was() {
        let mut p = Package::default();
        assert_eq!(p.answer(206, Some("bytes 90-99/100"), Some("\"abc\"")), Ok((90, 99, 100)));
        assert_eq!(p.etag.as_deref(), Some("\"abc\""));
        assert_eq!(p.answer(206, Some("bytes 0-9/100"), None), Ok((0, 9, 100)));
        // Another size: another version of the package.
        assert!(p.answer(206, Some("bytes 0-9/120"), None).unwrap_err().contains("changed"));
        // A whole answer to If-Range: the package changed.
        assert!(p.answer(200, None, None).unwrap_err().contains("If-Range"));
        assert!(p.answer(412, None, None).unwrap_err().contains("changed"));
        // Without a tag, a 200 is a server that doesn't do ranges.
        let mut q = Package::default();
        assert!(q.answer(200, None, None).unwrap_err().contains("doesn't do ranges"));
        assert!(q.answer(206, None, None).unwrap_err().contains("Content-Range"));
        // A weak tag is not sent.
        let mut w = Package::default();
        w.answer(206, Some("bytes 0-0/1"), Some("W/\"x\"")).unwrap();
        assert_eq!(w.etag, None);
    }

    #[test]
    fn content_range_reads_what_a_206_says() {
        assert_eq!(content_range("bytes 0-99/1000"), Some((0, 99, 1000)));
        assert_eq!(content_range(" bytes 900-999/1000 "), Some((900, 999, 1000)));
        for bad in ["bytes */1000", "bytes 5-4/10", "bytes 0-10/10", "items 0-1/2", "bytes 0-1/*", "bytes 0-1", "bytes -1-2/9", ""] {
            assert_eq!(content_range(bad), None, "{bad}");
        }
    }
}
