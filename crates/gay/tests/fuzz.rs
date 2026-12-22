//! `gay fuzz` end to end: it finds a game's mistakes, saves them as recordings that play back, and
//! leaves a sound game alone.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A game folder with this `update` body (the state has x, n and items).
fn game(name: &str, update: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gay-fuzz-{}-{name}", std::process::id()));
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
    assert!(text.contains(&format!("(update {updates})")), "{text}");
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
    let _ = std::fs::remove_dir_all(&dir);
}
