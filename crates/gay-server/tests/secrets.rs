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
- [GET, /send, send]
- [GET, /leak, leak]
- [GET, /o-seen, o-seen]
- [GET, /o-mac, o-mac]
- [GET, /o-hook, o-hook]
- [GET, /o-keep, o-keep]
- [GET, /o-forge, o-forge]
- [GET, /o-quote, o-quote]
- [GET, /o-later, o-later]
defn seen(req): json(hash-map('secrets' req.secrets 'env' req.env))
defn mac(req): ask(hmac-sha256(req.secrets.GAY_SECRETS_SIGNING 'hello') \(text(_)))
defn admin(req): ask(same-secret(req.secrets.GAY_SECRETS_SIGNING str(req.query.key)) \(json(_)))
# The secret is no key set: whatever the error says goes to the caller.
defn keys(req): ask(hash-map('jwt' hash-map('keys' req.secrets.GAY_SECRETS_SIGNING 'token' 'a.b.c')) \(json(_)))
# A handle from another request, as a caller hands it back.
defn stored(req): ask(hmac-sha256(str(req.query.h) 'hello') \(json(_)))
# The token goes out in the header; the other server's answer comes back whole.
defn send(req): ask(fetch(str(req.env.GAY_SECRETS_ECHO '/echo') hash-map('headers' hash-map('authorization' hash-map('bearer' req.secrets.GAY_SECRETS_TOKEN)))) \(json(_)))
# A bug: the token in the body, where app.yaml doesn't let it go.
defn leak(req): ask(fetch(str(req.env.GAY_SECRETS_ECHO '/echo') hash-map('method' 'post' 'body' hash-map('t' req.secrets.GAY_SECRETS_TOKEN))) \(json(_)))
# An opaque secret (GAY_SECRETS_HOOK): whatever the app turns it into, it is no handle.
defn o-seen(req): json(hash-map('secrets' req.secrets 'text' str(req.secrets.GAY_SECRETS_HOOK) 'set' boolean(req.secrets.GAY_SECRETS_HOOK)))
defn o-mac(req): ask(hmac-sha256(req.secrets.GAY_SECRETS_HOOK 'hello') \(text(_)))
# It goes in a URL as one of the URL's parts.
defn o-hook(req): ask(fetch(vector(req.env.GAY_SECRETS_ECHO '/hook/' req.secrets.GAY_SECRETS_HOOK '?wait=true')) \(json(_)))
# Stored, it would come back as text: the ask fails.
defn o-keep(req): ask(kv-put('hook' req.secrets.GAY_SECRETS_HOOK) \(json(_)))
# Text made from another secret's handle stands for nothing.
defn o-forge(req): ask(hmac-sha256(replace(req.secrets.GAY_SECRETS_SIGNING 'SIGNING' 'HOOK') 'hello') \(json(_)))
# An ask whose error quotes it.
defn o-quote(req): ask(hash-map('fetch' hash-map('url' 'https://nowhere.invalid/' 'http' req.secrets.GAY_SECRETS_HOOK)) \(json(_)))
# A reply shows nil for it; its later asks still hold it.
defn o-later(req): later(json(hash-map('hook' req.secrets.GAY_SECRETS_HOOK)) fetch(vector(req.env.GAY_SECRETS_ECHO '/later/' req.secrets.GAY_SECRETS_HOOK)))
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
    // Each request has handles of its own.
    assert!(!get(&s, "/seen").contains(&handle));
    assert_eq!(seen["secrets"]["GAY_SECRETS_UNSET"], serde_json::Value::Null);
    assert_eq!(seen["env"], serde_json::json!({"GAY_SECRETS_MODE": "demo"}), "a secret is not in env");

    assert_eq!(get(&s, "/mac"), mac_of("first-signing-key"));
    assert_eq!(get(&s, "/admin?key=first-signing-key"), "true");
    assert_eq!(get(&s, "/admin?key=guess"), "false");
    for target in ["/seen", "/mac", "/keys", "/admin?key=first-signing-key"] {
        let body = get(&s, target);
        assert!(!body.contains("first-signing-key"), "{target} shows the value: {body}");
    }
    let stale = get(&s, &format!("/stored?h={handle}"));
    assert!(stale.contains("is not from this request") && !stale.contains("first-signing-key"), "{stale}");

    // Rotated: the next request signs with the new value.
    std::fs::write(dir.join("secrets/GAY_SECRETS_SIGNING"), "second-signing-key\n").unwrap();
    let until = Instant::now() + Duration::from_secs(20);
    while get(&s, "/mac") != mac_of("second-signing-key") {
        assert!(Instant::now() < until, "the changed secret was never read again");
        std::thread::sleep(Duration::from_millis(250));
    }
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

