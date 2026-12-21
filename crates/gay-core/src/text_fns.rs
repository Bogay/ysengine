//! `text-impl-advs`, `text-impl-width` and `text-impl-xs` for the prelude
//! (75-text.ys): how wide each character of a text is in a TTF font, shaped
//! (kerning, ligatures, scripts that join; #909) by the same code that draws
//! the text (crates/gay-render/src/shaping.rs). Pure: the same fonts, text
//! and features give the same numbers on the desktop, in the browser's
//! module and in tests. The fonts come with each call, as a stack of the ids
//! the font metrics carry (`"shaper"`: the font, then its fallback fonts), so
//! no game's fonts can touch another's. The desktop and the browser's module
//! both install them in every runtime.

use gay_render::shaping;
use gay_ys_host::gay_ys;
use gay_ys::eval::{R, err};
use gay_ys::value::{pr_str, Value};

/// Put the shaping natives into `ys`.
pub fn install(ys: &mut gay_ys_host::Instance) {
    ys.define_native("clojure.core/text-impl-advs", advs, 3);
    ys.define_native("clojure.core/text-impl-width", width, 3);
    ys.define_native("clojure.core/text-impl-xs", xs, 3);
}

/// YS for a runtime that has no shaping (`gay dump`'s consumers, such as the
/// `ysc` binary), put before the prelude: the same natives answering nil, so
/// text is measured by the per-character table, without kerning.
pub const STAND_INS: &str = "defn text-impl-advs(stack text features): nil\ndefn text-impl-width(stack text features): nil\ndefn text-impl-xs(stack text features): nil\n";

/// The items of a YS list or vector (nil is empty); anything else is an error with `msg`.
fn items(v: &Value, msg: &str) -> R<Vec<Value>> {
    match v {
        Value::Nil => Ok(Vec::new()),
        Value::Vec(_) | Value::List(_) | Value::Lazy(_) => gay_ys::core::seq_vec(v),
        _ => err(msg),
    }
}

/// What a native shapes with: the faces of its stack, the text, the features.
struct Job<'a> {
    faces: Vec<std::sync::Arc<shaping::Face>>,
    text: &'a str,
    features: Vec<shaping::Feature>,
}

impl Job<'_> {
    fn refs(&self) -> Vec<&shaping::Face> {
        self.faces.iter().map(|f| &**f).collect()
    }
}

/// The arguments: a stack (a list of font ids), the text, the features (nil
/// or a list of names). None when a font of the stack isn't registered, so
/// the prelude measures with its table.
fn args(a: &[Value]) -> R<Option<Job<'_>>> {
    let Value::Str(text) = &a[1] else {
        return err("text-impl-advs takes a list of font ids and a string");
    };
    let ids: Vec<String> = items(&a[0], "text-impl-advs takes a list of font ids")?.iter().filter_map(|v| if let Value::Str(s) = v { Some(s.to_string()) } else { None }).collect();
    let features = shaping::parse_feature_items(
        items(&a[2], shaping::FEATURES_NOT_A_LIST)?,
        |f| if let Value::Str(s) = f { Some(s.to_string()) } else { None },
        pr_str,
    );
    let features = match features {
        Ok(f) => f,
        Err(e) => return err(e),
    };
    Ok(shaping::stack_of(&ids).filter(|s| !s.is_empty()).map(|faces| Job { faces, text, features }))
}

/// The advance per em of every character of the text (a line break is 0), or
/// nil when the font can't be shaped here: the prelude then adds up the
/// per-character table.
fn advs(a: &[Value]) -> R<Value> {
    Ok(match args(a)? {
        Some(j) => match shaping::advances(&j.refs(), j.text, &j.features) {
            Ok(v) => Value::vec(v.into_iter().map(Value::Float).collect()),
            Err(_) => Value::Nil,
        },
        None => Value::Nil,
    })
}

/// The text's advances added in order from 0 (so it equals adding
/// `text-impl-advs` up in the prelude), or nil as for `advs`.
fn width(a: &[Value]) -> R<Value> {
    Ok(match args(a)? {
        Some(j) => match shaping::advances(&j.refs(), j.text, &j.features) {
            Ok(v) => Value::Float(v.iter().fold(0.0, |w, a| w + a)),
            Err(_) => Value::Nil,
        },
        None => Value::Nil,
    })
}

