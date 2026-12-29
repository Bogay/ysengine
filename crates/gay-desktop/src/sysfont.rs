//! The installed CJK font the desktop draws missing CJK characters with
//! (the `font-fallback` effect; the editor turns it on). The browser uses its
//! own fonts instead (web/fallback-font.js).
//!
//! Han characters look different in Chinese (simplified and traditional),
//! Japanese and Korean, so the effect names which of those to prefer, or
//! "auto" for the player's language.

use crate::fonts;
use crate::load_media::Face;
use ab_glyph::FontArc;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Which CJK style a fallback font is picked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Hans,
    Hant,
    Ja,
    Ko,
}

impl Style {
    /// The style for a BCP 47 language ("ja-JP", "zh-TW", "zh-Hant"), if
    /// it is a CJK one.
    pub fn of_locale(code: &str) -> Option<Style> {
        let lower = code.to_ascii_lowercase().replace('_', "-");
        let mut parts = lower.split('-');
        match parts.next()? {
            "ja" => Some(Style::Ja),
            "ko" => Some(Style::Ko),
            "zh" | "yue" => {
                let rest: Vec<&str> = parts.collect();
                let hant = rest.iter().any(|p| matches!(*p, "hant" | "tw" | "hk" | "mo"));
                Some(if hant { Style::Hant } else { Style::Hans })
            }
            _ => None,
        }
    }

    /// fontconfig's language for the style.
    fn fc_lang(self) -> &'static str {
        match self {
            Style::Hans => "zh-cn",
            Style::Hant => "zh-tw",
            Style::Ja => "ja",
            Style::Ko => "ko",
        }
    }

    /// A character any font for the style has.
    fn probe(self) -> char {
        match self {
            Style::Hans | Style::Hant => '中',
            Style::Ja => 'あ',
            Style::Ko => '한',
        }
    }

    /// Fonts Windows and macOS ship for the style, best first: where, the
    /// file, and the family of the face to use in a collection ("" for the
    /// first face).
    fn known(self) -> &'static [(Dir, &'static str, &'static str)] {
        use Dir::{Mac, Win};
        match self {
            Style::Hans => &[
                (Win, "msyh.ttc", "Microsoft YaHei"),
                (Win, "simsun.ttc", "SimSun"),
                (Mac, "PingFang.ttc", "PingFang SC"),
                (Mac, "Hiragino Sans GB.ttc", ""),
                (Mac, "STHeiti Medium.ttc", ""),
            ],
            Style::Hant => &[
                (Win, "msjh.ttc", "Microsoft JhengHei"),
                (Win, "mingliu.ttc", "MingLiU"),
                (Mac, "PingFang.ttc", "PingFang TC"),
                (Mac, "STHeiti Medium.ttc", ""),
            ],
            Style::Ja => &[
                (Win, "YuGothM.ttc", "Yu Gothic"),
                (Win, "meiryo.ttc", "Meiryo"),
                (Win, "msgothic.ttc", "MS Gothic"),
                (Mac, "ヒラギノ角ゴシック W3.ttc", ""),
                (Mac, "Hiragino Sans GB.ttc", ""),
            ],
            Style::Ko => &[
                (Win, "malgun.ttf", ""),
                (Win, "gulim.ttc", "Gulim"),
                (Mac, "AppleSDGothicNeo.ttc", "Apple SD Gothic Neo"),
            ],
        }
    }
}

/// Where a known font lives.
#[derive(Clone, Copy)]
enum Dir {
    /// Windows' Fonts folder, under %SystemRoot% (not always C:\Windows).
    Win,
    /// macOS's /System/Library/Fonts.
    Mac,
}

impl Dir {
    fn path(self, file: &str) -> PathBuf {
        match self {
            Dir::Win => {
                let root = std::env::var_os("SystemRoot").or_else(|| std::env::var_os("WINDIR")).unwrap_or_else(|| "C:\\Windows".into());
                PathBuf::from(root).join("Fonts").join(file)
            }
            Dir::Mac => Path::new("/System/Library/Fonts").join(file),
        }
    }
}

