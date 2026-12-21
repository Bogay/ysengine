use super::*;

fn font(path: &str) -> Font {
    let bytes = std::fs::read(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join(path)).unwrap();
    crate::load::load::<crate::load_media::ShapeFont>(bytes).unwrap().0
}

fn outfit() -> Font {
    font("examples/games/typeset/assets/outfit.ttf")
}

fn shaped(f: &Font, text: &str, features: &[&str]) -> Shaped {
    shape_line(&[f], text, &parse_features(features).unwrap()).unwrap()
}

/// outfit has kern pairs: "AV" is narrower than A and V on their own.
#[test]
fn kerning_narrows_pairs() {
    let f = outfit();
    let (a, v, av) = (shaped(&f, "A", &[]).width, shaped(&f, "V", &[]).width, shaped(&f, "AV", &[]));
    assert!(av.width < a + v - 0.05, "{} vs {}", av.width, a + v);
    // The kern goes to the first character: V keeps its own advance.
    assert!((av.advances[1] - v).abs() < 1e-9 && av.advances[0] < a);
    // "-kern" turns it off.
    assert!((shaped(&f, "AV", &["-kern"]).width - (a + v)).abs() < 1e-9);
    assert_eq!(shaped(&f, "AV", &["kern"]).width, av.width);
}

/// outfit has an "fi" ligature: one glyph, whose width sits on the "f".
#[test]
fn ligatures_follow_features() {
    let f = outfit();
    let on = shaped(&f, "fi", &[]);
    assert_eq!((on.glyphs.len(), on.advances[1]), (1, 0.0));
    let off = shaped(&f, "fi", &["-liga"]);
    assert_eq!(off.glyphs.len(), 2);
    assert!(off.advances[1] > 0.0 && off.width > on.width);
    assert_eq!(shaped(&f, "fi", &["liga"]).glyphs.len(), 1);
    assert_ne!(on.glyphs[0].key, off.glyphs[0].key);
}

#[test]
fn bad_features_are_errors() {
    assert!(parse_features(&["liga", "-kern", "ss01", "salt=2"]).is_ok());
    assert!(parse_features(&["not a feature!"]).unwrap_err().contains("bad OpenType feature"));
    assert!(parse_features(&["kern[2:4]"]).unwrap_err().contains("ranges"));
}

/// The line's width is its advances added in order, the last pen position
/// is that width, and every glyph lies inside the line.
#[test]
fn width_is_the_sum_of_advances() {
    let f = outfit();
    for t in ["", "Hello, World", "AVAVA To fi ffi", "a\u{301}bc", "abc אבג def"] {
        let s = shaped(&f, t, &[]);
        assert_eq!(s.advances.len(), t.chars().count());
        assert_eq!(s.width, s.advances.iter().fold(0.0, |w, a| w + a));
        assert!(s.glyphs.iter().all(|g| g.x >= -0.5 && g.x <= s.width + 0.5), "{t}");
        assert!(s.width >= 0.0 && !s.width.is_sign_negative());
    }
}

/// A CJK character no font has takes its cell, as a character drawn alone.
#[test]
fn cells_for_cjk_the_font_lacks() {
    let f = outfit();
    let s = shaped(&f, "a中b", &[]);
    assert_eq!(s.advances[1], 1.0);
    assert!(matches!(s.glyphs[1].key, GlyphKey::Char('中')));
    assert!((s.glyphs[2].x - (s.advances[0] + 1.0)).abs() < 1e-9);
}

/// A fallback font draws what the first font lacks, with its own advances.
#[test]
fn fallback_fonts_fill_in() {
    let (f, cjk) = (outfit(), font("tests/fonts/cjk-test.ttf"));
    let s = shape_line(&[&f, &cjk], "a\u{4E00}\u{4E01}b", &[]).unwrap();
    // cjk-test: U+4E00 is 1 em wide, U+4E01 0.8 em.
    assert_eq!(&s.advances[1..3], &[1.0, 0.8]);
    assert!(matches!(s.glyphs[1].key, GlyphKey::Id { font: 1, .. }));
    assert!(matches!(s.glyphs[0].key, GlyphKey::Id { font: 0, .. }));
    // Without it they are cells.
    assert_eq!(shaped(&f, "\u{4E00}", &[]).advances, [1.0]);
}

/// Right-to-left text is levelled by unicode-bidi and its runs ordered
/// visually. (No font in the repo has Hebrew or Arabic glyphs, so what is
/// checked is the order of the runs, not the shapes.)
#[test]
fn right_to_left_runs_reorder() {
    let chars: Vec<char> = "ab אבג cd".chars().collect();
    let (levels, paras) = bidi_levels("ab אבג cd", &chars);
    assert_eq!(levels, [0, 0, 0, 1, 1, 1, 0, 0, 0]);
    assert_eq!(paras, [0..9]);
    // Runs at levels [0, 1, 0] stay in place, [1, 2, 1] reverse as a whole
    // and the inner one turns back, [0, 1, 1, 0] reverses the middle.
    assert_eq!(visual_order(&[0, 1, 0]), [0, 1, 2]);
    assert_eq!(visual_order(&[1, 2, 1]), [2, 1, 0]);
    assert_eq!(visual_order(&[0, 1, 1, 0]), [0, 2, 1, 3]);
    assert_eq!(visual_order(&[0, 0]), [0, 1]);
    // A right-to-left paragraph reads from its right edge.
    let (levels, _) = bidi_levels("אב cd", &"אב cd".chars().collect::<Vec<_>>());
    assert_eq!(levels, [1, 1, 1, 2, 2]);
    // Shaped, the Hebrew run lies right of "ab " and its two glyphs swap sides:
    // the first Hebrew letter is the right one.
    let f = outfit();
    let s = shaped(&f, "ab אב", &[]);
    assert_eq!(s.glyphs.len(), 5);
    assert!(s.glyphs.windows(2).all(|w| w[0].x <= w[1].x));
    // Hebrew and Latin in one line shape to the same width as in pieces.
    let parts = shaped(&f, "ab ", &[]).width + shaped(&f, "אב", &[]).width;
    assert!((s.width - parts).abs() < 1e-9);
}

/// The registry gives the prelude the same numbers as the direct call.
#[test]
fn registry_stacks_fonts_by_name() {
    let (f, cjk) = (outfit(), font("tests/fonts/cjk-test.ttf"));
    set_fonts([("outfit".to_string(), f.clone()), ("cjk".to_string(), cjk)], &Fallbacks::from([("outfit".to_string(), vec!["cjk".into(), "nope".into()])]));
    let got = with_stack("outfit", |s| advances(s, "a\u{4E00}\nAV", &[]).unwrap()).unwrap();
    assert_eq!(got.len(), 5);
    assert_eq!(got[1], 1.0);
    assert_eq!(got[2], 0.0, "a line break has no width");
    assert_eq!(&got[3..], &shaped(&f, "AV", &[]).advances[..]);
    assert!(with_stack("nope", |_| ()).is_none());
}