/// The x per em of a caret before each character of a line and after the last
/// (one more than the characters), as drawn: right to left runs go right to
/// left (`Shaped::carets`). Nil as for `advs`, and for text with a line break.
fn xs(a: &[Value]) -> R<Value> {
    let Some(j) = args(a)? else { return Ok(Value::Nil) };
    if j.text.contains('\n') {
        return Ok(Value::Nil);
    }
    Ok(match shaping::shape_cached(&j.refs(), j.text, &j.features) {
        Ok(s) => Value::vec(s.carets().into_iter().map(Value::Float).collect()),
        Err(_) => Value::Nil,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn font(path: &str) -> String {
        let root = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
        gay_render::fonts::load_shaper_with(&root.join(path), |p| std::fs::read(p)).unwrap().id()
    }

    fn run(src: &str) -> serde_json::Value {
        let mut ys = gay_ys_host::Instance::new();
        install(&mut ys);
        ys.eval(&format!("!ys-0\n=>: {src}\n")).unwrap()
    }

    /// A runtime without the natives runs the prelude with the stand-ins, and
    /// text-width then adds up the per-character table.
    #[test]
    fn stand_ins_measure_by_the_table() {
        let mut ys = gay_ys_host::Instance::new();
        let fonts = r#"{"f": {"ascent": 0.8, "descent": -0.2, "line": 1.25, "missing": 1, "shaper": "0000000000000001", "adv": {"a": 0.5, "b": 0.75}}}"#;
        let src = format!("!ys-0\n{}{}engine-fonts =:: {fonts}\n=>: text-width(\"abb\" {{\"font\" \"f\" \"size\" 10}})\n", STAND_INS, crate::game::PRELUDE);
        assert_eq!(ys.eval(&src).unwrap().as_f64().unwrap(), 20.0);
        // Without them the natives are missing.
        let mut bare = gay_ys_host::Instance::new();
        let src = format!("!ys-0\n{}engine-fonts =:: {fonts}\n=>: text-width(\"abb\" {{\"font\" \"f\" \"size\" 10}})\n", crate::game::PRELUDE);
        assert!(bare.eval(&src).is_err());
    }

    #[test]
    fn advances_and_width_agree() {
        let id = font("examples/games/typeset/assets/outfit.ttf");
        let v = run(&format!(
            "vector(text-impl-advs([\"{id}\"] \"AV fi\" nil) text-impl-width([\"{id}\"] \"AV fi\" nil) text-impl-width([\"{id}\"] \"AV fi\" [\"-kern\" \"-liga\"]) text-impl-advs([\"0000000000000001\"] \"a\" nil))"
        ));
        let advs = v[0].as_array().unwrap();
        assert_eq!(advs.len(), 5);
        let sum = advs.iter().fold(0.0, |w, a| w + a.as_f64().unwrap());
        assert_eq!(v[1].as_f64().unwrap(), sum);
        assert!(v[2].as_f64().unwrap() > sum);
        assert!(v[3].is_null(), "an unknown font id measures with the table");
    }

    /// The same list is read the same way as the draw command's: any list,
    /// vector or seq, and an item that isn't a name is an error saying which.
    #[test]
    fn features_are_read_like_the_draw_command() {
        let id = font("examples/games/typeset/assets/outfit.ttf");
        let off = |f: &str| run(&format!("text-impl-width([\"{id}\"] \"AV\" {f})")).as_f64().unwrap();
        let (on, no_kern) = (off("nil"), off("[\"-kern\"]"));
        assert!(no_kern > on);
        assert_eq!(off("(list \"-kern\")"), no_kern);
        assert_eq!(off("(map identity [\"-kern\"])"), no_kern);
        for bad in ["[\"liga\" 3]", "\"kern\"", "[\"not a feature!\"]"] {
            let e = run(&format!("try(text-impl-width([\"{id}\"] \"AV\" {bad}) catch(Exception e ex-message(e)))"));
            let e = e.as_str().unwrap();
            assert!(e.starts_with("text features:") || e.contains("text features"), "{bad}: {e}");
        }
        let e = run(&format!("try(text-impl-width([\"{id}\"] \"AV\" [\"liga\" 3]) catch(Exception e ex-message(e)))"));
        assert!(e.as_str().unwrap().contains("item 1 (3)"), "{e}");
    }

    /// Two fonts that differ, one stack each in one process: the numbers follow the stack.
    #[test]
    fn stacks_are_per_call() {
        let (a, b) = (font("examples/games/typeset/assets/outfit.ttf"), font("editor/assets/mono.ttf"));
        assert_ne!(a, b);
        let w = |id: &str| run(&format!("text-impl-width([\"{id}\"] \"Typeset\" nil)")).as_f64().unwrap();
        assert_ne!(w(&a), w(&b));
        // Registering the same file again is the same id.
        assert_eq!(font("examples/games/typeset/assets/outfit.ttf"), a);
        // A fallback in the stack fills in what the first lacks.
        let cjk = font("tests/fonts/cjk-test.ttf");
        let v = run(&format!("vector(text-impl-advs([\"{a}\" \"{cjk}\"] \"\u{4E01}\" nil) text-impl-advs([\"{a}\"] \"\u{4E01}\" nil))"));
        assert_eq!(v, json!([[0.8], [1.0]]));
    }

    #[test]
    fn carets_follow_the_shaping() {
        let id = font("examples/games/typeset/assets/outfit.ttf");
        let v = run(&format!(
            "vector(text-impl-xs([\"{id}\"] \"AV\" [\"-kern\"]) text-impl-xs([\"{id}\"] \"AV\" nil) text-impl-xs([\"{id}\"] \"fi\" nil) text-impl-xs([\"{id}\"] \"a\\nb\" nil))"
        ));
        let n = |i: usize, j: usize| v[i][j].as_f64().unwrap();
        // Three carets for two characters, the last at the line's width.
        assert_eq!(v[1].as_array().unwrap().len(), 3);
        assert_eq!(n(1, 0), 0.0);
        assert!(n(1, 2) < n(0, 2), "kerned");
        // The ligature's two characters split its box: a caret between f and i.
        assert!(n(2, 1) > 0.0 && n(2, 1) < n(2, 2));
        assert!(v[3].is_null());
    }
}
