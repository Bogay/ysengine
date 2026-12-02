//! An app's settings (`app.yaml`) and its test files (`test/*.yaml`),
//! checked: what they mean, or an error naming the key that is wrong.
//!
//! Both arrive as JSON values from the loader (src/load.rs `Yaml`); this file
//! only depends on serde_json, so crates/fuzz-cases includes it with `#[path]`
//! and fuzzes the checks too.

use serde_json::{Map, Value};

/// What `app.yaml` sets. Every key is optional.
#[derive(Debug, Clone, PartialEq)]
pub struct AppConfig {
    pub port: u16,
    pub host: String,
    /// Isolates (threads, each with its own ysc runtime); 0: one per core.
    pub isolates: usize,
    /// The app's program, relative to the app folder.
    pub main: String,
    /// CPU time one call into YS may take (the handler, or one continuation).
    pub cpu_ms: f64,
    /// The largest request body.
    pub body_kb: usize,
    /// Wall time a whole request may take, asks included.
    pub deadline_ms: u64,
    /// The most asks one request may make.
    pub asks: usize,
    /// Hosts `fetch` may reach (src/http.rs allow-list entries).
    pub fetch: Vec<String>,
    /// Environment variables the app sees as `req.env`.
    pub env: Vec<String>,
    /// Read the client's address from `X-Forwarded-For` (behind a proxy).
    pub trust_proxy: bool,
    /// The SQLite file of the `sql` and `kv` asks, relative to the app.
    pub db: String,
    /// How much one call into YS may allocate and keep (a runaway stops there).
    pub memory_mb: usize,
    /// On SIGTERM or Ctrl-C, how long requests in flight get to finish.
    pub drain_ms: u64,
    /// Serve HTTPS with this certificate chain and key (PEM files, relative to the app).
    pub tls: Option<(String, String)>,
    /// Where to serve Prometheus metrics (`127.0.0.1:9090`); none by default.
    pub metrics: Option<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        AppConfig {
            port: 8787,
            host: "127.0.0.1".into(),
            isolates: 0,
            main: "main.ys".into(),
            cpu_ms: 100.0,
            body_kb: 1024,
            deadline_ms: 30_000,
            asks: 64,
            fetch: Vec::new(),
            env: Vec::new(),
            trust_proxy: false,
            db: ".data/app.sqlite".into(),
            memory_mb: 128,
            drain_ms: 10_000,
            tls: None,
            metrics: None,
        }
    }
}

/// The keys `app.yaml` may have, for the error on one it doesn't know.
pub const KEYS: &[&str] = &["port", "host", "isolates", "main", "limits", "fetch", "env", "trust-proxy", "db", "tls", "metrics"];
const LIMIT_KEYS: &[&str] = &["cpu-ms", "body-kb", "deadline-ms", "asks", "memory-mb", "drain-ms"];

fn unknown(what: &str, k: &str, known: &[&str]) -> String {
    format!("{what}: unknown key {k:?} (known: {})", known.join(", "))
}

fn whole(v: &Value, key: &str, lo: u64, hi: u64) -> Result<u64, String> {
    match v.as_u64() {
        Some(n) if (lo..=hi).contains(&n) => Ok(n),
        _ => Err(format!("app.yaml: {key} wants a whole number from {lo} to {hi}, not {v}")),
    }
}

fn names(v: &Value, key: &str) -> Result<Vec<String>, String> {
    match v {
        Value::Null => Ok(Vec::new()),
        Value::String(s) => Ok(vec![s.clone()]),
        Value::Array(a) => a
            .iter()
            .map(|x| match x.as_str() {
                Some(s) if !s.trim().is_empty() => Ok(s.trim().to_string()),
                _ => Err(format!("app.yaml: {key} wants a list of names, not {x}")),
            })
            .collect(),
        other => Err(format!("app.yaml: {key} wants a list of names, not {other}")),
    }
}

