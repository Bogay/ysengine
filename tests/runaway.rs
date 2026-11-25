//! The watchdogs end to end: game code that runs away (an endless loop, an
//! allocation that never stops, recursion with no end, an infinite seq
//! realized, a loop that catches its own time-limit error) in init, update
//! or view is stopped by the time limit, the memory limit or the stack
//! budget. The engine says why and exits cleanly (no panic, no abort), and
//! the editor hosting such a game keeps answering and shows the error.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

/// The runaways, as Clojure bodies, and what the engine says about each.
const RUNAWAYS: &[(&str, &str, &str)] = &[
    ("loop", "(loop [n 0] (recur (inc n)))", "kept running"),
    ("alloc", "(loop [v []] (recur (conj v [1 2 3])))", "memory went over its limit"),
    ("recursion", "((fn f [n] (inc (f n))) 0)", "stack overflow"),
    ("infinite-seq", "(count (vec (range)))", "infinite seq"),
    ("catching-loop", "(loop [] (try (loop [n 0] (recur (inc n))) (catch Exception e nil)) (recur))", "kept running"),
];

/// A game whose `phase` (init, update or view) runs `body` (update on its
/// second tick, so the first one passes).
fn game(tag: &str, phase: &str, body: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gay-runaway-{tag}-{phase}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (init, update, view) = match phase {
        "init" => ("bad()", "s", "vector()"),
        "update" => ("hash-map(\"n\" 0)", "if((s.n == 1) bad() assoc(s \"n\" inc(s.n)))", "vector()"),
        _ => ("hash-map(\"n\" 0)", "assoc(s \"n\" inc(s.n))", "if((s.n == 1) bad() vector())"),
    };
    let main = format!(
        "!ys-0\ndefn bad(): !clj {body}\ndefn init(env): {init}\ndefn update(s in): {update}\ndefn view(s): {view}\n"
    );
    std::fs::write(dir.join("main.ys"), main).unwrap();
    dir
}

fn engine() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_gay-engine"));
    c.current_dir(root());
    c
}

#[test]
fn runaway_game_code_is_stopped_with_a_reason() {
    // One at a time: the allocation case takes the memory limit's worth.
    let mut cases = Vec::new();
    for (tag, body, why) in RUNAWAYS {
        for phase in ["init", "update", "view"] {
            // Every kind in update; the two limits in every phase.
            if phase == "update" || matches!(*tag, "loop" | "alloc") {
                cases.push((*tag, phase, *body, *why));
            }
        }
    }
    for (tag, phase, body, why) in cases {
        let dir = game(tag, phase, body);
        let t = Instant::now();
        let out = engine()
            .arg("shot")
            .arg(&dir)
            .args(["--out", dir.join("shot.png").to_str().unwrap(), "--ticks", "4"])
            .output()
            .unwrap();
        let took = t.elapsed();
        let err = String::from_utf8_lossy(&out.stderr);
        let case = format!("{tag} in {phase}");
        // Exit code 1 from main's error, not a signal or an abort.
        assert_eq!(out.status.code(), Some(1), "{case}: {:?}\n{err}", out.status);
        assert!(!err.contains("panicked"), "{case}: {err}");
        assert!(err.contains(why), "{case}: wanted {why:?} in\n{err}");
        assert!(err.contains(phase), "{case}: the error names {phase}():\n{err}");
        // The call limit is 5 s; the rest is start-up and freeing.
        assert!(took < Duration::from_secs(30), "{case} took {took:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Red pixels (the error bar the editor draws over a hosted game) in a PNG.
fn red_pixels(png: &Path) -> usize {
    let img = image::ImageReader::open(png).unwrap().decode().unwrap().to_rgba8();
    img.pixels().filter(|p| p[0] > 150 && p[1] < 70 && p[2] < 70).count()
}

#[test]
fn the_editor_survives_a_runaway_game() {
    let shot = |dir: &Path| -> (Vec<String>, PathBuf) {
        let png = dir.join("editor.png");
        let cmds = format!("[{{cmd: scenes}}, {{cmd: shot, out: '{}'}}, {{cmd: scenes}}]", png.display());
        let out = engine().arg("edit").arg(dir).args(["--cmd", &cmds]).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        assert!(out.status.success(), "{text}\n{}", String::from_utf8_lossy(&out.stderr));
        (text.lines().map(str::to_string).collect(), png)
    };
    // A healthy game first: no error bar.
    let fine = game("fine", "update", "nil");
    std::fs::write(fine.join("main.ys"), "!ys-0\ndefn init(env):: {n: 0}\ndefn update(s in): s\ndefn view(s): vector()\n").unwrap();
    let (_, png) = shot(&fine);
    let calm = red_pixels(&png);
    // The editor runs a hosted game's init (and draws it) without playing it.
    for (tag, phase) in [("loop", "init"), ("alloc", "init")] {
        let body = RUNAWAYS.iter().find(|r| r.0 == tag).unwrap().1;
        let dir = game(&format!("ed-{tag}"), phase, body);
        let (replies, png) = shot(&dir);
        // Every command answered, after the game ran away.
        assert_eq!(replies.len(), 3, "{tag} in {phase}: {replies:?}");
        assert!(replies.iter().all(|r| r.contains("\"ok\":true")), "{tag} in {phase}: {replies:?}");
        // And the hosted game's error shows over its view.
        let red = red_pixels(&png);
        assert!(red > calm + 2000, "{tag} in {phase}: {red} red pixels, {calm} without an error");
        let _ = std::fs::remove_dir_all(&dir);
    }
    let _ = std::fs::remove_dir_all(&fine);
}
