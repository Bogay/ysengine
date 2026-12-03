//! The installed CJK font the desktop draws missing CJK characters with
//! (the `font-fallback` effect; the editor turns it on). The browser uses its
//! own fonts instead (web/fallback-font.js).
//!
//! Han characters look different in Chinese (simplified and traditional),
//! Japanese and Korean, so the effect names which of those to prefer, or
//! "auto" for the player's language.

use crate::fonts;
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

    /// Fonts Windows and macOS ship for the style, best first: (path, face).
    fn known(self) -> &'static [(&'static str, u32)] {
        match self {
            Style::Hans => &[
                ("C:\\Windows\\Fonts\\msyh.ttc", 0),
                ("C:\\Windows\\Fonts\\simsun.ttc", 0),
                ("/System/Library/Fonts/PingFang.ttc", 0),
                ("/System/Library/Fonts/Hiragino Sans GB.ttc", 0),
                ("/System/Library/Fonts/STHeiti Medium.ttc", 0),
            ],
            Style::Hant => &[
                ("C:\\Windows\\Fonts\\msjh.ttc", 0),
                ("C:\\Windows\\Fonts\\mingliu.ttc", 0),
                ("/System/Library/Fonts/PingFang.ttc", 1),
                ("/System/Library/Fonts/STHeiti Medium.ttc", 0),
            ],
            Style::Ja => &[
                ("C:\\Windows\\Fonts\\YuGothM.ttc", 0),
                ("C:\\Windows\\Fonts\\meiryo.ttc", 0),
                ("C:\\Windows\\Fonts\\msgothic.ttc", 0),
                ("/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc", 0),
                ("/System/Library/Fonts/Hiragino Sans GB.ttc", 0),
            ],
            Style::Ko => &[
                ("C:\\Windows\\Fonts\\malgun.ttf", 0),
                ("C:\\Windows\\Fonts\\gulim.ttc", 0),
                ("/System/Library/Fonts/AppleSDGothicNeo.ttc", 0),
            ],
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
        for (path, index) in fontconfig(s).into_iter().chain(s.known().iter().map(|(p, i)| (PathBuf::from(p), *i))) {
            if let Some(f) = load(&path, index)
                && fonts::has(&f, s.probe())
            {
                return Some((f, path));
            }
        }
    }
    None
}

fn load(path: &Path, index: u32) -> Option<FontArc> {
    let bytes = std::fs::read(path).ok()?;
    crate::load::load::<crate::load_media::FontFace>((bytes, index)).ok().map(|f| f.0)
}

/// fontconfig's best sans-serif font for the style (Linux and the BSDs),
/// when `fc-match` is installed.
fn fontconfig(style: Style) -> Option<(PathBuf, u32)> {
    if cfg!(any(windows, target_os = "macos")) {
        return None;
    }
    let pattern = format!("sans-serif:lang={}", style.fc_lang());
    let out = std::process::Command::new("fc-match").args(["-f", "%{file}|%{index}", &pattern]).output().ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    let (file, index) = text.trim().rsplit_once('|')?;
    Some((PathBuf::from(file), index.parse().unwrap_or(0)))
}

/// Apply a `font-fallback` effect's value to `gpu`. The same value again
/// does nothing; a system with no CJK font says so once and draws the
/// missing glyph.
pub fn apply(gpu: &mut crate::gpu::Gpu, v: &Value) {
    let locales: Vec<String> = crate::game::player_locales().into_iter().chain(crate::game::system_locales()).collect();
    let style = match parse(v, &locales) {
        Ok(s) => s,
        Err(m) => return eprintln!("{m}"),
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
            eprintln!("font-fallback: no CJK font is installed (for {s:?}); install one (Noto Sans CJK, say) to see CJK text");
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

    /// The container has WenQuanYi Zen Hei (CLAUDE.md); a machine with no
    /// CJK font at all skips this.
    #[test]
    fn finds_an_installed_font() {
        let Some((f, path)) = find(Style::Ja) else {
            eprintln!("no CJK font installed; skipped");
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