/// Check `app.yaml` (null for an empty or missing file).
pub fn check_config(v: &Value) -> Result<AppConfig, String> {
    let mut c = AppConfig::default();
    let m = match v {
        Value::Null => return Ok(c),
        Value::Object(m) => m,
        other => return Err(format!("app.yaml: wants a map of settings, not {other}")),
    };
    for (k, v) in m {
        match k.as_str() {
            "port" => c.port = whole(v, "port", 0, 65535)? as u16,
            "host" => c.host = v.as_str().filter(|s| !s.is_empty()).ok_or("app.yaml: host wants an address like 127.0.0.1 or 0.0.0.0")?.into(),
            "isolates" => c.isolates = whole(v, "isolates", 0, 1024)? as usize,
            "main" => {
                let s = v.as_str().unwrap_or("");
                if !s.ends_with(".ys") || s.contains("..") || s.starts_with('/') {
                    return Err(format!("app.yaml: main wants a .ys file in the app folder, not {v}"));
                }
                c.main = s.into();
            }
            "limits" => {
                let Value::Object(l) = v else { return Err(format!("app.yaml: limits wants a map, not {v}")) };
                for (k, v) in l {
                    match k.as_str() {
                        "cpu-ms" => c.cpu_ms = whole(v, "limits.cpu-ms", 1, 60_000)? as f64,
                        "body-kb" => c.body_kb = whole(v, "limits.body-kb", 0, 1 << 20)? as usize,
                        "deadline-ms" => c.deadline_ms = whole(v, "limits.deadline-ms", 1, 3_600_000)?,
                        "asks" => c.asks = whole(v, "limits.asks", 0, 100_000)? as usize,
                        "memory-mb" => c.memory_mb = whole(v, "limits.memory-mb", 1, 1 << 20)? as usize,
                        "drain-ms" => c.drain_ms = whole(v, "limits.drain-ms", 0, 3_600_000)?,
                        k => return Err(unknown("app.yaml limits", k, LIMIT_KEYS)),
                    }
                }
            }
            "fetch" => {
                c.fetch = names(v, "fetch")?;
                if let Some(bad) = c.fetch.iter().find(|h| h.contains('/')) {
                    return Err(format!("app.yaml: fetch wants host names like api.example.com or localhost:8080, not {bad:?}"));
                }
            }
            "env" => c.env = names(v, "env")?,
            "db" => c.db = v.as_str().filter(|s| !s.trim().is_empty()).ok_or("app.yaml: db wants a file name, like .data/app.sqlite")?.into(),
            "tls" => {
                let file = |k: &str| v.get(k).and_then(Value::as_str).filter(|s| !s.trim().is_empty()).map(str::to_string);
                match (v, file("cert"), file("key")) {
                    (Value::Null, ..) => c.tls = None,
                    (Value::Object(m), Some(cert), Some(key)) if m.len() == 2 => c.tls = Some((cert, key)),
                    _ => return Err(format!("app.yaml: tls wants {{cert: cert.pem, key: key.pem}}, not {v}")),
                }
            }
            "metrics" => {
                c.metrics = match v {
                    Value::Null | Value::Bool(false) => None,
                    Value::String(a) if a.parse::<std::net::SocketAddr>().is_ok() => Some(a.clone()),
                    _ => return Err(format!("app.yaml: metrics wants an address like 127.0.0.1:9090, not {v}")),
                }
            }
            "trust-proxy" => c.trust_proxy = v.as_bool().ok_or("app.yaml: trust-proxy wants true or false")?,
            k => return Err(unknown("app.yaml", k, KEYS)),
        }
    }
    Ok(c)
}

/// One test of a test file: a request, the answers its asks get, and what
/// the reply must have.
#[derive(Debug, Clone, PartialEq)]
pub struct TestCase {
    pub name: String,
    pub method: String,
    /// Path and query.
    pub target: String,
    /// Lowercased names.
    pub headers: Vec<(String, String)>,
    pub content_type: Option<String>,
    pub body: Vec<u8>,
    /// What the request's `env` is (only these names).
    pub env: Map<String, Value>,
    /// The request's `now` (ms).
    pub now: u64,
    /// Each ask in turn: what it must have (keys it lists, compared
    /// as [`partial`] does), and the answer it gets.
    pub answers: Vec<(Option<Value>, Value)>,
    /// What the reply must have: `status`, `headers` (those listed), `json`,
    /// `text` or `html`.
    pub reply: Map<String, Value>,
}

