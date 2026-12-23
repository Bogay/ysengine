//! app.yaml `secrets:`: the app holds a handle, an ask fills it where a key
//! goes, no reply shows the value, and a rotated secret keeps its handle.
use gay_server::server::{start, Options, Running};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

// As gay-server's main.rs: counts allocations for limits.memory-mb.
#[global_allocator]
static GLOBAL: gay_ys::mem::Counting<std::alloc::System> = gay_ys::mem::Counting(std::alloc::System);

const MAIN: &str = r#"!ys-0
routes =::
- [GET, /seen, seen]
- [GET, /mac, mac]
- [GET, /admin, admin]
- [GET, /keys, keys]
- [GET, /stored, stored]
defn seen(req): json(hash-map('secrets' req.secrets 'env' req.env))
defn mac(req): ask(hmac-sha256(req.secrets.GAY_SECRETS_SIGNING 'hello') \(text(_)))
defn admin(req): ask(same-secret(req.secrets.GAY_SECRETS_SIGNING str(req.query.key)) \(json(_)))
# The secret is no key set: whatever the error says goes to the caller.
defn keys(req): ask(hash-map('jwt' hash-map('keys' req.secrets.GAY_SECRETS_SIGNING 'token' 'a.b.c')) \(json(_)))
# A handle kept from an earlier run of the server.
defn stored(req): ask(hmac-sha256('gaysecret_GAY_SECRETS_SIGNING_0123456789abcdef0123456789abcdef_' 'hello') \(json(_)))
"#;

fn scratch(name: &str, yaml: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gay-secrets-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("app/test")).unwrap();
    std::fs::create_dir_all(dir.join("secrets")).unwrap();
    std::fs::write(dir.join("app/main.ys"), MAIN).unwrap();
    std::fs::write(dir.join("app/app.yaml"), yaml).unwrap();
    dir
}

fn serve(dir: &std::path::Path) -> Result<Running, String> {
    start(&dir.join("app"), Options { port: Some(0), isolates: Some(1), quiet: true, secrets_dir: Some(dir.join("secrets")), ..Options::default() })
}

fn get(s: &Running, target: &str) -> String {
    let mut c = std::net::TcpStream::connect(s.addr).unwrap();
    c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    c.write_all(format!("GET {target} HTTP/1.1\r\nhost: x\r\nconnection: close\r\n\r\n").as_bytes()).unwrap();
    let mut out = String::new();
    let _ = c.read_to_string(&mut out);
    out.split("\r\n\r\n").nth(1).unwrap_or_default().to_string()
}

/// HMAC-SHA256 of "hello", as hex.
fn mac_of(key: &str) -> String {
    let a = gay_server::crypto::perform(&serde_json::json!({"hmac": {"key": key, "text": "hello"}}), 0).unwrap();
    a.as_str().unwrap().to_string()
}

