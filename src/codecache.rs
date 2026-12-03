//! A cache of compiled Clojure for big YS sources that rarely change: the
//! prelude, and the editor's own code (see docs/performance.md).
//!
//! libys turns a YS program into Clojure and then evaluates it. For the
//! prelude that took about 3 s on every start and reload (1.8 s compiling,
//! 1.3 s in libys's eval). Evaluating the compiled Clojure as a `!clj`
//! block takes about 0.3 s, so the Clojure is kept in a file named by a
//! hash of the YS version and the source. The browser does the same
//! (web/codecache.js) and uses the same key, so a file compiled here loads
//! there too.
//!
//! A load that fails on the cached or freshly compiled Clojure falls back
//! to the plain eval, so errors read exactly as they did before.

use crate::ys::{Ys, YsError};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// Bump when the way a cached file is made or loaded changes.
const FORMAT: &str = "gay-engine-clj-1";

/// How many files to keep per label (the prelude of a few engine builds).
const KEEP: usize = 4;

/// Where compiled code is kept: `GAY_ENGINE_CACHE` if set ("off" turns the
/// cache off), else the user's cache folder. None when there is none; code
/// is then compiled on every load (still faster than the plain eval).
pub fn dir() -> Option<PathBuf> {
    let env = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if let Some(d) = env("GAY_ENGINE_CACHE") {
        return Some(d);
    }
    let base = if cfg!(windows) {
        env("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|h| h.join("Library/Caches"))
    } else {
        env("XDG_CACHE_HOME").or_else(|| env("HOME").map(|h| h.join(".cache")))
    };
    base.map(|b| b.join("gay-engine"))
}

/// True when `GAY_ENGINE_CACHE=off`: load with the plain eval only.
pub fn disabled() -> bool {
    std::env::var("GAY_ENGINE_CACHE").is_ok_and(|v| v == "off")
}

/// The cache key of a YS program for a YS version (hex SHA-256).
pub fn key(version: &str, src: &str) -> String {
    let mut h = Sha256::new();
    h.update(format!("{FORMAT}\nys {version}\n").as_bytes());
    h.update(src.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// The YS program that compiles `src` and returns the Clojure text.
pub fn compile_source(src: &str) -> String {
    let lit = serde_json::to_string(src).expect("a string serializes");
    format!("!ys-0\n=>: !clj |2\n  (yamlscript.compiler/compile {lit})\n")
}

/// Evaluates compiled Clojure (`CLJ`, a string) one top-level form at a
/// time. Like libys's own eval, a definition first unmaps a name the
/// namespace refers to from elsewhere (the prelude's `exit` shadows YS's),
/// which would otherwise print a "WARNING: exit already refers to" line.
/// web/codecache.js has a copy.
pub const LOADER: &str = r##"(let [defs #{'def 'defn 'defn- 'defmacro 'defmulti 'defonce}
      here clojure.core/*ns*
      names (fn [x] (clojure.core/cond
                      (clojure.core/not (clojure.core/seq? x)) nil
                      (clojure.core/= 'declare (clojure.core/first x)) (clojure.core/rest x)
                      (defs (clojure.core/first x)) [(clojure.core/second x)]))
      foreign? (fn [s] (clojure.core/let [v (clojure.core/ns-resolve here s)]
                         (clojure.core/and (clojure.core/var? v)
                           (clojure.core/not= (clojure.core/str v) (clojure.core/str "#'" (clojure.core/ns-name here) "/" s)))))]
  (clojure.core/doseq [f (clojure.core/read-string (clojure.core/str "[" CLJ "]"))]
    (clojure.core/doseq [x (clojure.core/tree-seq clojure.core/seq? clojure.core/seq f)
                         s (names x)
                         :when (clojure.core/and (clojure.core/symbol? s) (foreign? s))]
      (clojure.core/ns-unmap here s))
    (clojure.core/eval f))
  nil)"##;

/// The YS program that evaluates compiled Clojure and returns nil.
pub fn load_source(clj: &str) -> String {
    let lit = serde_json::to_string(clj).expect("a string serializes");
    let mut out = String::from("!ys-0\n=>: !clj |2\n");
    for line in LOADER.replace("CLJ", &lit).lines() {
        out.push_str("  ");
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// Evaluate the YS program `src` (one whose value is not needed) through
/// the cache in `dir`, under `label` (a file-name prefix).
pub fn eval(ys: &Ys, label: &str, src: &str, dir: Option<&Path>) -> Result<(), YsError> {
    // Without a known YS version a key can't tell compilers apart, so a
    // cached file could be stale: load the plain way.
    // ysc compiles the prelude in about 50 ms: nothing to cache.
    // The prelude loads under its own name, so an error inside a prelude
    // function names the prelude's line, not a line of the game.
    if ys.runtime() == crate::ys::Runtime::Ysc {
        return if label == "prelude" {
            ys.eval_named(label, src)
        } else {
            ys.eval(src)
        }
        .map(drop);
    }
    let version = ys.version();
    if disabled() || version.starts_with("unknown") {
        return ys.eval(src).map(drop);
    }
    let key = key(&version, src);
    let file = dir.map(|d| d.join(format!("{label}-{}.clj", &key[..32])));
    if let Some(f) = &file
        && let Ok(clj) = std::fs::read_to_string(f)
    {
        if ys.eval(&load_source(&clj)).is_ok() {
            return Ok(());
        }
        // A damaged file: compile again below.
        let _ = std::fs::remove_file(f);
    }
    if let Ok(Value::String(clj)) = ys.eval(&compile_source(src))
        && ys.eval(&load_source(&clj)).is_ok()
    {
        if let Some(f) = &file {
            store(f, label, &clj);
        }
        return Ok(());
    }
    ys.eval(src).map(drop)
}

/// The compiled prelude with its key on the first line, for the browser
/// (`src/prelude.clj` in `bundle --web` and the published REPL): it loads
/// that instead of compiling when the key matches (web/codecache.js).
pub fn shipped_prelude(ys: &Ys) -> Result<String, YsError> {
    let src = format!("!ys-0\n{}=>: nil\n", crate::game::PRELUDE);
    match ys.eval(&compile_source(&src))? {
        Value::String(clj) => Ok(format!(
            ";; gay-engine-clj {}\n{clj}\n",
            key(&ys.version(), &src)
        )),
        other => Err(YsError(format!("compiling the prelude gave {other}"))),
    }
}

/// `gay-engine prelude-clj FILE`: write `shipped_prelude` to FILE.
pub fn run(mut args: impl Iterator<Item = String>) -> anyhow::Result<()> {
    let out = args
        .next()
        .ok_or_else(|| anyhow::anyhow!("usage: gay-engine prelude-clj FILE"))?;
    let text = shipped_prelude(&Ys::open_runtime(crate::ys::Runtime::Libys)?)
        .map_err(|e| anyhow::anyhow!("prelude: {e}"))?;
    std::fs::write(&out, text)?;
    Ok(())
}

/// Write `clj` to `file` (whole or not at all) and drop the oldest files of
/// the same label beyond `KEEP`. Failing to write only costs speed.
fn store(file: &Path, label: &str, clj: &str) {
    let Some(dir) = file.parent() else { return };
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let tmp = dir.join(format!(".{label}-{}.tmp", std::process::id()));
    if std::fs::write(&tmp, clj).is_err() || std::fs::rename(&tmp, file).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return;
    }
    let prefix = format!("{label}-");
    let mut old: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .filter(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            n.starts_with(&prefix) && n.ends_with(".clj") && n.len() == prefix.len() + 36
        })
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    old.sort();
    let extra = old.len().saturating_sub(KEEP);
    for (_, p) in old.into_iter().take(extra) {
        if p != file {
            let _ = std::fs::remove_file(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_follows_version_and_source() {
        let a = key("0.3.7", "!ys-0\na =: 1\n");
        assert_eq!(a.len(), 64);
        assert_ne!(a, key("0.3.8", "!ys-0\na =: 1\n"));
        assert_ne!(a, key("0.3.7", "!ys-0\na =: 2\n"));
        // web/codecache.js computes the same key (web/codecache.test.mjs).
        assert_eq!(
            key("0.3.7", "x"),
            "3966a202aa4dfc212c3d8a9150c8d3516ec955588fc39050357878d4eb6a7587"
        );
    }

    #[test]
    fn the_loader_takes_the_code_as_one_string() {
        let s = load_source("(def a \"x\nCLJ\")");
        assert!(s.starts_with("!ys-0\n=>: !clj |2\n  (let [defs"));
        assert!(
            s.contains(r#"(clojure.core/str "[" "(def a \"x\nCLJ\")" "]")"#),
            "{s}"
        );
    }

    /// The prelude loaded from a cache file passes every prelude test, and
    /// a load from a damaged file or of broken code ends as a plain eval
    /// would.
    #[test]
    fn the_cached_prelude_passes_the_prelude_tests() {
        use crate::game::{PRELUDE, TEST_ASSERT, strip_header};
        let _guard = crate::ys::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if Ys::open_runtime(crate::ys::Runtime::Libys).is_err() {
            eprintln!("libys not found; skipping");
            return;
        }
        let tmp =
            std::env::temp_dir().join(format!("gay-engine-codecache-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let prelude = format!("!ys-0\n{PRELUDE}=>: nil\n");
        // The first load compiles and stores the file.
        eval(
            &Ys::open_runtime(crate::ys::Runtime::Libys).unwrap(),
            "prelude",
            &prelude,
            Some(&tmp),
        )
        .unwrap();
        let files: Vec<_> = std::fs::read_dir(&tmp)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        assert_eq!(files.len(), 1, "{files:?}");

        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/prelude/tests");
        let mut tests: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        tests.sort();
        let mut failures = Vec::new();
        for f in tests
            .iter()
            .filter(|p| p.extension().is_some_and(|x| x == "ys"))
        {
            let ys = Ys::open_runtime(crate::ys::Runtime::Libys).unwrap();
            let t = std::time::Instant::now();
            eval(&ys, "prelude", &prelude, Some(&tmp)).unwrap();
            // A cache hit: well under the ~3 s of a plain load.
            let took = t.elapsed();
            let body = std::fs::read_to_string(f).unwrap();
            match ys.eval(&format!("!ys-0\n{TEST_ASSERT}\n{}\n", strip_header(&body))) {
                Ok(Value::Array(a)) if a.is_empty() => {}
                other => failures.push(format!("{}: {other:?}", f.display())),
            }
            assert!(
                took.as_secs_f64() < 2.0,
                "loading the cached prelude took {took:?}"
            );
        }
        assert!(
            failures.is_empty(),
            "with the cached prelude:\n{}",
            failures.join("\n")
        );

        // A damaged file is dropped and compiled again.
        std::fs::write(&files[0], "(this is not").unwrap();
        let ys = Ys::open_runtime(crate::ys::Runtime::Libys).unwrap();
        eval(&ys, "prelude", &prelude, Some(&tmp)).unwrap();
        assert_eq!(
            ys.eval("!ys-0\n=>: clamp(5 0 3)\n").unwrap(),
            serde_json::json!(3)
        );
        assert_ne!(std::fs::read_to_string(&files[0]).unwrap(), "(this is not");

        // Broken code fails as the plain eval does, and stores nothing.
        let bad = "!ys-0\ndefn f(x: x\n=>: nil\n";
        let ys = Ys::open_runtime(crate::ys::Runtime::Libys).unwrap();
        let plain = ys.eval(bad).unwrap_err().0;
        assert_eq!(eval(&ys, "bad", bad, Some(&tmp)).unwrap_err().0, plain);
        let late = "!ys-0\na =: 1\n=>: nil(2)\n";
        let plain = ys.eval(late).unwrap_err().0;
        assert_eq!(eval(&ys, "bad", late, Some(&tmp)).unwrap_err().0, plain);
        assert!(
            !std::fs::read_dir(&tmp).unwrap().any(|e| e
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("bad-"))
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