const TEST_KEYS: &[&str] = &["name", "request", "env", "answers", "reply"];
const REQUEST_KEYS: &[&str] = &["method", "path", "headers", "body", "now"];
const REPLY_KEYS: &[&str] = &["status", "headers", "json", "text", "html"];

/// Check a test file: a list of tests.
pub fn check_tests(file: &str, v: &Value) -> Result<Vec<TestCase>, String> {
    let Value::Array(items) = v else {
        return Err(format!("{file}: wants a list of tests"));
    };
    items.iter().enumerate().map(|(i, t)| check_test(file, i, t)).collect()
}

fn check_test(file: &str, i: usize, t: &Value) -> Result<TestCase, String> {
    let at = format!("{file} test {}", i + 1);
    let Value::Object(m) = t else { return Err(format!("{at}: wants a map")) };
    if let Some(k) = m.keys().find(|k| !TEST_KEYS.contains(&k.as_str())) {
        return Err(unknown(&at, k, TEST_KEYS));
    }
    let name = match m.get("name") {
        Some(Value::String(s)) => s.clone(),
        None => format!("test {}", i + 1),
        Some(other) => return Err(format!("{at}: name wants text, not {other}")),
    };
    let at = format!("{file}: {name}");
    let Some(Value::Object(req)) = m.get("request") else {
        return Err(format!("{at}: wants a request: {{method, path, headers, body}}"));
    };
    if let Some(k) = req.keys().find(|k| !REQUEST_KEYS.contains(&k.as_str())) {
        return Err(unknown(&format!("{at} request"), k, REQUEST_KEYS));
    }
    let method = req.get("method").and_then(Value::as_str).unwrap_or("GET").to_ascii_uppercase();
    if method.is_empty() || !method.bytes().all(|b| b.is_ascii_alphabetic()) {
        return Err(format!("{at}: request method wants a word like GET"));
    }
    let target = match req.get("path") {
        Some(Value::String(p)) if p.starts_with('/') => p.clone(),
        other => return Err(format!("{at}: request path wants text starting with /, not {}", other.unwrap_or(&Value::Null))),
    };
    let mut headers = Vec::new();
    match req.get("headers") {
        None | Some(Value::Null) => {}
        Some(Value::Object(h)) => {
            for (k, v) in h {
                let Some(v) = v.as_str() else { return Err(format!("{at}: header {k} wants text")) };
                headers.push((k.to_ascii_lowercase(), v.to_string()));
            }
        }
        Some(other) => return Err(format!("{at}: request headers wants a map, not {other}")),
    }
    let given_ct = headers.iter().find(|(k, _)| k == "content-type").map(|(_, v)| v.clone());
    let (content_type, body) = match req.get("body") {
        None | Some(Value::Null) => (given_ct, Vec::new()),
        Some(Value::String(s)) => (given_ct.or(Some("text/plain".into())), s.clone().into_bytes()),
        Some(v) => (given_ct.or(Some("application/json".into())), v.to_string().into_bytes()),
    };
    if !headers.iter().any(|(k, _)| k == "content-type")
        && let Some(ct) = &content_type
    {
        headers.push(("content-type".into(), ct.clone()));
    }
    let now = match req.get("now") {
        None => 0,
        Some(v) => v.as_u64().ok_or(format!("{at}: request now wants a whole number of ms"))?,
    };
    let env = match m.get("env") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(e)) => e.clone(),
        Some(other) => return Err(format!("{at}: env wants a map, not {other}")),
    };
    let mut answers = Vec::new();
    match m.get("answers") {
        None | Some(Value::Null) => {}
        Some(Value::Array(a)) => {
            for (j, x) in a.iter().enumerate() {
                let Some(o) = x.as_object().filter(|o| o.contains_key("answer") && o.keys().all(|k| k == "answer" || k == "ask")) else {
                    return Err(format!("{at}: answer {} wants {{answer: ..}}, with ask: {{..}} to check the ask", j + 1));
                };
                answers.push((o.get("ask").cloned(), o["answer"].clone()));
            }
        }
        Some(other) => return Err(format!("{at}: answers wants a list, not {other}")),
    }
    let reply = match m.get("reply") {
        Some(Value::Object(r)) => r.clone(),
        _ => return Err(format!("{at}: wants a reply: {{status, json, text, headers}}")),
    };
    if let Some(k) = reply.keys().find(|k| !REPLY_KEYS.contains(&k.as_str())) {
        return Err(unknown(&format!("{at} reply"), k, REPLY_KEYS));
    }
    Ok(TestCase { name, method, target, headers, content_type, body, env, now, answers, reply })
}

