//! `gay-server build <app>`: one file with the app inside, which runs it.

use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::time::Duration;

#[test]
fn one_file_runs_its_app() {
    let tmp = gay_test_tmp::dir().join(format!("gay-server-bundle-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let app = tmp.join("app");
    std::fs::create_dir_all(app.join("migrations")).unwrap();
    std::fs::write(app.join("main.ys"), "!ys-0\nroutes =::\n- [GET, /, home]\ndefn home(req): ask(kv-get('k') \\(json(_)))\n").unwrap();
    std::fs::write(app.join("app.yaml"), "db: data/app.sqlite\n").unwrap();
    std::fs::write(app.join("migrations/001.sql"), "CREATE TABLE t (x);\n").unwrap();
    std::fs::create_dir_all(app.join("test")).unwrap();
    std::fs::write(app.join("test/skip.yaml"), "[]\n").unwrap();

    let out = tmp.join("my-api");
    let st = Command::new(env!("CARGO_BIN_EXE_gay-server")).arg("build").arg(&app).arg("--out").arg(&out).status().unwrap();
    assert!(st.success());
    // The built one carries the notices of what it is made from, as gay-server does.
    let text = |exe: &std::path::Path, arg: &str| String::from_utf8(Command::new(exe).arg(arg).output().unwrap().stdout).unwrap();
    let notices = text(&out, "--licenses");
    for line in ["wasmtime 52", "rusqlite ", "(its wasm module, when built)", "Copyright (c) 2006-2010 Kirill Simonov", "Ingy döt Net"] {
        assert!(notices.contains(line), "no {line:?}");
    }
    assert_eq!(notices, text(env!("CARGO_BIN_EXE_gay-server").as_ref(), "licenses"));
    // Built again from the built one: still one app, not two.
    let again = tmp.join("my-api-2");
    let st = Command::new(&out).arg("--version").status().unwrap();
    assert!(st.success());
    let st = Command::new(env!("CARGO_BIN_EXE_gay-server")).arg("build").arg(&app).arg("--out").arg(&again).status().unwrap();
    assert!(st.success());
    assert_eq!(std::fs::metadata(&out).unwrap().len(), std::fs::metadata(&again).unwrap().len());

    let work = tmp.join("work");
    std::fs::create_dir_all(&work).unwrap();
    // It unpacks its app in the temporary folder and keeps it there.
    let unpacked = tmp.join("unpacked");
    std::fs::create_dir_all(&unpacked).unwrap();
    let mut child = Command::new(&out).args(["--port", "0"]).current_dir(&work).env("TMPDIR", &unpacked).stderr(Stdio::piped()).spawn().unwrap();
    let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
    let addr = loop {
        let line = lines.next().expect("the server says where it listens").unwrap();
        if let Some(at) = line.split(" on http://").nth(1) {
            break at.to_string();
        }
    };
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(10))).build().into();
    let body = agent.get(format!("http://{addr}/")).call().unwrap().body_mut().read_to_string().unwrap();
    assert_eq!(body, r#"{"ok":true,"value":null}"#);
    // The database is where it ran, with the migration.
    assert!(work.join("data/app.sqlite").exists());
    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&tmp);
}
