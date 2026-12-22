//! `cargo xtask wasm-sizes`: the browser's wasm packages stay under the gzipped sizes
//! scripts/wasm-sizes.txt allows (its head says when to raise one). A page downloads the
//! engine's module before it shows anything, so a big jump should be a choice, not a surprise.
//! Each file also stays under RAW_MOST, the most a static host takes for one file.

use std::fs;
use std::io::Read;
use std::process::{Command, Stdio};

const LIST: &str = "scripts/wasm-sizes.txt";

/// The biggest file Cloudflare serves as a static asset (Workers and Pages: 25 MiB),
/// where the website and `gay bundle --web` exports go (docs/cloudflare.md).
const RAW_MOST: u64 = 25 * 1024 * 1024;

pub fn run(args: &[String]) -> Result<bool, String> {
    if let Some(a) = args.first() {
        return Err(format!("wasm-sizes: unknown argument: {a}"));
    }
    let text = fs::read_to_string(LIST).map_err(|e| format!("reading {LIST}: {e}"))?;
    let mut ok = true;
    for (limit, path) in parse(&text)? {
        if fs::metadata(&path).is_err() {
            println!("{path}: not built (scripts/build-web.sh), not checked");
            continue;
        }
        let size = gzipped(&path)?;
        let raw = fs::metadata(&path).map_err(|e| format!("{path}: {e}"))?.len();
        let line = format!("{path}: {} gzipped ({} raw), limit {}", mb(size), mb(raw), mb(limit));
        if size > limit {
            ok = false;
            println!("{line}: too big. Find what grew (a new dependency, a feature turned on), or raise the limit in {LIST} and say why in the pull request");
        } else if raw > RAW_MOST {
            ok = false;
            println!("{line}: more than 25 MiB raw, which Cloudflare won't serve as one file. Build more of it for size (opt-level in its Cargo.toml)");
        } else {
            println!("{line}");
        }
    }
    Ok(ok)
}

/// `LIMIT PATH` lines (bytes, gzipped); `#` starts a comment.
fn parse(text: &str) -> Result<Vec<(u64, String)>, String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let (n, path) = line.split_once(char::is_whitespace).ok_or_else(|| format!("{LIST}: want `LIMIT PATH`, got {line:?}"))?;
        let n = n.parse().map_err(|_| format!("{LIST}: {n:?} is not a size in bytes"))?;
        out.push((n, path.trim().to_string()));
    }
    Ok(out)
}

/// The file's size as `gzip -9` writes it: about what a server sends.
fn gzipped(path: &str) -> Result<u64, String> {
    let mut child = Command::new("gzip")
        .args(["-9", "-c", path])
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("gzip: {e}"))?;
    let mut n = 0u64;
    let mut buf = [0u8; 1 << 16];
    let mut out = child.stdout.take().unwrap();
    loop {
        let k = out.read(&mut buf).map_err(|e| format!("gzip: {e}"))?;
        if k == 0 {
            break;
        }
        n += k as u64;
    }
    let status = child.wait().map_err(|e| format!("gzip: {e}"))?;
    if !status.success() {
        return Err(format!("gzip {path} failed"));
    }
    Ok(n)
}

fn mb(n: u64) -> String {
    format!("{:.2} MB", n as f64 / 1e6)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_list() {
        let l = parse("# head\n6500000 web/engine/pkg/a.wasm  # why\n\n").unwrap();
        assert_eq!(l, vec![(6_500_000, "web/engine/pkg/a.wasm".to_string())]);
        assert!(parse("lots web/x.wasm").is_err());
    }
}