/// What a `font-fallback` effect asks for: None turns the fallback off.
/// `"auto"` (or `true`) prefers the player's language, else simplified Chinese.
pub fn parse(v: &Value, locales: &[String]) -> Result<Option<Style>, String> {
    let auto = || locales.iter().find_map(|l| Style::of_locale(l)).unwrap_or(Style::Hans);
    match v {
        Value::Null | Value::Bool(false) => Ok(None),
        Value::Bool(true) => Ok(Some(auto())),
        Value::String(s) => match s.as_str() {
            "off" => Ok(None),
            "auto" => Ok(Some(auto())),
            "zh-hans" => Ok(Some(Style::Hans)),
            "zh-hant" => Ok(Some(Style::Hant)),
            "ja" => Ok(Some(Style::Ja)),
            "ko" => Ok(Some(Style::Ko)),
            _ => Err(format!("font-fallback wants auto, zh-hans, zh-hant, ja, ko or off, not {v}")),
        },
        _ => Err(format!("font-fallback wants auto, zh-hans, zh-hant, ja, ko or off, not {v}")),
    }
}

/// The installed font for `style`, and where it came from; None when the
/// system has no CJK font (a bare Linux install).
pub fn find(style: Style) -> Option<(FontArc, PathBuf)> {
    // Every style's fonts, the asked one first: a Japanese font beats tofu
    // for Chinese text.
    let order = [style, Style::Hans, Style::Ja, Style::Hant, Style::Ko];
    for s in order {
        let fc = fontconfig(s).into_iter().map(|(path, i)| (path, Face::Index(i)));
        let known = s.known().iter().map(|&(dir, file, family)| (dir.path(file), if family.is_empty() { Face::Index(0) } else { Face::Family(family) }));
        for (path, face) in fc.chain(known) {
            if let Some(f) = load(&path, face)
                && fonts::has(&f, s.probe())
            {
                return Some((f, path));
            }
        }
    }
    None
}

fn load(path: &Path, face: Face) -> Option<FontArc> {
    let bytes = std::fs::read(path).ok()?;
    crate::load::load::<crate::load_media::FontFace>((bytes, face)).ok().map(|f| f.0)
}

/// fontconfig's sans-serif fonts that have the style's characters, best first
/// (Linux and the BSDs); none without `fc-match`. The best font for the
/// language alone may lack them: where the system names a Latin font for
/// sans-serif, that comes first for every language.
fn fontconfig(style: Style) -> Vec<(PathBuf, u32)> {
    if cfg!(any(windows, target_os = "macos")) {
        return Vec::new();
    }
    let pattern = format!("sans-serif:lang={}", style.fc_lang());
    let out = std::process::Command::new("fc-match").args(["-s", "-f", "%{file}|%{index}|%{charset}\\n", &pattern]).output();
    out.map(|o| with_char(&String::from_utf8_lossy(&o.stdout), style.probe())).unwrap_or_default()
}

/// The fonts of `fc-match`'s lines `file|index|charset` that have `c`. A
/// charset is characters and ranges of them in hexadecimal: `20-7e a0 4e00-9fa5`. The index is the
/// face's in the low 16 bits; above them, a variable font's has the number of a named instance.
fn with_char(list: &str, c: char) -> Vec<(PathBuf, u32)> {
    let hex = |s: &str| u32::from_str_radix(s, 16).ok();
    let has = |part: &str| {
        let (from, to) = part.split_once('-').unwrap_or((part, part));
        hex(from).zip(hex(to)).is_some_and(|(from, to)| (from..=to).contains(&(c as u32)))
    };
    let font = |line: &str| {
        let (rest, chars) = line.rsplit_once('|')?;
        let (file, index) = rest.rsplit_once('|')?;
        chars.split_whitespace().any(has).then(|| (PathBuf::from(file), index.parse().map_or(0, |i: u32| i & 0xffff)))
    };
    list.lines().filter_map(font).collect()
}

/// Apply a `font-fallback` effect's value to `gpu`. The same value again
/// does nothing; a system with no CJK font says so once and draws the
/// missing glyph.
pub fn apply(gpu: &mut crate::gpu::Gpu, v: &Value) {
    let locales: Vec<String> = crate::game::player_locales().into_iter().chain(crate::game::system_locales()).collect();
    let style = match parse(v, &locales) {
        Ok(s) => s,
        Err(m) => return gay_formats::note!("{m}"),
    };
    let key = format!("{style:?}");
    if gpu.font_fallback_key == key {
        return;
    }
    gpu.font_fallback_key = key;
    match style.map(|s| (s, find(s))) {
        None => gpu.set_font_fallback(None),
        Some((_, Some((font, _)))) => gpu.set_font_fallback(Some(fallback(font))),
        Some((s, None)) => {
            gay_formats::note!("font-fallback: no CJK font is installed (for {s:?}); install one (Noto Sans CJK, say) to see CJK text");
            gpu.set_font_fallback(None);
        }
    }
}

