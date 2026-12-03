//! Third-party notices for this build, from `cargo metadata`.
//!
//! `notices.txt` lists every crate this binary is built from (normal
//! dependencies only, for the target and features being built) with its
//! license and the license texts that ship in the crate, plus the
//! non-Rust parts we ship (libys, the editor's fonts). `notices-web.txt`
//! does the same for a web export: the wasm crates in web/engine and
//! web/physics, ys.wasm and js-yaml. `gay-engine licenses` prints them and
//! `gay-engine bundle` puts them in every bundle (src/licenses.rs).
//!
//! It runs `cargo metadata --offline`: by the time a build script runs,
//! cargo has every source this build needs. If it fails anyway (say, a web
//! crate whose dependencies were never fetched), the file says so instead of
//! failing the build.

use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

/// Names (upper-cased) of files in a crate's root that hold license text.
const TEXT_PREFIXES: &[&str] = &[
    "LICENSE",
    "LICENCE",
    "COPYING",
    "COPYRIGHT",
    "NOTICE",
    "UNLICENSE",
];

pub fn write() {
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    println!(
        "cargo:rerun-if-changed={}",
        root.join("Cargo.lock").display()
    );
    println!(
        "cargo:rerun-if-changed={}",
        root.join("build/notices.rs").display()
    );

    // This binary: the target and features being built.
    let target = env::var("TARGET").unwrap();
    let mut features: Vec<String> = env::vars()
        .filter_map(|(k, _)| {
            k.strip_prefix("CARGO_FEATURE_")
                .map(|f| f.to_lowercase().replace('_', "-"))
        })
        .filter(|f| f != "default")
        .collect();
    features.sort();
    let mut text = header("gay-engine", &target, &features);
    text.push_str(&crates(&root.join("Cargo.toml"), &target, Some(&features)));
    text.push_str(&extras(&root, &[YAMLSCRIPT_NATIVE]));
    text.push_str(&fonts(&root));
    fs::write(out.join("notices.txt"), text).unwrap();

    // A web export: the wasm crates, then ys.wasm and js-yaml.
    let wasm = "wasm32-unknown-unknown";
    let mut web = header("A GAY Engine web export", wasm, &["default".to_string()]);
    for dir in ["web/engine", "web/physics"] {
        println!(
            "cargo:rerun-if-changed={}",
            root.join(dir).join("Cargo.lock").display()
        );
        println!(
            "cargo:rerun-if-changed={}",
            root.join(dir).join("Cargo.toml").display()
        );
        web.push_str(&format!(
            "\n\n######## {dir} (its wasm module, when built)\n"
        ));
        web.push_str(&crates(&root.join(dir).join("Cargo.toml"), wasm, None));
    }
    web.push_str(&extras(&root, &[YAMLSCRIPT_WASM, JS_YAML]));
    fs::write(out.join("notices-web.txt"), web).unwrap();
}

fn header(what: &str, target: &str, features: &[String]) -> String {
    let feats = if features.is_empty() {
        "none".to_string()
    } else {
        features.join(", ")
    };
    format!(
        "THIRD-PARTY NOTICES\n\n\
         GAY Engine is under the MIT License (LICENSE; `gay-engine licenses --self`).\n\
         {what} also contains the third-party software below, each under its own\n\
         license. Generated at build time from Cargo.lock\n\
         (target {target}, features: {feats}).\n"
    )
}

/// The crate list and license texts for one manifest, or a note if
/// `cargo metadata` fails.
/// `features` None builds with the crate's default features.
fn crates(manifest: &Path, target: &str, features: Option<&[String]>) -> String {
    match metadata(manifest, target, features) {
        Ok(meta) => render(&meta),
        Err(e) => {
            println!(
                "cargo:warning=third-party notices for {}: {e}",
                manifest.display()
            );
            format!(
                "\n(The Rust dependency list could not be generated for this build: {e}.\n\
                 Run `cargo metadata` on {} to list them.)\n",
                manifest.display()
            )
        }
    }
}

fn metadata(manifest: &Path, target: &str, features: Option<&[String]>) -> Result<Value, String> {
    let cargo = env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let mut cmd = Command::new(cargo);
    cmd.args([
        "metadata",
        "--format-version",
        "1",
        "--offline",
        "--locked",
        "--filter-platform",
        target,
    ]);
    cmd.arg("--manifest-path").arg(manifest);
    if let Some(features) = features {
        cmd.arg("--no-default-features");
        if !features.is_empty() {
            cmd.args(["--features", &features.join(",")]);
        }
    }
    let out = cmd
        .output()
        .map_err(|e| format!("running cargo metadata: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(err
            .lines()
            .find(|l| l.starts_with("error"))
            .unwrap_or("cargo metadata failed")
            .to_string());
    }
    // cargo's own output, not outside input.
    #[allow(clippy::disallowed_methods)]
    serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())
}

