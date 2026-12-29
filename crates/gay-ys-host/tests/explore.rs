//! The explore plugin (crates/gay-explore) on small models written in YS.
#![cfg(feature = "explore")]

use gay_ys_host::Instance;
use serde_json::{Value as Json, json};

/// Rooms 0 to 5 in a row with a key in room 1 and a door after room 3 that
/// locks behind you: walking through without the key leaves no way to the
/// chest in room 5, which needs it. A state is {"at" n "key" bool}.
const MODEL: &str = r#"!ys-0

defn steps(s):
  walk =: fn([d] vector(if((d > 0) "right" "left") assoc(s "at" (s.at + d))))
  =>: concat(
    when((s.at < 5) vector(walk(1)))
    when(((s.at > 0) && (s.at != 4)) vector(walk(-1)))
    when(((s.at == 1) && not(s.key)) vector(vector("take" assoc(s "key" true)))))

defn won?(s): (s.at == 5) && s.key
defn start(): hash-map("at" 0 "key" false)

# Counting up to n, a step at a time.
defn count-to(n): fn([i] when((i < n) vector(vector("inc" (i + 1)))))
"#;

fn run(src: &str) -> Json {
    let mut i = Instance::new();
    i.eval(MODEL).unwrap();
    i.eval(&format!("!ys-0\n=>: {src}\n")).unwrap_or_else(|e| panic!("{src}: {e}"))
}

fn fails(src: &str) -> String {
    let mut i = Instance::new();
    i.eval(MODEL).unwrap();
    i.eval(&format!("!ys-0\n=>: {src}\n")).unwrap_err().to_string()
}

#[test]
fn it_sees_every_state_and_says_how_far_they_go() {
    let r = run("explore/states(0 count-to(9))");
    assert_eq!(r["ended"], "all");
    assert_eq!(r["complete"], true);
    assert_eq!(r["states"], 10);
    assert_eq!(r["edges"], 9);
    assert_eq!(r["depth"], 9);
    assert_eq!(r["broken"], Json::Null);
    // Nothing was asked about goals.
    assert_eq!(r["goals"], Json::Null);
    assert_eq!(r["stuck"], Json::Null);
}