/// A fallback for `Gpu::set_font_fallback` that draws with `font`.
pub fn fallback(font: FontArc) -> crate::gpu::FontFallback {
    Box::new(move |c, em_px| fonts::rasterize_in_cell(&font, c, em_px, fonts::cell_advance(c)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn styles_from_locales() {
        assert_eq!(Style::of_locale("ja-JP"), Some(Style::Ja));
        assert_eq!(Style::of_locale("ko"), Some(Style::Ko));
        assert_eq!(Style::of_locale("zh-TW"), Some(Style::Hant));
        assert_eq!(Style::of_locale("zh-Hant-HK"), Some(Style::Hant));
        assert_eq!(Style::of_locale("zh_CN"), Some(Style::Hans));
        assert_eq!(Style::of_locale("zh"), Some(Style::Hans));
        assert_eq!(Style::of_locale("en-US"), None);
    }

    #[test]
    fn parses_the_effect() {
        let en = vec!["en-US".to_string(), "ja".to_string()];
        assert_eq!(parse(&json!("auto"), &en), Ok(Some(Style::Ja)));
        assert_eq!(parse(&json!(true), &[]), Ok(Some(Style::Hans)));
        assert_eq!(parse(&json!("ko"), &en), Ok(Some(Style::Ko)));
        assert_eq!(parse(&json!("zh-hant"), &en), Ok(Some(Style::Hant)));
        assert_eq!(parse(&json!("off"), &en), Ok(None));
        assert_eq!(parse(&json!(false), &en), Ok(None));
        assert!(parse(&json!("fr"), &en).is_err());
        assert!(parse(&json!(3), &en).is_err());
    }

    #[test]
    fn passes_over_fonts_without_the_characters() {
        // As on a system whose sans-serif is a Latin font.
        let list = "/f/LiberationSans-Regular.ttf|0|20-7e a0-17f\n/f/NotoSansCJK-VF.otf.ttc|262146|20-7e 4e00-9fff ac00-d7a3\n/f/One.otf|0|4e2d\nnonsense\n";
        let noto = (PathBuf::from("/f/NotoSansCJK-VF.otf.ttc"), 2);
        assert_eq!(with_char(list, '中'), [noto.clone(), (PathBuf::from("/f/One.otf"), 0)]);
        assert_eq!(with_char(list, '한'), [noto]);
        assert!(with_char(list, 'あ').is_empty());
    }

    /// A collection's face by family: WenQuanYi Zen Hei's second face is
    /// "WenQuanYi Zen Hei Mono", whose Latin letters are all half an em
    /// (the container has it; skipped without).
    #[test]
    fn picks_a_face_by_family() {
        let path = Path::new("/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc");
        let Ok(bytes) = std::fs::read(path) else {
            gay_test_skip::skip("cjk-font", "no WenQuanYi Zen Hei (fonts-wqy-zenhei)");
            return;
        };
        let widths = |face| {
            let f = crate::load::load::<crate::load_media::FontFace>((bytes.clone(), face)).ok().unwrap().0;
            "iMW".chars().map(|c| fonts::advance(&f, c)).collect::<Vec<_>>()
        };
        let (first, mono) = (widths(Face::Index(0)), widths(Face::Index(1)));
        assert_ne!(first, mono);
        assert_eq!(widths(Face::Family("WenQuanYi Zen Hei Mono")), mono);
        // Exact before prefix; a prefix; no match is face 0.
        assert_eq!(widths(Face::Family("WenQuanYi Zen Hei")), first);
        assert_eq!(widths(Face::Family("WenQuanYi Zen Hei M")), mono);
        assert_eq!(widths(Face::Family("Nope")), first);
    }

    /// The container has WenQuanYi Zen Hei (CLAUDE.md); a machine with no
    /// CJK font at all skips this.
    #[test]
    fn finds_an_installed_font() {
        let Some((f, path)) = find(Style::Ja) else {
            gay_test_skip::skip("cjk-font", "no CJK font installed (fonts-wqy-zenhei)");
            return;
        };
        assert!(fonts::has(&f, '中'), "{}", path.display());
        let mut fb = fallback(f);
        let r = fb('中', 32.0).expect("a raster");
        assert!(r.w > 10 && r.h > 10);
        // Latin isn't the fallback's to draw.
        assert!(fb('a', 32.0).is_none());
    }
}
