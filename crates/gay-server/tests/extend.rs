//! A native plugin's asks and signers (gay_server_core::extend): the server
//! fills a secret where the plugin says it takes one, the plugin's Rust gets
//! the value, and the app's YS never does.
use gay_server::extend::{register, AskKind, Extension};
use gay_server::secrets::Sending;
use gay_server::server::{start, Options, Running};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::time::Duration;

// As gay-server's main.rs: counts allocations for limits.memory-mb.
#[global_allocator]
static GLOBAL: gay_ys::mem::Counting<std::alloc::System> = gay_ys::mem::Counting(std::alloc::System);

/// `{"stamp" {"key" k "text" t}}`: a tag made from the key, and what it was
/// given, so the test can see what reached it.
fn stamp(body: &Value, now_ms: u64) -> Value {
    let (key, text) = (body["key"].as_str().unwrap_or_default(), body["text"].as_str().unwrap_or_default());
    json!({"tag": format!("{}:{}", key.len(), text.len()), "key": key, "text": text, "now": now_ms > 0})
}

/// `{"stamped" [id secret]}`: a header that signs the request's method and URL.
fn stamped(arg: &Value, to: &Sending, value: &mut dyn FnMut(&str) -> Result<String, String>) -> Result<String, String> {
    let Some([Value::String(id), Value::String(secret)]) = arg.as_array().map(Vec::as_slice) else { return Err("{\"stamped\" [id secret]} wants two texts".into()) };
    Ok(format!("Stamp {id} {} {} {}", to.method, to.url, value(secret)?))
}

static PLUGIN: Extension = Extension { name: "stamp", asks: &[AskKind { kind: "stamp", keys: &[&["key"]], run: stamp }], signers: &[("stamped", stamped)] };
static CLASH: Extension = Extension { name: "clash", asks: &[AskKind { kind: "hmac", keys: &[], run: stamp }], signers: &[] };
static CLASH2: Extension = Extension { name: "clash2", asks: &[], signers: &[("bearer", stamped)] };
static CLASH3: Extension = Extension { name: "clash3", asks: &[AskKind { kind: "stamp", keys: &[], run: stamp }], signers: &[] };

const MAIN: &str = r#"!ys-0
routes =::
- [GET, /stamp, stamp]
- [GET, /elsewhere, elsewhere]
- [GET, /send, send]
- [GET, /nope, nope]
defn stamp(req): ask(hash-map('stamp' hash-map('key' req.secrets.GAY_EXTEND_KEY 'text' 'hello')) \(json(_)))
# A handle where the plugin names no key stays text.
defn elsewhere(req): ask(hash-map('stamp' hash-map('key' 'plain' 'text' req.secrets.GAY_EXTEND_KEY)) \(json(hash-map('same' (_.text == req.secrets.GAY_EXTEND_KEY) 'tag' _.tag))))
defn send(req): ask(fetch(str(req.env.GAY_EXTEND_ECHO '/echo') hash-map('query' hash-map('q' 'a b') 'headers' hash-map('authorization' hash-map('stamped' vector('me' req.secrets.GAY_EXTEND_KEY))))) \(json(_)))
defn nope(req): ask(hash-map('unheard-of' 1) \(json(_)))
"#;

fn get(s: &Running, target: &str) -> String {
    let mut c = std::net::TcpStream::connect(s.addr).unwrap();
    c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    c.write_all(format!("GET {target} HTTP/1.1\r\nhost: x\r\nconnection: close\r\n\r\n").as_bytes()).unwrap();
    let mut out = String::new();
    let _ = c.read_to_string(&mut out);
    out.split("\r\n\r\n").nth(1).unwrap_or_default().to_string()
}