#[test]
fn an_app_signs_with_a_secret_it_never_sees() {
    let dir = scratch("signs", "env: [GAY_SECRETS_MODE]\nsecrets: [GAY_SECRETS_SIGNING, GAY_SECRETS_UNSET]\n");
    std::fs::write(dir.join("secrets/GAY_SECRETS_SIGNING"), "first-signing-key\n").unwrap();
    std::fs::write(dir.join("secrets/GAY_SECRETS_MODE"), "demo\n").unwrap();
    let s = serve(&dir).unwrap();

    let seen: serde_json::Value = gay_server::load::trusted_json(&get(&s, "/seen")).unwrap();
    let handle = seen["secrets"]["GAY_SECRETS_SIGNING"].as_str().unwrap().to_string();
    assert!(handle.starts_with("gaysecret_GAY_SECRETS_SIGNING_") && handle.len() == "gaysecret_GAY_SECRETS_SIGNING_".len() + 33, "{handle}");
    assert_eq!(seen["secrets"]["GAY_SECRETS_UNSET"], serde_json::Value::Null);
    assert_eq!(seen["env"], serde_json::json!({"GAY_SECRETS_MODE": "demo"}), "a secret is not in env");

    assert_eq!(get(&s, "/mac"), mac_of("first-signing-key"));
    assert_eq!(get(&s, "/admin?key=first-signing-key"), "true");
    assert_eq!(get(&s, "/admin?key=guess"), "false");
    for target in ["/seen", "/mac", "/keys", "/stored", "/admin?key=first-signing-key"] {
        let body = get(&s, target);
        assert!(!body.contains("first-signing-key"), "{target} shows the value: {body}");
    }
    let stale = get(&s, "/stored");
    assert!(stale.contains("is not from this server"), "{stale}");

    // Rotated: the same handle signs with the new value.
    std::fs::write(dir.join("secrets/GAY_SECRETS_SIGNING"), "second-signing-key\n").unwrap();
    let until = Instant::now() + Duration::from_secs(20);
    while get(&s, "/mac") != mac_of("second-signing-key") {
        assert!(Instant::now() < until, "the changed secret was never read again");
        std::thread::sleep(Duration::from_millis(250));
    }
    let again: serde_json::Value = gay_server::load::trusted_json(&get(&s, "/seen")).unwrap();
    assert_eq!(again["secrets"]["GAY_SECRETS_SIGNING"], serde_json::json!(handle));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn app_yaml_keeps_a_name_in_one_list() {
    let dir = scratch("both", "env: [A_KEY]\nsecrets: [A_KEY]\n");
    let e = serve(&dir).err().expect("a name in env and secrets");
    assert!(e.contains("A_KEY is in env and in secrets"), "{e}");
    let dir = scratch("name", "secrets: [my-key]\n");
    let e = serve(&dir).err().expect("a name a handle can't carry");
    assert!(e.contains("secrets wants names of letters, digits and _"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_test_file_gives_secrets_made_up_values() {
    let dir = scratch("testfile", "secrets: [GAY_SECRETS_SIGNING]\n");
    let mac = mac_of("made-up");
    std::fs::write(
        dir.join("app/test/secrets.yaml"),
        format!(
            "- name: the handle is one a test can write\n  secrets: {{GAY_SECRETS_SIGNING: made-up}}\n  request: {{path: /seen}}\n  \
               reply: {{json: {{secrets: {{GAY_SECRETS_SIGNING: gaysecret_GAY_SECRETS_SIGNING_00000000000000000000000000000000_}}, env: {{}}}}}}\n\
             - name: signs with the made-up value\n  secrets: {{GAY_SECRETS_SIGNING: made-up}}\n  request: {{path: /mac}}\n  reply: {{text: {mac}}}\n\
             - name: not set\n  request: {{path: /seen}}\n  reply: {{json: {{secrets: {{}}, env: {{}}}}}}\n"
        ),
    )
    .unwrap();
    let out = gay_server::testrun::run(&dir.join("app"), None, true).unwrap();
    assert_eq!((out.passed, out.failed.len()), (3, 0), "{:?}", out.failed);
    std::fs::write(dir.join("app/test/secrets.yaml"), "- name: unknown\n  secrets: {OTHER: x}\n  request: {path: /seen}\n  reply: {status: 200}\n").unwrap();
    let out = gay_server::testrun::run(&dir.join("app"), None, true).unwrap();
    assert!(out.failed[0].1.contains("OTHER isn't in app.yaml secrets"), "{:?}", out.failed);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A caller who sends a handle they saw, or text like one, isn't let in.
#[test]
fn a_handle_is_no_password() {
    let dir = scratch("guess", "secrets: [GAY_SECRETS_SIGNING]\n");
    std::fs::write(dir.join("secrets/GAY_SECRETS_SIGNING"), "the-signing-key\n").unwrap();
    let s = serve(&dir).unwrap();
    let seen: serde_json::Value = gay_server::load::trusted_json(&get(&s, "/seen")).unwrap();
    let handle = seen["secrets"]["GAY_SECRETS_SIGNING"].as_str().unwrap();
    for guess in [handle, "gaysecret_GAY_SECRETS_SIGNING_0123456789abcdef0123456789abcdef_", "gaysecret_GAY_SECRETS_SIGNING_", ""] {
        assert_eq!(get(&s, &format!("/admin?key={guess}")), "false", "{guess}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