/// The first line of each request an [`echo`] got.
static GOT: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// A server that answers every request with the request it got, as text.
fn echo() -> std::net::SocketAddr {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    std::thread::spawn(move || {
        for c in l.incoming() {
            let Ok(mut c) = c else { continue };
            let _ = c.set_read_timeout(Some(Duration::from_millis(300)));
            let (mut got, mut buf) = (Vec::new(), [0u8; 4096]);
            // The head, then whatever body comes with it.
            while let Ok(n) = c.read(&mut buf) {
                if n == 0 {
                    break;
                }
                got.extend_from_slice(&buf[..n]);
                if got.windows(4).any(|w| w == b"\r\n\r\n") && !got.starts_with(b"POST") {
                    break;
                }
            }
            let body = String::from_utf8_lossy(&got).into_owned();
            GOT.lock().unwrap().push(body.lines().next().unwrap_or_default().to_string());
            let _ = c.write_all(format!("HTTP/1.1 200 OK\r\ncontent-type: text/plain\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).as_bytes());
        }
    });
    addr
}

#[test]
fn a_fetch_sends_the_value_and_the_answer_comes_back_without_it() {
    let at = echo();
    let dir = scratch("fetch", &format!("fetch: ['{at}']\nenv: [GAY_SECRETS_ECHO]\nsecrets:\n  GAY_SECRETS_TOKEN: {{hosts: ['{at}']}}\n"));
    std::fs::write(dir.join("secrets/GAY_SECRETS_TOKEN"), "token-for-the-echo\n").unwrap();
    std::fs::write(dir.join("secrets/GAY_SECRETS_ECHO"), format!("http://{at}\n")).unwrap();
    let s = serve(&dir).unwrap();
    // The echo got the value, and said so; the app got the name in its place.
    let sent = get(&s, "/send");
    assert!(sent.contains("authorization: Bearer [secret GAY_SECRETS_TOKEN]") && !sent.contains("token-for-the-echo"), "{sent}");
    let leak = get(&s, "/leak");
    assert!(leak.contains("secret GAY_SECRETS_TOKEN may not go in the body") && !leak.contains("token-for-the-echo"), "{leak}");

    // In a test file nothing is sent, but the same rule fails the test.
    std::fs::write(
        dir.join("app/test/fetch.yaml"),
        "- name: sends\n  env: {GAY_SECRETS_ECHO: 'http://HOSTPORT'}\n  secrets: {GAY_SECRETS_TOKEN: made-up}\n  request: {path: /send}\n  \
           answers:\n  - ask: {fetch: {headers: {authorization: {bearer: gaysecret_GAY_SECRETS_TOKEN_00000000000000000000000000000000_}}}}\n    answer: {ok: true}\n  reply: {json: {ok: true}}\n\
         - name: leaks\n  env: {GAY_SECRETS_ECHO: 'http://HOSTPORT'}\n  secrets: {GAY_SECRETS_TOKEN: made-up}\n  request: {path: /leak}\n  \
           answers:\n  - answer: {ok: true}\n  reply: {json: {ok: true}}\n"
            .replace("HOSTPORT", &at.to_string()),
    )
    .unwrap();
    let out = gay_server::testrun::run(&dir.join("app"), None, false).unwrap();
    assert_eq!(out.passed, 1, "{:?}", out.failed);
    assert!(out.failed.len() == 1 && out.failed[0].1.contains("ask 1: fetch: secret GAY_SECRETS_TOKEN may not go in the body"), "{:?}", out.failed);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `opaque: true`: the app holds a value that is no text, asks take it where
/// they take a handle, and no text stands for the secret.
#[test]
fn an_opaque_secret_is_no_text() {
    let at = echo();
    let yaml = format!("fetch: ['{at}']\nenv: [GAY_SECRETS_ECHO]\nsecrets:\n  GAY_SECRETS_SIGNING:\n  GAY_SECRETS_HOOK: {{hosts: ['{at}'], in: url, opaque: true}}\n");
    let dir = scratch("opaque", &yaml);
    std::fs::write(dir.join("secrets/GAY_SECRETS_HOOK"), "hook-value-1234\n").unwrap();
    std::fs::write(dir.join("secrets/GAY_SECRETS_SIGNING"), "the-signing-key\n").unwrap();
    std::fs::write(dir.join("secrets/GAY_SECRETS_ECHO"), format!("http://{at}\n")).unwrap();
    let s = serve(&dir).unwrap();
    let seen: serde_json::Value = gay_server::load::trusted_json(&get(&s, "/o-seen")).unwrap();
    assert_eq!((&seen["secrets"]["GAY_SECRETS_HOOK"], &seen["set"]), (&serde_json::Value::Null, &serde_json::json!(true)), "{seen}");
    assert!(!seen.to_string().contains("gaysecret_GAY_SECRETS_HOOK") && !seen.to_string().contains("hook-value"), "{seen}");
    assert_eq!(get(&s, "/o-mac"), mac_of("hook-value-1234"));
    // The echo got the value in the URL; the app got the name in its place.
    let sent = get(&s, "/o-hook");
    assert!(sent.contains("GET /hook/[secret GAY_SECRETS_HOOK]?wait=true") && !sent.contains("hook-value"), "{sent}");
    let keep = get(&s, "/o-keep");
    assert!(keep.contains("kv: secret GAY_SECRETS_HOOK is opaque") && !keep.contains("gaysecret_"), "{keep}");
    let forged = get(&s, "/o-forge");
    assert!(forged.contains("secret GAY_SECRETS_HOOK is opaque: only the value in req.secrets stands for it"), "{forged}");
    let quote = get(&s, "/o-quote");
    assert!(quote.contains("\"ok\":false") && !quote.contains("gaysecret_") && !quote.contains("hook-value"), "{quote}");
    assert_eq!(get(&s, "/o-later"), "{\"hook\":null}");
    let until = Instant::now() + Duration::from_secs(5);
    while !GOT.lock().unwrap().iter().any(|l| l.starts_with("GET /later/hook-value-1234 ")) {
        assert!(Instant::now() < until, "the later fetch never came: {:?}", GOT.lock().unwrap());
        std::thread::sleep(Duration::from_millis(20));
    }

    // A test file writes the opaque handle with its own nonce.
    std::fs::write(
        dir.join("app/test/opaque.yaml"),
        "- name: hook\n  env: {GAY_SECRETS_ECHO: 'http://HOSTPORT'}\n  secrets: {GAY_SECRETS_HOOK: made-up-hook}\n  request: {path: /o-hook}\n  \
           answers:\n  - ask: {fetch: {url: ['http://HOSTPORT', /hook/, gaysecret_GAY_SECRETS_HOOK_11111111111111111111111111111111_, '?wait=true']}}\n    answer: {ok: true}\n  reply: {json: {ok: true}}\n"
            .replace("HOSTPORT", &at.to_string()),
    )
    .unwrap();
    let out = gay_server::testrun::run(&dir.join("app"), None, false).unwrap();
    assert_eq!((out.passed, out.failed.len()), (1, 0), "{:?}", out.failed);
    let _ = std::fs::remove_dir_all(&dir);
}
