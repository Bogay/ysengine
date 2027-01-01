//! The watchdogs end to end: game code that runs away (an endless loop, an
//! allocation that never stops, recursion with no end, an infinite seq
//! realized, a loop that catches its own time-limit or memory-limit error)
//! in init, update or view is stopped by the time limit, the memory limit or
//! the stack budget. The engine says why and exits cleanly (no panic, no abort), and
//! the editor hosting such a game keeps answering and shows the error.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

fn root() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

/// The runaways, as Clojure bodies, and what the engine says about each.
const RUNAWAYS: &[(&str, &str, &str)] = &[
    ("loop", "(loop [n 0] (recur (inc n)))", "kept running"),
    ("alloc", "(loop [v []] (recur (conj v [1 2 3])))", "memory went over its limit"),
    ("recursion", "((fn f [n] (inc (f n))) 0)", "stack overflow"),
    ("infinite-seq", "(count (vec (range)))", "infinite seq"),
    ("catching-loop", "(loop [] (try (loop [n 0] (recur (inc n))) (catch Exception e nil)) (recur))", "kept running"),
    // Catching the memory error frees the memory (the fn's frame goes), so
    // only the stop staying stopped and `try` letting it through keep this
    // from running on to the time limit instead.
    (
        "catching-alloc",
        "(loop [k 0] (try ((fn [] (loop [v []] (recur (conj v [1 2 3]))))) (catch Exception e nil)) (recur (inc k)))",
        "memory went over its limit",
    ),
];

/// A game whose `phase` (init, update or view) runs `body` (update on its
/// second tick, so the first one passes).
fn game(tag: &str, phase: &str, body: &str) -> PathBuf {
    let dir = gay_test_tmp::dir().join(format!("gay-runaway-{tag}-{phase}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (init, update, view) = match phase {
        "init" => ("bad()", "s", "vector()"),
        "update" => ("hash-map(\"n\" 0)", "if((s.n == 1) bad() assoc(s \"n\" inc(s.n)))", "vector()"),
        _ => ("hash-map(\"n\" 0)", "assoc(s \"n\" inc(s.n))", "if((s.n == 1) bad() vector())"),
    };
    // A 256 MB memory limit (not the default 1 GB): filling 1 GB takes about
    // 4 s alone, so under a loaded full test run the 5 s time limit could
    // stop an allocation first and the test would see the wrong reason.
    let main = format!(
        "!ys-0\ndefn config(): hash-map(\"run\" hash-map(\"memory-limit\" 256))\ndefn bad(): !clj {body}\ndefn init(env): {init}\ndefn update(s in): {update}\ndefn view(s): {view}\n"
    );
    std::fs::write(dir.join("main.ys"), main).unwrap();
    dir
}

fn engine() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_gay"));
    c.current_dir(root());
    c
}

/// Runs `c` to the end, killing it and failing if it is still going after
/// `limit`: a watchdog that never fires fails the test instead of hanging it.
fn run(mut c: Command, limit: Duration, case: &str) -> Output {
    let mut child = c.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let drain = |mut r: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = r.read_to_end(&mut b);
            b
        })
    };
    let out = drain(Box::new(child.stdout.take().unwrap()));
    let err = drain(Box::new(child.stderr.take().unwrap()));
    let t = Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break s;
        }
        if t.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            let err = String::from_utf8_lossy(&err.join().unwrap()).to_string();
            panic!("{case}: still running after {limit:?}, nothing stopped it\n{err}");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    Output { status, stdout: out.join().unwrap(), stderr: err.join().unwrap() }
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
        let case = format!("{tag} in {phase}");
        let mut c = engine();
        c.arg("shot").arg(&dir).args(["--out", dir.join("shot.png").to_str().unwrap(), "--ticks", "4"]);
        // The call limit is 5 s; the rest is start-up and freeing.
        let out = run(c, Duration::from_secs(30), &case);
        let err = String::from_utf8_lossy(&out.stderr);
        // Exit code 1 from main's error, not a signal or an abort.
        assert_eq!(out.status.code(), Some(1), "{case}: {:?}\n{err}", out.status);
        assert!(!err.contains("panicked"), "{case}: {err}");
        assert!(err.contains(why), "{case}: wanted {why:?} in\n{err}");
        // The error names the phase (view runs in the same engine call as
        // update, so its label says update() and its trace says view).
        let named = err.starts_with(&format!("{phase}(): ")) || err.contains(&format!("in {phase}, "));
        assert!(named, "{case}: the error names {phase}:\n{err}");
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
        let mut c = engine();
        c.arg("edit").arg(dir).args(["--cmd", &cmds]);
        let out = run(c, Duration::from_secs(60), &format!("editor on {}", dir.display()));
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

/// `gay test` starts the game to load it, and a test starts it again with `test-init`. The meshes of
/// the first start are let go, so both don't count against the limit. One start takes about 230 MB here.
#[test]
fn a_test_has_the_memory_of_one_start() {
    let dir = gay_test_tmp::dir().join(format!("gay-test-meshes-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("tests")).unwrap();
    let main = r#"!ys-0
defn config(): hash-map("run" hash-map("memory-limit" 320))
defn land(i): assoc(mesh-heightfield(str("land-" i) vec(repeat(40000 0)) 200 1 1) "colors" vec(repeat(160000 0.5)))
defn init(env): apply(fx hash-map("n" 1) mapv(land range(12)))
defn update(s in): s
defn view(s): vector()
"#;
    std::fs::write(dir.join("main.ys"), main).unwrap();
    std::fs::write(dir.join("tests/a.ys"), "!ys-0\ns =: test-init(1)\n=>: check(expect(\"starts\" s.n 1))\n").unwrap();
    let mut c = engine();
    c.arg("test").arg(&dir);
    let out = run(c, Duration::from_secs(60), "a game with large meshes");
    assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let _ = std::fs::remove_dir_all(&dir);
}
