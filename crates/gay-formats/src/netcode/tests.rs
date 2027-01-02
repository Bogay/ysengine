use super::*;
use crate::wire::decode;

#[test]
fn desync_check_compares_hashes_as_they_meet() {
    assert!(!DesyncCheck::due(0) && DesyncCheck::due(HASH_EVERY) && !DesyncCheck::due(HASH_EVERY + 1));
    let mut c = DesyncCheck::default();
    // Theirs before ours, then ours: equal, nothing to say.
    assert_eq!(c.theirs(1, 60, 7), None);
    assert_eq!(c.mine(60, 7), None);
    assert_eq!(c.matched, Some(60));
    // Ours first, then a different one of theirs: found, once.
    assert_eq!(c.mine(120, 8), None);
    let d = c.theirs(1, 120, 9).unwrap();
    assert_eq!(d, Desync { tick: 120, player: 1, mine: 8, theirs: 9 });
    assert!(d.to_string().contains("player 2 since tick 120"));
    assert_eq!(c.theirs(2, 120, 10), None, "only the first mismatch is reported");
    // A mismatch found when ours arrives last.
    let mut c = DesyncCheck::default();
    c.theirs(0, 60, 1);
    assert_eq!(c.mine(60, 2).map(|d| d.player), Some(0));
    // Old hashes are forgotten.
    let mut c = DesyncCheck::default();
    for i in 1..=20 {
        c.mine(i * HASH_EVERY, 5);
    }
    assert_eq!(c.mine.len() as u64, HASHES_KEPT);
    assert_eq!(c.theirs(1, HASH_EVERY, 6), None, "too old to compare");

    // Per-tick cadence (`every = 1` on ysc) keeps the 600-tick retention window.
    assert!(!DesyncCheck::due_every(0, 1));
    assert!(DesyncCheck::due_every(1, 1) && DesyncCheck::due_every(2, 1));
    assert!(!DesyncCheck::due_every(60, 0));
    assert_eq!(DesyncCheck::forget(650), Some(50));

    let mut c = DesyncCheck::default();
    for t in 1..=650 {
        assert_eq!(c.mine(t, t as i64 * 10), None);
    }
    assert_eq!(c.mine.len() as u64, HASH_EVERY * HASHES_KEPT);
    assert_eq!(c.theirs(1, 50, 999), None, "tick 50 forgotten at tick 650");
    assert_eq!(
        c.theirs(1, 51, 999),
        Some(Desync { tick: 51, player: 1, mine: 510, theirs: 999 }),
        "tick 51 still retained within 600-tick window"
    );
}

/// On ysc, hashes go out HASH_BATCH at a time, and every one of them
/// arrives with its own tick, so a desync is still pinned to its tick.
#[test]
fn hashes_go_out_in_batches() {
    let mut b = HashBatch::default();
    let mut sent = vec![];
    for t in 1..=25 {
        sent.extend(b.push(t, t as i64 * 3, 1, HASH_BATCH));
    }
    assert_eq!(sent.len(), 2, "25 ticks are two full batches so far");
    assert_eq!(sent[0]["tick"], json!(10));
    assert_eq!(sent[0]["hash"], json!(30), "the newest is a plain hash, for older clients");
    assert_eq!(sent[0]["earlier"].as_array().unwrap().len(), HASH_BATCH - 1);
    let got: Vec<(u64, i64)> = sent.iter().flat_map(hashes_in).collect();
    assert_eq!(got, (1..=20).map(|t| (t, t as i64 * 3)).collect::<Vec<_>>());
    // A gap sends what was waiting first, so ticks never shift.
    let gap = b.push(30, 90, 1, HASH_BATCH);
    assert_eq!(gap.len(), 1);
    assert_eq!(hashes_in(&gap[0]), (21..=25).map(|t| (t, t as i64 * 3)).collect::<Vec<_>>());
    let last = b.flush().unwrap();
    assert_eq!(last, json!({"type": "hash", "tick": 30, "hash": 90}), "a lone hash is the old message");
    assert_eq!(b.flush(), None);
    // Every 60 ticks, one at a time (0.2 clients on libys hashed so).
    assert_eq!(b.push(60, 1, HASH_EVERY, 1), vec![json!({"type": "hash", "tick": 60, "hash": 1})]);
    // Batches from players compare like single hashes.
    let mut c = DesyncCheck::default();
    for t in 1..=10 {
        c.mine(t, t as i64);
    }
    let theirs = json!({"type": "hash", "tick": 10, "hash": 10, "every": 1, "earlier": [1, 2, 3, 4, 5, 6, 77, 8, 9]});
    let found: Vec<Desync> = hashes_in(&theirs).into_iter().filter_map(|(t, h)| c.theirs(1, t, h)).collect();
    assert_eq!(found, vec![Desync { tick: 7, player: 1, mine: 7, theirs: 77 }]);
    // Nonsense batches fall back to the newest hash alone.
    assert_eq!(hashes_in(&json!({"tick": 2, "hash": 5, "every": 1, "earlier": [1, 2, 3]})), vec![(2, 5)]);
    // 2^63 twice is 2^64, which once wrapped to a span of 0 ticks.
    assert_eq!(hashes_in(&json!({"tick": 5, "hash": 5, "every": 1u64 << 63, "earlier": [1, 2]})), vec![(5, 5)]);
    assert_eq!(hashes_in(&json!({"tick": u64::MAX, "hash": 5, "every": u64::MAX, "earlier": [1]})), vec![(0, 1), (u64::MAX, 5)]);
    assert_eq!(hashes_in(&json!({"tick": 2})), vec![]);
}

