//! `gay-engine movie <dir> --input REC --out DIR|F.gif|F.mp4`: play a recording
//! headless, as `shot` does, and write its frames as a PNG sequence, a GIF, or
//! a video through `ffmpeg`. Recordings replay exactly, so every frame is the
//! one the player saw, whatever the machine's speed. No sound yet.

use crate::Headless;
use anyhow::{Context, Result, bail};
use image::RgbaImage;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};

/// The movie flags (`--from`, `--to`, `--fps`, `--scale`).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Opts {
    /// Game time, in seconds, of the first frame.
    pub from: Option<f64>,
    /// Game time, in seconds, the movie ends at (the end of the recording when not given).
    pub to: Option<f64>,
    /// Frames per second (the game's tick rate, 30 for a GIF, 2 for a turn-based game).
    pub fps: Option<f64>,
    /// Size of the frames against the game's (2 doubles it, 0.5 halves it).
    pub scale: Option<f64>,
}

/// File extensions `movie` hands to ffmpeg.
const VIDEO: [&str; 5] = ["mp4", "webm", "mov", "mkv", "avi"];

/// Default frames per second of a GIF: GIF delays are in hundredths of a
/// second and browsers slow down frames shorter than 2.
const GIF_FPS: f64 = 30.0;
/// Default frames per second for a turn-based game (`tick-rate: 0`), where
/// each update is one frame.
const TURN_FPS: f64 = 2.0;

#[derive(Debug, PartialEq)]
enum Kind {
    Pngs,
    Gif,
    Video,
}

fn kind(out: &Path) -> Result<Kind> {
    let ext = out
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    Ok(match ext.as_deref() {
        Some("gif") => Kind::Gif,
        Some(e) if VIDEO.contains(&e) => Kind::Video,
        Some("png") => bail!(
            "movie writes PNG frames into a folder: use --out {}",
            out.with_extension("").display()
        ),
        None => Kind::Pngs,
        Some(_) if out.is_dir() => Kind::Pngs,
        Some(e) => bail!(
            "movie can't write .{e}: use --out DIR (PNG frames), F.gif or F.{}",
            VIDEO.join("|F.")
        ),
    })
}

/// How long each GIF frame shows, in hundredths of a second, so that frame
/// `k` starts at `k / fps` without the rounding adding up.
fn gif_delay(k: u64, fps: f64) -> u32 {
    let at = |k: u64| (k as f64 * 100.0 / fps).round() as u32;
    at(k + 1) - at(k)
}

/// Where the frames go.
enum Sink {
    Pngs {
        dir: PathBuf,
    },
    Gif {
        enc: image::codecs::gif::GifEncoder<std::io::BufWriter<std::fs::File>>,
        held: Option<(RgbaImage, u32)>,
    },
    Video {
        out: PathBuf,
        child: Option<(Child, ChildStdin)>,
    },
}