struct Crate {
    name: String,
    version: String,
    license: String,
    repo: String,
    /// False when the crate's source isn't on disk (never fetched).
    fetched: bool,
    /// (file name, text) of each license file in the crate.
    texts: Vec<(String, String)>,
}

/// Every package reachable from the root through normal (not dev, not
/// build) dependencies, minus the root and other path crates.
fn reachable(meta: &Value) -> Vec<Crate> {
    let resolve = &meta["resolve"];
    let nodes: BTreeMap<&str, &Value> = resolve["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| (n["id"].as_str().unwrap(), n))
        .collect();
    let mut seen = BTreeSet::new();
    let mut stack = vec![resolve["root"].as_str().unwrap()];
    while let Some(id) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        for d in nodes[id]["deps"].as_array().unwrap() {
            if d["dep_kinds"]
                .as_array()
                .unwrap()
                .iter()
                .any(|k| k["kind"].is_null())
            {
                stack.push(d["pkg"].as_str().unwrap());
            }
        }
    }
    let mut out: Vec<Crate> = meta["packages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| seen.contains(p["id"].as_str().unwrap()) && !p["source"].is_null())
        .map(|p| {
            let dir = Path::new(p["manifest_path"].as_str().unwrap())
                .parent()
                .unwrap();
            Crate {
                name: p["name"].as_str().unwrap().into(),
                version: p["version"].as_str().unwrap().into(),
                license: p["license"].as_str().unwrap_or("see license file").into(),
                repo: p["repository"].as_str().unwrap_or("").into(),
                fetched: dir.is_dir(),
                texts: license_texts(dir, p["license_file"].as_str()),
            }
        })
        .collect();
    out.sort_by(|a, b| (&a.name, &a.version).cmp(&(&b.name, &b.version)));
    out
}

fn license_texts(dir: &Path, license_file: Option<&str>) -> Vec<(String, String)> {
    let mut files: BTreeSet<PathBuf> = BTreeSet::new();
    if let Some(f) = license_file {
        files.insert(dir.join(f));
    }
    for d in [dir.to_path_buf(), dir.join("LICENSES")] {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_uppercase();
            if e.path().is_file() && (d != dir || TEXT_PREFIXES.iter().any(|p| name.starts_with(p)))
            {
                files.insert(e.path());
            }
        }
    }
    files
        .into_iter()
        .filter_map(|f| {
            let text = fs::read_to_string(&f).ok()?;
            let name = f.strip_prefix(dir).unwrap_or(&f).display().to_string();
            Some((name, text.trim_end().to_string()))
        })
        .collect()
}

fn render(meta: &Value) -> String {
    let crates = reachable(meta);
    let mut s = format!("\n{} Rust crates:\n\n", crates.len());
    let w = crates
        .iter()
        .map(|c| c.name.len() + c.version.len() + 1)
        .max()
        .unwrap_or(0);
    for c in &crates {
        s.push_str(&format!(
            "  {:w$}  {}\n",
            format!("{} {}", c.name, c.version),
            c.license
        ));
    }

    // Many crates ship the same file (the Apache-2.0 text, a project's
    // shared MIT notice): print each text once, under every crate that has
    // it. Line breaks and spacing don't count, as they differ between copies.
    let mut texts: BTreeMap<String, (Vec<String>, &str)> = BTreeMap::new();
    let mut bare = Vec::new();
    let mut missing = Vec::new();
    for c in &crates {
        if !c.fetched {
            missing.push(c);
        } else if c.texts.is_empty() {
            bare.push(c);
        }
        for (name, text) in &c.texts {
            let key = text.split_whitespace().collect::<Vec<_>>().join(" ");
            let who = format!("{} {} ({name})", c.name, c.version);
            texts
                .entry(key)
                .or_insert_with(|| (Vec::new(), text))
                .0
                .push(who);
        }
    }
    let mut texts: Vec<_> = texts.into_values().collect();
    texts.sort();
    for (who, text) in texts {
        s.push_str(&format!(
            "\n\n{}\n\n{text}\n",
            wrap(&format!("======== {}", who.join(", ")))
        ));
    }
    if !missing.is_empty() {
        println!(
            "cargo:warning=third-party notices: {} crates were never fetched, so their license texts are missing",
            missing.len()
        );
        s.push_str("\n\n======== Crates whose source was not fetched when this was built (see each repository):\n\n");
        for c in &missing {
            s.push_str(&format!(
                "  {} {}: {} {}\n",
                c.name, c.version, c.license, c.repo
            ));
        }
    }
    if !bare.is_empty() {
        s.push_str("\n\n======== Crates that ship no license file (their licenses' standard texts follow):\n\n");
        for c in &bare {
            s.push_str(&format!(
                "  {} {}: {} {}\n",
                c.name, c.version, c.license, c.repo
            ));
        }
        let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
        for (id, file) in STANDARD_TEXTS {
            if bare.iter().any(|c| {
                c.license
                    .split(|ch: char| !(ch.is_alphanumeric() || ch == '.' || ch == '-'))
                    .any(|w| w == *id)
            }) {
                let p = root.join(file);
                println!("cargo:rerun-if-changed={}", p.display());
                let text = fs::read_to_string(&p).unwrap();
                s.push_str(&format!("\n-------- {id}\n\n{}\n", text.trim_end()));
            }
        }
    }
    s
}