/// Does `got` have what `want` lists? Maps: each key of `want`, recursively;
/// anything else: equal (whole-number floats equal integers).
pub fn partial(want: &Value, got: &Value) -> bool {
    match (want, got) {
        (Value::Object(w), Value::Object(g)) => w.iter().all(|(k, v)| g.get(k).is_some_and(|x| partial(v, x))),
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        (Value::Array(a), Value::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(x, y)| same(x, y)),
        _ => want == got,
    }
}

/// Equal, with whole-number floats equal to integers.
pub fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        (Value::Array(a), Value::Array(b)) => a.len() == b.len() && a.iter().zip(b).all(|(x, y)| same(x, y)),
        (Value::Object(a), Value::Object(b)) => a.len() == b.len() && a.iter().all(|(k, v)| b.get(k).is_some_and(|x| same(v, x))),
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn config_defaults_and_keys() {
        assert_eq!(check_config(&Value::Null).unwrap(), AppConfig::default());
        let c = check_config(&json!({"port": 9000, "limits": {"cpu-ms": 20}, "fetch": ["api.example.com"], "env": "KEY"})).unwrap();
        assert_eq!((c.port, c.cpu_ms, c.fetch.len(), c.env), (9000, 20.0, 1, vec!["KEY".to_string()]));
        assert!(check_config(&json!({"prot": 1})).unwrap_err().contains("unknown key \"prot\""));
        assert!(check_config(&json!({"limits": {"cpu": 1}})).is_err());
        assert!(check_config(&json!({"port": 70000})).is_err());
        assert!(check_config(&json!({"main": "../x.ys"})).is_err());
        assert!(check_config(&json!({"fetch": ["https://x.com/"]})).is_err());
        let c = check_config(&json!({"limits": {"memory-mb": 64, "drain-ms": 0}, "tls": {"cert": "c.pem", "key": "k.pem"}, "metrics": "127.0.0.1:9090"})).unwrap();
        assert_eq!((c.memory_mb, c.drain_ms, c.tls, c.metrics), (64, 0, Some(("c.pem".into(), "k.pem".into())), Some("127.0.0.1:9090".into())));
        assert!(check_config(&json!({"tls": {"cert": "c.pem"}})).is_err());
        assert!(check_config(&json!({"metrics": "localhost"})).is_err());
    }

    #[test]
    fn tests_file() {
        let t = check_tests("t.yaml", &json!([{
            "name": "post", "request": {"method": "post", "path": "/u?x=1", "body": {"a": 1}},
            "answers": [{"answer": [1]}, {"ask": {"sleep": 1}, "answer": null}],
            "reply": {"status": 201}
        }]))
        .unwrap();
        assert_eq!(t[0].method, "POST");
        assert_eq!(t[0].content_type.as_deref(), Some("application/json"));
        assert_eq!(t[0].body, br#"{"a":1}"#);
        assert_eq!(t[0].answers.len(), 2);
        assert!(check_tests("t.yaml", &json!([{"request": {"path": "x"}, "reply": {}}])).is_err());
        assert!(check_tests("t.yaml", &json!([{"request": {"path": "/"}, "reply": {"stauts": 1}}])).is_err());
        assert!(check_tests("t.yaml", &json!([{"request": {"path": "/"}}])).is_err());
    }

    #[test]
    fn partial_matches() {
        assert!(partial(&json!({"a": 1}), &json!({"a": 1.0, "b": 2})));
        assert!(!partial(&json!({"a": {"c": 1}}), &json!({"a": {"c": 2}})));
        assert!(partial(&json!([1, {"x": 2}]), &json!([1, {"x": 2.0}])));
        assert!(!partial(&json!([1]), &json!([1, 2])));
    }
}