#[test]
fn a_broken_rule_comes_with_the_shortest_way_to_it() {
    // The key can be carried to room 3 in four moves, and no fewer.
    let r = run(r#"explore/states(start() steps {"always" fn([s] not((s.at == 3) && s.key))})"#);
    assert_eq!(r["ended"], "broken");
    assert_eq!(r["complete"], false);
    assert_eq!(r["broken"], json!({"path": ["right", "take", "right", "right"], "state": {"at": 3, "key": true}}));
    // Stuck states are only told for a whole graph.
    assert_eq!(r["stuck"], Json::Null);
}

#[test]
fn states_no_goal_can_be_reached_from_are_counted_with_the_nearest() {
    let r = run(r#"explore/states(start() steps {"goal" won?})"#);
    assert_eq!(r["complete"], true);
    // Rooms 0 to 5, with the key and without.
    assert_eq!(r["states"], 12);
    assert_eq!(r["goals"], 1);
    assert_eq!(r["goal"]["path"], json!(["right", "take", "right", "right", "right", "right"]));
    // Past the door without the key: rooms 4 and 5.
    assert_eq!(r["stuck"], 2);
    assert_eq!(r["stuck-at"], json!({"path": ["right", "right", "right", "right"], "state": {"at": 4, "key": false}}));
}

#[test]
fn a_model_without_dead_ends_has_no_stuck_state() {
    // Without the lock every room leads back to the key.
    let open = r#"fn([s] concat(steps(s) when((s.at == 4) vector(vector("back" assoc(s "at" 3))))))"#;
    let r = run(&format!(r#"explore/states(start() {open} {{"goal" won?}})"#));
    assert_eq!(r["complete"], true);
    assert_eq!(r["stuck"], 0);
    assert_eq!(r["stuck-at"], Json::Null);
}

#[test]
fn out_of_room_is_not_an_answer_about_stuck_states() {
    let r = run(r#"explore/states(start() steps {"goal" won? "max-states" 6})"#);
    assert_eq!(r["ended"], "limit");
    assert_eq!(r["complete"], false);
    assert_eq!(r["states"], 6);
    assert_eq!(r["stuck"], Json::Null);
    assert_eq!(r["stuck-at"], Json::Null);
    // Every state within this many moves was seen, so a rule that held holds that far.
    let n = run(r#"explore/states(0 count-to(100) {"max-states" 10 "always" fn([i] (i < 50))})"#);
    assert_eq!(n["ended"], "limit");
    assert_eq!(n["depth"], 9);
    assert_eq!(n["broken"], Json::Null);
}

#[test]
fn stop_at_the_goal_gives_the_fewest_moves() {
    let r = run(r#"explore/states(start() steps {"goal" won? "stop" "goal"})"#);
    assert_eq!(r["ended"], "goal");
    assert_eq!(r["goal"]["path"].as_array().unwrap().len(), 6);
    assert_eq!(r["stuck"], Json::Null);
    // No way at all: it ends having seen everything, with no goal.
    let none = run(r#"explore/states(start() steps {"goal" won? "stop" "goal" "allow" fn([s] not(s.key))})"#);
    assert_eq!(none["ended"], "all");
    assert_eq!(none["goal"], Json::Null);
    assert_eq!(none["states"], 6);
}

#[test]
fn what_was_found_counts_before_the_limit() {
    // The start leads to 1, 2 and 3, and there is room for 1 and 2 only.
    let three = r#"fn([i] when((i == 0) map(fn([n] vector(n n)) vector(1 2 3))))"#;
    let r = run(&format!(r#"explore/states(0 {three} {{"max-states" 3 "always" fn([i] (i != 2))}})"#));
    assert_eq!((&r["ended"], &r["broken"]["path"]), (&json!("broken"), &json!([2])));
    let g = run(&format!(r#"explore/states(0 {three} {{"max-states" 3 "goal" fn([i] (i == 2)) "stop" "goal"}})"#));
    assert_eq!((&g["ended"], &g["goal"]["path"]), (&json!("goal"), &json!([2])));
}

#[test]
fn key_says_which_states_are_the_same() {
    // Counting the moves makes every state new; the key leaves the count out.
    let counted = r#"fn([s] map(fn([m] vector(m.0 assoc(m.1 "n" (s.n + 1)))) steps(s)))"#;
    let r = run(&format!(r#"explore/states(assoc(start() "n" 0) {counted} {{"key" fn([s] dissoc(s "n")) "goal" won?}})"#));
    assert_eq!(r["complete"], true);
    assert_eq!(r["states"], 12);
    let all = run(&format!(r#"explore/states(assoc(start() "n" 0) {counted} {{"max-states" 500}})"#));
    assert_eq!(all["ended"], "limit");
}

#[test]
fn the_same_model_gives_the_same_answer() {
    let src = r#"explore/states(start() steps {"goal" won?})"#;
    assert_eq!(run(src), run(src));
}

#[test]
fn mistakes_are_named() {
    assert!(fails("explore/states(0 fn([i] vector(1)))").contains("[label state] pairs"), "{}", fails("explore/states(0 fn([i] vector(1)))"));
    assert!(fails(r#"explore/states(0 count-to(3) {"gaol" true?})"#).contains("opts takes"));
    assert!(fails(r#"explore/states(0 count-to(3) {"max-states" 0})"#).contains("max-states"));
    assert!(fails(r#"explore/states(0 count-to(3) {"stop" "goal"})"#).contains("needs a goal"));
    // Not a proof over no states at all.
    assert!(fails(r#"explore/states(0 count-to(3) {"allow" fn([i] (i > 0))})"#).contains("allow is false for the start"));
}
