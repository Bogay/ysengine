//! QR codes, a native plugin: text into the squares of a code, and the
//! codes in a picture back into their texts.
//!
//! ```yaml
//! code =: qr-encode("https://example.org")     # {"size" 25 "version" 2 "rows" ["#######..." ...]}
//! texts =: qr-read(answer.bytes)               # ["https://example.org"], from an fs read "as" "bytes"
//! ```
//!
//! A game draws the code itself, so it can look like anything a camera
//! still reads. The picture may come from anyone: it is read in
//! crates/gay-formats/src/load_media.rs (`QrCodes`), with a fuzz case.

use gay_plugin::{NativeFunction, NativePlugin};
use gay_ys::eval::{R, err};
use gay_ys::map::Map;
use gay_ys::value::{Value, pr_str};
use qrcodegen::{QrCode, QrCodeEcc};

/// The plugin, as `gay_ys_host::plugins` lists it.
pub struct Qr;

static FUNCTIONS: &[NativeFunction] = &[
    NativeFunction {
        name: "qr-encode",
        args: "text level?",
        min_args: 1,
        doc: "The QR code of a text: {\"size\" n \"version\" v \"rows\" [n strings, # dark and . light]}, or nil when the text is too long for one. level is how much of it may be damaged: \"low\" (7%), \"medium\" (15%, the default), \"quartile\" (25%) or \"high\" (30%).",
        f: qr_encode,
    },
    NativeFunction {
        name: "qr-read",
        args: "bytes",
        min_args: 1,
        doc: "The texts of the QR codes in a PNG or JPEG, given as base64 (as an fs read's \"bytes\") or a list of bytes: [] when there is none, nil when it is no such picture or a too large one.",
        f: qr_read,
    },
];

impl NativePlugin for Qr {
    fn name(&self) -> &'static str {
        "qr"
    }

    fn description(&self) -> &'static str {
        "QR codes: a text as a code's squares, and the texts of the codes in a picture (qr-encode, qr-read)."
    }

    fn version(&self) -> Option<&'static str> {
        Some(env!("CARGO_PKG_VERSION"))
    }

    fn license(&self) -> Option<&'static str> {
        Some(env!("CARGO_PKG_LICENSE"))
    }

    fn functions(&self) -> &'static [NativeFunction] {
        FUNCTIONS
    }
}

fn text_arg<'a>(f: &str, what: &str, v: &'a Value) -> R<&'a str> {
    match v {
        Value::Str(s) => Ok(s),
        other => err(format!("{f}: {what} must be text, got {}", other.type_name())),
    }
}

fn qr_encode(a: &[Value]) -> R<Value> {
    const F: &str = "qr-encode";
    let text = text_arg(F, "the text", &a[0])?;
    let level = match a.get(1) {
        None | Some(Value::Nil) => QrCodeEcc::Medium,
        Some(v) => match text_arg(F, "the level", v)? {
            "low" => QrCodeEcc::Low,
            "medium" => QrCodeEcc::Medium,
            "quartile" => QrCodeEcc::Quartile,
            "high" => QrCodeEcc::High,
            other => return err(format!("{F}: the level is \"low\", \"medium\", \"quartile\" or \"high\", got {other:?}")),
        },
    };
    let Ok(q) = QrCode::encode_text(text, level) else { return Ok(Value::Nil) };
    let n = q.size();
    let row = |y| (0..n).map(|x| if q.get_module(x, y) { '#' } else { '.' }).collect::<String>();
    let rows: Vec<Value> = (0..n).map(|y| Value::str(&row(y))).collect();
    let mut m = Map::new();
    m.insert(Value::str("size"), Value::Int(i64::from(n)));
    m.insert(Value::str("version"), Value::Int(i64::from(q.version().value())));
    m.insert(Value::str("rows"), Value::vec(rows));
    Ok(Value::map(m))
}

fn qr_read(a: &[Value]) -> R<Value> {
    use base64::Engine;
    const F: &str = "qr-read";
    let bytes = match &a[0] {
        Value::Str(s) => match base64::engine::general_purpose::STANDARD.decode(s.as_bytes()) {
            Ok(b) => b,
            Err(_) => return err(format!("{F}: the text isn't base64")),
        },
        Value::Vec(v) => {
            let mut out = Vec::with_capacity(v.len());
            for b in v.iter() {
                match b {
                    Value::Int(b) if (0..256).contains(b) => out.push(*b as u8),
                    other => return err(format!("{F}: a byte is a whole number from 0 to 255, got {}", pr_str(other))),
                }
            }
            out
        }
        other => return err(format!("{F}: the picture must be base64 or a list of bytes, got {}", other.type_name())),
    };
    Ok(match gay_formats::load::load::<gay_formats::load_media::QrCodes>(&bytes) {
        Ok(codes) => Value::vec(codes.0.iter().map(|t| Value::str(t)).collect()),
        Err(_) => Value::Nil,
    })
}