impl Sink {
    fn open(out: &Path) -> Result<Sink> {
        let kind = kind(out)?;
        if kind != Kind::Pngs
            && let Some(parent) = out.parent().filter(|p| !p.as_os_str().is_empty())
        {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("making {}", parent.display()))?;
        }
        Ok(match kind {
            Kind::Pngs => {
                std::fs::create_dir_all(out)
                    .with_context(|| format!("making {}", out.display()))?;
                // A shorter movie into the same folder shouldn't leave the old one's tail.
                for e in std::fs::read_dir(out)?.flatten() {
                    let name = e.file_name();
                    let name = name.to_string_lossy();
                    if name.starts_with("frame-") && name.ends_with(".png") {
                        std::fs::remove_file(e.path())?;
                    }
                }
                Sink::Pngs {
                    dir: out.to_path_buf(),
                }
            }
            Kind::Gif => {
                let f = std::fs::File::create(out)
                    .with_context(|| format!("writing {}", out.display()))?;
                let mut enc =
                    image::codecs::gif::GifEncoder::new_with_speed(std::io::BufWriter::new(f), 10);
                enc.set_repeat(image::codecs::gif::Repeat::Infinite)?;
                Sink::Gif { enc, held: None }
            }
            Kind::Video => {
                match Command::new("ffmpeg")
                    .arg("-version")
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                {
                    Ok(_) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        bail!(
                            "--out {} needs ffmpeg on the PATH; without it use --out DIR (PNG frames) or F.gif",
                            out.display()
                        )
                    }
                    Err(e) => bail!("running ffmpeg: {e}"),
                }
                Sink::Video {
                    out: out.to_path_buf(),
                    child: None,
                }
            }
        })
    }

    /// Add frame `k` (counted from 0).
    fn frame(&mut self, k: u64, img: &RgbaImage, fps: f64) -> Result<()> {
        match self {
            Sink::Pngs { dir } => img.save(dir.join(format!("frame-{k:05}.png")))?,
            Sink::Gif { enc, held } => {
                let cs = gif_delay(k, fps);
                // A frame like the one before only makes that one longer.
                match held {
                    Some((prev, d)) if prev == img => *d += cs,
                    _ => {
                        if let Some((prev, d)) = held.replace((img.clone(), cs)) {
                            gif_frame(enc, prev, d)?;
                        }
                    }
                }
            }
            Sink::Video { out, child } => {
                if child.is_none() {
                    let mut c = Command::new("ffmpeg")
                        .args([
                            "-hide_banner",
                            "-loglevel",
                            "error",
                            "-y",
                            "-f",
                            "rawvideo",
                            "-pix_fmt",
                            "rgba",
                        ])
                        .args([
                            "-s",
                            &format!("{}x{}", img.width(), img.height()),
                            "-framerate",
                            &fps.to_string(),
                            "-i",
                            "-",
                        ])
                        // Most players want even sizes and 4:2:0.
                        .args([
                            "-vf",
                            "pad=ceil(iw/2)*2:ceil(ih/2)*2",
                            "-pix_fmt",
                            "yuv420p",
                        ])
                        .arg(&*out)
                        .stdin(Stdio::piped())
                        .spawn()
                        .context("starting ffmpeg")?;
                    let stdin = c.stdin.take().context("ffmpeg's input")?;
                    *child = Some((c, stdin));
                }
                let (_, stdin) = child.as_mut().unwrap();
                stdin
                    .write_all(img.as_raw())
                    .context("ffmpeg stopped taking frames")?;
            }
        }
        Ok(())
    }

    fn finish(self) -> Result<()> {
        match self {
            Sink::Pngs { .. } => {}
            Sink::Gif { mut enc, held } => {
                if let Some((img, d)) = held {
                    gif_frame(&mut enc, img, d)?;
                }
            }
            Sink::Video { out, child } => {
                if let Some((mut c, stdin)) = child {
                    drop(stdin);
                    let st = c.wait()?;
                    if !st.success() {
                        bail!("ffmpeg failed writing {} ({st})", out.display());
                    }
                }
            }
        }
        Ok(())
    }
}

fn gif_frame<W: Write>(
    enc: &mut image::codecs::gif::GifEncoder<W>,
    img: RgbaImage,
    cs: u32,
) -> Result<()> {
    let delay = image::Delay::from_numer_denom_ms(cs * 10, 1);
    enc.encode_frame(image::Frame::from_parts(img, 0, 0, delay))?;
    Ok(())
}

/// Resize to `size` (the movie's first frame, scaled): sharp pixels when
/// growing by a whole number, smoothed otherwise.
fn fit(img: RgbaImage, size: (u32, u32)) -> RgbaImage {
    if img.dimensions() == size {
        return img;
    }
    let whole = size.0 % img.width() == 0 && size.1 % img.height() == 0;
    let filter = if whole {
        image::imageops::FilterType::Nearest
    } else {
        image::imageops::FilterType::Triangle
    };
    image::imageops::resize(&img, size.0, size.1, filter)
}