#[test]
fn state_diff_names_the_paths_that_differ() {
    let a = json!({"ball": {"x": 1.5, "y": 2}, "score": [1, 2], "mode": "play"});
    let b = json!({"ball": {"x": 1.5000000000000002, "y": 2}, "score": [1, 3], "extra": true, "mode": "play"});
    assert_eq!(
        state_diff(&a, &b, 10),
        vec!["ball.x: 1.5 vs 1.5000000000000002", "extra: (missing) vs true", "score.1: 2 vs 3"]
    );
    assert_eq!(state_diff(&a, &b, 1).len(), 1);
    assert!(state_diff(&a, &a, 10).is_empty());
    assert!(state_diff(&json!({"p": 255.0}), &json!({"p": 255}), 10).is_empty());
}

/// The typed messages write the bytes the `json!` ones did.
#[test]
fn typed_messages_keep_their_bytes() {
    let mut b = HashBatch { pending: vec![(1, 7), (2, 8), (3, 9)], every: 1 };
    let old = json!({"type": "hash", "tick": 3, "hash": 9, "every": 1, "earlier": [7, 8]});
    assert_eq!(encode(&b.flush().unwrap()), encode(&old));
    b.pending = vec![(4, 1)];
    assert_eq!(encode(&b.flush().unwrap()), encode(&json!({"type": "hash", "tick": 4, "hash": 1})));
    let e = [(3, json!({"a": 1, "b": 2})), (2, json!({"a": 1, "b": 3})), (1, json!({"a": 1, "b": 3})), (0, json!({"c": 1}))];
    let old = json!({"type": "inputs", "inputs": [{"tick": 3, "input": {"a": 1, "b": 2}}, {"tick": 2, "changed": {"b": 3}}, {"tick": 1}, {"tick": 0, "input": {"c": 1}}], "player": 1});
    let text = pack(&e, Some(1), 10_000).unwrap();
    assert_eq!(text, encode(&old));
    let got = unpack(&decode(&text).unwrap());
    assert_eq!(got.len(), 4);
    assert_eq!(encode(&got[1]), encode(&json!({"type": "input", "player": 1, "tick": 2, "input": {"a": 1, "b": 3}})));
    assert!(unpack(&json!({"type": "inputs", "inputs": []})).is_empty(), "no player");
}

