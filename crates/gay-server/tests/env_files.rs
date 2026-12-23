//! app.yaml `env:` values from files (`--secrets-dir`, `NAME_FILE`): a
//! running server hands a file's value to `req.env`, reads a changed file
//! again, and refuses to start on a name set in two places.
use gay_server::server::{start, Options, Running};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

// As gay-server's main.rs: counts allocations for limits.memory-mb.
#[global_allocator]
static GLOBAL: gay_ys::mem::Counting<std::alloc::System> = gay_ys::mem::Counting(std::alloc::System);

const MAIN: &str = r#"!ys-0
routes =::
- [GET, /env, env]
defn env(req): json(req.env)
"#;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gay-env-files-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("app")).unwrap();
    std::fs::create_dir_all(dir.join("secrets")).unwrap();
    std::fs::write(dir.join("app/main.ys"), MAIN).unwrap();
    dir
}

fn serve(dir: &std::path::Path) -> Result<Running, String> {
    start(&dir.join("app"), Options { port: Some(0), isolates: Some(1), quiet: true, secrets_dir: Some(dir.join("secrets")), ..Options::default() })
}

/// The body of `GET /env`.
fn env(s: &Running) -> String {
    let mut c = std::net::TcpStream::connect(s.addr).unwrap();
    c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    c.write_all(b"GET /env HTTP/1.1\r\nhost: x\r\nconnection: close\r\n\r\n").unwrap();
    let mut out = String::new();
    let _ = c.read_to_string(&mut out);
    out.split("\r\n\r\n").nth(1).unwrap_or_default().to_string()
}

#[test]
fn a_file_in_the_secrets_folder_is_the_value_and_is_read_again() {
    let dir = scratch("folder");
    // No variable of this name is set in the test's environment.
    std::fs::write(dir.join("app/app.yaml"), "env: [GAY_ENV_FILES_TOKEN, GAY_ENV_FILES_UNSET]\n").unwrap();
    std::fs::write(dir.join("secrets/GAY_ENV_FILES_TOKEN"), "first\n").unwrap();
    let s = serve(&dir).unwrap();
    assert_eq!(env(&s), r#"{"GAY_ENV_FILES_TOKEN":"first","GAY_ENV_FILES_UNSET":null}"#);
    // Rotated: within a few seconds the running server answers with the new value.
    std::fs::write(dir.join("secrets/GAY_ENV_FILES_TOKEN"), "second\n").unwrap();
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        let got = env(&s);
        if got.contains(r#""GAY_ENV_FILES_TOKEN":"second""#) {
            break;
        }
        assert!(Instant::now() < until, "the changed file was never read again: {got}");
        std::thread::sleep(Duration::from_millis(250));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_name_set_twice_stops_the_server() {
    let dir = scratch("twice");
    // PATH is set wherever tests run; a file of that name makes two sources.
    std::fs::write(dir.join("app/app.yaml"), "env: [PATH]\n").unwrap();
    std::fs::write(dir.join("secrets/PATH"), "x").unwrap();
    let e = serve(&dir).err().expect("two sources for one name");
    assert!(e.starts_with("env PATH is set in 2 places: ") && e.ends_with("Keep one."), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}
