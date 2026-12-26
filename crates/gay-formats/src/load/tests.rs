use super::*;

#[test]
fn pem_base64_matches_the_base64_crate() {
    use base64::Engine;
    let std = base64::engine::general_purpose::STANDARD;
    for n in 0..70u8 {
        let data: Vec<u8> = (0..n).map(|i| i.wrapping_mul(37).wrapping_add(n)).collect();
        assert_eq!(pem_base64(&std.encode(&data)).as_deref(), Some(&data[..]), "{n} bytes");
    }
    for bad in ["A", "AB=C", "A===", "AB==AB==", "AB*=", "AR==", "ABD="] {
        assert_eq!(pem_base64(bad), None, "{bad}");
        assert!(std.decode(bad).is_err(), "{bad}");
    }
}

#[test]
fn an_lsp_length_too_big_to_hold_is_an_error() {
    let mut r = std::io::Cursor::new(b"Content-Length: 18446744073709551615\r\n\r\n{}".to_vec());
    let e = load::<LspMessage>(&mut r).err().expect("refused");
    assert!(e.0.contains("is more than"), "{e}");
    let mut r = std::io::Cursor::new(b"Content-Length: 2\r\n\r\n{}".to_vec());
    assert_eq!(load::<LspMessage>(&mut r).unwrap().0, Some(Ok(json!({}))));
}

#[test]
fn yaml_numbers_are_finite_and_keys_strings() {
    assert_eq!(load::<Yaml>("{1: a, true: b, ~: c}").unwrap().0, json!({"1": "a", "true": "b", "null": "c"}));
    assert!(load::<Yaml>("x: .inf").is_err());
}

#[test]
fn every_kind_has_its_own_name() {
    let mut names: Vec<_> = InputKind::ALL.iter().map(|k| k.name()).collect();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), InputKind::ALL.len());
}