/// Greedy word wrap at 78 columns, for the long "used by" lines.
fn wrap(line: &str) -> String {
    let mut out = String::new();
    let mut col = 0;
    for w in line.split(' ') {
        if col > 0 && col + 1 + w.len() > 78 {
            out.push_str("\n        ");
            col = 8;
        } else if col > 0 {
            out.push(' ');
            col += 1;
        }
        out.push_str(w);
        col += w.len();
    }
    out
}

/// Standard license texts (in licenses/) for crates that ship none.
const STANDARD_TEXTS: &[(&str, &str)] = &[
    ("Apache-2.0", "licenses/Apache-2.0.txt"),
    ("MIT", "licenses/MIT.txt"),
    ("MPL-2.0", "licenses/MPL-2.0.txt"),
];

//------------------------------------------------------------ non-Rust parts

struct Extra {
    name: &'static str,
    about: &'static str,
    /// A license file in the repo, relative to its root.
    file: Option<&'static str>,
}

const YAMLSCRIPT_NATIVE: Extra = Extra {
    name: "YAMLScript (libys, in lib/)",
    about: "https://github.com/yaml/yamlscript (MIT License, below).\n\
            libys is a GraalVM native image. It also contains the Clojure runtime\n\
            (Eclipse Public License 1.0, https://github.com/clojure/clojure) and GraalVM\n\
            and OpenJDK runtime code (GPL-2.0 with the Classpath Exception,\n\
            https://github.com/oracle/graal).",
    file: Some("licenses/yamlscript-LICENSE.txt"),
};

const YAMLSCRIPT_WASM: Extra = Extra {
    name: "YAMLScript (ys-gz.wasm)",
    about: "https://github.com/yaml/yamlscript (MIT License, below).\n\
            YAMLScript is written in Clojure, so the WASI build also contains the Clojure\n\
            runtime (Eclipse Public License 1.0, https://github.com/clojure/clojure).",
    file: Some("licenses/yamlscript-LICENSE.txt"),
};

const JS_YAML: Extra = Extra {
    name: "js-yaml (vendor/js-yaml.mjs)",
    about: "MIT License; https://github.com/nodeca/js-yaml",
    file: Some("web/vendor/js-yaml.LICENSE"),
};

fn extras(root: &Path, list: &[Extra]) -> String {
    let mut s = String::from("\n\n######## Other third-party software\n");
    for e in list {
        s.push_str(&format!("\n\n======== {}\n\n{}\n", e.name, e.about));
        if let Some(f) = e.file {
            println!("cargo:rerun-if-changed={}", root.join(f).display());
            let text = fs::read_to_string(root.join(f)).unwrap();
            s.push_str(&format!("\n{}\n", text.trim_end()));
        }
    }
    s
}

/// The editor's fonts (editor/assets/*.ttf), which this binary embeds.
fn fonts(root: &Path) -> String {
    let mut s = String::new();
    for (font, license) in [
        ("mono.ttf", "mono-LICENSE.txt"),
        ("outfit.ttf", "outfit-OFL.txt"),
    ] {
        let p = root.join("editor/assets").join(license);
        println!("cargo:rerun-if-changed={}", p.display());
        let text = fs::read_to_string(&p).unwrap();
        s.push_str(&format!(
            "\n\n======== Editor font editor/assets/{font}\n\n{}\n",
            text.trim_end()
        ));
    }
    s
}
