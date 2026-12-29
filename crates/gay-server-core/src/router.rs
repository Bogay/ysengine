//! The route table: `routes` in main.ys is data, rows of
//! `[method path handler middleware]`; this matches a request against them.
//!
//! - `method` is GET, POST, ... (any case), or ANY. A GET route answers HEAD.
//! - `path` is parts between slashes: text, `:name` (one part, in
//!   `req.params`), or `*` last (the rest, in `req.params["*"]`).
//! - Rows are tried in order; the first that matches wins. A path some row
//!   matches with another method is a 405 (`not-allowed`), no row a 404.
//!
//! Only depends on std and serde_json: the Workers target compiles it too.

#![allow(clippy::enum_variant_names)]

use crate::load::percent_decode;
use serde_json::{Map, Value};

#[derive(Debug, Clone, PartialEq)]
enum Part {
    Text(String),
    Param(String),
    Rest,
}

/// One row, checked.
#[derive(Debug, Clone, PartialEq)]
pub struct Route {
    /// Uppercase; None for ANY.
    pub method: Option<String>,
    pub path: String,
    parts: Vec<Part>,
    pub upload: UploadRule,
}

/// What a route's options say about uploads.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct UploadRule {
    /// `upload: true`: any body but multipart reaches the handler as
    /// `req.upload` (request.rs).
    pub any_body: bool,
    /// `upload-mb: n`: an upload on this route is at most n MB, also where
    /// `limits.upload-mb` allows more.
    pub max_mb: Option<usize>,
}

/// What a request found.
#[derive(Debug, Clone, PartialEq)]
pub enum Found {
    /// Row index and its params.
    Route(usize, Map<String, Value>),
    /// Rows match the path with other methods: those methods.
    WrongMethod(Vec<String>),
    NotFound,
}

impl Route {
    pub fn new(method: &str, path: &str) -> Result<Route, String> {
        let m = method.trim().to_ascii_uppercase();
        if m.is_empty() || !m.bytes().all(|b| b.is_ascii_alphabetic()) {
            return Err(format!("route method {method:?}: want GET, POST, ... or ANY"));
        }
        let method = if m == "ANY" || m == "*" { None } else { Some(m) };
        if !path.starts_with('/') {
            return Err(format!("route path {path:?}: starts with /"));
        }
        let raw: Vec<&str> = split(path);
        let mut parts = Vec::new();
        for (i, p) in raw.iter().enumerate() {
            let part = if *p == "*" {
                if i + 1 != raw.len() {
                    return Err(format!("route path {path:?}: * comes last"));
                }
                Part::Rest
            } else if let Some(name) = p.strip_prefix(':') {
                if name.is_empty() || name == "*" {
                    return Err(format!("route path {path:?}: a :param needs a name"));
                }
                if parts.iter().any(|q| q == &Part::Param(name.to_string())) {
                    return Err(format!("route path {path:?}: :{name} twice"));
                }
                Part::Param(name.to_string())
            } else {
                Part::Text(p.to_string())
            };
            parts.push(part);
        }
        Ok(Route { method, path: path.to_string(), parts, upload: UploadRule::default() })
    }

    fn method_ok(&self, method: &str) -> bool {
        match &self.method {
            None => true,
            Some(m) => m == method || (m == "GET" && method == "HEAD"),
        }
    }

    /// The params, when the path fits.
    fn fit(&self, segs: &[&str]) -> Option<Map<String, Value>> {
        let mut params = Map::new();
        for (i, part) in self.parts.iter().enumerate() {
            match part {
                Part::Rest => {
                    let rest: Vec<String> = segs[i.min(segs.len())..].iter().map(|s| percent_decode(s, false)).collect();
                    params.insert("*".into(), Value::String(rest.join("/")));
                    return Some(params);
                }
                Part::Text(t) => {
                    if segs.get(i).map(|s| percent_decode(s, false)) != Some(t.clone()) {
                        return None;
                    }
                }
                Part::Param(name) => {
                    let s = segs.get(i).filter(|s| !s.is_empty())?;
                    params.insert(name.clone(), Value::String(percent_decode(s, false)));
                }
            }
        }
        (segs.len() == self.parts.len()).then_some(params)
    }
}

/// `/a/b/` as ["a", "b"]; `/` as [].
fn split(path: &str) -> Vec<&str> {
    let p = path.trim_start_matches('/');
    let p = p.strip_suffix('/').unwrap_or(p);
    if p.is_empty() { Vec::new() } else { p.split('/').collect() }
}

