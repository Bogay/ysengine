//! What a native plugin, a Rust crate compiled into the server, adds to the
//! asks: kinds of its own and signers for a fetch's headers. Each says where
//! it takes a secret, so the server fills the handle in on the way and scrubs
//! the answer on the way back, as it does for its own asks. An app's YS never
//! holds a secret's value, with a plugin or without (docs/server.md,
//! "Secrets").
//!
//! ```ignore
//! static SIGV4: Extension = Extension {
//!     name: "aws",
//!     asks: &[AskKind { kind: "aws-presign", keys: &[&["secret"]], run: presign }],
//!     signers: &[("aws-sigv4", sigv4)],
//! };
//! gay_server_core::extend::register(&SIGV4)?;   // before the server starts
//! ```

use crate::secrets::Signer;
use serde_json::Value;
use std::sync::RwLock;

/// One plugin's additions.
pub struct Extension {
    /// The plugin's name, for messages.
    pub name: &'static str,
    pub asks: &'static [AskKind],
    /// Signers by the name an app writes: `{"authorization" {name arg}}`.
    pub signers: &'static [(&'static str, Signer)],
}

/// A kind of ask: `{kind body}`.
pub struct AskKind {
    pub kind: &'static str,
    /// Where its body takes a secret, each a path of keys (`&["store",
    /// "secret"]`). A handle there is the secret's value by the time `run`
    /// sees the body; a handle anywhere else stays the text it is. Name a
    /// place only when the answer is made from the secret (a signature, a
    /// MAC) and never holds it: the scrubber would take an echoed value out,
    /// but only in the forms it knows.
    pub keys: &'static [&'static [&'static str]],
    /// Answer the ask from its body, at once: no network, no waiting. `now_ms`
    /// is the request's time. An answer `{"ok" false "error" ..}` is a failure.
    pub run: fn(body: &Value, now_ms: u64) -> Value,
}

static ALL: RwLock<Vec<&'static Extension>> = RwLock::new(Vec::new());

fn all() -> Vec<&'static Extension> {
    ALL.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Add a plugin's asks and signers, before the server starts. An ask kind
/// or a signer that is already there (the server's own, or another
/// plugin's) is an error: the first one stays.
pub fn register(x: &'static Extension) -> Result<(), String> {
    let mut all = ALL.write().unwrap_or_else(|e| e.into_inner());
    if all.iter().any(|y| std::ptr::eq(*y, x)) {
        return Ok(());
    }
    for a in x.asks {
        let taken = crate::asks::KINDS.contains(&a.kind) || all.iter().any(|y| y.asks.iter().any(|b| b.kind == a.kind));
        if taken || a.kind.is_empty() {
            return Err(format!("plugin {}: the ask {:?} is taken", x.name, a.kind));
        }
    }
    for (n, _) in x.signers {
        let taken = *n == "secret" || crate::secrets::SIGNERS.iter().any(|(m, _)| m == n) || all.iter().any(|y| y.signers.iter().any(|(m, _)| m == n));
        if taken || n.is_empty() {
            return Err(format!("plugin {}: the signer {n:?} is taken", x.name));
        }
    }
    all.push(x);
    Ok(())
}

/// A registered kind's key places.
pub fn keys(kind: &str) -> Option<&'static [&'static [&'static str]]> {
    all().iter().flat_map(|x| x.asks).find(|a| a.kind == kind).map(|a| a.keys)
}

/// The names of the registered kinds.
pub fn kinds() -> Vec<&'static str> {
    all().iter().flat_map(|x| x.asks).map(|a| a.kind).collect()
}

/// Do a registered ask (its keys already filled); None when no plugin has
/// the kind.
pub fn perform(effect: &Value, now_ms: u64) -> Option<Value> {
    let (kind, body) = effect.as_object()?.iter().next()?;
    let run = all().iter().flat_map(|x| x.asks).find(|a| a.kind == kind)?.run;
    Some(run(body, now_ms))
}

/// Every signer: the server's own, then the plugins'.
pub fn signers() -> Vec<(&'static str, Signer)> {
    crate::secrets::SIGNERS.iter().copied().chain(all().iter().flat_map(|x| x.signers).copied()).collect()
}