#[test]
fn messages_are_kyaml_and_json_is_accepted() {
    let m = json!({"type": "input", "tick": 3, "input": {"keys": {"up": true}, "mouse": {"x": 12.0, "y": 0.5}}});
    let text = encode(&m);
    assert!(text.contains("type: \"input\"") && text.starts_with('{') && !text.contains('\n'), "not KYAML: {text}");
    assert!(decode("type: input\ntick: 3").is_err(), "block YAML is version 1");
    let back = decode(&text).unwrap();
    assert_eq!(back["input"]["mouse"]["x"], json!(12), "whole floats become integers");
    assert_eq!(back["input"]["mouse"]["y"], json!(0.5));
    assert_eq!(decode(r#"{"type": "leave", "player": 1}"#).unwrap()["player"], json!(1));
    assert!(decode("- not a map").is_err());
}

#[test]
fn room_names_come_from_the_path() {
    assert_eq!(room_of("ws://localhost:7878/pong-1"), "pong-1");
    assert_eq!(room_of("ws://localhost:7878/a/b?x=1"), "a/b");
    assert_eq!(room_of("ws://localhost:7878"), "lobby");
    assert_eq!(room_of("ws://localhost:7878/"), "lobby");
}

#[test]
fn lockstep_waits_for_every_player() {
    let neutral = json!({"keys": {}});
    let mut l = Lockstep::new(0, 2, 2, &neutral);
    // The first `delay` ticks are neutral for everyone.
    for t in 0..2 {
        assert!(l.ready());
        assert_eq!(l.local(json!({"me": t})), Some(t + 2));
        assert_eq!(l.take(), vec![neutral.clone(), neutral.clone()]);
    }
    // Tick 2 has our input but not player 1's.
    assert!(!l.ready());
    assert_eq!(l.waiting_for(), vec![1]);
    l.receive(1, 3, json!({"them": 3}));
    assert!(!l.ready());
    l.receive(1, 2, json!({"them": 2}));
    assert!(l.ready());
    assert_eq!(l.take(), vec![json!({"me": 0}), json!({"them": 2})]);
    l.receive(1, 0, json!("late")); // already run: dropped
    assert_eq!(l.take(), vec![json!({"me": 1}), json!({"them": 3})]);
    // Our input for a tick that is already here (replayed from the
    // relay's log) is not sampled again.
    l.receive(0, 6, json!({"me": "logged"}));
    assert_eq!(l.local(json!({"me": "now"})), None);
    assert!(l.has(0, 6) && !l.has(1, 6));
}

/// A restarted engine, back in its seat, replays the relay's log. Until its
/// own input for a tick arrives it waits, however slowly the log comes:
/// sampling a new one would run (and send) something the others never ran.
#[test]
fn rejoining_waits_for_our_own_logged_input() {
    let neutral = json!({"keys": {}});
    let start = json!({"players": 2, "delay": 2});
    let mut l = Lockstep::new(0, 2, 2, &neutral);
    l.seat(&start, Some(4));
    let mut r = Rollback::new(0, 2, 2, ROLLBACK_WINDOW, &neutral);
    r.seat(&start, Some(4));
    for _ in 0..2 {
        assert_eq!(l.local(json!("now")), None);
        l.take();
        assert_eq!(r.local(json!("now")), None);
        r.run(r.next);
    }
    // The other's half of the log is here, ours is not.
    for t in 2..4 {
        l.receive(1, t, json!("them"));
        r.receive(1, t, json!("them"));
    }
    assert_eq!((l.waiting_for(), r.confirmed()), (vec![0], 2));
    for t in 2..4 {
        l.receive(0, t, json!("logged"));
        r.receive(0, t, json!("logged"));
    }
    // From `resume` on, our input is ours to make again.
    assert_eq!((l.local(json!("now")), r.local(json!("now"))), (Some(4), Some(4)));
    assert_eq!(l.take(), vec![json!("logged"), json!("them")]);
    assert_eq!(r.run(2).inputs, vec![json!("logged"), json!("them")]);
}

/// tests/net/rollback-vectors.yaml.
#[test]
fn rollback_vectors() {
    let v = decode(include_str!("../../../../tests/net/rollback-vectors.yaml")).unwrap();
    let cases = v["without-edges"].as_array().unwrap();
    for c in cases {
        assert_eq!(without_edges(&c["in"]), c["out"], "without_edges({})", c["in"]);
    }
    let mut checked = cases.len();
    for case in v["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let n = |k: &str| case[k].as_u64().unwrap();
        let mut r = Rollback::new(n("me") as usize, n("players") as usize, n("delay"), n("window"), &case["neutral"]);
        for (i, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let at = format!("{name}, step {i}: {step}");
            let tick = |v: &Value| v.as_u64().unwrap();
            if let Some(input) = step.get("local") {
                assert_eq!(json!(r.local(input.clone())), step["tick"], "{at}");
            } else if let Some(m) = step.get("receive") {
                r.receive(m["player"].as_u64().unwrap() as usize, tick(&m["tick"]), m["input"].clone());
            } else if let Some(t) = step.get("run") {
                let s = r.run(tick(t));
                assert_eq!(s.tick, tick(t), "{at}");
                if let Some(want) = step.get("inputs") {
                    assert_eq!(&json!(s.inputs), want, "{at}");
                }
                if let Some(want) = step.get("predicted") {
                    assert_eq!(&json!(s.predicted), want, "{at}");
                }
            } else if let Some(times) = step.get("advance") {
                for _ in 0..tick(times) {
                    r.run(r.next);
                }
            } else if let Some(m) = step.get("predicted") {
                assert_eq!(r.predicted(m["player"].as_u64().unwrap() as usize, tick(&m["tick"])), step["input"], "{at}");
            } else if let Some(m) = step.get("skip") {
                let rtt = m["rtt"].as_f64().unwrap();
                let said: Vec<u64> = (0..tick(&m["times"])).filter(|_| r.should_skip(rtt)).collect();
                assert_eq!(json!(said), step["skipped"], "{at}");
            } else if let Some(want) = step.get("expect").and_then(Value::as_object) {
                let got = json!({
                    "next": r.next,
                    "confirmed": r.confirmed(),
                    "settled": r.settled(),
                    "rollback_to": r.rollback_to(),
                    "can_advance": r.can_advance(),
                    "waiting_for": r.waiting_for(),
                });
                for (k, w) in want {
                    assert_eq!(&got[k], w, "{at}: {k}");
                }
            } else {
                panic!("{at}: unknown step");
            }
            checked += 1;
        }
    }
    assert!(checked > 50, "only {checked} checks ran");
}

fn open_start(seated: &[usize]) -> Value {
    json!({"type": "start", "seed": 1, "players": 3, "delay": 2, "seats": "open", "seated": seated})
}

/// In an open room (#485) a seat counts from its `joined` tick to its
/// `left` tick: nobody waits for an empty seat, its input is null, and
/// `update` hears who came and went on the tick it happened.
#[test]
fn open_seats_change_on_their_tick() {
    let n = json!("n");
    let mut l = Lockstep::new(0, 3, 2, &n);
    l.roster = Roster::of_start(3, &open_start(&[0]));
    assert_eq!(net_env(0, 3, &open_start(&[0])), json!({"me": 0, "players": 3, "seats": "open", "seated": [0]}));
    assert!(l.ready());
    assert_eq!(l.take(), vec![json!("n"), Value::Null, Value::Null]);
    l.take();
    l.receive(0, 2, json!("a2"));
    l.receive(0, 3, json!("a3"));
    let joined = json!({"type": "joined", "player": 2, "tick": 3, "n": 0, "meta": {"name": "Cy"}});
    l.change(&joined).unwrap();
    l.change(&joined).unwrap(); // heard again (a replayed log): once only
    assert!(l.ready());
    assert_eq!(l.changes(), None);
    assert_eq!(l.take(), vec![json!("a2"), Value::Null, Value::Null]);
    assert_eq!(l.waiting_for(), vec![2], "tick 3 waits for the newcomer");
    assert_eq!(l.changes(), Some(json!({"joined": [{"player": 2, "meta": {"name": "Cy"}}]})));
    l.receive(2, 3, json!("c3"));
    let changes = l.changes();
    assert_eq!(with_changes(merged_input(0.0, 3, l.take()), changes), json!({"dt": 0, "tick": 3, "players": ["a3", null, "c3"], "joined": [{"player": 2, "meta": {"name": "Cy"}}]}));
    // Player 0 leaves on 5: only player 2 counts from there.
    l.change(&json!({"type": "left", "player": 0, "tick": 5, "n": 1})).unwrap();
    l.receive(0, 4, json!("a4"));
    l.receive(2, 4, json!("c4"));
    l.receive(2, 5, json!("c5"));
    assert_eq!(l.take(), vec![json!("a4"), Value::Null, json!("c4")]);
    assert_eq!(l.changes(), Some(json!({"left": [{"player": 0}]})));
    assert_eq!(l.take(), vec![Value::Null, Value::Null, json!("c5")]);
    assert!(l.change(&json!({"type": "joined", "player": 1, "tick": 4, "n": 2})).is_err(), "a tick that ran can't change");
    // The newcomer's side: nothing to send before its seat counts.
    let mut me = Lockstep::new(2, 3, 2, &n);
    me.roster = Roster::of_start(3, &open_start(&[0]));
    me.change(&joined).unwrap();
    assert_eq!(me.local(json!("c")), None, "tick 2: not seated yet");
    me.receive(0, 2, json!("a2"));
    me.take();
    assert_eq!(me.local(json!("c3")), Some(3));
}

/// A newcomer whose `joined` is late in the log waits for it before the
/// tick it first sends on: run without it, that input was never sent.
#[test]
fn a_newcomer_waits_for_its_own_seat() {
    let n = json!("n");
    let joined = json!({"type": "joined", "player": 1, "tick": 4, "n": 0});
    let mut l = Lockstep::new(1, 2, 2, &n);
    l.seat(&open_start(&[0]), Some(4));
    let mut r = Rollback::new(1, 2, 2, 8, &n);
    r.seat(&open_start(&[0]), Some(4));
    for t in 2..4 {
        l.receive(0, t, json!("a"));
        r.receive(0, t, json!("a"));
    }
    for t in 0..2 {
        assert!(l.ready() && r.can_advance(), "tick {t} needs no input of ours");
        assert_eq!((l.local(n.clone()), r.local(n.clone())), (None, None));
        l.take();
        r.run(t);
    }
    assert!(!l.ready() && !r.can_advance());
    l.change(&joined).unwrap();
    r.change(&joined).unwrap();
    assert!(l.ready() && r.can_advance());
    assert_eq!((l.local(n.clone()), r.local(n)), (Some(4), Some(4)));
}

/// Rollback in an open room: ticks that ran on the old seats run again
/// once a `joined` says the newcomer counts from an earlier tick.
#[test]
fn rollback_reruns_ticks_a_join_changes() {
    let n = json!("n");
    let mut r = Rollback::new(0, 3, 2, 8, &n);
    r.roster = Roster::of_start(3, &open_start(&[0, 1]));
    for t in 2..10 {
        r.receive(0, t, json!(format!("a{t}")));
    }
    for t in 2..6 {
        r.receive(1, t, json!(format!("b{t}")));
    }
    for t in 0..10 {
        let step = r.run(t);
        assert_eq!((step.inputs[2].clone(), step.predicted[2]), (Value::Null, false), "an empty seat is not guessed");
    }
    assert_eq!((r.settled(), r.confirmed(), r.rollback_to()), (6, 6, None));
    // The relay has every input up to 5: player 2 counts from 6.
    r.change(&json!({"type": "joined", "player": 2, "tick": 6, "n": 0})).unwrap();
    assert_eq!(r.rollback_to(), Some(6), "6 to 9 ran without them");
    assert_eq!(r.waiting_for(), vec![1, 2]);
    for t in 6..10 {
        let step = r.run(t);
        assert!(step.predicted[2], "a guess for the newcomer");
        assert_eq!(step.changes, (t == 6).then(|| json!({"joined": [{"player": 2}]})));
    }
    assert_eq!(r.rollback_to(), None);
    assert!(r.change(&json!({"type": "left", "player": 0, "tick": 3, "n": 1})).is_err(), "3 settled long ago");
}

/// A newcomer catching up runs every tick on real inputs, so each one
/// settles as it runs: the step still says who sat down on it (their own
/// sit-down too), though the seats have folded it in by then.
#[test]
fn rollback_step_keeps_a_settled_ticks_changes() {
    let n = json!("n");
    let mut r = Rollback::new(1, 2, 2, 8, &n);
    r.seat(&open_start(&[0]), None);
    r.change(&json!({"type": "joined", "player": 1, "tick": 5, "n": 0, "meta": {"name": "Bob"}})).unwrap();
    for t in 2..9 {
        r.receive(0, t, json!(format!("a{t}")));
    }
    for t in 5..9 {
        r.receive(1, t, json!(format!("b{t}")));
    }
    for t in 0..9 {
        let step = r.run(t);
        assert_eq!(r.settled(), t + 1, "{t} settles as it runs");
        assert_eq!(step.changes, (t == 5).then(|| json!({"joined": [{"player": 1, "meta": {"name": "Bob"}}]})), "tick {t}");
    }
}

/// A tick a join landed on that runs again in a re-run, and settles as
/// it does, still hands its `joined` to that run (#638: the re-run lost
/// it, so every machine agreed on a state that never saw the join).
#[test]
fn rollback_rerun_keeps_a_joins_changes() {
    let n = json!("n");
    let mut r = Rollback::new(0, 2, 2, 8, &n);
    r.seat(&open_start(&[0]), None);
    r.change(&json!({"type": "joined", "player": 1, "tick": 4, "n": 0, "meta": {"name": "Bo"}})).unwrap();
    for t in 2..8 {
        r.local(json!(format!("a{t}")));
        r.receive(0, t, json!(format!("a{t}")));
        assert_eq!(r.run(t.saturating_sub(2)).changes.is_some(), t == 6, "first runs: only 4 has the join");
    }
    // Bo's real inputs arrive: 4 and 5 ran on guesses that were wrong.
    for t in 4..8 {
        r.receive(1, t, json!(format!("b{t}")));
    }
    assert_eq!(r.rollback_to(), Some(4));
    let to = r.next;
    for t in 4..to {
        let step = r.run(t);
        assert_eq!(step.changes, (t == 4).then(|| json!({"joined": [{"player": 1, "meta": {"name": "Bo"}}]})), "re-run of {t}");
    }
    assert!(r.settled() > 4, "4 settled during the re-run");
}

/// A newcomer in a seat somebody left is guessed from the neutral input
/// until their own arrives, not from what the seat's last player sent.
#[test]
fn rollback_guesses_a_newcomer_from_neutral() {
    let n = json!("n");
    let mut r = Rollback::new(0, 2, 2, 8, &n);
    r.roster = Roster::of_start(2, &open_start(&[0, 1]));
    for t in 2..8 {
        r.receive(0, t, json!(format!("a{t}")));
    }
    for t in 2..4 {
        r.receive(1, t, json!(format!("b{t}")));
    }
    r.change(&json!({"type": "left", "player": 1, "tick": 4, "n": 0})).unwrap();
    for t in 0..6 {
        r.run(t);
    }
    assert_eq!(r.settled(), 6, "4 and 5 need nobody in seat 1");
    // Somebody else takes seat 1 on 6 (the left on 4 has settled: folded).
    r.change(&json!({"type": "joined", "player": 1, "tick": 6, "n": 1})).unwrap();
    let step = r.run(6);
    assert_eq!((step.inputs[1].clone(), step.predicted[1]), (n.clone(), true), "not b3");
    assert_eq!(r.predicted(1, 7), n);
    r.receive(1, 6, json!("c6"));
    assert_eq!(r.predicted(1, 7), json!("c6"));
    assert_eq!(r.rollback_to(), Some(6), "6 ran on the guess");

    // A seat that changes hands within the unsettled ticks: the old
    // player's inputs before the join are not the newcomer's.
    let mut r = Rollback::new(0, 2, 0, 8, &n);
    r.roster = Roster::of_start(2, &open_start(&[0, 1]));
    r.receive(1, 0, json!("b0"));
    r.receive(1, 1, json!("b1"));
    r.change(&json!({"type": "left", "player": 1, "tick": 2, "n": 0})).unwrap();
    r.change(&json!({"type": "joined", "player": 1, "tick": 3, "n": 1})).unwrap();
    assert_eq!(r.settled(), 0, "player 0 sent nothing yet");
    assert_eq!(r.predicted(1, 3), n);
    r.receive(1, 3, json!("c3"));
    assert_eq!(r.predicted(1, 5), json!("c3"));
}

#[test]
fn rollback_forgets_settled_inputs() {
    let n = json!({"keys": {}});
    let mut r = Rollback::new(0, 2, 2, ROLLBACK_WINDOW, &n);
    for t in 0..1000u64 {
        r.local(n.clone());
        if t >= 2 {
            r.receive(1, t, n.clone());
        }
        r.run(r.next);
        assert!(r.inputs.len() <= 4 && r.ran.len() <= 1, "tick {t}: {} inputs, {} ran", r.inputs.len(), r.ran.len());
    }
    assert_eq!(r.settled(), 1000);
}

#[test]
fn player_input_leaves_out_what_is_this_machines() {
    let p = player_input(json!({
        "dt": 0.1, "tick": 3, "keys": ["a"],
        "music": {"name": "waltz", "pos": 1.5, "playing": true},
        "press-times": {"a": 0.004},
        "preedit": {"text": "ni", "cursor": null}
    }));
    assert!(p.get("press-times").is_none());
    assert!(p.get("preedit").is_none() && p.get("music").is_none() && p.get("dt").is_none() && p.get("tick").is_none());
    assert_eq!(p["keys"], json!(["a"]));
}

#[test]
fn merged_dt_is_canonical() {
    assert_eq!(merged_input(0.0, 5, vec![])["dt"], json!(0));
    assert_eq!(merged_input(1.0 / 60.0, 5, vec![])["dt"], json!(1.0 / 60.0));
}

#[test]
fn edges() {
    assert!(!has_edge(&json!({"pressed": {}, "text": "", "pads": []})));
    assert!(has_edge(&json!({"pressed": {"space": true}})));
    assert!(has_edge(&json!({"text": "a"})));
    assert!(has_edge(&json!({"pads": [{"pressed": {"a": true}}]})));
    assert!(!has_edge(&json!({"touches": [{"id": 0, "pressed": false, "released": false}]})));
    assert!(has_edge(&json!({"touches": [{"id": 0, "pressed": false, "released": true}]})));
}

#[test]
fn relay_urls() {
    assert_eq!(token_of("ws://h:1/room?token=abc&x=1").as_deref(), Some("abc"));
    assert_eq!(token_of("ws://h:1/room"), None);
    assert_eq!(login_param("ws://h:1/room?token=t&login=abc.def.ghi").as_deref(), Some("abc.def.ghi"));
    assert_eq!(login_param("ws://h:1/room?login=#x"), None);
    assert_eq!(room_url("ws://h:7878", "pong-1"), "ws://h:7878/pong-1");
    assert_eq!(room_url("wss://h/old/?token=t", "r"), "wss://h/r?token=t");
    assert_eq!(clean_room("  My room #2! "), "My-room--2");
    assert_eq!(without_query("wss://h/r?token=t&login=a.b.c#x"), "wss://h/r");
}

#[test]
fn hellos_carry_the_runtime_token_and_login() {
    let h = hello_message("r", "G", 2, 4, "ws://h/r?token=t", "ysc 1", Some("from-env"));
    assert_eq!(
        h,
        json!({"type": "hello", "room": "r", "game": "G", "players": 2, "delay": 4, "version": VERSION,
            "runtime": "ysc 1", "token": "t", "login": "from-env"})
    );
    // The URL's login wins; no login, no key.
    assert_eq!(hello_message("r", "G", 2, 4, "ws://h/r?login=url", "ysc", Some("env"))["login"], json!("url"));
    assert!(hello_message("r", "G", 2, 4, "ws://h/r", "ysc", Some("")).get("login").is_none());
    let r = rejoin_message("ws://h/room-1?token=t", "G", "s3cret", 120, "libys", None);
    assert_eq!((&r["room"], &r["rejoin"], &r["from"], &r["players"]), (&json!("room-1"), &json!("s3cret"), &json!(120), &json!(0)));
    let l = list_message("G", "ws://h?token=t", "ysc", None);
    assert_eq!(l, json!({"type": "list", "game": "G", "version": VERSION, "runtime": "ysc", "token": "t"}));
}

#[test]
fn seats_keep_their_secrets() {
    assert_eq!(secrets_key("ws://h:1/r?token=x", "G"), "ws://h:1/r\nG");
    let mut s = Seats::read("");
    assert_eq!(s.text(), None);
    s.keep(0, "a");
    s.keep(1, "b");
    let text = s.text().unwrap();
    let mut back = Seats::read(&text);
    assert_eq!(back.all(), vec!["a", "b"]);
    assert!(back.forget(0) && !back.forget(0));
    assert_eq!(back.all(), vec!["b"]);
    assert!(back.forget(1));
    assert_eq!(back.text(), None);
    assert!(Seats::read("not json").all().is_empty());
    assert!(Seats::read("[1, 2]").all().is_empty());
}
