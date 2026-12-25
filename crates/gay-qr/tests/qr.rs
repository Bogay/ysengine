//! Codes drawn into pictures, saved as a site would save them, and read back.

use gay_plugin::NativePlugin;
use gay_qr::Qr;
use gay_ys::value::Value;
use image::imageops::{FilterType, resize};
use image::{Rgb, RgbImage};

fn call(name: &str, args: &[Value]) -> Result<Value, String> {
    let f = Qr.functions().iter().find(|f| f.name == name).unwrap();
    (f.f)(args).map_err(|e| gay_ys::eval::flow_msg(&e))
}

fn rows(text: &str, level: &str) -> Vec<String> {
    let Value::Map(ref m) = call("qr-encode", &[Value::str(text), Value::str(level)]).unwrap() else { panic!("no code") };
    let Some(Value::Vec(v)) = m.get(&Value::str("rows")) else { panic!("no rows") };
    v.iter().map(|r| if let Value::Str(s) = r { s.to_string() } else { panic!("a row is text") }).collect()
}

/// The code with squares of `px` pixels at 700, 60 of a picture, in the red of a seal on paper.
fn picture(rows: &[String], px: u32) -> RgbImage {
    let mut im = RgbImage::from_fn(1280, 720, |x, y| Rgb([(x / 5) as u8, (y / 3) as u8, ((x * y) >> 9) as u8]));
    let n = rows.len() as u32 + 8;
    for (x, y) in (0..n * px).flat_map(|x| (0..n * px).map(move |y| (x, y))) {
        let at = |v: u32| (v / px).wrapping_sub(4) as usize;
        let dark = rows.get(at(y)).and_then(|r| r.as_bytes().get(at(x))) == Some(&b'#');
        im.put_pixel(700 + x, 60 + y, if dark { Rgb([150, 40, 34]) } else { Rgb([243, 232, 208]) });
    }
    im
}

fn jpeg(im: &RgbImage, quality: u8) -> Value {
    let mut b = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut b, quality).encode_image(im).unwrap();
    base64(&b)
}

fn base64(b: &[u8]) -> Value {
    use base64::Engine;
    Value::str(&base64::engine::general_purpose::STANDARD.encode(b))
}

fn read(picture: Value) -> Vec<String> {
    let Value::Vec(ref v) = call("qr-read", &[picture]).unwrap() else { panic!("not read") };
    v.iter().map(|r| if let Value::Str(s) = r { s.to_string() } else { panic!("a code's text is text") }).collect()
}

/// A text of `n` of the letters that QR codes pack two to eleven bits.
fn long(n: usize) -> String {
    let mut r = 7u32;
    let mut next = || {
        r = r.wrapping_mul(1664525).wrapping_add(1013904223);
        b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ $%*+-./:"[(r >> 16) as usize % 45] as char
    };
    (0..n).map(|_| next()).collect()
}

#[test]
fn a_code_has_the_corners_of_one() {
    let r = rows("https://example.org", "medium");
    assert_eq!(r.len(), 25);
    assert!(r[0].starts_with("#######.") && r[0].ends_with(".#######") && r[24].starts_with("#######."), "{r:?}");
}

#[test]
fn what_is_drawn_is_read_from_a_picture_that_was_saved_anew() {
    let text = long(1200);
    let im = picture(&rows(&text, "low"), 4);
    for q in [90, 70, 50] {
        assert_eq!(read(jpeg(&im, q)), std::slice::from_ref(&text), "quality {q}");
    }
    assert_eq!(read(jpeg(&resize(&im, 1024, 576, FilterType::Triangle), 80)), [text], "made smaller");
}

#[test]
fn squares_of_three_pixels_are_read_after_a_closer_look() {
    let text = long(1350);
    assert_eq!(read(jpeg(&picture(&rows(&text, "medium"), 3), 70)), [text]);
}

#[test]
fn text_of_any_language_comes_back() {
    let im = picture(&rows("江戶 → Þvörusleikir", "high"), 5);
    assert_eq!(read(jpeg(&im, 80)), ["江戶 → Þvörusleikir"]);
}

#[test]
fn a_picture_without_a_code_has_none_and_other_files_are_no_picture() {
    assert!(read(jpeg(&picture(&[], 1), 80)).is_empty());
    assert_eq!(call("qr-read", &[base64(b"GIF89a, or so it says")]), Ok(Value::Nil));
    assert_eq!(call("qr-read", &[Value::vec(vec![Value::Int(137), Value::Int(80)])]), Ok(Value::Nil));
}

#[test]
fn a_huge_picture_is_refused_by_its_size() {
    // A PNG's header alone, which says 60000 by 60000.
    let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    b.extend([0, 0, 0xEA, 0x60, 0, 0, 0xEA, 0x60, 8, 2, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(call("qr-read", &[base64(&b)]), Ok(Value::Nil));
}

#[test]
fn too_much_text_is_nil_and_a_wrong_argument_says_so() {
    assert_eq!(call("qr-encode", &[Value::str(&"x".repeat(3000))]), Ok(Value::Nil));
    assert!(call("qr-encode", &[Value::str("x"), Value::str("most")]).unwrap_err().contains("\"quartile\""));
    assert!(call("qr-encode", &[Value::Int(3)]).unwrap_err().contains("must be text"));
    assert!(call("qr-read", &[Value::str("not base64!")]).unwrap_err().contains("base64"));
    assert!(call("qr-read", &[Value::vec(vec![Value::Int(256)])]).unwrap_err().contains("0 to 255"));
}
