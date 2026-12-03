use serde_json::json;
use ysc_host::Instance;

const SRC: &str = "!ys-0\n\ndefn helper(x):\n  y =: x * 2\n  inc: y\n\ndefn tick(n):\n  a =: helper(n)\n  b =: helper(a)\n  vector: a b\n";

#[test]
fn breakpoint_pauses_and_steps() {
    let mut i = Instance::new();
    i.eval(SRC).unwrap();
    let st = i.debug(&json!({"on": true, "breakpoints": [{"file": "ys", "line": 8}]}));
    assert_eq!(st["paused"], false);
    assert_eq!(i.call("tick", &[json!(1)]).unwrap(), json!([3, 7]));
    assert!(i.debug_paused());
    let st = i.debug_state();
    let stop = &st["stop"];
    assert_eq!(
        (stop["line"].as_u64(), stop["hit"].as_bool()),
        (Some(8), Some(true)),
        "{st}"
    );
    assert_eq!(stop["stack"][0]["name"], "tick");
    assert_eq!(stop["locals"][0], json!({"name": "n", "value": "1"}));
    // Into helper.
    let st = i.debug_step("into");
    assert_eq!(st["stop"]["line"], 4, "{st}");
    assert_eq!(st["stop"]["stack"][1]["line"], 8);
    // Out: back in tick, at the next line.
    let st = i.debug_step("out");
    assert_eq!(st["stop"]["line"], 9, "{st}");
    assert_eq!(st["stop"]["locals"][1], json!({"name": "a", "value": "3"}));
    assert_eq!(i.debug_value("a", &json!([])), Some(json!(3)));
    // Over helper: line 10.
    let st = i.debug_step("over");
    assert_eq!(st["stop"]["line"], 10, "{st}");
    let st = i.debug_step("back");
    assert_eq!(st["stop"]["line"], 9, "{st}");
    // Continue: no breakpoint left, so the game resumes.
    let st = i.debug_step("continue");
    assert_eq!(st["paused"], false);
    // A step past the end stops at the start of the next call.
    i.call("tick", &[json!(1)]).unwrap();
    assert!(i.debug_paused());
    let mut st = i.debug_step("over");
    while st["paused"] == true {
        st = i.debug_step("over");
    }
    i.debug(&json!({"breakpoints": []}));
    i.call("tick", &[json!(1)]).unwrap();
    let st = i.debug_state();
    assert_eq!(
        st["stop"]["line"], 8,
        "break at the start of the next tick: {st}"
    );
    i.debug_step("continue");
    i.call("tick", &[json!(1)]).unwrap();
    assert!(!i.debug_paused());
    i.debug(&json!({"on": false}));
    assert_eq!(i.debug_state(), json!({"on": false, "paused": false}));
}

#[test]
fn places_map_game_files() {
    let mut i = Instance::new();
    i.eval(SRC).unwrap();
    // As if SRC's lines 3.. were main.ys lines 2.. (one header line).
    i.debug(&json!({"on": true, "places": [["ys", "main.ys", 3, 8, 1]],
        "breakpoints": [{"file": "main.ys", "line": 3}]}));
    i.call("tick", &[json!(1)]).unwrap();
    let st = i.debug_state();
    assert_eq!(
        (st["stop"]["file"].as_str(), st["stop"]["line"].as_u64()),
        (Some("main.ys"), Some(3)),
        "{st}"
    );
}

#[test]
fn a_call_while_paused_keeps_the_recording() {
    // The engine still draws (calls view) while a tick is paused: a stop in
    // that call must not replace the recording being stepped through.
    let mut i = Instance::new();
    i.eval(SRC).unwrap();
    i.debug(&json!({"on": true, "breakpoints": [{"file": "ys", "line": 8}]}));
    i.call("tick", &[json!(1)]).unwrap();
    let st = i.debug_step("over");
    assert_eq!(st["stop"]["line"], 9, "{st}");
    i.call("tick", &[json!(5)]).unwrap();
    let st = i.debug_state();
    assert_eq!(st["stop"]["line"], 9, "{st}");
    assert_eq!(
        st["stop"]["locals"][0],
        json!({"name": "n", "value": "1"}),
        "{st}"
    );
}

// A comment, a blank line and a `defn` header between calls, and a call
// in an `if` key.
const IF_SRC: &str = "!ys-0\n\n# Is x big?\ndefn big(x):\n  x > 2\n\ndefn tick(n):\n  if big(n):\n    inc: n\n    dec: n\n\n# The end.\n";

