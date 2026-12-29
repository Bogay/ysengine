//! `gay fuzz` end to end: it finds a game's mistakes, saves them as recordings that play back, and
//! leaves a sound game alone; a game's `fuzz-key` or a recording takes it farther in.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A game folder with this `update` body (the state has x, n and items).
fn game(name: &str, update: &str) -> PathBuf {
    let dir = gay_test_tmp::dir().join(format!("gay-fuzz-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = format!(
        "!ys-0\ndefn config()::\n  title: Fuzzed\n  width: 320\n  height: 180\n  tick-rate: 60\n\ndefn init(env):\n  =>: fx({{\"x\" 160 \"n\" 0 \"items\" vector(1 2 3)}} {{\"load\" \"main\"}})\n\ndefn update(s in):\n  s =: assoc(s \"n\" (s.n + 1))\n{update}\ndefn view(s)::\n- rect:: vector(s.x 80 10 10)\n  color: white\n"
    );
    std::fs::write(dir.join("main.ys"), src).unwrap();
    dir
}

fn fuzz(dir: &Path, more: &[&str]) -> (Output, PathBuf) {
    let out = dir.join("found");
    let run = Command::new(env!("CARGO_BIN_EXE_gay"))
        .arg("fuzz")
        .arg(dir)
        .args(["--fuzz-seed", "1", "--out"])
        .arg(&out)
        .args(more)
        .output()
        .unwrap();
    (run, out)
}

/// `fuzz` for a mistake that takes many runs to reach. `--time` is seconds, not runs, so a busy
/// machine may not get there: then once more with a lot of time.
fn fuzz_far(dir: &Path, more: &[&str]) -> (Output, PathBuf) {
    let with = |secs| fuzz(dir, &[&["--time", secs], more].concat());
    let first = with("6");
    if first.0.status.code() == Some(0) { with("60") } else { first }
}

fn recordings(out: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(out).map(|d| d.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    found.sort();
    found
}

#[test]
fn an_error_is_found_saved_and_plays_back() {
    // Walking off the right edge reads past the list.
    let dir = game("error", "  cond:\n    in.keys.left: assoc(s \"x\" (s.x - 2))\n    in.keys.right: assoc(s \"x\" (s.x + 2))\n    (s.x > 400): assoc(s \"got\" nth(s.items 7))\n    else: s\n");
    let (run, out) = fuzz(&dir, &["--time", "3"]);
    let text = String::from_utf8_lossy(&run.stdout);
    assert_eq!(run.status.code(), Some(1), "{text}\n{}", String::from_utf8_lossy(&run.stderr));
    assert!(text.contains("keys left mouse-left right"), "{text}");
    assert!(text.contains("FAIL  update(): main.ys:16:") && text.contains("index 7 out of bounds"), "{text}");
    assert!(text.contains("1 problem"), "{text}");
    let found = recordings(&out);
    assert_eq!(found.len(), 1, "the same mistake is saved once: {found:?}");
    // The recording has a whole header and ends at the update that fails.
    let rec = std::fs::read_to_string(&found[0]).unwrap();
    let head: serde_json::Value = serde_json::from_str(rec.lines().next().unwrap()).unwrap();
    assert_eq!(head["seed"], 1);
    assert_eq!(head["locales"], serde_json::json!([]));
    assert!(head["scenes"].is_string() && head["format"].is_number(), "{head}");
    let updates = rec.lines().count() - 1;
    assert!(text.contains(&format!("(update {updates}")), "{text}");
    // `gay shot --input` runs it into the same error.
    let shot = Command::new(env!("CARGO_BIN_EXE_gay")).arg("shot").arg(&dir).arg("--input").arg(&found[0]).arg("--out").arg(dir.join("shot.png")).output().unwrap();
    let err = String::from_utf8_lossy(&shot.stderr);
    assert!(!shot.status.success() && err.contains("index 7 out of bounds"), "{err}");
    assert!(err.contains(&format!("(tick {})", updates - 1)), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn nan_in_the_state_and_an_endless_update_are_problems() {
    let dir = game("nan", "  if in.keys.space:\n    assoc: s \"speed\" sqrt(-1.0)\n    else: s\n");
    let (run, out) = fuzz(&dir, &["--time", "3"]);
    let text = String::from_utf8_lossy(&run.stdout);
    assert_eq!(run.status.code(), Some(1), "{text}\n{}", String::from_utf8_lossy(&run.stderr));
    assert!(text.contains("FAIL  the state's speed is NaN"), "{text}");
    assert_eq!(recordings(&out).len(), 1);
    let _ = std::fs::remove_dir_all(&dir);

    // One NaN spreads: the first is the problem, not what came of it by the time it was seen.
    let dir = game("spread", "  s =: if(get(s \"zspeed\") assoc(s \"n\" (s.n + s.zspeed)) s)\n  if in.keys.space:\n    assoc: s \"zspeed\" sqrt(-1.0)\n    else: s\n");
    let (run, out) = fuzz(&dir, &["--time", "3"]);
    let text = String::from_utf8_lossy(&run.stdout);
    assert!(text.contains("FAIL  the state's zspeed is NaN") && text.contains("1 problem") && !text.contains("warn"), "{text}");
    assert_eq!(recordings(&out).len(), 1);
    let _ = std::fs::remove_dir_all(&dir);

    let dir = game("hang", "  if in.keys.space:\n    loop i 0: recur(i + 1)\n    else: s\n");
    let (run, out) = fuzz(&dir, &["--time", "3", "--step-limit", "100"]);
    let text = String::from_utf8_lossy(&run.stdout);
    assert_eq!(run.status.code(), Some(1), "{text}\n{}", String::from_utf8_lossy(&run.stderr));
    assert!(text.contains("FAIL  update(): ") && text.contains("this kept running"), "{text}");
    assert_eq!(recordings(&out).len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_sound_game_passes_and_runs_do_not_leak_into_each_other() {
    // It saves on space, and stops when a run starts with a slot already saved: only a save
    // left over from an earlier run could do that.
    let dir = game(
        "sound",
        "  cond:\n    ((s.n == 1) && get(get(in \"load\") \"main\")): assoc(s \"got\" nth(s.items 7))\n    in.keys.space: fx(s {\"save\" {\"n\" s.n} \"slot\" \"main\"})\n    in.keys.left: assoc(s \"x\" (s.x - 2))\n    else: s\n",
    );
    let (run, out) = fuzz(&dir, &["--time", "3", "--depth", "50", "--keys", "space,left"]);
    let text = String::from_utf8_lossy(&run.stdout);
    assert_eq!(run.status.code(), Some(0), "{text}\n{}", String::from_utf8_lossy(&run.stderr));
    assert!(text.contains("keys space left") && text.contains("nothing found") && !text.contains("warn"), "{text}");
    assert!(recordings(&out).is_empty());
    // Nothing was written into the game's folder either.
    assert!(!dir.join("saves").exists() && !dir.join("user").exists());
    // With the slot there from the start (--saves), the same check fires at once.
    let saves = dir.join("slots");
    std::fs::create_dir_all(&saves).unwrap();
    std::fs::write(saves.join("main.json"), "{\"n\": 3}").unwrap();
    let (run, _) = fuzz(&dir, &["--time", "3", "--saves", saves.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&run.stdout);
    assert_eq!(run.status.code(), Some(1), "{text}");
    assert!(text.contains("index 7 out of bounds  (update 1)"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_run_ends_when_the_game_quits() {
    // Escape quits; an update after that would fail, but a player's game never gets one.
    let dir = game("quit", "  cond:\n    get(s \"over\"): assoc(s \"got\" nth(s.items 7))\n    in.keys.escape: fx(assoc(s \"over\" true) {\"quit\" true})\n    else: s\n");
    let (run, out) = fuzz(&dir, &["--time", "2"]);
    let text = String::from_utf8_lossy(&run.stdout);
    assert_eq!(run.status.code(), Some(0), "{text}\n{}", String::from_utf8_lossy(&run.stderr));
    assert!(text.contains("nothing found") && !text.contains("warn"), "{text}");
    assert!(recordings(&out).is_empty());

    // Neither do runs start from the update that quits at the end of a recording.
    let rec = dir.join("quit.jsonl");
    std::fs::write(&rec, format!("{{\"seed\": 1}}\n{}{{\"keys\": {{\"escape\": true}}}}\n", "{}\n".repeat(70))).unwrap();
    let (run, out) = fuzz(&dir, &["--time", "2", "--input", rec.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&run.stdout);
    assert_eq!(run.status.code(), Some(0), "{text}\n{}", String::from_utf8_lossy(&run.stderr));
    assert!(text.contains("nothing found") && !text.contains("warn") && recordings(&out).is_empty(), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Three rooms in a row, each 150 updates of walking right; the third one's far wall reads past
/// a list. `more` is added to the source (the game's fuzz hooks).
fn rooms(name: &str, more: &str) -> PathBuf {
    let dir = game(
        name,
        "  s =:\n    cond:\n      in.keys.left: assoc(s \"x\" (s.x - 2))\n      in.keys.right: assoc(s \"x\" (s.x + 2))\n      else: s\n  room =: get(s \"room\" 1)\n  cond:\n    ((s.x >= 300) && (room < 3)): assoc(s \"room\" (room + 1) \"x\" 0)\n    (s.x >= 300): assoc(s \"got\" nth(s.items 7))\n    else: s\n",
    );
    let main = dir.join("main.ys");
    let src = std::fs::read_to_string(&main).unwrap();
    std::fs::write(&main, format!("{src}\n{more}")).unwrap();
    dir
}

#[test]
fn a_fuzz_key_leads_runs_through_the_rooms() {
    // 100 updates a run can't cross a room, let alone three: on its own the fuzzer finds nothing.
    let dir = rooms("unguided", "");
    let (run, out) = fuzz(&dir, &["--time", "3", "--depth", "100"]);
    let text = String::from_utf8_lossy(&run.stdout);
    assert_eq!(run.status.code(), Some(0), "{text}\n{}", String::from_utf8_lossy(&run.stderr));
    assert!(text.contains("the game has no fuzz-key(state), so every run starts after init") && text.contains("nothing found"), "{text}");
    assert!(!text.contains("cells") && recordings(&out).is_empty(), "{text}");
    let _ = std::fs::remove_dir_all(&dir);

    // With a cell for every room and 40 pixels, runs start from ever farther right.
    let dir = rooms("guided", "defn fuzz-key(s): vector(get(s \"room\" 1) quot(s.x 40))\n");
    let (run, out) = fuzz_far(&dir, &["--depth", "100"]);
    let text = String::from_utf8_lossy(&run.stdout);
    assert_eq!(run.status.code(), Some(1), "{text}\n{}", String::from_utf8_lossy(&run.stderr));
    assert!(text.contains("guided by the game's fuzz-key") && text.contains(" cells, 1 problem"), "{text}");
    assert!(text.contains("FAIL  update(): ") && text.contains("index 7 out of bounds") && !text.contains("warn"), "{text}");
    // The recording goes from init through all three rooms, far more than one run's updates,
    // and plays back: going on from a start point is the same as playing from the start.
    let found = recordings(&out);
    assert_eq!(found.len(), 1, "{found:?}");
    let updates = std::fs::read_to_string(&found[0]).unwrap().lines().count() - 1;
    assert!(updates >= 370, "{updates} updates can't cross three rooms");
    let shot = Command::new(env!("CARGO_BIN_EXE_gay")).arg("shot").arg(&dir).arg("--input").arg(&found[0]).arg("--out").arg(dir.join("shot.png")).output().unwrap();
    let err = String::from_utf8_lossy(&shot.stderr);
    assert!(!shot.status.success() && err.contains("index 7 out of bounds") && err.contains(&format!("(tick {})", updates - 1)), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_recording_gives_runs_a_start_deep_in_the_game() {
    let dir = rooms("input", "");
    // Hand-written: hold right through two rooms and half of the third (70 + 150 + 80 updates).
    let rec = dir.join("walk.jsonl");
    let mut lines = vec!["{\"seed\": 5, \"saves\": {\"main\": {\"n\": 2}}}".to_string()];
    lines.extend((0..300).map(|_| "{\"keys\": {\"right\": true}}".to_string()));
    std::fs::write(&rec, lines.join("\n")).unwrap();
    let (run, out) = fuzz_far(&dir, &["--depth", "100", "--input", rec.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&run.stdout);
    assert_eq!(run.status.code(), Some(1), "{text}\n{}", String::from_utf8_lossy(&run.stderr));
    // The recording's seed and save slots are the session's.
    assert!(text.contains(": seed 5,") && text.contains("runs start after init and along the recording"), "{text}");
    assert!(text.contains("FAIL  update(): ") && text.contains("index 7 out of bounds") && !text.contains("warn"), "{text}");
    let found = recordings(&out);
    assert_eq!(found.len(), 1, "{found:?}");
    let saved = std::fs::read_to_string(&found[0]).unwrap();
    let head: serde_json::Value = serde_json::from_str(saved.lines().next().unwrap()).unwrap();
    assert_eq!((&head["seed"], &head["saves"]["main"]["n"]), (&serde_json::json!(5), &serde_json::json!(2)), "{head}");
    assert!(saved.lines().count() > 301, "it goes on from the recording");

    // A recording that breaks the game by itself is said so, not fuzzed.
    lines.extend((0..80).map(|_| "{\"keys\": {\"right\": true}}".to_string()));
    std::fs::write(&rec, lines.join("\n")).unwrap();
    let (run, _) = fuzz(&dir, &["--time", "3", "--input", rec.to_str().unwrap()]);
    let err = String::from_utf8_lossy(&run.stderr);
    assert!(!run.status.success() && err.contains("the recording itself runs into a problem at update 370"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_fuzz_check_names_what_is_wrong_and_a_broken_hook_is_not_the_games_fault() {
    let dir = rooms("check", "defn fuzz-check(s):\n  when (s.x < 100): str(\"x fell to \" s.x)\n");
    let (run, out) = fuzz(&dir, &["--time", "3"]);
    let text = String::from_utf8_lossy(&run.stdout);
    assert_eq!(run.status.code(), Some(1), "{text}\n{}", String::from_utf8_lossy(&run.stderr));
    assert!(text.contains("FAIL  fuzz-check: x fell to 98"), "{text}");
    assert_eq!(recordings(&out).len(), 1, "x fell to 98 and to 96 are one problem");
    let _ = std::fs::remove_dir_all(&dir);

    // Hooks that fail are warned about once each, and the game still passes.
    let dir = rooms("hooks", "defn fuzz-key(s): nth(s.items 9)\ndefn fuzz-check(s): nth(s.items 8)\n");
    let (run, out) = fuzz(&dir, &["--time", "2", "--depth", "50"]);
    let text = String::from_utf8_lossy(&run.stdout);
    assert_eq!(run.status.code(), Some(0), "{text}\n{}", String::from_utf8_lossy(&run.stderr));
    assert_eq!(text.matches("warn  fuzz-key itself failed").count(), 1, "{text}");
    assert_eq!(text.matches("warn  fuzz-check itself failed").count(), 1, "{text}");
    assert!(text.contains("nothing found") && recordings(&out).is_empty(), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_find_is_shortened_to_what_it_takes_and_json_says_the_same() {
    // 121 updates of right take x past 400; the first update after them without left or right fails.
    let dir = game("short", "  cond:\n    in.keys.left: assoc(s \"x\" (s.x - 2))\n    in.keys.right: assoc(s \"x\" (s.x + 2))\n    (s.x > 400): assoc(s \"got\" nth(s.items 7))\n    else: s\n");
    let (run, out) = fuzz(&dir, &["--time", "3", "--json"]);
    let text = String::from_utf8_lossy(&run.stdout);
    assert_eq!(run.status.code(), Some(1), "{text}\n{}", String::from_utf8_lossy(&run.stderr));
    // Every line is JSON: a start, the problem, an end.
    let events: Vec<serde_json::Value> = text.lines().map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{e}: {l}"))).collect();
    assert_eq!(events[0]["event"], "start");
    assert_eq!(events[0]["keys"], serde_json::json!(["left", "mouse-left", "right"]));
    let end = events.last().unwrap();
    assert_eq!((&end["event"], &end["problems"]), (&serde_json::json!("end"), &serde_json::json!(1)));
    let problem = events.iter().find(|e| e["event"] == "problem").expect("a problem");
    assert_eq!(problem["kind"], "error");
    assert!(problem["message"].as_str().unwrap().contains("index 7 out of bounds"), "{problem}");
    assert_eq!(problem["update"], 122, "{problem}");
    assert!(problem["found-at"].as_u64().unwrap() > 122, "{problem}");
    let found = recordings(&out);
    assert_eq!(problem["file"].as_str().map(PathBuf::from).as_ref(), found.first(), "{problem}");
    // The recording is those 122 updates: right held, then let go (pressed and released fit).
    let rec = std::fs::read_to_string(&found[0]).unwrap();
    let inputs: Vec<serde_json::Value> = rec.lines().skip(1).map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(inputs.len(), 122);
    assert!(inputs[..121].iter().all(|i| i["keys"]["right"] == true && i["keys"]["left"].is_null()), "{rec}");
    assert_eq!(inputs[0]["pressed"]["right"], true);
    assert!(inputs[1..121].iter().all(|i| i["pressed"]["right"].is_null()), "pressed once only");
    assert_eq!(inputs[121]["released"]["right"], true);
    // --shrink 0 keeps the recording as it was found.
    let (run, out) = fuzz(&dir, &["--time", "3", "--shrink", "0"]);
    let text = String::from_utf8_lossy(&run.stdout);
    assert!(text.contains("FAIL") && !text.contains("shortened"), "{text}");
    assert!(std::fs::read_to_string(&recordings(&out)[0]).unwrap().lines().count() - 1 > 122);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_shortened_recording_holds_the_answers_where_they_are_asked_for() {
    // The twentieth update reads a slot back; space after that fails.
    let dir = game("answers", "  s =: if(get-in(in [\"load\" \"gold\" \"n\"]) assoc(s \"rich\" true) s)\n  cond:\n    (s.n == 20): fx(s {\"load\" \"gold\"})\n    (in.pressed.space && get(s \"rich\")): assoc(s \"got\" nth(s.items 7))\n    else: s\n");
    let saves = dir.join("slots");
    std::fs::create_dir_all(&saves).unwrap();
    std::fs::write(saves.join("gold.json"), "{\"n\": 3}").unwrap();
    let (run, out) = fuzz(&dir, &["--time", "3", "--saves", saves.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&run.stdout);
    assert_eq!(run.status.code(), Some(1), "{text}\n{}", String::from_utf8_lossy(&run.stderr));
    let rec = std::fs::read_to_string(&recordings(&out)[0]).unwrap();
    let inputs: Vec<serde_json::Value> = rec.lines().skip(1).map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!((inputs.len(), &inputs[20]["load"]["gold"]["n"]), (21, &serde_json::json!(3)), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_state_that_keeps_growing_is_warned_about_and_one_that_grew_once_is_not() {
    // Every update keeps 4,000 more characters.
    let dir = game("grows", "  assoc: s \"items\" conj(s.items apply(str repeat(4000 \"x\")))\n");
    let (run, _) = fuzz(&dir, &["--time", "3"]);
    let text = String::from_utf8_lossy(&run.stdout);
    assert_eq!(run.status.code(), Some(0), "{text}\n{}", String::from_utf8_lossy(&run.stderr));
    assert!(text.contains("warn  the state grew from") && text.contains("in 600 updates"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
    // The tenth update loads a world of 2 MB, which then stays as it is.
    let dir = game("loads", "  if (s.n == 10):\n    assoc: s \"world\" vec(repeat(500 apply(str repeat(4000 \"x\"))))\n    else: s\n");
    let (run, _) = fuzz(&dir, &["--time", "3"]);
    let text = String::from_utf8_lossy(&run.stdout);
    assert_eq!(run.status.code(), Some(0), "{text}\n{}", String::from_utf8_lossy(&run.stderr));
    assert!(text.contains("nothing found") && !text.contains("warn"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}