/// The first row for `method` and `path` (as sent, percent-encoded).
pub fn find(routes: &[Route], method: &str, path: &str) -> Found {
    let segs = split(path);
    let mut allowed: Vec<String> = Vec::new();
    for (i, r) in routes.iter().enumerate() {
        let Some(params) = r.fit(&segs) else { continue };
        if r.method_ok(method) {
            return Found::Route(i, params);
        }
        if let Some(m) = &r.method
            && !allowed.contains(m)
        {
            allowed.push(m.clone());
        }
    }
    if allowed.is_empty() {
        Found::NotFound
    } else {
        if allowed.iter().any(|m| m == "GET") && !allowed.iter().any(|m| m == "HEAD") {
            allowed.push("HEAD".into());
        }
        Found::WrongMethod(allowed)
    }
}

/// What the route that `method` and `path` find (as sent) says about uploads.
/// The host asks before it reads the body, to know its limit.
pub fn upload_rule(routes: &[Route], method: &str, path: &str) -> UploadRule {
    match find(routes, method, path) {
        Found::Route(i, _) => routes[i].upload,
        _ => UploadRule::default(),
    }
}

/// The rows that no request reaches, because an earlier one takes all of
/// theirs: (row, the earlier one). An app may put a route of its own before a
/// plugin's on purpose, so this is something to say, not an error.
pub fn never_reached(routes: &[Route]) -> Vec<(usize, usize)> {
    // Every path that fits b fits a too.
    fn wider(a: &[Part], b: &[Part]) -> bool {
        match (a, b) {
            ([Part::Rest, ..], _) | ([], []) => true,
            ([Part::Param(_), a @ ..], [Part::Text(_) | Part::Param(_), b @ ..]) => wider(a, b),
            ([Part::Text(x), a @ ..], [Part::Text(y), b @ ..]) => x == y && wider(a, b),
            _ => false,
        }
    }
    let covers = |a: &Route, b: &Route| (a.method.is_none() || b.method.as_ref().is_some_and(|m| a.method_ok(m))) && wider(&a.parts, &b.parts);
    routes.iter().enumerate().filter_map(|(i, r)| Some((i, routes[..i].iter().position(|e| covers(e, r))?))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn table(rows: &[(&str, &str)]) -> Vec<Route> {
        rows.iter().map(|(m, p)| Route::new(m, p).unwrap()).collect()
    }

    #[test]
    fn matches_in_order() {
        let t = table(&[("GET", "/"), ("GET", "/users/me"), ("GET", "/users/:id"), ("post", "/users"), ("ANY", "/files/*")]);
        assert_eq!(find(&t, "GET", "/"), Found::Route(0, Map::new()));
        assert_eq!(find(&t, "GET", "/users/me"), Found::Route(1, Map::new()));
        let Found::Route(2, p) = find(&t, "GET", "/users/a%20b/") else { panic!() };
        assert_eq!(Value::Object(p), json!({"id": "a b"}));
        assert_eq!(find(&t, "HEAD", "/users/me"), Found::Route(1, Map::new()));
        let Found::Route(4, p) = find(&t, "DELETE", "/files/a/b%2Fc") else { panic!() };
        assert_eq!(p["*"], json!("a/b/c"));
        let Found::Route(4, p) = find(&t, "GET", "/files") else { panic!() };
        assert_eq!(p["*"], json!(""));
        assert_eq!(find(&t, "PUT", "/users"), Found::WrongMethod(vec!["POST".into()]));
        assert_eq!(find(&t, "PUT", "/users/me"), Found::WrongMethod(vec!["GET".into(), "HEAD".into()]));
        assert_eq!(find(&t, "GET", "/nope"), Found::NotFound);
        assert_eq!(find(&t, "GET", "/users//"), Found::NotFound);
    }

    #[test]
    fn rows_behind_others() {
        let t = table(&[
            ("GET", "/a/me"),
            ("GET", "/a/:id"),
            ("GET", "/a/you"),
            ("GET", "/a/:name"),
            ("POST", "/a/:id"),
            ("GET", "/a/:id/x"),
            ("ANY", "/b/*"),
            ("PUT", "/b/x/:y"),
            ("GET", "/*"),
            ("HEAD", "/c"),
            ("ANY", "/c"),
        ]);
        assert_eq!(never_reached(&t), [(2, 1), (3, 1), (7, 6), (9, 8)]);
    }

    #[test]
    fn bad_rows() {
        assert!(Route::new("GET", "users").is_err());
        assert!(Route::new("G T", "/").is_err());
        assert!(Route::new("GET", "/*/x").is_err());
        assert!(Route::new("GET", "/:").is_err());
        assert!(Route::new("GET", "/:a/:a").is_err());
    }
}