#[test]
fn a_breakpoint_off_code_stops_on_the_next_line_with_code() {
    let mut i = Instance::new();
    i.eval(IF_SRC).unwrap();
    // The comment above big and big's header: its first line, 5.
    for line in [3, 4] {
        let st = i.debug(&json!({"on": true, "breakpoints": [{"file": "ys", "line": line}]}));
        assert_eq!(
            st["breakpoints"],
            json!([{"file": "ys", "line": line, "at": 5}]),
            "{st}"
        );
        i.call("tick", &[json!(5)]).unwrap();
        let st = i.debug_state();
        assert_eq!(
            (st["stop"]["line"].as_u64(), st["stop"]["hit"].as_bool()),
            (Some(5), Some(true)),
            "{st}"
        );
        i.debug(&json!({"on": false}));
    }
    // The blank line and tick's header: the `if` line, 8.
    let st = i.debug(
        &json!({"on": true, "breakpoints": [{"file": "ys", "line": 6}, {"file": "ys", "line": 7}]}),
    );
    assert_eq!(st["breakpoints"][0]["at"], 8, "{st}");
    i.call("tick", &[json!(5)]).unwrap();
    assert_eq!(i.debug_state()["stop"]["line"], 8);
    i.debug(&json!({"on": false}));
    // After the last line of code: it can't stop, and says so.
    let st = i.debug(&json!({"on": true, "breakpoints": [{"file": "ys", "line": 12}]}));
    assert_eq!(
        st["breakpoints"],
        json!([{"file": "ys", "line": 12, "at": null}]),
        "{st}"
    );
    i.call("tick", &[json!(5)]).unwrap();
    assert!(!i.debug_paused());
}

#[test]
fn a_breakpoint_moves_with_a_reload() {
    let mut i = Instance::new();
    i.eval(IF_SRC).unwrap();
    let st = i.debug(&json!({"on": true, "breakpoints": [{"file": "ys", "line": 9}]}));
    assert_eq!(st["breakpoints"][0]["at"], 9, "{st}");
    // Line 9 becomes a comment: the breakpoint now stops on line 10.
    i.eval(&IF_SRC.replace("    inc: n\n", "    # inc\n    inc: n\n"))
        .unwrap();
    assert_eq!(i.debug_state()["breakpoints"][0]["at"], 10);
    i.call("tick", &[json!(5)]).unwrap();
    assert_eq!(i.debug_state()["stop"]["line"], 10);
}

#[test]
fn a_breakpoint_snaps_within_its_own_file() {
    // As if lines 3..6 were a.ys and 7..10 b.ys: a.ys's last line is blank.
    let mut i = Instance::new();
    i.eval(IF_SRC).unwrap();
    let st = i.debug(
        &json!({"on": true, "places": [["ys", "a.ys", 3, 4, 0], ["ys", "b.ys", 7, 4, 0]],
        "breakpoints": [{"file": "a.ys", "line": 4}, {"file": "b.ys", "line": 1}]}),
    );
    assert_eq!(
        st["breakpoints"][0],
        json!({"file": "a.ys", "line": 4, "at": null}),
        "{st}"
    );
    assert_eq!(
        st["breakpoints"][1],
        json!({"file": "b.ys", "line": 1, "at": 2}),
        "{st}"
    );
}

#[test]
fn a_call_in_an_if_key_is_on_its_own_line() {
    let mut i = Instance::new();
    i.eval(IF_SRC).unwrap();
    i.debug(&json!({"on": true, "breakpoints": [{"file": "ys", "line": 8}]}));
    i.call("tick", &[json!(5)]).unwrap();
    let st = i.debug_state();
    assert_eq!(
        (st["stop"]["line"].as_u64(), st["stop"]["func"].as_str()),
        (Some(8), Some("tick")),
        "{st}"
    );
    // Into big: the stack says it was called from line 8.
    let st = i.debug_step("into");
    assert_eq!(st["stop"]["line"], 5, "{st}");
    assert_eq!(
        st["stop"]["stack"][1],
        json!({"name": "tick", "file": "ys", "line": 8}),
        "{st}"
    );
    i.debug(&json!({"on": false}));
    // An error in the test names line 8 too.
    let e = i.call("tick", &[json!("x")]).unwrap_err().to_string();
    assert!(e.contains("ys:8") || e.contains(":8:"), "{e}");
}