/// Run `h` and write the movie to `out`.
pub fn run(h: &mut Headless, out: &Path, opts: &Opts, has_input: bool) -> Result<()> {
    let gif = kind(out)? == Kind::Gif;
    let rate = h.game.config.tick_rate;
    let fps = opts.fps.unwrap_or(if rate == 0 {
        TURN_FPS
    } else if gif {
        GIF_FPS
    } else {
        rate as f64
    });
    anyhow::ensure!(fps > 0.0 && fps.is_finite(), "--fps must be above 0");
    anyhow::ensure!(
        !gif || fps <= 50.0,
        "a GIF can't show more than 50 frames a second: use --fps 50 or less"
    );
    let scale = opts.scale.unwrap_or(1.0);
    anyhow::ensure!(scale > 0.0 && scale.is_finite(), "--scale must be above 0");
    let from = opts.from.unwrap_or(0.0).max(0.0);
    let to = opts.to.unwrap_or(f64::INFINITY);
    anyhow::ensure!(to > from, "--to must be after --from");
    if !has_input && opts.to.is_none() {
        bail!("movie without --input needs --to SECONDS");
    }
    let mut sink = Sink::open(out)?;
    let mut size = None;
    // Game time: each update adds its tick's length (one frame's for a turn-based game).
    let mut time = 0.0;
    let mut k = 0u64;
    let started = std::time::Instant::now();
    loop {
        // Frame k shows the game at the first update at or after its time.
        let mut img: Option<RgbaImage> = None;
        while k as f64 / fps + from <= time + 1e-9 && (k as f64 / fps + from) < to {
            if img.is_none() {
                let raw = h.render()?;
                let s = *size.get_or_insert_with(|| {
                    let (w, hh) = raw.dimensions();
                    (
                        ((w as f64 * scale).round() as u32).max(1),
                        ((hh as f64 * scale).round() as u32).max(1),
                    )
                });
                img = Some(fit(raw, s));
            }
            sink.frame(k, img.as_ref().unwrap(), fps)?;
            k += 1;
        }
        if time >= to || (opts.to.is_none() && h.left() == 0) {
            break;
        }
        let rate = h.game.config.tick_rate;
        if !h.step() {
            break;
        }
        time += if rate == 0 {
            1.0 / fps
        } else {
            1.0 / rate as f64
        };
    }
    sink.finish()?;
    if let Some(e) = &h.game.error {
        eprintln!("{e}");
    }
    let (w, hh) = size.unwrap_or_default();
    println!(
        "saved {} ({k} frames, {w}x{hh}, {fps} fps, {:.2} s of game, {} updates in {:.2?})",
        out.display(),
        k as f64 / fps,
        h.game.tick,
        started.elapsed()
    );
    if k == 0 {
        bail!("no frames: the recording ends before --from");
    }
    if h.game.error.is_some() {
        bail!(
            "the game stopped with the error above (tick {})",
            h.game.tick
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn out_kinds() {
        assert_eq!(kind(Path::new("out/frames")).unwrap(), Kind::Pngs);
        assert_eq!(kind(Path::new("a.GIF")).unwrap(), Kind::Gif);
        assert_eq!(kind(Path::new("a.mp4")).unwrap(), Kind::Video);
        assert_eq!(kind(Path::new("a.webm")).unwrap(), Kind::Video);
        assert!(
            kind(Path::new("a.png"))
                .unwrap_err()
                .to_string()
                .contains("--out a")
        );
        assert!(kind(Path::new("a.bmp")).is_err());
    }

    #[test]
    fn gif_delays_add_up_to_the_time() {
        assert_eq!(gif_delay(0, 25.0), 4);
        let total: u32 = (0..30).map(|k| gif_delay(k, 30.0)).sum();
        assert_eq!(total, 100);
        assert!((0..30).all(|k| (3..=4).contains(&gif_delay(k, 30.0))));
    }

    #[test]
    fn fit_keeps_pixels_sharp_when_doubling() {
        let mut img = RgbaImage::new(2, 1);
        img.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
        img.put_pixel(1, 0, image::Rgba([0, 0, 255, 255]));
        let big = fit(img, (4, 2));
        assert_eq!(big.get_pixel(1, 1), &image::Rgba([255, 0, 0, 255]));
        assert_eq!(big.get_pixel(2, 0), &image::Rgba([0, 0, 255, 255]));
    }
}
