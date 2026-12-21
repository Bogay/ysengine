//! `text-impl-advs` and `text-impl-width` for the prelude (75-text.ys): how
//! wide each character of a text is in a TTF font, shaped (kerning,
//! ligatures, scripts that join; #909) by the same code that draws the text
//! (crates/gay-render/src/shaping.rs). Pure: the same font and text give
//! the same numbers on the desktop, in the browser's module and in tests.
//! The desktop and the browser's module both install them in every runtime.

use gay_render::shaping;
use gay_ys_host::gay_ys;
use gay_ys::eval::{R, err};
use gay_ys::value::Value;

/// Put `text-impl-advs` and `text-impl-width` into `ys`.
pub fn install(ys: &mut gay_ys_host::Instance) {
    ys.define_native("clojure.core/text-impl-advs", advs, 3);
    ys.define_native("clojure.core/text-impl-width", width, 3);
}

/// The arguments: font name, text, features (nil or a list of strings).
fn args(a: &[Value]) -> R<(&str, &str, Vec<shaping::Feature>)> {
    let (Value::Str(font), Value::Str(text)) = (&a[0], &a[1]) else {
        return err("text-impl-advs takes a font name and a string");
    };
    let strs = |items: &mut dyn Iterator<Item = &Value>| -> Vec<String> {
        items.filter_map(|f| if let Value::Str(s) = f { Some(s.to_string()) } else { None }).collect()
    };
    let names: Vec<String> = match &a[2] {
        Value::Nil => Vec::new(),
        Value::Vec(v) => strs(&mut v.iter()),
        _ => return err("text features needs a list of names like [\"liga\" \"-kern\"]"),
    };
    match shaping::parse_features(&names) {
        Ok(f) => Ok((font, text, f)),
        Err(e) => err(format!("text features: {e}")),
    }
}

/// The advance per em of every character of the text (a line break is 0), or
/// nil when the font can't be shaped here: the prelude then adds up the
/// per-character table.
fn advs(a: &[Value]) -> R<Value> {
    let (font, text, features) = args(a)?;
    let got = shaping::with_stack(font, |s| shaping::advances(s, text, &features));
    Ok(match got {
        Some(Ok(v)) => Value::vec(v.into_iter().map(Value::Float).collect()),
        _ => Value::Nil,
    })
}

/// The text's advances added in order from 0 (so it equals adding
/// `text-impl-advs` up in the prelude), or nil as for `advs`.
fn width(a: &[Value]) -> R<Value> {
    let (font, text, features) = args(a)?;
    let got = shaping::with_stack(font, |s| shaping::advances(s, text, &features));
    Ok(match got {
        Some(Ok(v)) => Value::Float(v.iter().fold(0.0, |w, a| w + a)),
        _ => Value::Nil,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn advances_and_width_agree() {
        let dir = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/games/typeset/assets"));
        let f = gay_render::fonts::load_shaper_with(&dir.join("outfit.ttf"), |p| std::fs::read(p)).unwrap();
        shaping::set_fonts([("outfit".to_string(), f)], &Default::default());
        let mut ys = gay_ys_host::Instance::new();
        install(&mut ys);
        let src = "!ys-0\n=>: vector(text-impl-advs(\"outfit\" \"AV fi\" nil) text-impl-width(\"outfit\" \"AV fi\" nil) text-impl-width(\"outfit\" \"AV fi\" [\"-kern\" \"-liga\"]) text-impl-advs(\"nope\" \"a\" nil))\n";
        let v = ys.eval(src).unwrap();
        let advs = v[0].as_array().unwrap();
        assert_eq!(advs.len(), 5);
        let sum = advs.iter().fold(0.0, |w, a| w + a.as_f64().unwrap());
        assert_eq!(v[1].as_f64().unwrap(), sum);
        assert!(v[2].as_f64().unwrap() > sum);
        assert!(v[3].is_null());
        let e = ys.eval("!ys-0\n=>: try(text-impl-width(\"outfit\" \"a\" [\"not a feature!\"]) catch(Exception e ex-message(e)))\n").unwrap();
        assert!(e.as_str().unwrap().contains("bad OpenType feature"), "{e}");
    }
}
