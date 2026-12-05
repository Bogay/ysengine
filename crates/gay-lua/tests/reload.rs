//! SPIKE: hot reload puts new code in the same slot, so a function value a
//! game already holds calls the new code; map/vector round trips.
use ysc::Runtime;

#[test]
fn reload_keeps_names_and_held_values() {
    let mut rt = Runtime::new();
    let id = gay_lua::install(&mut rt, "p", "return { f = function(x) return x + 1 end }", &["f"], None).unwrap();
    rt.load("(def held p-f)").unwrap();
    assert_eq!(ysc::value::pr_str(&rt.load("(held 1)").unwrap()), "2");
    gay_lua::install(&mut rt, "p", "return { f = function(x) return x * 10 end }", &["f"], Some(id)).unwrap();
    assert_eq!(ysc::value::pr_str(&rt.load("(p-f 1)").unwrap()), "10");
    assert_eq!(ysc::value::pr_str(&rt.load("(held 1)").unwrap()), "10");
}

#[test]
fn round_trip() {
    let mut rt = Runtime::new();
    gay_lua::install(&mut rt, "p", "return { id = function(x) return x end }", &["id"], None).unwrap();
    for (input, out) in [
        ("{\"b\" [1 2.5 \"x\"] \"a\" {\"n\" nil \"t\" true}}", "{\"a\" {\"t\" true}, \"b\" [1 2.5 \"x\"]}"),
        ("[]", "[]"),
        ("{}", "[]"),
        (":kw", "\"kw\""),
        ("[[1] {}]", "[[1] []]"),
    ] {
        assert_eq!(ysc::value::pr_str(&rt.load(&format!("(p-id {input})")).unwrap()), out, "{input}");
    }
}
