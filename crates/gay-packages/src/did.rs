//! Fetching `did:web:<domain>` DID documents safely (through `gay-http` with
//! `public_only` and no redirects), plus thread/process-safe test overrides so
//! unit tests never mutate process environment variables with `unsafe`.

use anyhow::{anyhow, bail, Result};
use gay_formats::load::{load, Json};
use serde_json::Value;
use std::time::Duration;

#[cfg(test)]
std::thread_local! {
    static TEST_GITHUB_API: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
static TEST_DID_WEB: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
#[cfg(test)]
static TEST_SIGNING_KEY: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

#[cfg(test)]
pub(crate) fn set_test_github_api(url: Option<String>) {
    TEST_GITHUB_API.with(|c| *c.borrow_mut() = url);
}

#[cfg(test)]
pub(crate) fn set_test_signing(key: String, did_web: String) {
    *TEST_SIGNING_KEY.lock().unwrap() = Some(key);
    *TEST_DID_WEB.lock().unwrap() = Some(did_web);
}

pub(crate) fn github_api_url() -> String {
    #[cfg(test)]
    if let Some(u) = TEST_GITHUB_API.with(|c| c.borrow().clone()) {
        return u;
    }
    std::env::var("GAY_GITHUB_API").unwrap_or_else(|_| "https://api.github.com".into())
}

pub(crate) fn signing_key_env() -> Option<String> {
    #[cfg(test)]
    if let Some(k) = TEST_SIGNING_KEY.lock().unwrap().clone() {
        return Some(k);
    }
    std::env::var("GAY_SIGNING_KEY").ok().filter(|k| !k.trim().is_empty())
}

fn did_web_override() -> Option<String> {
    #[cfg(test)]
    if let Some(u) = TEST_DID_WEB.lock().unwrap().clone() {
        return Some(u);
    }
    std::env::var("GAY_DID_WEB").ok().filter(|s| !s.is_empty())
}

/// Fetch `did`'s DID document within `timeout`.
///
/// Without `GAY_DID_WEB`, fetches `https://<domain>/.well-known/did.json` via
/// `gay_http::send` with `public_only: true` and no redirects so a sandboxed
/// game or untrusted package cannot reach loopback/private addresses.
pub(crate) fn fetch_did_document(did: &str, timeout: Duration) -> Result<Value> {
    if timeout.is_zero() {
        bail!("{did}'s DID document: no time left to fetch it");
    }
    let default = gay_core::pack_check::did_url(did).map_err(|e| anyhow!(e))?;
    let domain = &did["did:web:".len()..];
    if let Some(base) = did_web_override() {
        let url = format!("{}/{domain}/did.json", base.trim_end_matches('/'));
        crate::pkg::check_https(&url)?;
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(timeout))
            .user_agent(format!("gay-engine/{}", gay_formats::version::VERSION))
            .https_only(url.starts_with("https://"))
            .max_redirects(0)
            .http_status_as_error(false)
            .build()
            .into();
        let mut resp = agent.get(&url).call().map_err(|e| anyhow!("{did}'s DID document ({url}): {e}"))?;
        let status = resp.status().as_u16();
        let body = resp.body_mut().with_config().limit(1 << 20).read_to_vec().map_err(|e| anyhow!("{url}: {e}"))?;
        if status != 200 {
            bail!("{did}'s DID document ({url}): {status}; its owner publishes it with `gay pkg key show {domain}`");
        }
        let Json(v) = load::<Json>(&body[..]).map_err(|e| anyhow!("{url}: {e}"))?;
        return Ok(v);
    }
    let req = gay_http::Request {
        id: "did".into(),
        method: gay_http::Method::Get,
        url: default.clone(),
        body: None,
        form: false,
        headers: Vec::new(),
        secrets: Vec::new(),
        timeout,
        image: None,
        pack: None,
        release: None,
        public_only: true,
        beside: false,
        upload: None,
    };
    let ans = gay_http::send(&req, &gay_http::HttpHooks::default()).value;
    let status = ans.get("status").and_then(Value::as_u64).unwrap_or(0);
    if status == 0 {
        let err = ans.get("error").and_then(Value::as_str).unwrap_or("request failed");
        bail!("{did}'s DID document ({default}): {err}");
    }
    if status != 200 {
        bail!("{did}'s DID document ({default}): {status}; its owner publishes it with `gay pkg key show {domain}`");
    }
    match ans.get("body") {
        Some(v) if v.is_object() => Ok(v.clone()),
        _ => bail!("{default}: DID document is not a JSON object"),
    }
}