/// A server that answers a request with its head, as text.
fn echo() -> std::net::SocketAddr {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    std::thread::spawn(move || {
        for c in l.incoming() {
            let Ok(mut c) = c else { continue };
            let _ = c.set_read_timeout(Some(Duration::from_millis(300)));
            let (mut got, mut buf) = (Vec::new(), [0u8; 4096]);
            while let Ok(n) = c.read(&mut buf) {
                got.extend_from_slice(&buf[..n]);
                if n == 0 || got.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            let body = String::from_utf8_lossy(&got).into_owned();
            let _ = c.write_all(format!("HTTP/1.1 200 OK\r\ncontent-type: text/plain\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).as_bytes());
        }
    });
    addr
}

#[test]
fn a_plugin_adds_an_ask_and_a_signer_that_take_a_secret() {
    register(&PLUGIN).unwrap();
    // Again is nothing new; a name that is taken is refused.
    register(&PLUGIN).unwrap();
    assert_eq!(register(&CLASH).unwrap_err(), "plugin clash: the ask \"hmac\" is taken");
    assert_eq!(register(&CLASH2).unwrap_err(), "plugin clash2: the signer \"bearer\" is taken");
    assert_eq!(register(&CLASH3).unwrap_err(), "plugin clash3: the ask \"stamp\" is taken");

    let at = echo();
    let dir = gay_test_tmp::dir().join(format!("gay-extend-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("app/test")).unwrap();
    std::fs::create_dir_all(dir.join("secrets")).unwrap();
    std::fs::write(dir.join("app/main.ys"), MAIN).unwrap();
    std::fs::write(dir.join("app/app.yaml"), format!("fetch: ['{at}']\nenv: [GAY_EXTEND_ECHO]\nsecrets:\n  GAY_EXTEND_KEY: {{hosts: ['{at}']}}\n")).unwrap();
    std::fs::write(dir.join("secrets/GAY_EXTEND_KEY"), "a-key-for-the-plugin\n").unwrap();
    std::fs::write(dir.join("secrets/GAY_EXTEND_ECHO"), format!("http://{at}\n")).unwrap();
    let s = start(&dir.join("app"), Options { port: Some(0), isolates: Some(1), quiet: true, secrets_dir: Some(dir.join("secrets")), ..Options::default() }).unwrap();

    // The plugin's Rust got the value (20 characters); what it echoed of it is scrubbed.
    let a: Value = serde_json::from_str(&get(&s, "/stamp")).unwrap();
    assert_eq!(a, json!({"tag": "20:5", "key": "[secret GAY_EXTEND_KEY]", "text": "hello", "now": true}));
    // Where it names no key, the handle is the text it is.
    let a: Value = serde_json::from_str(&get(&s, "/elsewhere")).unwrap();
    assert_eq!(a["same"], json!(true), "{a}");
    assert_ne!(a["tag"], json!("5:20"));
    // Its signer saw the whole URL and made the header; the answer has no value.
    let sent = get(&s, "/send");
    assert!(sent.contains(&format!("authorization: Stamp me get http://{at}/echo?q=a+b [secret GAY_EXTEND_KEY]")) && !sent.contains("a-key-for-the-plugin"), "{sent}");
    // An unknown ask's message lists the plugin's kind with the server's.
    let nope = get(&s, "/nope");
    assert!(nope.contains("unknown ask") && nope.contains("upload-url, job, plugin-file, mail, stamp"), "{nope}");

    // A test file with --db does the plugin's ask for real, with the test's made-up secret (and its time, 0).
    std::fs::write(
        dir.join("app/test/stamp.yaml"),
        "- name: stamps\n  secrets: {GAY_EXTEND_KEY: made-up-key}\n  request: {path: /stamp}\n  reply: {json: {tag: '11:5', key: '[secret GAY_EXTEND_KEY]', text: hello, now: false}}\n",
    )
    .unwrap();
    let out = gay_server::testrun::run(&dir.join("app"), None, true).unwrap();
    assert_eq!((out.passed, out.failed.len()), (1, 0), "{:?}", out.failed);
    let _ = std::fs::remove_dir_all(&dir);
}
