//! The game's tests: packages and plugins, sources, config, input, effects.

use super::*;

#[test]
fn requires_loads_built_in_packages_among_the_sources() {
    let dir = gay_test_tmp::dir().join(format!("gay-builtins-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::create_dir_all(dir.join("plugins/grid")).unwrap();
    std::fs::write(dir.join("main.ys"), "!ys-0\ndefn config():\n  =>:: {requires: [physics, hex, grid]}\n").unwrap();
    std::fs::write(dir.join("src/10-game.ys"), "!ys-0\n").unwrap();
    std::fs::write(dir.join("plugins/grid/05-grid.ys"), "!ys-0\n").unwrap();
    let all: &[(&str, &str, &str)] = &[
        ("hex", "05-hex.ys", "!ys-0\ndefn hex-a(): 1\n"),
        ("hex", "plugin.yaml", "name: hex\nrequires: [axial]\n"),
        ("axial", "01-axial.ys", "!ys-0\n"),
        ("grid", "02-grid.ys", "!ys-0\n"),
        ("noise", "03-noise.ys", "!ys-0\n"),
    ];
    let (texts, packages) = game_texts_with(&crate::platform::Native, &dir, all).unwrap();
    let names: Vec<&str> = texts.iter().map(|(n, _)| n.as_str()).collect();
    // hex and the axial it requires; grid is the game's own plugin; noise isn't asked for.
    assert_eq!(packages, ["axial", "hex"]);
    // By file name, as src/ and plugins/ files already load.
    assert_eq!(names, ["plugins/axial/01-axial.ys", "plugins/grid/05-grid.ys", "plugins/hex/05-hex.ys", "src/10-game.ys", "main.ys"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A window applies init's mesh effects when it opens, before any update, so the first
/// frame finds the meshes (#551); the other init effects wait for the first update.
#[test]
fn init_meshes_come_out_for_the_window() {
    let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("examples/games/mesh-terrain");
    let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    game.init_late.push(json!({"volume": 0.5}));
    game.init_late.push(json!({"image-make": "a", "bytes": ""}));
    let made = game.take_init_meshes();
    assert_eq!(made.len(), 2, "{made:?}");
    assert_eq!((&made[0]["mesh-make"], &made[1]["image-make"]), (&json!("terrain"), &json!("a")));
    assert_eq!(game.init_late, [json!({"volume": 0.5})]);
    assert!(game.take_init_meshes().is_empty());
}

/// What init asks for is done as if the first update had asked, ahead of its own.
#[test]
fn every_effect_is_honoured_from_init() {
    let dir = gay_test_tmp::dir().join(format!("gay-init-fx-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = r#"!ys-0
defn config()::
  title: T
  tick-rate: 60
defn init(env):
  fx({"n" 0} {"window" "side" "size" [100 80]} {"title" "Hi"} {"tick-rate" 30} {"wake-in" 1} {"soudn" "x"})
defn update(s in):
  fx({"n" (s.n + 1)} {"cursor" false})
defn view(s): vector()
"#;
    std::fs::write(dir.join("main.ys"), src).unwrap();
    let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(game.config.tick_rate, 30);
    assert_eq!(game.init_wake, [json!({"wake-in": 1})]);
    let first = game.update(&json!({}));
    let rest = [json!({"window": "side", "size": [100, 80]}), json!({"title": "Hi"}), json!({"soudn": "x"}), json!({"cursor": false})];
    assert_eq!(first, rest);
    assert_eq!(game.update(&json!({})), [json!({"cursor": false})]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn plugins_that_reuse_a_name_are_warned_about_or_stopped() {
    let file = |names: &[&str]| gay_ys_host::FileDefs { defs: names.iter().map(|n| n.to_string()).collect(), ..Default::default() };
    let mut defs = HashMap::new();
    defs.insert("main.ys".to_string(), file(&["update", "clamp"]));
    defs.insert("src/10-a.ys".to_string(), file(&["trail-push"]));
    defs.insert("plugins/trail/05-trail.ys".to_string(), file(&["trail-push", "clamp", "view"]));
    defs.insert("plugins/zap/05-zap.ys".to_string(), file(&["trail-push", "zap-go"]));
    defs.insert("plugins/zap/06-more.ys".to_string(), file(&["zap-go"]));
    // A built-in plugin is checked as a plugin.
    defs.insert("plugins/hex/05-hex.ys".to_string(), file(&["hex-a"]));
    let prelude: std::collections::HashSet<String> = ["clamp".to_string()].into();
    let (w, e) = plugin_clashes(&prelude, &defs);
    assert_eq!(w.len(), 2, "{w:#?}");
    assert!(w[0].contains("plugins/trail/05-trail.ys defines clamp, which the prelude has too"), "{}", w[0]);
    assert!(w[1].contains("defines view, the game's own hook"), "{}", w[1]);
    let e = e.unwrap_or_default();
    assert!(e.contains("plugins/zap/05-zap.ys and plugins/trail/05-trail.ys both define trail-push") && e.contains("(trail/..., zap/...)"), "{e}");
    // The real prelude's names, as the compiler finds them.
    assert!(prelude_defs().contains("clamp"));
    let compiled = gay_ys_host::inspect_defs(&format!("!ys-0\n{PRELUDE}=>: nil\n")).unwrap().defs;
    let odd: Vec<&String> = compiled.symmetric_difference(prelude_defs()).collect();
    assert!(odd.is_empty(), "{odd:?}");
}

#[test]
fn particle_warnings_leave_the_registry() {
    let mut r = json!({"fire": {"spawn": [], "warnings": ["warning: unknown key \"glow\""]}, "bad": {"error": "x"}});
    print_particle_warnings(&mut r);
    assert_eq!(r, json!({"fire": {"spawn": []}, "bad": {"error": "x"}}));
}

#[test]
fn header_and_lines() {
    assert_eq!(strip_header("!ys-0\na: 1\n"), "a: 1\n");
    assert_eq!(strip_header("a: 1\n"), "a: 1\n");
    let off = 10;
    assert_eq!(fix_lines("error at L15.C3-L17.C1", off), "main.ys: error at L6.C3-L8.C1");
}

/// The engine hands the prelude the metrics of examples/games/typeset's font, and
/// text-width agrees with the advances the renderer uses.
#[test]
fn font_metrics_reach_text_width() {
    let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("examples/games/typeset");
    let game = Game::open(&dir, 1, Saves::default()).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    let got = game.ys.eval("!ys-0\n=>: text-width(\"Typeset\" {\"font\" \"outfit\" \"size\" 40})\n").unwrap();
    let font = crate::fonts::load_with(&dir.join("assets/outfit.ttf"), |p| std::fs::read(p)).unwrap();
    let plain: f32 = "Typeset".chars().map(|c| crate::fonts::advance(&font, c) * 40.0).sum();
    // Shaped as the renderer draws it: kerned, so a little narrower than
    // the characters' own advances added up (the "Ty" pair).
    let shaper = crate::fonts::load_shaper_with(&dir.join("assets/outfit.ttf"), |p| std::fs::read(p)).unwrap();
    let want = gay_render::shaping::shape_line(&[&*shaper], "Typeset", &[]).unwrap().width * 40.0;
    assert!((got.as_f64().unwrap() - want).abs() < 1e-9, "{got} vs {want}");
    assert!(want < plain as f64 - 0.5, "kerning narrows Typeset: {want} vs {plain}");
    // Reset what this test defined, for tests that run after it.
    game.ys.eval("!ys-0\nengine-fonts =:: {}\n=>: nil\n").unwrap();
}

/// text-width and text-wrap shape the text as the renderer does: kerned,
/// with ligatures, and with `features` to change that. A paragraph wraps by
/// the shaped widths, and a line wrapped at its own text-width stays whole.
#[test]
fn shaped_text_measures_and_wraps() {
    let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("examples/games/typeset");
    let game = Game::open(&dir, 1, Saves::default()).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    let num = |src: &str| game.ys.eval(&format!("!ys-0\n=>: {src}\n")).unwrap().as_f64().unwrap();
    let shaper = crate::fonts::load_shaper_with(&dir.join("assets/outfit.ttf"), |p| std::fs::read(p)).unwrap();
    let em = |t: &str, f: &[&str]| gay_render::shaping::shape_line(&[&*shaper], t, &gay_render::shaping::parse_features(f).unwrap()).unwrap().width;
    let w = |t: &str, f: &str| num(&format!("text-width(\"{t}\" {{\"font\" \"outfit\" \"size\" 20 \"features\" [{f}]}})"));
    // The same numbers as shaping directly, kerning and ligatures on or off.
    assert_eq!(w("AV To", ""), em("AV To", &[]) * 20.0);
    assert_eq!(w("AV To", "\"-kern\""), em("AV To", &["-kern"]) * 20.0);
    assert!(w("AV To", "\"-kern\"") > w("AV To", "") + 1.0);
    assert_eq!(w("office", "\"-liga\" \"-clig\""), em("office", &["-liga", "-clig"]) * 20.0);
    assert!(w("office", "\"-liga\"") > w("office", ""));
    // Several lines: the widest.
    assert_eq!(w("AV\\nAV To", ""), em("AV To", &[]) * 20.0);
    // Wrapping: every wrapped line fits, and a line wrapped at its own width stays whole.
    let story = "Tomorrow we travel to Venice, where waves wash over Avalon Way; AVA Typewriter";
    let opts = "{\"font\" \"outfit\" \"size\" 18}";
    let wrapped = game.ys.eval(&format!("!ys-0\n=>: text-wrap(\"{story}\" 200 {opts})\n")).unwrap();
    let lines: Vec<&str> = wrapped.as_str().unwrap().split('\n').collect();
    assert!(lines.len() > 2, "{lines:?}");
    for l in &lines {
        assert!(em(l, &[]) * 18.0 <= 200.0 + 1e-6, "{l:?} is {}", em(l, &[]) * 18.0);
    }
    assert_eq!(lines.join(" "), story);
    let own = em(story, &[]) * 18.0;
    let whole = game.ys.eval(&format!("!ys-0\n=>: text-wrap(\"{story}\" {own} {opts})\n")).unwrap();
    assert_eq!(whole.as_str().unwrap(), story);
    // The drawn line is as wide as measured: text-width is shape_line's width.
    assert_eq!(num(&format!("text-width(\"{story}\" {opts})")), own);
    game.ys.eval("!ys-0\nengine-fonts =:: {}\n=>: nil\n").unwrap();
}

/// A game folder with one font, named `name`, copied from `font` (under the repo root).
fn font_game(tag: &str, name: &str, font: &str) -> std::path::PathBuf {
    let dir = gay_test_tmp::dir().join(format!("gay-shaping-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    std::fs::copy(root.join(font), dir.join(format!("assets/{name}.ttf"))).unwrap();
    std::fs::write(dir.join("main.ys"), "!ys-0\ndefn config(): hash-map(\"fonts\" [\"f\"])\ndefn init(env): 0\ndefn update(s in): s\ndefn view(s): vector()\n").unwrap();
    dir
}

/// Two games on one thread (the editor and a game it hosts) with the same
/// font name for different files each measure with their own: the fonts
/// travel in the metrics, not in a global per name.
#[test]
fn games_with_the_same_font_name_measure_their_own() {
    let a = font_game("a", "f", "examples/games/typeset/assets/outfit.ttf");
    let b = font_game("b", "f", "editor/assets/mono.ttf");
    let (ga, gb) = (Game::open(&a, 1, Saves::default()).unwrap(), Game::open(&b, 1, Saves::default()).unwrap());
    assert!(ga.error.is_none() && gb.error.is_none(), "{:?} {:?}", ga.error, gb.error);
    let w = |g: &Game| g.ys.eval("!ys-0\n=>: text-width(\"Typeset AV\" {\"font\" \"f\" \"size\" 20})\n").unwrap().as_f64().unwrap();
    let (wa, wb) = (w(&ga), w(&gb));
    // mono: ten characters, 0.6 em each; outfit is proportional and kerned.
    assert!((wb - 10.0 * 0.6 * 20.0).abs() < 1e-9, "{wb}");
    assert!((wa - wb).abs() > 1.0);
    // Opening the second changed nothing for the first, nor the first for the second.
    assert_eq!(w(&ga), wa);
    assert_eq!(w(&gb), wb);
    // The same font again is the same id, and wraps the same.
    let id = |g: &Game| g.ys.eval("!ys-0\n=>: get(get(engine-fonts \"f\") \"shaper\")\n").unwrap();
    let gc = Game::open(&font_game("c", "f", "examples/games/typeset/assets/outfit.ttf"), 1, Saves::default()).unwrap();
    assert_eq!(id(&ga), id(&gc));
    assert_ne!(id(&ga), id(&gb));
    for g in [&ga, &gb, &gc] {
        g.ys.eval("!ys-0\nengine-fonts =:: {}\n=>: nil\n").unwrap();
    }
}

/// The text fields' columns: left to right they are the running advances (as
/// before shaping), right-to-left text runs right to left, and a click lands
/// on the nearest column, in a ligature too.
#[test]
fn field_columns_follow_the_shaping() {
    let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("examples/games/typeset");
    let game = Game::open(&dir, 1, Saves::default()).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    let ev = |src: &str| game.ys.eval(&format!("!ys-0\n=>: {src}\n")).unwrap();
    let to = "{\"font\" \"outfit\" \"size\" 20 \"features\" [\"-liga\" \"-clig\"]}";
    // Left to right: each column is the sum of the advances before it.
    let xs = ev(&format!("ui-impl-fields-xs(\"Hello AV\" {to})"));
    let lxs = ev(&format!("ui-impl-fields-lxs(\"Hello AV\" {to})"));
    let nums = |v: &serde_json::Value| v.as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect::<Vec<_>>();
    assert_eq!(nums(&xs), nums(&lxs));
    assert_eq!(xs.as_array().unwrap().len(), 9);
    let total = ev(&format!("text-width(\"Hello AV\" {to})")).as_f64().unwrap();
    assert!((xs[8].as_f64().unwrap() - total).abs() < 1e-9);
    // Right to left: the first character is the rightmost, the columns descend.
    let rtl = ev(&format!("ui-impl-fields-xs(\"\u{5D0}\u{5D1}\u{5D2}\" {to})"));
    let r: Vec<f64> = rtl.as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
    assert!(r[0] > r[1] && r[1] > r[2] && r[2] > r[3] && r[3] == 0.0, "{r:?}");
    // A click picks the nearest column: near the right edge is before the first character.
    let at = |x: f64| ev(&format!("ui-impl-fields-col-at(\"\u{5D0}\u{5D1}\u{5D2}\" {to} {x})")).as_i64().unwrap();
    assert_eq!((at(r[0] + 1.0), at(r[1] + 0.1), at(r[3] - 1.0)), (0, 1, 3));
    // Left to right clicks as before: past the middle of a character is after it.
    let a = lxs[1].as_f64().unwrap();
    let c = |x: f64| ev(&format!("ui-impl-fields-col-at(\"Hello AV\" {to} {x})")).as_i64().unwrap();
    assert_eq!((c(-5.0), c(a / 2.0 - 0.01), c(a / 2.0 + 0.01), c(1e6)), (0, 0, 1, 8));
    // Fields turn ligatures off, so "fi" has a column between its letters; with
    // ligatures on (features []) the ligature's box is split and a click can still land there.
    let lig = "{\"font\" \"outfit\" \"size\" 20 \"features\" []}";
    let f = ev(&format!("ui-impl-fields-xs(\"fi\" {lig})"));
    let (m, e) = (f[1].as_f64().unwrap(), f[2].as_f64().unwrap());
    assert!(m > 0.0 && (m - e / 2.0).abs() < 1e-9, "{f}");
    assert_eq!(ev(&format!("ui-impl-fields-col-at(\"fi\" {lig} {})", m + 0.5)).as_i64(), Some(1));
    // The field's own options switch the ligatures off, on the measuring and the drawing.
    assert_eq!(ev("ui-impl-fields-opts({\"size\" 20}).features"), serde_json::json!(["-liga", "-clig", "-calt", "-dlig"]));
    assert_eq!(ev("ui-impl-fields-opts({\"features\" [\"liga\"]}).features"), serde_json::json!(["liga"]));
    assert_eq!(ev("get(ui-impl-text-opts(ui-new({}) ui-impl-fields-opts({\"size\" 20})) \"features\")"), serde_json::json!(["-liga", "-clig", "-calt", "-dlig"]));
    game.ys.eval("!ys-0\nengine-fonts =:: {}\n=>: nil\n").unwrap();
}

/// Rich text: a span with an effect is drawn a character at a time, so each
/// of its characters is as wide as that character alone; plain text keeps
/// its kerning.
#[test]
fn rich_effects_measure_characters_alone() {
    let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("examples/games/typeset");
    let game = Game::open(&dir, 1, Saves::default()).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    let ev = |src: &str| game.ys.eval(&format!("!ys-0\n=>: {src}\n")).unwrap();
    let o = "{\"font\" \"outfit\" \"size\" 20}";
    let ws = |markup: &str| ev(&format!("mapv(\\(get(_1 \"w\")) first(get(rich-layout(\"{markup}\" {o}) \"lines\")).units)"));
    let alone = |c: &str| ev(&format!("text-width(\"{c}\" {{\"font\" \"outfit\" \"size\" 20 \"features\" [\"-liga\" \"-clig\"]}})")).as_f64().unwrap();
    let fx = ws("[wave]AV[/wave]");
    assert_eq!(fx.as_array().unwrap().len(), 2);
    assert_eq!((fx[0].as_f64().unwrap(), fx[1].as_f64().unwrap()), (alone("A"), alone("V")));
    // Without the effect "AV" is one run, kerned: its width is the pair's.
    let plain = ws("AV");
    let sum: f64 = plain.as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).sum();
    assert!(sum < alone("A") + alone("V") - 0.5, "{sum}");
    game.ys.eval("!ys-0\nengine-fonts =:: {}\n=>: nil\n").unwrap();
}

/// A separator that isn't a space (tab) is drawn as a space and counts as one.
#[test]
fn wrap_counts_a_space_for_its_separator() {
    let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("examples/games/typeset");
    let game = Game::open(&dir, 1, Saves::default()).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    let ev = |src: &str| game.ys.eval(&format!("!ys-0\n=>: {src}\n")).unwrap();
    let o = "{\"font\" \"outfit\" \"size\" 20}";
    let w = ev(&format!("text-width(\"aa bb\" {o})")).as_f64().unwrap();
    // Tab, carriage return and form feed between the words: it still fits where "aa bb" does.
    for sep in ["\\t", "\\r", "\\f"] {
        let got = ev(&format!("text-wrap(str(\"aa\" \"{sep}\" \"bb\") {w} {o})"));
        assert_eq!(got.as_str(), Some("aa bb"), "{sep:?}");
        let narrow = ev(&format!("text-wrap(str(\"aa\" \"{sep}\" \"bb\") {} {o})", w - 0.01));
        assert_eq!(narrow.as_str(), Some("aa\nbb"), "{sep:?}");
    }
    game.ys.eval("!ys-0\nengine-fonts =:: {}\n=>: nil\n").unwrap();
}

/// A CJK character outfit lacks measures its cell (fonts::cell_advance),
/// and the prelude's table matches the engine's at every range edge.
#[test]
fn missing_cjk_measures_its_cell() {
    let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("examples/games/typeset");
    let game = Game::open(&dir, 1, Saves::default()).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    let font = crate::fonts::load_with(&dir.join("assets/outfit.ttf"), |p| std::fs::read(p)).unwrap();
    let w = |t: &str| game.ys.eval(&format!("!ys-0\n=>: text-width(\"{t}\" {{\"font\" \"outfit\" \"size\" 20}})\n")).unwrap().as_f64().unwrap();
    let a = crate::fonts::advance(&font, 'a') as f64 * 20.0;
    assert!((w("a主人公") - (a + 60.0)).abs() < 0.01, "{}", w("a主人公"));
    assert!((w("ｶﾅ") - 20.0).abs() < 0.01, "{}", w("ｶﾅ"));
    let edges = [
        0x1100, 0x115F, 0x2E80, 0x303E, 0x3041, 0x33FF, 0x3400, 0x4DBF, 0x4E00, 0x9FFF, 0xA960, 0xA97F, 0xAC00, 0xD7A3,
        0xF900, 0xFAFF, 0xFE10, 0xFE19, 0xFE30, 0xFE6F, 0xFF01, 0xFF60, 0xFF61, 0xFFDC, 0xFFE0, 0xFFE6, 0x20000, 0x2FFFD,
        0x30000, 0x3FFFD,
    ];
    let points: Vec<u32> = edges.iter().flat_map(|&e: &u32| [e - 1, e, e + 1]).collect();
    let list = points.iter().map(u32::to_string).collect::<Vec<_>>().join(" ");
    let got = game.ys.eval(&format!("!ys-0\n=>: mapv(text-impl-cell [{list}])\n")).unwrap();
    for (i, &n) in points.iter().enumerate() {
        let want = char::from_u32(n).and_then(crate::fonts::cell_advance).map(f64::from);
        assert_eq!(got[i].as_f64(), want, "U+{n:04X}");
    }
    game.ys.eval("!ys-0\nengine-fonts =:: {}\n=>: nil\n").unwrap();
}

/// A character a font lacks measures as in its first fallback font that
/// has it (config `fonts`, #507), else as before.
#[test]
fn fallback_fonts_reach_text_width() {
    let dir = gay_test_tmp::dir().join(format!("gay-font-fallback-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    std::fs::copy(root.join("examples/games/typeset/assets/outfit.ttf"), dir.join("assets/outfit.ttf")).unwrap();
    std::fs::copy(root.join("tests/fonts/cjk-test.ttf"), dir.join("assets/cjk.ttf")).unwrap();
    std::fs::write(
        dir.join("main.ys"),
        "!ys-0\ndefn config(): hash-map(\"fonts\" [hash-map(\"name\" \"outfit\" \"fallback\" [\"cjk\"]) \"cjk\"])\n\
         defn init(env): 0\ndefn update(s in): s\ndefn view(s): vector()\n",
    )
    .unwrap();
    let game = Game::open(&dir, 1, Saves::default()).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(game.config.font_fallbacks["outfit"], ["cjk"]);
    let w = |t: &str, f: &str| game.ys.eval(&format!("!ys-0\n=>: text-width(\"{t}\" {{\"font\" \"{f}\" \"size\" 20}})\n")).unwrap().as_f64().unwrap();
    let font = crate::fonts::load_with(&dir.join("assets/outfit.ttf"), |p| std::fs::read(p)).unwrap();
    let a = crate::fonts::advance(&font, 'a') as f64 * 20.0;
    // U+4E01 is 0.8 em and U+3041 0.9 em in cjk; outfit has neither.
    assert!((w("a\u{4E01}\u{3041}", "outfit") - (a + 16.0 + 18.0)).abs() < 0.01, "{}", w("a\u{4E01}\u{3041}", "outfit"));
    // Hangul is in neither: its cell, one em, as without a fallback.
    assert!((w("\u{AC00}", "outfit") - 20.0).abs() < 0.01);
    // cjk has no fallback, so 'a' is still its own.
    assert!((w("a", "cjk") - 10.0).abs() < 0.01);
    game.ys.eval("!ys-0\nengine-fonts =:: {}\n=>: nil\n").unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn config_overrides_replace_package_files() {
    let dir = gay_test_tmp::dir().join(format!("gay-override-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for d in ["assets", "prefabs", "plugins/ui/assets", "plugins/ui/prefabs"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    std::fs::write(dir.join("plugins/ui/plugin.yaml"), "kind: assets\n").unwrap();
    std::fs::write(dir.join("plugins/ui/assets/blue.png"), b"pack").unwrap();
    std::fs::write(dir.join("assets/my-blue.png"), b"mine").unwrap();
    std::fs::write(dir.join("plugins/ui/prefabs/button.yaml"), "look: pack\n").unwrap();
    std::fs::write(dir.join("plugins/ui/prefabs/panel.yaml"), "look: panel\n").unwrap();
    std::fs::write(dir.join("prefabs/my-button.yaml"), "look: mine\n").unwrap();
    std::fs::write(
        dir.join("main.ys"),
        "!ys-0\ndefn config()::\n  requires: [ui]\n  assets:\n    override:\n      pack://ui/blue: my-blue\n      pack://ui/button: my-button\n      \
         pack://ui/panel: my-panel\n\ndefn init(env)::\n  button:: get(env.prefabs \"pack://ui/button\")\n  \
         panel:: get(env.prefabs \"pack://ui/panel\")\ndefn update(s _): s\ndefn view(_):: []\n",
    )
    .unwrap();
    let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(game.state()["button"]["look"], "mine");
    // No my-panel prefab: the package's stays.
    assert_eq!(game.state()["panel"]["look"], "panel");
    use crate::gpu::Assets;
    let mut a = crate::packs::GameAssets::of(&dir);
    assert_eq!(a.read("pack://ui/blue.png").unwrap(), Some(b"mine".to_vec()));
    crate::packs::set_overrides(&dir, Default::default());
    assert_eq!(a.read("pack://ui/blue.png").unwrap(), Some(b"pack".to_vec()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn renamed_package_files_keep_their_old_address() {
    let dir = gay_test_tmp::dir().join(format!("gay-renamed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for d in ["assets", "plugins/ui/assets/ui", "plugins/ui/prefabs"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    std::fs::write(dir.join("plugins/ui/plugin.yaml"), "kind: assets\nrenamed:\n  blue: ui/blue\n  button: button2\n").unwrap();
    std::fs::write(dir.join("plugins/ui/assets/ui/blue.png"), b"moved").unwrap();
    std::fs::write(dir.join("plugins/ui/prefabs/button2.yaml"), "look: moved\n").unwrap();
    std::fs::write(
        dir.join("main.ys"),
        "!ys-0\ndefn config():: {requires: [ui]}\ndefn init(env)::\n  button:: get(env.prefabs \"pack://ui/button\")\ndefn update(s _): s\ndefn view(_):: []\n",
    )
    .unwrap();
    let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(game.state()["button"]["look"], "moved");
    use crate::gpu::Assets;
    let mut a = crate::packs::GameAssets::of(&dir);
    assert_eq!(a.read("pack://ui/blue.png").unwrap(), Some(b"moved".to_vec()));
    crate::packs::set_overrides(&dir, Default::default());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn joined_sources_map_errors_to_their_files() {
    let files = vec![
        ("src/a.ys".to_string(), "!ys-0\nx: 1\ny: 2\n".to_string()),
        ("src/b.ys".to_string(), "z: 3".to_string()),
        ("main.ys".to_string(), "!ys-0\n\nw: 4\n".to_string()),
    ];
    let (body, map) = join_sources(10, &files);
    assert_eq!(body, "x: 1\ny: 2\nz: 3\n\nw: 4\n");
    // Joined lines 11-12 are a.ys 2-3, 13 is b.ys 1, 14-15 main.ys 2-3.
    assert_eq!(map.fix("bad at L12.C1-L13.C2"), "src/a.ys: bad at L3.C1-L1.C2");
    assert_eq!(map.fix("bad at L15.C4"), "main.ys: bad at L3.C4");
    assert_eq!(map.fix("no position"), "main.ys: no position");
    assert_eq!(
        map.fix_sites("boom\n  in a, calling b (L12)\n  in update, calling a (L15)\n  in engine-tick, calling update (L99)"),
        "boom\n  in a, calling b (src/a.ys L3)\n  in update, calling a (main.ys L3)\n  in engine-tick, calling update"
    );
    assert_eq!(
        map.fix_sites("ys:12:3: boom\n  12 | y: 2\n     |   ^\n  in a, calling b (ys:12:3)\n  in engine-tick, calling update (ys:99:1)"),
        "src/a.ys:3:3: boom\n  3 | y: 2\n    |   ^\n  in a, calling b (src/a.ys:3:3)\n  in engine-tick, calling update"
    );
    assert_eq!(
        map.fix("ys:15:4: bad\n  15 | w: 4\n     |    ^"),
        "main.ys:3:4: bad\n  3 | w: 4\n    |    ^"
    );
}

/// `src/*.ys` load before main.ys in name order; errors name their file;
/// editing one hot-reloads the game and keeps its state.
#[test]
fn games_can_have_several_files() {
    let dir = gay_test_tmp::dir().join(format!("gay-multi-file-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/a-base.ys"), "!ys-0\ndefn multi-base(): 40\n").unwrap();
    std::fs::write(dir.join("src/b-more.ys"), "!ys-0\n# uses the file before it\ndefn multi-more(): multi-base() + 2\n").unwrap();
    std::fs::write(dir.join("src/notes.txt"), "not code").unwrap();
    std::fs::write(
        dir.join("main.ys"),
        "!ys-0\ndefn init(env):: {n: 0}\ndefn update(s in): assoc(s \"n\" multi-more())\ndefn view(s): vector()\n",
    )
    .unwrap();
    let names: Vec<String> = sources(&crate::platform::Native, &dir).iter().map(|p| p.file_name().unwrap().to_string_lossy().to_string()).collect();
    assert_eq!(names, ["a-base.ys", "b-more.ys", "main.ys"]);
    let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    game.update(&json!({"dt": 0.0}));
    assert_eq!(game.state()["n"], 42);

    // A syntax error in a src file names it, with its own line number.
    write_and_bump_mtime(&dir.join("src/b-more.ys"), "!ys-0\n# uses the file before it\ndefn multi-more(): multi-base( + 2\n", 1);
    assert!(game.poll_reload());
    let e = game.error.clone().unwrap_or_default();
    assert!(e.starts_with("src/b-more.ys: ") || e.starts_with("src/b-more.ys:3:"), "{e}");
    // Fixed: the state is kept and the new code runs.
    write_and_bump_mtime(&dir.join("src/b-more.ys"), "!ys-0\ndefn multi-more(): multi-base() + 3\n", 2);
    assert!(game.poll_reload());
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(game.state()["n"], 42);
    game.update(&json!({"dt": 0.0}));
    assert_eq!(game.state()["n"], 43);
    // A new file is noticed too.
    write_and_bump_mtime(&dir.join("src/c-new.ys"), "!ys-0\ndefn multi-new(): 1\n", 3);
    assert!(game.poll_reload());
    assert!(!game.poll_reload());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A game's plugins/<name>/*.ys files load before its src/*.ys, each
/// plugin after the ones it requires whatever the file names; plugins()
/// names them; errors name the plugin's file; adding a plugin
/// hot-reloads the game.
#[test]
fn plugins_load_with_the_game_files() {
    let dir = gay_test_tmp::dir().join(format!("gay-plugins-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::create_dir_all(dir.join("plugins/twice")).unwrap();
    std::fs::create_dir_all(dir.join("plugins/later")).unwrap();
    // A library, a plugin that requires it (its file sorts first by
    // name, but it loads after), and the game's src file using both.
    std::fs::write(dir.join("plugins/twice/50-twice.ys"), "!ys-0\ndefn twice(x): x * 2\n").unwrap();
    std::fs::write(dir.join("plugins/twice/README.md"), "not code").unwrap();
    std::fs::write(dir.join("plugins/later/01-later.ys"), "!ys-0\ndefn plug-more(): twice(20) + 2\n").unwrap();
    std::fs::write(dir.join("plugins/later/plugin.yaml"), "requires: [twice]\n").unwrap();
    std::fs::write(dir.join("src/00-base.ys"), "!ys-0\ndefn plug-base(): plug-more()\n").unwrap();
    std::fs::write(
        dir.join("main.ys"),
        "!ys-0\ndefn config():: {requires: [later]}\ndefn init(env):: {n: 0}\ndefn update(s in): merge(s {\"n\" plug-base() \"plugins\" plugins() \"has\" plugin?(\"twice\") \"not\" plugin?(\"nope\")})\ndefn view(s): vector()\n",
    )
    .unwrap();
    // A folder config doesn't require doesn't load.
    std::fs::create_dir_all(dir.join("plugins/idle")).unwrap();
    std::fs::write(dir.join("plugins/idle/01-idle.ys"), "!ys-0\ndefn twice(x): x * 3\n").unwrap();
    let rel: Vec<String> =
        sources(&crate::platform::Native, &dir).iter().map(|p| p.strip_prefix(&dir).unwrap().to_string_lossy().replace('\\', "/")).collect();
    assert_eq!(rel, ["plugins/twice/50-twice.ys", "plugins/later/01-later.ys", "src/00-base.ys", "main.ys"]);
    assert_eq!(unused_plugins(&crate::platform::Native, &dir), ["idle"]);
    let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    game.update(&json!({"dt": 0.0}));
    let s = game.state().clone();
    assert_eq!(s["n"], 42);
    assert_eq!(s["plugins"], json!(["later", "twice"]));
    assert_eq!(s["has"], true);
    assert_eq!(s["not"], false);

    // An error in a plugin names its file and line.
    std::fs::write(dir.join("plugins/later/01-later.ys"), "!ys-0\n\ndefn plug-more(): twice(20 + 2\n").unwrap();
    assert!(game.poll_reload());
    let e = game.error.clone().unwrap_or_default();
    assert!(e.starts_with("plugins/later/01-later.ys: ") || e.starts_with("plugins/later/01-later.ys:3:"), "{e}");

    // A new plugin, once config requires it, is a reload, and the state is kept.
    std::fs::write(dir.join("plugins/later/01-later.ys"), "!ys-0\ndefn plug-more(): twice(20) + 2\n").unwrap();
    std::fs::create_dir_all(dir.join("plugins/extra")).unwrap();
    std::fs::write(dir.join("plugins/extra/x.ys"), "!ys-0\ndefn plug-extra(): 1\n").unwrap();
    let main = std::fs::read_to_string(dir.join("main.ys")).unwrap().replace("[later]", "[later, extra]");
    std::fs::write(dir.join("main.ys"), main).unwrap();
    assert!(game.poll_reload());
    assert!(game.error.is_none(), "{:?}", game.error);
    game.update(&json!({"dt": 0.0}));
    assert_eq!(game.state()["plugins"], json!(["extra", "later", "twice"]));

    // Plugins that require each other stop the game, naming the cycle.
    std::fs::write(dir.join("plugins/twice/plugin.yaml"), "requires: [later]\n").unwrap();
    assert!(game.poll_reload());
    let e = game.error.clone().unwrap_or_default();
    assert!(e.contains("later -> twice -> later") && e.contains("require each other"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// What stops a game before its plugins load: a folder named like a
/// capability, a source plugin only a dependency asks for, a fetched
/// plugin with a built-in's name.
#[test]
fn plugin_problems_stop_the_game() {
    let dir = gay_test_tmp::dir().join(format!("gay-plugin-problems-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let w = |p: &str, t: &str| {
        let f = dir.join(p);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, t).unwrap();
    };
    let problem = || plugin_problem(&crate::platform::Native, &dir).unwrap_or_default();
    w("main.ys", "!ys-0\ndefn config():: {requires: [trail]}\n");
    w("plugins/trail/plugin.yaml", "requires: [tool]\n");
    w("plugins/tool/plugin.yaml", "kind: source\nrun: [tool]\n");
    assert!(problem().contains("plugins/tool/ is kind: source") && problem().contains("only trail requires it"), "{}", problem());
    w("main.ys", "!ys-0\ndefn config():: {requires: [trail, tool]}\n");
    assert_eq!(problem(), "");
    w("plugins/physics/a.ys", "!ys-0\n");
    assert!(problem().contains("the name of the capability physics"), "{}", problem());
    std::fs::remove_dir_all(dir.join("plugins/physics")).unwrap();
    // A copy of hex you edit may stand in for the built-in; one pkg fetched may not, unless it says so.
    w("main.ys", "!ys-0\ndefn config():: {requires: [hex]}\n");
    w("plugins/hex/plugin.yaml", "version: \"9.0\"\n");
    assert_eq!(problem(), "");
    w("plugins.lock", "format: 1\npackages:\n  hex: {source: \"path:x\", resolved: x, hash: h}\n");
    assert!(problem().contains("built-in plugin hex") && problem().contains("override: true"), "{}", problem());
    w("plugins/hex/plugin.yaml", "version: \"9.0\"\noverride: true\n");
    assert_eq!(problem(), "");
    // Asked for by full id: the folder of that name must be that plugin.
    w("main.ys", "!ys-0\ndefn config():: {requires: [hex, trail, tool, bogay.dev/rope]}\n");
    w("plugins/rope/plugin.yaml", "id: bogay.dev/rope\n");
    assert_eq!(problem(), "");
    w("plugins/trail/plugin.yaml", "requires: [tool, other.org/rope]\n");
    assert!(problem().contains("trail requires other.org/rope, but plugins/rope/ is bogay.dev/rope"), "{}", problem());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A `kind: wasm` plugin's functions are there for the game's code, a new
/// module is a hot reload that keeps the state, and a bad one stops the
/// game by its file.
#[test]
fn wasm_plugins_load_with_the_game() {
    let dir = gay_test_tmp::dir().join(format!("gay-wasm-plugins-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("plugins/calc")).unwrap();
    let module = |k: i32| {
        wat::parse_str(format!(
            r#"(module (memory (export "memory") 1)
                 (func (export "add_k") (param i32 i32) (result i32) (i32.add (i32.add (local.get 0) (local.get 1)) (i32.const {k}))))"#
        ))
        .unwrap()
    };
    std::fs::write(dir.join("plugins/calc/plugin.yaml"), "kind: wasm\nfunctions:\n  add_k: {args: a b, doc: a + b + k}\n").unwrap();
    std::fs::write(dir.join("plugins/calc/calc.wasm"), module(0)).unwrap();
    std::fs::write(
        dir.join("main.ys"),
        "!ys-0\ndefn config():: {requires: [calc]}\ndefn init(env):: {n: 0}\ndefn update(s in): assoc(s \"n\" calc/add-k(s.n 2) \"kind\" get(plugin-info(\"calc\") \"kind\"))\ndefn view(s): vector()\n",
    )
    .unwrap();
    let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    game.update(&json!({"dt": 0.0}));
    assert_eq!(game.state()["n"], 2);
    assert_eq!(game.state()["kind"], "wasm");

    // A new module: the same functions run the new code; the state stays.
    std::fs::write(dir.join("plugins/calc/calc.wasm"), module(100)).unwrap();
    assert!(game.poll_reload());
    assert!(game.error.is_none(), "{:?}", game.error);
    game.update(&json!({"dt": 0.0}));
    assert_eq!(game.state()["n"], 104);

    // A module that isn't one names its file.
    std::fs::write(dir.join("plugins/calc/calc.wasm"), b"nope").unwrap();
    assert!(game.poll_reload());
    let e = game.error.clone().unwrap_or_default();
    assert!(e.starts_with("plugins/calc/calc.wasm: "), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A plugin's plugin.yaml reaches plugin-info, config plugins: reaches
/// plugin-config, a missing required plugin or a component plugin stops
/// the game by name, and a manifest edit is a hot reload.
#[test]
fn plugin_manifests_and_settings() {
    let dir = gay_test_tmp::dir().join(format!("gay-plugin-manifests-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("plugins/a")).unwrap();
    std::fs::write(dir.join("plugins/a/05-a.ys"), "!ys-0\ndefn a-speed(): get(plugin-config(\"a\") \"speed\" 1)\n").unwrap();
    std::fs::write(dir.join("plugins/a/plugin.yaml"), "version: \"1.2\"\nrequires: [b]\n").unwrap();
    std::fs::write(
        dir.join("main.ys"),
        "!ys-0\ndefn config():: {requires: [a], plugins: {a: {speed: 3}}}\ndefn init(env):: {n: 0}\n\
         defn update(s in): merge(s {\"speed\" a-speed() \"plugins\" plugins() \"a\" plugin-info(\"a\") \"b\" plugin-info(\"b\")})\n\
         defn view(s): vector()\n",
    )
    .unwrap();
    let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
    let e = game.error.clone().unwrap_or_default();
    assert!(e.contains("plugins/a/plugin.yaml") && e.contains("needs the plugin b"), "{e}");

    // A plugin can be only a manifest; then a has what it requires.
    std::fs::create_dir_all(dir.join("plugins/b")).unwrap();
    std::fs::write(dir.join("plugins/b/plugin.yaml"), "description: Just a manifest\n").unwrap();
    assert!(game.poll_reload());
    assert!(game.error.is_none(), "{:?}", game.error);
    game.update(&json!({"dt": 0.0}));
    let s = game.state().clone();
    assert_eq!(s["speed"], 3);
    assert_eq!(s["plugins"], json!(["a", "b"]));
    assert_eq!(s["a"], json!({"name": "a", "version": "1.2", "kind": "ys", "requires": ["b"]}));
    assert_eq!(s["b"]["description"], "Just a manifest");

    // A component plugin is refused by name, and a fix reloads.
    std::fs::write(dir.join("plugins/b/plugin.yaml"), "kind: component\n").unwrap();
    assert!(game.poll_reload());
    let e = game.error.clone().unwrap_or_default();
    assert!(e.contains("plugins/b/plugin.yaml") && e.contains("WebAssembly component"), "{e}");
    std::fs::write(dir.join("plugins/b/plugin.yaml"), "description: Back again\n").unwrap();
    assert!(game.poll_reload());
    assert!(game.error.is_none(), "{:?}", game.error);
    game.update(&json!({"dt": 0.0}));
    assert_eq!(game.state()["b"]["description"], "Back again");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Scene files reach init as env.scenes, and a change while the game
/// runs goes through scene-edited before update (crates/gay-core/src/driver.ys). A bad
/// file pauses the game until it is fixed, and the fix still arrives.
#[test]
fn scene_files_and_live_edits() {
    let dir = gay_test_tmp::dir().join(format!("gay-scene-edit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("scenes")).unwrap();
    std::fs::write(
        dir.join("main.ys"),
        "!ys-0\n\
         defn init(env)::\n  scene:: get(env.scenes \"level\")\n  prefabs:: env.prefabs\n  edits: 0\n  seen: null\n\
         defn scene-edited(s edit):\n  fx: assoc(s \"scene\" get-in(edit vector(\"scenes\" \"level\")) \"edits\" (s.edits + 1)) {\"log\" \"edited\"}\n\
         defn update(s in): assoc(s \"seen\" get(in \"scene-edit\"))\n\
         defn view(s): vector()\n",
    )
    .unwrap();
    let level = dir.join("scenes/level.yaml");
    std::fs::write(&level, "n: 1\n").unwrap();
    let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(game.state()["scene"], json!({"n": 1}));
    assert_eq!(game.state()["prefabs"], json!({}));
    assert!(!game.poll_scenes());

    std::fs::write(&level, "n: 22\n").unwrap();
    assert!(game.poll_scenes());
    let edit = game.take_scene_edit().expect("an edit waits for the next update");
    assert_eq!(edit, json!({"scenes": {"level": {"n": 22}}, "prefabs": {}, "animations": {}, "tilesets": {}, "particles": {}, "vfx": {}}));
    let fx = game.update(&json!({"dt": 0.0, "scene-edit": edit}));
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(fx, vec![json!({"log": "edited"})]);
    assert_eq!(game.state()["scene"], json!({"n": 22}));
    assert_eq!(game.state()["edits"], 1);
    assert_eq!(game.state()["seen"]["scenes"]["level"]["n"], 22);
    // A plain update doesn't call scene-edited.
    game.update(&json!({"dt": 0.0}));
    assert_eq!(game.state()["edits"], 1);

    // A broken file pauses the game; fixing it reloads, and the change
    // still arrives as an edit.
    std::fs::write(&level, "n: [\n").unwrap();
    assert!(game.poll_scenes());
    assert!(game.error.as_deref().unwrap_or("").contains("level.yaml"), "{:?}", game.error);
    std::fs::write(&level, "n: 333\n").unwrap();
    assert!(!game.poll_scenes());
    assert!(game.poll_reload());
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(game.take_scene_edit().unwrap()["scenes"]["level"]["n"], 333);
    // A restart sees the files and has nothing left to tell.
    std::fs::remove_file(&level).unwrap();
    assert!(game.poll_scenes());
    game.start();
    assert!(!game.has_scene_edit());
    assert_eq!(game.state()["scene"], Value::Null);

    // Without a scene-edited the edit leaves the state alone (the test
    // game's one now does nothing).
    game.ys.eval("!ys-0\ndefn scene-edited(s edit): s\n=>: nil\n").unwrap();
    let before = game.state().clone();
    game.update(&json!({"dt": 0.0, "scene-edit": {"scenes": {"level": {"n": 4}}, "prefabs": {}}}));
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(game.state()["scene"], before["scene"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// input.yaml reaches init as env.input ({} without one), and a change
/// arrives as the "input" of input.scene-edit.
#[test]
fn input_file_reaches_env_and_edits() {
    let dir = gay_test_tmp::dir().join(format!("gay-input-file-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("main.ys"),
        "!ys-0\n\
         defn init(env)::\n  input:: env.input\n  binds:: input-binds(env)\n\
         defn scene-edited(s edit): assoc(s \"input\" get(edit \"input\"))\n\
         defn update(s in): s\n\
         defn view(s): vector()\n",
    )
    .unwrap();
    let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(game.state()["input"], json!({}));
    assert_eq!(game.state()["binds"]["confirm"], json!(["enter", "space", "pad-a"]));

    let file = dir.join("input.yaml");
    std::fs::write(&file, "format: 1\nactions:\n  jump: [space, pad-a]\n").unwrap();
    assert!(game.poll_scenes());
    let edit = game.take_scene_edit().expect("an edit waits for the next update");
    assert_eq!(edit["input"], json!({"format": 1, "actions": {"jump": ["space", "pad-a"]}}));
    game.update(&json!({"dt": 0.0, "scene-edit": edit}));
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(game.state()["input"]["actions"]["jump"], json!(["space", "pad-a"]));
    // A restart reads it into env.input, with the saved rebinds over it.
    game.saves.slots.insert("input".into(), json!({"actions": {"jump": ["k"]}}));
    game.start();
    assert_eq!(game.state()["input"]["actions"]["jump"], json!(["space", "pad-a"]));
    assert_eq!(game.state()["binds"]["jump"], json!(["k"]));
    assert_eq!(game.state()["binds"]["left"][0], "left");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A game can't end the engine with System/exit or YS's exit (the
/// editor and hosts would go with it): System/exit doesn't compile, and
/// exit stops the game with an error, after a reload too.
#[test]
fn games_cannot_exit_the_engine() {
    let dir = gay_test_tmp::dir().join(format!("gay-no-exit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // ysc has no host interop at all (crates/gay-ys/README.md): a game can't
    // read the environment or the clock.
    let init = "home: x\n  up: true";
    let src = |call: &str| {
        format!(
            "!ys-0\n\
             defn init(env)::\n  {init}\n\
             defn update(s in):\n  when (in.tick == 1): {call}\n  =>: s\n\
             defn view(s): vector()\n"
        )
    };
    for call in ["System/exit(3)", "exit()"] {
        std::fs::write(dir.join("main.ys"), src(call)).unwrap();
        let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
        if call.starts_with("System/") {
            let e = game.error.clone().unwrap_or_default();
            assert!(e.contains("host interop"), "{call}: {e}");
            continue;
        }
        for _ in 0..2 {
            assert!(game.error.is_none(), "{call}: {:?}", game.error);
            assert_eq!(game.state()["up"], true);
            assert!(game.state()["home"].is_string(), "{:?}", game.state());
            game.update(&json!({"dt": 0.0, "tick": 0}));
            assert!(game.error.is_none(), "{call}: {:?}", game.error);
            game.update(&json!({"dt": 0.0, "tick": 1}));
            let e = game.error.clone().unwrap_or_default();
            assert!(e.contains("can't quit the engine"), "{call}: {e}");
            // A reload loads the prelude again: still blocked.
            std::fs::write(dir.join("main.ys"), src(call) + "# again\n").unwrap();
            assert!(game.poll_reload());
            game.start();
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `Math/sin` and friends are host interop, which ysc refuses. Shader bodies
/// are translated to WGSL, not run, so 90-shader.ys may name them.
#[test]
fn prelude_avoids_math_class() {
    let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("crates/gay-core/prelude");
    for e in std::fs::read_dir(&dir).unwrap() {
        let path = e.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        if !name.ends_with(".ys") || name == "90-shader.ys" {
            continue;
        }
        for (n, line) in std::fs::read_to_string(&path).unwrap().lines().enumerate() {
            // Skip comments: whole-line ones and the tail after " #".
            if line.trim_start().starts_with('#') {
                continue;
            }
            let code = line.split(" #").next().unwrap_or("");
            assert!(!code.contains("Math/"), "{name}:{}: use clojure::math/ instead of Math/", n + 1);
        }
    }
}

#[test]
fn config_filter() {
    let linear = |v: Value| Config::from_json(&v).linear;
    assert!(!linear(Value::Null), "nearest by default");
    assert!(!linear(json!({"filter": "nearest"})));
    assert!(linear(json!({"filter": "linear"})));
    assert!(!linear(json!({"filter": "bilinear"})), "unknown: nearest, with a message");
}

/// Helpers whose results go into the state must give the same bits on
/// every machine (docs/prelude/det.md): `clojure::math/sin` and friends
/// differ between the desktop on ARM and the browser, so an online
/// dominoes or cubes game (cam3-ray picks where a ball is thrown from)
/// drifted apart. They use the det- versions instead.
#[test]
fn state_helpers_use_det_math() {
    let fns = ["sin", "cos", "tan", "asin", "acos", "atan", "atan2", "exp", "log", "pow", "sinh", "cosh", "tanh"];
    let helpers = [
        "v-from-angle", "camera-follow", "cam3-orbit", "cam3-follow", "cam3-ray", "quat-axis-angle", "quat-from-euler",
        "quat-slerp", "quat-impl-slerp", "v-rotate", "poly-transform", "curve-at", "angle-to", "smooth-damp", "spring-step",
    ];
    let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("crates/gay-core/prelude");
    let mut seen = Vec::new();
    for e in std::fs::read_dir(&dir).unwrap() {
        let path = e.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        if !name.ends_with(".ys") {
            continue;
        }
        let mut current: Option<String> = None;
        for (n, line) in std::fs::read_to_string(&path).unwrap().lines().enumerate() {
            // A top-level line starts (or ends) a definition.
            if !line.starts_with(' ') && !line.is_empty() {
                current = line.strip_prefix("defn ").map(|r| r.split(['(', ' ', ':']).next().unwrap_or("").to_string());
                if current.as_deref().is_some_and(|c| helpers.contains(&c) || c.starts_with("ease-")) {
                    seen.push(current.clone().unwrap());
                } else {
                    current = None;
                }
            }
            let Some(f) = &current else { continue };
            let code = line.split(" #").next().unwrap_or("");
            for m in fns {
                assert!(
                    !code.contains(&format!("clojure::math/{m}(")),
                    "{name}:{}: {f} goes into game states, so use det-{m} (docs/prelude/det.md)",
                    n + 1
                );
            }
        }
    }
    for h in helpers {
        assert!(seen.iter().any(|s| s == h), "{h} not found in the prelude");
    }
}

/// The prelude's own tests (crates/gay-core/prelude/tests).
#[test]
fn prelude_tests() {
    let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("crates/gay-core/prelude/tests");
    let mut files: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).collect();
    files.sort();
    let mut failures = Vec::new();
    for f in files.iter().filter(|p| p.extension().is_some_and(|x| x == "ys")) {
        let name = f.file_name().unwrap().to_string_lossy().to_string();
        let body = std::fs::read_to_string(f).unwrap();
        let prefix = format!("!ys-0\n{PRELUDE}{TEST_ASSERT}\n");
        // A blank line stands in for a stripped `!ys` header, so the
        // shifted line numbers in errors match the test file's lines.
        let rest = strip_header(&body);
        let blank = if rest.len() < body.len() { "\n" } else { "" };
        let offset = prefix.lines().count() as i64 + 1;
        let src = format!("{prefix}{blank}{rest}\n");
        match crate::ys::Ys::open().unwrap().eval(&src) {
            Ok(Value::Array(a)) if a.is_empty() => {}
            Ok(Value::Array(a)) => failures.extend(a.iter().map(|m| format!("{name}: {}", m.as_str().unwrap_or("?")))),
            Ok(other) => failures.push(format!("{name}: expected check(...) to return a list, got {other}")),
            Err(e) => failures.push(format!("{name}: {}", fix_lines(&e.to_string(), offset).trim_start_matches("main.ys: "))),
        }
    }
    assert!(failures.is_empty(), "prelude test failures:\n{}", failures.join("\n"));
}

/// Logs how long pathfinding takes in YAMLScript on a 64x64 maze (about
/// 3000 open cells, the path winding through most of them): one A* path
/// corner to corner, with diagonals, a smoothed path, and flow fields.
/// The numbers go in docs/prelude/tilemap.md; the bounds only catch a
/// search gone badly wrong. Run with
/// `cargo test --release path_timing -- --ignored --nocapture`
/// (about a minute, so it is not part of the default run).
#[test]
#[ignore = "slow timing log; run with --ignored --nocapture"]
pub(super) fn path_timing() {
    const N: u32 = 5;
    let grid = r##"
defn bx-cell(x y):
  if ((x % 4) == 2) && (y != ((x * 5) % 64)):
then: "#"
else: "."
defn bx-row(y): vec(map(\(bx-cell(_ y)) range(64)))
bx-g =: vec(map(bx-row range(64)))
bx-walk =: \(_ != "#")
"##;
    // Each eval compiles the prelude again, so time N runs of the call
    // against a run without it and take the difference.
    let run = |body: &str| {
        let src = format!("!ys-0\n{PRELUDE}{grid}{body}\n");
        let t = std::time::Instant::now();
        let v = crate::ys::Ys::open().unwrap().eval(&src).unwrap_or_else(|e| panic!("{body}: {e}"));
        (t.elapsed(), v)
    };
    let base = (0..2).map(|_| run("=>: count(bx-g)").0).min().unwrap();
    let cases = [
        ("path 64x64", "tilemap-path(bx-g [0 0] [63 63] bx-walk)", 479),
        ("path 64x64 diagonal", r#"tilemap-path(bx-g [0 0] [63 63] bx-walk {"diagonal" true})"#, 448),
        ("path 64x64 with costs", r#"tilemap-path(bx-g [0 0] [63 63] bx-walk {"cost" {"." 1}})"#, 479),
        ("short path", "tilemap-path(bx-g [0 0] [1 5] bx-walk)", 7),
        ("smoothed points", r#"tilemap-path-points(bx-g [5 5] [2021 2021] 32 bx-walk {"smooth" true})"#, 34),
        ("flow field 64x64", "get(tilemap-flow(bx-g [63 63] bx-walk) \"dist\")", 64),
        ("flow field diagonal", r#"get(tilemap-flow(bx-g [63 63] bx-walk {"diagonal" true}) "dist")"#, 64),
    ];
    for (name, call, want) in cases {
        let (t, v) = run(&format!("=>: count(last(map((fn [i] {call}) range({N}))))"));
        assert_eq!(v, json!(want), "{name}");
        let each = t.saturating_sub(base) / N;
        eprintln!("path timing: {name}: {} ms", each.as_millis());
        assert!(each < Duration::from_secs(3), "{name} took {each:?}");
    }
}

/// Save effects update the slots, and init sees slots and data files.
#[test]
fn saves_and_data_reach_init() {
    let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("crates/gay/src/testdata/savegame");
    let saves = Saves::memory(json!({"main": {"n": 2}}).as_object().unwrap().clone());
    let mut game = Game::open(&dir, 1, saves).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(game.state()["n"], 2);
    assert_eq!(game.state()["items"]["sword"]["dmg"], 3);
    let fx = game.update(&json!({"dt": 0, "tick": 0, "keys": {}, "pressed": {}, "released": {}}));
    assert!(game.error.is_none(), "{:?}", game.error);
    assert!(fx.is_empty(), "save effects are handled by Game: {fx:?}");
    assert_eq!(game.saves.slots["main"], json!({"n": 3}));
    game.start();
    assert_eq!(game.state()["n"], 3);
}

/// A `load` effect is answered in the next input from the slots in
/// memory (including what an earlier update saved); online it is dropped.
#[test]
fn load_effect_is_answered_in_the_next_input() {
    let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("crates/gay/src/testdata/loadgame");
    let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    let input = || json!({"dt": 0, "tick": 0, "keys": {}, "pressed": {}, "released": {}});
    assert!(!game.has_load_requests());
    let fx = game.update(&input());
    assert!(game.error.is_none(), "{:?}", game.error);
    assert!(game.has_load_requests(), "fx {fx:?} state {}", game.state());
    let mut i = input();
    game.answer_load(&mut i);
    assert_eq!(i["load"], json!({"world": {"v": 7}, "empty": null}));
    assert!(!game.has_load_requests());
    game.update(&i);
    assert_eq!(game.state()["got"], json!({"world": {"v": 7}, "empty": null}));
    // A replayed input keeps its recorded answer.
    game.start();
    game.update(&input());
    let mut i = input();
    i["load"] = json!({"world": "recorded"});
    game.answer_load(&mut i);
    assert_eq!(i["load"], json!({"world": "recorded"}));
    // Online games drop load requests.
    game.net = json!({"me": 0, "players": 2});
    game.start();
    game.update(&input());
    assert!(!game.has_load_requests());
}

#[test]
fn the_precompiled_prelude_is_this_prelude_compiled() {
    // The sources the load (load_source_inner) and the lint's prelude.ys
    // (gay-ys-host code/read.rs analyze_file) compile, as build/precompile.rs wrote them.
    use gay_ys_host::gay_ys_front::precompiled::matches;
    assert!(matches(PRELUDE_LOAD_PRE, &format!("!ys-0\n{PRELUDE}=>: nil\n")));
    assert!(matches(PRELUDE_LINT_PRE, &format!("!ys-0\n{PRELUDE}")));
}

/// A hot reload takes new config values, except start-only keys
/// (config_keys.rs), which keep the ones the game started with.
#[test]
fn start_only_config_keys_outlast_a_hot_reload() {
    let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = gay_test_tmp::dir().join(format!("gay-cfg-reload-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = |title: &str, relay: &str| {
        format!(
            "!ys-0\ndefn config()::\n  title: {title}\n  online: {{relay: {relay}}}\n  tick_rate: 5\n\
             defn init(env): 0\ndefn update(s in): s\ndefn view(s): vector()\n"
        )
    };
    std::fs::write(dir.join("main.ys"), src("One", "wss://a")).unwrap();
    let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(game.config.relay.as_deref(), Some("wss://a"));
    assert!(game.config_warned.iter().any(|w| w.contains("did you mean \"tick-rate\"")), "{:?}", game.config_warned);
    std::fs::write(dir.join("main.ys"), src("Two", "wss://b")).unwrap();
    game.stamp.clear();
    assert!(game.poll_reload());
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(game.config.title, "Two", "a live key changes");
    assert_eq!(game.config.relay.as_deref(), Some("wss://a"), "relay is start-only");
    assert_eq!(game.raw_config["online"]["relay"], "wss://a");
    assert!(game.config_warned.contains("online.relay changed: it takes effect when the game restarts"), "{:?}", game.config_warned);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A config key from before the groups stops a game that starts, and in a hot
/// reload leaves the running game its config until it is fixed.
#[test]
fn moved_config_keys_stop_the_game() {
    let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = gay_test_tmp::dir().join(format!("gay-cfg-moved-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let write = |config: &str| {
        let src = format!("!ys-0\ndefn config():: {{{config}}}\ndefn init(env): 0\ndefn update(s in): s\ndefn view(s): vector()\n");
        std::fs::write(dir.join("main.ys"), src).unwrap();
    };
    write("zoom: 2, http: [a.dev]");
    let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
    let e = game.error.clone().unwrap();
    assert!(e.contains("zoom, http moved: write window: {zoom: 2} and http: {hosts: [a.dev]}"), "{e}");
    let mut reload = |config: &str| {
        write(config);
        game.stamp.clear();
        assert!(game.poll_reload());
        (game.error.clone(), game.config.zoom, game.config.http.clone(), game.raw_config.clone())
    };
    // Fixed: it starts, with every key as written (zoom is start-only).
    let grouped = json!({"window": {"zoom": 2}, "http": {"hosts": ["a.dev"]}});
    assert_eq!(reload("window: {zoom: 2}, http: {hosts: [a.dev]}"), (None, 2.0, vec!["a.dev".to_string()], grouped.clone()));
    let (error, zoom, http, raw) = reload("window: {zoom: 2}, http: [b.dev]");
    assert!(error.unwrap().contains("http moved"));
    assert_eq!((zoom, http, raw), (2.0, vec!["a.dev".to_string()], grouped));
    assert_eq!(reload("window: {zoom: 2}, http: {hosts: [b.dev]}").2, ["b.dev"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Config `requires:`: a game whose capabilities this engine has starts;
/// an unknown one stops it before init, and a fix on hot reload starts it.
#[test]
fn config_requires() {
    let dir = gay_test_tmp::dir().join(format!("gay-requires-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = |req: &str| format!("!ys-0\ndefn config():: {{requires: {req}}}\ndefn init(env):: {{n: 1}}\ndefn update(s in): s\ndefn view(s): vector()\n");
    std::fs::write(dir.join("main.ys"), src("[physics, net, 3d]")).unwrap();
    let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(game.state()["n"], 1);
    std::fs::write(dir.join("main.ys"), src("[physics, teleport]")).unwrap();
    let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
    let e = game.error.clone().unwrap_or_default();
    assert!(e.contains("unknown capability or plugin \"teleport\"") && e.contains("newer GAY Engine"), "{e}");
    assert!(!game.has_state, "init never ran");
    std::fs::write(dir.join("main.ys"), src("[physics]")).unwrap();
    game.stamp.clear();
    assert!(game.poll_reload());
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(game.state()["n"], 1);
    // A built-in plugin loads with requires:, and the game's own
    // plugins/<name>/ stands in for the built-in of that name.
    std::fs::write(dir.join("main.ys"), src("[hex]")).unwrap();
    let game = Game::open(&dir, 1, Saves::default()).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(game.packages, ["hex"]);
    std::fs::create_dir_all(dir.join("plugins/hex")).unwrap();
    std::fs::write(dir.join("plugins/hex/05-hex.ys"), "!ys-0\ndefn my-hex(): 1\n").unwrap();
    let game = Game::open(&dir, 1, Saves::default()).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    assert!(game.packages.is_empty(), "{:?}", game.packages);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A native plugin (#101): `requires: [spatial]`, and its functions in
/// update.
#[test]
fn native_plugin_requires_and_runs() {
    let dir = gay_test_tmp::dir().join(format!("gay-native-plugin-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("main.ys"),
        "!ys-0\ndefn config():: {requires: [spatial]}\ndefn init(env):: {ents: [[0, 0], [5, 5], [90, 90]]}\n\
         defn update(s in): assoc(s :pairs spatial/pairs(spatial/grid(s.ents 16) 10))\ndefn view(s): vector()\n",
    )
    .unwrap();
    let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    game.update(&json!({"dt": 0.0}));
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(game.state()["pairs"], json!([[0, 1]]));

    let _ = std::fs::remove_dir_all(&dir);
}

/// lang/*.yaml reach `tr` through engine-lang: config's default-locale
/// first, a `locale` effect switches it (and outlasts a hot reload), a
/// changed file applies at once, and null goes back.
#[test]
fn lang_tables_and_locale_effect() {
    let dir = gay_test_tmp::dir().join(format!("gay-lang-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("lang")).unwrap();
    std::fs::write(dir.join("lang/en.yaml"), "hi: Hello\nbye: Bye\n").unwrap();
    std::fs::write(dir.join("lang/fr.yaml"), "hi: Bonjour\n").unwrap();
    let src = "!ys-0\n\
         defn config()::\n  default-locale: en\n\
         defn init(env): hash-map(\"t\" tr(\"hi\") \"l\" locale())\n\
         defn update(s in):\n  s2 =: assoc(s \"t\" str(tr(\"hi\") \"/\" tr(\"bye\")) \"l\" locale())\n  if contains?(in \"to\"): fx(s2 set-locale(get(in \"to\"))) s2\n\
         defn view(s): vector()\n";
    std::fs::write(dir.join("main.ys"), src).unwrap();
    let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(game.state()["t"], "Hello");
    let fx = game.update(&json!({"dt": 0.0, "to": "fr-CA"}));
    assert!(fx.is_empty(), "the locale effect is the engine's: {fx:?}");
    assert_eq!(game.state()["t"], "Hello/Bye", "the switch comes after this update");
    game.update(&json!({"dt": 0.0}));
    assert_eq!(game.state()["t"], "Bonjour/Bye", "fr, with en for what fr lacks");
    assert_eq!(game.state()["l"], "fr");
    // A changed file applies without a restart.
    std::fs::write(dir.join("lang/fr.yaml"), "hi: Salut\nbye: Au revoir\n").unwrap();
    game.scenes_stamp.clear();
    assert!(game.poll_scenes());
    assert!(!game.has_scene_edit(), "strings are not a scene edit");
    game.update(&json!({"dt": 0.0}));
    assert_eq!(game.state()["t"], "Salut/Au revoir");
    // A hot reload of the source keeps the chosen language.
    game.stamp.clear();
    assert!(game.poll_reload());
    game.update(&json!({"dt": 0.0}));
    assert_eq!(game.state()["t"], "Salut/Au revoir");
    // null goes back to the default (no system languages in tests).
    game.update(&json!({"dt": 0.0, "to": null}));
    game.update(&json!({"dt": 0.0}));
    assert_eq!(game.state()["t"], "Hello/Bye");
    assert_eq!(game.state()["l"], "en");
    // A table that isn't a map is an error that names the file.
    std::fs::write(dir.join("lang/fr.yaml"), "- a\n").unwrap();
    game.scenes_stamp.clear();
    game.poll_scenes();
    assert!(game.error.as_deref().is_some_and(|e| e.contains("lang/fr")), "{:?}", game.error);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn system_locales_from_posix_names() {
    assert_eq!(posix_to_bcp47("zh_TW.UTF-8").as_deref(), Some("zh-TW"));
    assert_eq!(posix_to_bcp47("en_US@euro").as_deref(), Some("en-US"));
    assert_eq!(posix_to_bcp47("de").as_deref(), Some("de"));
    assert_eq!(posix_to_bcp47("C.UTF-8"), None);
    assert_eq!(posix_to_bcp47("POSIX"), None);
    assert_eq!(posix_to_bcp47(""), None);
}

/// A `tick-rate` effect changes the rate until the next init, through a
/// hot reload; config `wake` turns on mouse-move updates.
#[test]
fn tick_rate_effect_and_wake() {
    let dir = gay_test_tmp::dir().join(format!("gay-tick-rate-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = "!ys-0\n\
         defn config()::\n  tick-rate: 0\n  wake: [mouse-move]\n\
         defn init(env): hash-map()\n\
         defn update(s in): fx(s hash-map(\"tick-rate\" get(in \"want\")))\n\
         defn view(s): vector()\n";
    std::fs::write(dir.join("main.ys"), src).unwrap();
    let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(game.config.tick_rate, 0);
    assert!(game.config.wake_mouse);
    let fx = game.update(&json!({"dt": 0.0, "want": 30}));
    assert!(fx.is_empty(), "{fx:?}");
    assert_eq!(game.config.tick_rate, 30);
    // A bad rate is reported and changes nothing.
    game.update(&json!({"dt": 0.0, "want": -1}));
    assert_eq!(game.config.tick_rate, 30);
    game.stamp.clear();
    assert!(game.poll_reload());
    assert_eq!(game.config.tick_rate, 30, "a hot reload keeps the rate");
    game.update(&json!({"dt": 0.0, "want": 0}));
    assert_eq!(game.config.tick_rate, 0);
    game.update(&json!({"dt": 0.0, "want": 60}));
    game.start();
    assert_eq!(game.config.tick_rate, 0, "init goes back to config's rate");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Pick effects stay with the game until the next input answers them,
/// and the answer reaches update as input.picks.
#[test]
fn picks_wait_for_the_next_input() {
    let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("examples/games/picking");
    let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
    let mut input = json!({"dt": 0, "tick": 0, "keys": {}, "pressed": {}, "released": {}, "mouse": {"x": 95, "y": 170}});
    let fx = game.update(&input);
    assert!(game.error.is_none(), "{:?}", game.error);
    assert!(fx.iter().all(|e| !crate::draw::is_pick(e)), "{fx:?}");
    assert_eq!(game.picks, vec![json!({"pick": [95, 170], "tag": "hover"})]);
    input["picks"] = crate::draw::pick_view(&mut crate::draw::NoTextures, game.view.nodes(), 1.0, (640, 360), &game.picks);
    assert_eq!(input["picks"], json!({"hover": ["ball", "panel"]}));
    game.update(&input);
    assert_eq!(game.state()["hover"], "ball");
    game.start();
    assert!(game.picks.is_empty());
}

/// A pick effect returned from init is answered in the first update's
/// input, like one from update (#670).
#[test]
fn picks_from_init_wait_for_the_first_input() {
    let dir = gay_test_tmp::dir().join(format!("gay-init-picks-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("main.ys"),
        "!ys-0\ndefn init(env):\n  fx: hash-map(\"got\" nil) hash-map(\"pick\" vector(10 10) \"tag\" \"r\")\n\
         defn update(s in):\n  r =: get-in(in [\"picks\" \"r\"])\n  =>: if(r assoc(s \"got\" r) s)\n\
         defn view(_):\n  =>: vector(hash-map(\"rect\" vector(0 0 40 40) \"id\" \"box\"))\n",
    )
    .unwrap();
    let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(game.picks, vec![json!({"pick": [10, 10], "tag": "r"})]);
    let mut input = json!({"dt": 0, "tick": 0, "keys": {}, "pressed": {}, "released": {}});
    input["picks"] = crate::draw::pick_view(&mut crate::draw::NoTextures, game.view.nodes(), 1.0, (640, 360), &game.picks);
    assert_eq!(input["picks"], json!({"r": ["box"]}));
    let fx = game.update(&input);
    assert!(game.error.is_none(), "{:?}", game.error);
    assert!(fx.iter().all(|e| !crate::draw::is_pick(e)), "{fx:?}");
    assert_eq!(game.state()["got"], json!(["box"]));
    assert!(game.picks.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// fs requests (from init too) wait for the next input, which answers
/// them in input.fs; a recorded answer is kept and the files are not
/// touched again; read-only folders refuse writes.
#[test]
fn fs_requests_are_answered_in_the_next_input() {
    let src = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("crates/gay/src/testdata/files");
    let root = gay_test_tmp::dir().join(format!("gay-engine-fs-game-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("scenes")).unwrap();
    std::fs::write(root.join("notes.txt"), "x").unwrap();
    #[derive(Debug)]
    struct NoEditor;
    impl crate::files::EditorFs for NoEditor {
        fn pkg(&self, _: &Path, _: &Value) -> Result<Value, String> {
            Err("no pkg here".into())
        }
        fn server_main(&self, _: &Path) -> Option<String> {
            None
        }
        fn server_code(&self, _: &Path, _: &Value, _: Option<&str>) -> Result<Value, String> {
            Err("no server apps here".into())
        }
    }
    let mut game = Game::open_edit(Box::new(crate::platform::Native), &NoEditor, &src, &root, 1, Saves::default()).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(game.state()["edit"], json!({"dir": root.to_string_lossy()}));
    assert!(game.has_fs_requests(), "init's fs-list waits");
    let input = |pressed: &str| json!({"dt": 0, "tick": 0, "keys": {}, "pressed": {pressed: true}, "released": {}});
    let mut i = input("w");
    game.answer_fs(&mut i);
    assert_eq!(i["fs"]["ls"]["entries"].as_array().unwrap().len(), 2);
    game.update(&i);
    assert_eq!(game.state()["listed"], json!(["notes.txt", "scenes"]));
    assert!(game.has_fs_requests(), "the write waits for the next input");
    let mut i = input("r");
    game.answer_fs(&mut i);
    assert_eq!(i["fs"], json!({"w": {"ok": true}}));
    assert_eq!(std::fs::read_to_string(root.join("scenes/new.yaml")).unwrap(), "id: a\npos: [1, 2]\n");
    game.update(&i);
    assert_eq!(game.state()["wrote"], true);
    // A replayed input keeps its recorded answer.
    let mut i = input("");
    i["fs"] = json!({"r": {"data": "recorded"}});
    game.answer_fs(&mut i);
    assert_eq!(i["fs"], json!({"r": {"data": "recorded"}}));
    game.update(&i);
    assert_eq!(game.state()["read"], "recorded");
    // Read-only (replay, shot): writes fail and nothing is written.
    std::fs::remove_file(root.join("scenes/new.yaml")).unwrap();
    game.files.access = crate::files::Access::Read;
    game.update(&input("w"));
    let mut i = input("");
    game.answer_fs(&mut i);
    assert!(i["fs"]["w"]["error"].is_string(), "{i}");
    assert!(!root.join("scenes/new.yaml").exists());
    // Online games drop fs requests.
    game.net = json!({"me": 0, "players": 2});
    game.update(&input("w"));
    assert!(!game.has_fs_requests());
    std::fs::remove_dir_all(&root).unwrap();
}

/// `engine://performance.json` answers a game whose config asks for it, for
/// the one answer it was made for.
#[test]
fn a_performance_record_answers_a_game_that_opts_in() {
    let src = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("examples/games/hello");
    let mut game = Game::open(&src, 1, Saves::default()).unwrap();
    let mut frames = gay_ys_host::frames::FrameHistory::default();
    frames.tick(1, 2.0, 1.0);
    let ask = |game: &mut Game, times: bool| {
        game.fs_requests = vec![json!({"fs": "read", "id": "r", "path": "engine://performance.json", "as": "json"})];
        if times {
            game.performance_record(&frames, None);
        }
        let mut i = json!({});
        game.answer_fs(&mut i);
        i["fs"]["r"].take()
    };
    let off = ask(&mut game, true);
    assert!(off["error"].as_str().is_some_and(|e| e.contains("performance-record: true")), "{off}");
    game.config.performance_record = true;
    let on = ask(&mut game, true);
    assert_eq!((&on["data"]["platform"], &on["data"]["frames"]["count"]), (&json!("desktop"), &json!(1)), "{on}");
    assert_eq!(on["data"]["gpu"], Value::Null);
    assert!(ask(&mut game, false)["error"].is_string(), "the last record is not kept");
}

/// Floats come back from YS with every bit. serde_json's default float
/// reader is off by one bit for about one float in ten, which made the
/// desktop and the browser (whose JSON.parse is exact) disagree; the
/// float_roundtrip feature fixes it.
#[test]
fn floats_cross_the_boundary_exactly() {
    let v: Value = serde_json::from_str("[0.050000000000000044]").unwrap();
    assert_eq!(v[0].as_f64().unwrap().to_bits(), 0.050000000000000044f64.to_bits());
    let ys = crate::ys::Ys::open().unwrap();
    // 0.3 minus 1/60 fifteen times, as a game counting down a timer would.
    let got = ys.eval("!ys-0\n=>: reduce(\\(_1 - _2) 0.3 repeat(15 (1 / 60)))\n").unwrap();
    let mut want = 0.3f64;
    for _ in 0..15 {
        want -= 1.0 / 60.0;
    }
    assert_eq!(got.as_f64().unwrap().to_bits(), want.to_bits(), "got {got}, want {want}");
}

pub(super) fn write_and_bump_mtime(path: &Path, content: &str, secs_ahead: u64) {
    std::fs::write(path, content).unwrap();
    let f = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    let _ = f.set_modified(SystemTime::now() + Duration::from_secs(secs_ahead));
}

/// A game that runs `tilemap-path-points` (which calls the prelude's
/// `cell-center`) with `src/20-grid.ys` and `main.ys` as given; the error
/// it stops with.
fn shadow_error(tag: &str, grid: &str, update: &str) -> String {
    let dir = gay_test_tmp::dir().join(format!("gay-shadow-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/20-grid.ys"), grid).unwrap();
    let main = format!("!ys-0\ndefn init(env):: {{}}\ndefn update(s _):\n  _ =: {update}\n  =>: s\ndefn view(_):: []\n");
    std::fs::write(dir.join("main.ys"), main).unwrap();
    let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    game.update(&json!({"dt": 0.016}));
    let _ = std::fs::remove_dir_all(&dir);
    game.error.expect("the game should stop with an error")
}

const PATH_CALL: &str = "tilemap-path-points([\"..\" \"..\"] [0 0] [1 0] 16 \\(true))";

/// The game's `cell-center(c)` replaces the prelude's, whose
/// `tilemap-path-points` calls it with four arguments: the error names the
/// game's definition (#405), even under `# shadow-ok`.
#[test]
fn error_in_prelude_names_the_games_replacement() {
    let e = shadow_error("arity", "!ys-0\n\n# shadow-ok\ndefn cell-center(c): c\n", PATH_CALL);
    assert!(e.contains("prelude:") && e.contains("wrong number of args (4) passed to cell-center"), "{e}");
    assert!(e.ends_with("\n`cell-center` here is the game's (src/20-grid.ys:4), not the prelude's"), "{e}");
    assert_eq!(e.matches("here is the game's").count(), 1, "{e}");
}

/// An error raised inside the replacement, called from the prelude, has the hint too.
#[test]
fn error_inside_the_replacement_called_by_the_prelude_has_the_hint() {
    let grid = "!ys-0\ndefn cell-center(a b c d):\n  throw: ex-info(\"boom\" {})\n";
    let e = shadow_error("inside", grid, PATH_CALL);
    assert!(e.contains("boom"), "{e}");
    assert!(e.ends_with("`cell-center` here is the game's (src/20-grid.ys:2), not the prelude's"), "{e}");
}

/// A clojure.core name the game defines gets no hint: the prelude, compiled
/// before the game, keeps clojure.core's, so its error is not the game's doing.
#[test]
fn no_hint_for_a_clojure_core_name() {
    let dir = gay_test_tmp::dir().join(format!("gay-shadow-core-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/20-grid.ys"), "!ys-0\ndefn take(a): a\n").unwrap();
    std::fs::write(dir.join("main.ys"), "!ys-0\ndefn init(env):: {}\ndefn update(s _): s\ndefn view(_):: []\n").unwrap();
    let game = Game::open(&dir, 1, Saves::default()).unwrap();
    let e = game.fix_sites("prelude:12:3: wrong number of args (2) passed to take");
    assert_eq!(e, "prelude:12:3: wrong number of args (2) passed to take");
    // A name the game doesn't define, and an error placed in the game's own code, get nothing.
    let e = game.fix_sites("prelude:12:3: wrong number of args (2) passed to drop");
    assert!(!e.contains("here is the game's"), "{e}");
    let e = game.fix_sites("main.ys:3:3: wrong number of args (2) passed to take");
    assert!(!e.contains("here is the game's"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The game calling its own `cell-center` wrongly is an ordinary bug: no hint.
#[test]
fn wrong_arity_call_from_the_game_has_no_hint() {
    let e = shadow_error("own", "!ys-0\ndefn cell-center(c): c\n", "cell-center(1 2 3 4)");
    assert!(e.contains("wrong number of args (4) passed to cell-center"), "{e}");
    assert!(!e.contains("here is the game's"), "{e}");
}

/// A changed function in src/ runs from main.ys's unchanged update, with or
/// without the `!ys-0` line the file may leave out.
#[test]
fn reload_of_a_src_file_reaches_its_callers() {
    let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for head in ["!ys-0\n", ""] {
        let dir = gay_test_tmp::dir().join(format!("gay-reload-src-{}-{}", std::process::id(), head.len()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/10-bump.ys"), format!("{head}defn bump(n):\n  n + 1\n")).unwrap();
        std::fs::write(dir.join("main.ys"), format!("{head}defn init(env):\n  hash-map(\"n\" 0)\n\ndefn update(s in):\n  assoc(s \"n\" bump(get(s \"n\")))\n\ndefn view(s):\n  vector()\n")).unwrap();
        let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        game.update(&json!({"dt": 0.0}));
        assert_eq!(game.state()["n"], 1);
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(dir.join("src/10-bump.ys"), format!("{head}defn bump(n):\n  n + 1000\n")).unwrap();
        assert!(game.poll_reload(), "head {head:?}");
        assert!(game.error.is_none(), "{:?}", game.error);
        game.update(&json!({"dt": 0.0}));
        assert_eq!(game.state()["n"], 1001, "head {head:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
