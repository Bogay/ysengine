//! `gay movie <dir> --input REC --out DIR|F.gif|F.mp4`: play a recording
//! headless, as `shot` does, and write its frames as a PNG sequence, a GIF, or
//! a video through `ffmpeg`. Recordings replay exactly, so every frame is the
//! one the player saw, whatever the machine's speed.
//!
//! Sound: the game's `sound` and `music` effects are mixed offline
//! ([`Audio::offline`]) as game time passes, never in real time, so they line
//! up with the frames to the sample. A video gets them as its sound track
//! (ffmpeg muxes a second pass); PNG frames get `audio.wav` beside them (48
//! kHz stereo, 16-bit). A GIF has no sound, nor does a movie with `--mute` or
//! from a game that made none.

use crate::Headless;
use gay_desktop::audio::Audio;
use anyhow::{bail, Context, Result};
use image::RgbaImage;
use std::io::{Seek, SeekFrom, Write};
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
    let ext = out.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
    Ok(match ext.as_deref() {
        Some("gif") => Kind::Gif,
        Some(e) if VIDEO.contains(&e) => Kind::Video,
        Some("png") => bail!("movie writes PNG frames into a folder: use --out {}", out.with_extension("").display()),
        None => Kind::Pngs,
        Some(_) if out.is_dir() => Kind::Pngs,
        Some(e) => bail!("movie can't write .{e}: use --out DIR (PNG frames), F.gif or F.{}", VIDEO.join("|F.")),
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
    Pngs { dir: PathBuf },
    Gif { enc: image::codecs::gif::GifEncoder<std::io::BufWriter<std::fs::File>>, held: Option<(RgbaImage, u32)> },
    /// `out` is where ffmpeg writes the frames: the movie itself, or (with
    /// sound) a file the sound is muxed with into the movie.
    Video { out: PathBuf, child: Option<(Child, ChildStdin)> },
}

/// The file beside `out` that a step of making it goes to (`.<name>.<what>.<ext>`).
fn side_file(out: &Path, what: &str) -> PathBuf {
    let name = out.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = out.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
    out.with_file_name(format!(".{name}.{what}.{ext}"))
}

impl Sink {
    /// `sound`: the video's frames go to a side file, to be muxed with the sound.
    fn open(out: &Path, sound: bool) -> Result<Sink> {
        let kind = kind(out)?;
        if kind != Kind::Pngs
            && let Some(parent) = out.parent().filter(|p| !p.as_os_str().is_empty())
        {
            std::fs::create_dir_all(parent).with_context(|| format!("making {}", parent.display()))?;
        }
        Ok(match kind {
            Kind::Pngs => {
                std::fs::create_dir_all(out).with_context(|| format!("making {}", out.display()))?;
                // A shorter movie into the same folder shouldn't leave the old one's tail.
                for e in std::fs::read_dir(out)?.flatten() {
                    let name = e.file_name();
                    let name = name.to_string_lossy();
                    if (name.starts_with("frame-") && name.ends_with(".png")) || name == "audio.wav" {
                        std::fs::remove_file(e.path())?;
                    }
                }
                Sink::Pngs { dir: out.to_path_buf() }
            }
            Kind::Gif => {
                let f = std::fs::File::create(out).with_context(|| format!("writing {}", out.display()))?;
                let mut enc = image::codecs::gif::GifEncoder::new_with_speed(std::io::BufWriter::new(f), 10);
                enc.set_repeat(image::codecs::gif::Repeat::Infinite)?;
                Sink::Gif { enc, held: None }
            }
            Kind::Video => {
                match Command::new("ffmpeg").arg("-version").stdout(Stdio::null()).stderr(Stdio::null()).status() {
                    Ok(_) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        bail!("--out {} needs ffmpeg on the PATH; without it use --out DIR (PNG frames) or F.gif", out.display())
                    }
                    Err(e) => bail!("running ffmpeg: {e}"),
                }
                Sink::Video { out: if sound { side_file(out, "video") } else { out.to_path_buf() }, child: None }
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
                        .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgba"])
                        .args(["-s", &format!("{}x{}", img.width(), img.height()), "-framerate", &fps.to_string(), "-i", "-"])
                        // Most players want even sizes and 4:2:0.
                        .args(["-vf", "pad=ceil(iw/2)*2:ceil(ih/2)*2", "-pix_fmt", "yuv420p"])
                        .arg(&*out)
                        .stdin(Stdio::piped())
                        .spawn()
                        .context("starting ffmpeg")?;
                    let stdin = c.stdin.take().context("ffmpeg's input")?;
                    *child = Some((c, stdin));
                }
                let (_, stdin) = child.as_mut().unwrap();
                stdin.write_all(img.as_raw()).context("ffmpeg stopped taking frames")?;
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

/// The soundtrack as it is made: the offline mix from game time 0, written
/// as a 16-bit WAV from `--from` on.
struct Track {
    file: std::io::BufWriter<std::fs::File>,
    path: PathBuf,
    rate: u32,
    channels: u16,
    /// Frames pulled from the mixer so far, and the first one kept.
    pulled: u64,
    first: u64,
    /// Frames written to the file.
    written: u64,
    /// Whether any sample was not silent.
    heard: bool,
    buf: Vec<f32>,
}

/// The 44 bytes before a 16-bit PCM WAV's samples.
fn wav_header(rate: u32, channels: u16, frames: u64) -> [u8; 44] {
    let align = u32::from(channels) * 2;
    let data = (frames * u64::from(align)).min(u64::from(u32::MAX - 36)) as u32;
    let mut h = [0u8; 44];
    let parts: [&[u8]; 13] = [
        b"RIFF",
        &(36 + data).to_le_bytes(),
        b"WAVEfmt ",
        &16u32.to_le_bytes(),
        &1u16.to_le_bytes(), // PCM
        &channels.to_le_bytes(),
        &rate.to_le_bytes(),
        &(rate * align).to_le_bytes(),
        &(align as u16).to_le_bytes(),
        &16u16.to_le_bytes(),
        b"data",
        &data.to_le_bytes(),
        &[],
    ];
    let mut i = 0;
    for p in parts {
        h[i..i + p.len()].copy_from_slice(p);
        i += p.len();
    }
    h
}

impl Track {
    fn open(path: PathBuf, rate: u32, channels: u16, from: f64) -> Result<Track> {
        let f = std::fs::File::create(&path).with_context(|| format!("writing {}", path.display()))?;
        let mut file = std::io::BufWriter::new(f);
        file.write_all(&wav_header(rate, channels, 0))?;
        let first = (from * f64::from(rate)).round() as u64;
        Ok(Track { file, path, rate, channels, pulled: 0, first, written: 0, heard: false, buf: Vec::new() })
    }

    /// Mix up to game time `t`.
    fn pull_to(&mut self, audio: &mut Audio, t: f64) -> Result<()> {
        let target = (t * f64::from(self.rate)).round() as u64;
        if target <= self.pulled {
            return Ok(());
        }
        self.buf.clear();
        audio.pull((target - self.pulled) as usize, &mut self.buf);
        let ch = usize::from(self.channels);
        let skip = self.first.saturating_sub(self.pulled) as usize * ch;
        for &s in self.buf.iter().skip(skip) {
            self.heard |= s != 0.0;
            self.file.write_all(&((s * 32767.0).round() as i16).to_le_bytes())?;
        }
        self.written += (self.buf.len().saturating_sub(skip) / ch) as u64;
        self.pulled = target;
        Ok(())
    }

    /// End the file at game time `end` (the movie's end); false, with the
    /// file removed, when nothing was heard.
    fn finish(mut self, end: f64) -> Result<bool> {
        let frames = ((end * f64::from(self.rate)).round() as u64).saturating_sub(self.first);
        self.file.flush()?;
        let mut f = self.file.into_inner().map_err(|e| e.into_error())?;
        if !self.heard {
            drop(f);
            std::fs::remove_file(&self.path)?;
            return Ok(false);
        }
        let frames = frames.min(self.written);
        f.set_len(44 + frames * u64::from(self.channels) * 2)?;
        f.seek(SeekFrom::Start(0))?;
        f.write_all(&wav_header(self.rate, self.channels, frames))?;
        Ok(true)
    }
}

/// Mux the frames in `video` with the sound in `wav` into `out`, then remove both.
fn mux(video: &Path, wav: &Path, out: &Path) -> Result<()> {
    let st = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(video)
        .arg("-i")
        .arg(wav)
        .args(["-map", "0:v", "-map", "1:a", "-c:v", "copy", "-shortest"])
        .arg(out)
        .status()
        .context("starting ffmpeg")?;
    if !st.success() {
        bail!("ffmpeg failed adding the sound to {} ({st})", out.display());
    }
    std::fs::remove_file(video)?;
    std::fs::remove_file(wav)?;
    Ok(())
}

fn gif_frame<W: Write>(enc: &mut image::codecs::gif::GifEncoder<W>, img: RgbaImage, cs: u32) -> Result<()> {
    let delay = image::Delay::from_numer_denom_ms(cs * 10, 1);
    enc.encode_frame(image::Frame::from_parts(img, 0, 0, delay))?;
    Ok(())
}

/// Resize to `size` (the movie's first frame), for a resizable game whose
/// size changed since: sharp pixels when growing by a whole number,
/// smoothed otherwise.
fn fit(img: RgbaImage, size: (u32, u32)) -> RgbaImage {
    if img.dimensions() == size {
        return img;
    }
    let whole = size.0.is_multiple_of(img.width()) && size.1.is_multiple_of(img.height());
    let filter = if whole { image::imageops::FilterType::Nearest } else { image::imageops::FilterType::Triangle };
    image::imageops::resize(&img, size.0, size.1, filter)
}

/// Whether `ffmpeg` runs, for a video.
pub fn has_ffmpeg() -> bool {
    Command::new("ffmpeg").arg("-version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok()
}

/// Where a movie a game asked for goes: `path`, which the game knows as
/// `shown`. A video without ffmpeg becomes a folder of PNG frames (and
/// audio.wav) of that name, and one already there is never replaced (the
/// editor numbers its movies from 1 again each session): name-2.mp4, name-3.mp4, ...
pub fn free_place(mut path: PathBuf, shown: &str) -> (PathBuf, String) {
    let mut shown = shown.to_string();
    let video = path.extension().and_then(|e| e.to_str()).is_some_and(|e| !e.eq_ignore_ascii_case("gif"));
    if video && !has_ffmpeg() {
        let ext = path.extension().map_or(0, |e| e.len() + 1);
        shown.truncate(shown.len() - ext);
        path = path.with_extension("");
    }
    if path.exists() {
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
        let free = (2u32..).map(|n| path.with_file_name(format!("{stem}-{n}{ext}"))).find(|p| !p.exists()).expect("a free name");
        let folder = shown.rfind('/').map_or(0, |i| i + 1);
        shown.replace_range(folder.., &free.file_name().unwrap_or_default().to_string_lossy());
        path = free;
    }
    (path, shown)
}

/// Run `h` and write the movie to `out`.
/// `mute`: leave the sound out. `progress` hears the frames written and the updates run so far.
pub fn run(h: &mut Headless, out: &Path, opts: &Opts, has_input: bool, mute: bool, progress: &mut dyn FnMut(u64, u64)) -> Result<()> {
    let kind = kind(out)?;
    let gif = kind == Kind::Gif;
    let rate = h.game.config.tick_rate;
    let fps = opts.fps.unwrap_or(if rate == 0 { TURN_FPS } else if gif { GIF_FPS } else { rate as f64 });
    anyhow::ensure!(fps > 0.0 && fps.is_finite(), "--fps must be above 0");
    anyhow::ensure!(!gif || fps <= 50.0, "a GIF can't show more than 50 frames a second: use --fps 50 or less");
    let scale = opts.scale.unwrap_or(1.0);
    anyhow::ensure!(scale > 0.0 && scale.is_finite(), "--scale must be above 0");
    let from = opts.from.unwrap_or(0.0).max(0.0);
    let to = opts.to.unwrap_or(f64::INFINITY);
    anyhow::ensure!(to > from, "--to must be after --from");
    if !has_input && opts.to.is_none() {
        bail!("movie without --input needs --to SECONDS");
    }
    let sound = !gif && !mute;
    let mut sink = Sink::open(out, sound)?;
    let mut track = None;
    if sound {
        h.audio = Audio::offline(h.game.dir.join("assets"));
        if let Some((rate, channels)) = h.audio.format() {
            let path = if kind == Kind::Pngs { out.join("audio.wav") } else { side_file(out, "sound") };
            track = Some(Track::open(path.with_extension("wav"), rate, channels, from)?);
        }
    }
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
                // Drawn at the movie's size, as a window that big shows the
                // game: sharp text, lines and 3D, not a stretched picture.
                let raw = h.render_scaled(scale)?;
                let s = *size.get_or_insert_with(|| raw.dimensions());
                img = Some(fit(raw, s));
            }
            sink.frame(k, img.as_ref().unwrap(), fps)?;
            k += 1;
            progress(k, h.game.tick);
        }
        if time >= to || (opts.to.is_none() && h.left() == 0) {
            break;
        }
        let rate = h.game.config.tick_rate;
        let dt = if rate == 0 { 1.0 / fps } else { 1.0 / rate as f64 };
        // The sound up to the next update, whose sounds start then, as its frame shows.
        if let Some(t) = &mut track {
            t.pull_to(&mut h.audio, time + dt)?;
        }
        if !h.step() {
            break;
        }
        time += dt;
        if k == 0 {
            progress(0, h.game.tick);
        }
    }
    let end = k as f64 / fps + from;
    let video = match &sink {
        Sink::Video { out, .. } => Some(out.clone()),
        _ => None,
    };
    sink.finish()?;
    let mut heard = false;
    let mut wav = None;
    if let Some(mut t) = track {
        t.pull_to(&mut h.audio, end)?;
        let path = t.path.clone();
        heard = t.finish(end)?;
        wav = heard.then_some(path);
    }
    // The frames went to a side file: mux the sound in, or (none heard, or
    // no mixer at all) just move them into place.
    if let Some(video) = video.filter(|v| v != out && v.exists()) {
        match wav {
            Some(wav) => mux(&video, &wav, out)?,
            None => std::fs::rename(&video, out).with_context(|| format!("writing {}", out.display()))?,
        }
    }
    if let Some(e) = &h.game.error {
        eprintln!("{e}");
    }
    let (w, hh) = size.unwrap_or_default();
    println!(
        "saved {} ({k} frames, {w}x{hh}, {fps} fps, {:.2} s of game, {}, {} updates in {:.2?})",
        out.display(),
        k as f64 / fps,
        match (heard, kind) {
            (true, Kind::Pngs) => "sound in audio.wav",
            (true, _) => "with sound",
            (false, Kind::Gif) => "no sound in a GIF",
            (false, _) if mute => "muted",
            (false, _) => "no sound played",
        },
        h.game.tick,
        started.elapsed()
    );
    if k == 0 {
        bail!("no frames: the recording ends before --from");
    }
    if h.game.error.is_some() {
        bail!("the game stopped with the error above (tick {})", h.game.tick);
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
        assert!(kind(Path::new("a.png")).unwrap_err().to_string().contains("--out a"));
        assert!(kind(Path::new("a.bmp")).is_err());
    }

    #[test]
    fn a_movie_never_replaces_one() {
        let dir = std::env::temp_dir().join(format!("gay-movie-place-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let place = |shown: &str| free_place(dir.join("a.gif"), shown);
        assert_eq!(place("user://clips/a.gif"), (dir.join("a.gif"), "user://clips/a.gif".into()));
        std::fs::write(dir.join("a.gif"), "").unwrap();
        assert_eq!(place("user://clips/a.gif"), (dir.join("a-2.gif"), "user://clips/a-2.gif".into()));
        assert_eq!(place("a.gif").1, "a-2.gif");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn wav_header_reads_back() {
        let h = wav_header(48_000, 2, 10);
        assert_eq!(&h[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(h[4..8].try_into().unwrap()), 36 + 40);
        assert_eq!(u16::from_le_bytes(h[22..24].try_into().unwrap()), 2);
        assert_eq!(u32::from_le_bytes(h[24..28].try_into().unwrap()), 48_000);
        assert_eq!(u32::from_le_bytes(h[28..32].try_into().unwrap()), 192_000);
        assert_eq!(u32::from_le_bytes(h[40..44].try_into().unwrap()), 40);
    }

    #[cfg(feature = "audio")]
    #[test]
    fn track_keeps_from_from_and_ends_with_the_movie() {
        let dir = std::env::temp_dir().join(format!("gay-movie-track-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut a = Audio::offline(PathBuf::from("/nonexistent"));
        a.make(&serde_json::json!({"sound-make": "tone", "rate": 48000, "samples": vec![0.25; 48_000]}));
        let mut t = Track::open(dir.join("a.wav"), 48_000, 2, 0.5).unwrap();
        a.sound(&serde_json::json!({"sound": "tone"}));
        t.pull_to(&mut a, 0.75).unwrap();
        t.pull_to(&mut a, 2.0).unwrap();
        assert!(t.finish(1.5).unwrap());
        let bytes = std::fs::read(dir.join("a.wav")).unwrap();
        // 1.5 - 0.5 = 1 s kept: 48000 stereo 16-bit frames.
        assert_eq!(bytes.len(), 44 + 48_000 * 4);
        assert_eq!(i16::from_le_bytes([bytes[44], bytes[45]]), (0.25f32 * 32767.0).round() as i16);
        // Nothing heard: no file.
        let mut quiet = Audio::offline(PathBuf::from("/nonexistent"));
        let t = Track::open(dir.join("b.wav"), 48_000, 2, 0.0);
        let mut t = t.unwrap();
        t.pull_to(&mut quiet, 1.0).unwrap();
        assert!(!t.finish(1.0).unwrap());
        assert!(!dir.join("b.wav").exists());
        std::fs::remove_dir_all(&dir).unwrap();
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
