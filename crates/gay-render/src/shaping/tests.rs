use super::*;

fn font(path: &str) -> Arc<Face> {
    let bytes = std::fs::read(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join(path)).unwrap();
    register(bytes).unwrap()
}

fn outfit() -> Arc<Face> {
    font("examples/games/typeset/assets/outfit.ttf")
}

fn shaped(f: &Face, text: &str, features: &[&str]) -> Shaped {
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
    let s = shape_line(&[&*f, &*cjk], "a\u{4E00}\u{4E01}b", &[]).unwrap();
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
    assert_eq!((paras.len(), paras[0].clone()), (1, 0..9));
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

/// Registering is by content: the same bytes are the same face, other bytes
/// another, and a stack of ids finds its faces.
#[test]
fn registering_is_by_content() {
    let (a, again, b) = (outfit(), outfit(), font("tests/fonts/cjk-test.ttf"));
    assert!(Arc::ptr_eq(&a, &again) && a.id() == again.id());
    assert_ne!(a.id(), b.id());
    assert_eq!(a.id().len(), 16);
    let stack = stack_of(&[a.id(), b.id()]).unwrap();
    assert_eq!(stack.len(), 2);
    assert!(stack_of(&[a.id(), "0000000000000000".to_string()]).is_none());
    assert!(register(vec![1, 2, 3]).is_err());
    // The stack decides what is shaped: with the cjk face behind it, U+4E01 is its own.
    let refs: Vec<&Face> = stack.iter().map(|f| &**f).collect();
    assert_eq!(advances(&refs, "a\u{4E01}\nAV", &[]).unwrap().len(), 5);
    assert_eq!(advances(&refs, "\u{4E01}", &[]).unwrap(), [0.8]);
    assert_eq!(advances(&refs[..1], "\u{4E01}", &[]).unwrap(), [1.0]);
}

/// The cache gives the same line back, for the same stack and features only.
#[test]
fn lines_are_cached() {
    let f = outfit();
    let a = shape_cached(&[&*f], "AV To", &[]).unwrap();
    assert!(Arc::ptr_eq(&a, &shape_cached(&[&*f], "AV To", &[]).unwrap()));
    let off = shape_cached(&[&*f], "AV To", &parse_features(&["-kern"]).unwrap()).unwrap();
    assert!(!Arc::ptr_eq(&a, &off) && off.width > a.width);
    assert_eq!(a.width, shape_line(&[&*f], "AV To", &[]).unwrap().width);
}

/// Carets: left to right they are the running advances; a ligature's two
/// characters split its box; marks sit at the cluster's edge.
#[test]
fn carets_follow_the_boxes() {
    let f = outfit();
    let s = shaped(&f, "Hello", &[]);
    let c = s.carets();
    assert_eq!(c.len(), 6);
    let mut run = 0.0;
    for (i, a) in s.advances.iter().enumerate() {
        assert_eq!(c[i], run);
        run += a;
    }
    assert_eq!(c[5], s.width);
    let fi = shaped(&f, "fi", &[]).carets();
    assert!(fi[1] > 0.0 && (fi[1] - fi[2] / 2.0).abs() < 1e-9, "{fi:?}");
    assert_eq!(shaped(&f, "", &[]).carets(), [0.0]);
    // A cell takes its box.
    assert_eq!(shaped(&f, "\u{4E2D}\u{4E2D}", &[]).carets(), [0.0, 1.0, 2.0]);
    // Characters of a right-to-left run have their carets at their right edge,
    // and the run is laid out right to left: the first character is the rightmost.
    let r = shaped(&f, "\u{5D0}\u{5D1}\u{5D2}", &[]);
    assert!(r.rtl.iter().all(|&x| x));
    let rc = r.carets();
    assert!(rc[0] > rc[1] && rc[1] > rc[2] && rc[2] > rc[3], "{rc:?}");
    assert_eq!((rc[0], rc[3]), (r.width, 0.0));
}
