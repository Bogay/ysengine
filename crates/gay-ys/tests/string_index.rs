//! Character indexes into strings (subs, get / nth, index-of): ASCII and
//! non-ASCII text give the same answers by character, and out-of-range
//! indexes fail as before. These no longer copy the whole string
//! (core.rs char_byte), which made a text area's per-row subs cost the size
//! of the whole text.

use gay_ys::Runtime;

fn same(rt: &mut Runtime, got: &str, want: &str) {
    let g = rt.load(got).unwrap_or_else(|e| panic!("{got}: {e:?}"));
    let w = rt.load(want).unwrap();
    assert!(g == w, "{got}: got {g:?}, want {w:?}");
}

#[test]
fn subs_by_characters() {
    let mut rt = Runtime::new();
    for s in ["\"hello world\"", "\"héllo wörld\"", "\"你好 世界!!\""] {
        same(&mut rt, &format!("(count (subs {s} 0 5))"), "5");
        same(&mut rt, &format!("(subs {s} 3 3)"), "\"\"");
        same(&mut rt, &format!("(= (subs {s} 6) (subs {s} 6 (count {s})))"), "true");
        same(&mut rt, &format!("(subs {s} (count {s}))"), "\"\"");
        assert!(rt.load(&format!("(subs {s} 0 99)")).is_err(), "{s}: end past the text");
        assert!(rt.load(&format!("(subs {s} 4 2)")).is_err(), "{s}: start after end");
        assert!(rt.load(&format!("(subs {s} -1 2)")).is_err(), "{s}: negative start");
    }
    same(&mut rt, "(subs \"你好世界\" 1 3)", "\"好世\"");
    same(&mut rt, "(subs \"aé😀b\" 1 3)", "\"é😀\"");
    same(&mut rt, "(subs \"aé😀b\" 3)", "\"b\"");
}

#[test]
fn get_and_nth_by_characters() {
    let mut rt = Runtime::new();
    same(&mut rt, "(get \"abc\" 1)", "\"b\"");
    same(&mut rt, "(get \"abc\" 3)", "nil");
    same(&mut rt, "(get \"aé😀\" 2)", "\"😀\"");
    same(&mut rt, "(nth \"你好\" 1)", "\"好\"");
}

#[test]
fn index_of_from_by_characters() {
    let mut rt = Runtime::new();
    same(&mut rt, "(clojure.string/index-of \"abcabc\" \"c\" 3)", "5");
    same(&mut rt, "(clojure.string/index-of \"好a好a\" \"a\" 2)", "3");
    same(&mut rt, "(clojure.string/index-of \"abc\" \"\" 3)", "3");
    same(&mut rt, "(clojure.string/index-of \"abc\" \"a\" 9)", "nil");
}
