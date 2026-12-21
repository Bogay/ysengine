//! `gay token`: signing keys and login tokens for a relay with accounts
//! (docs/multiplayer.md, "Player accounts"; crates/gay-formats/src/auth.rs).

use gay_formats::auth::{self, Account};
use crate::net::now_secs;
use anyhow::{bail, Context, Result};
use std::collections::HashMap;

/// A key list given on the command line: the text itself, or a file that
/// holds it.
pub fn read_keys(arg: &str) -> Result<String> {
    if !arg.contains(':') || std::path::Path::new(arg).is_file() {
        return std::fs::read_to_string(arg).with_context(|| format!("reading the key file {arg}"));
    }
    Ok(arg.to_string())
}

const TOKEN_USAGE: &str = "usage:
  gay token keygen [--hs256]
  gay token new --id ID [--name NAME] [--hours N] [--key KEY|FILE] [--issuer ISS] [--audience AUD]
  gay token check TOKEN [--key KEY|FILE] [--issuer ISS] [--audience AUD]
(--key defaults to GAY_JWT_KEY)";

/// `gay token`: make signing keys and login tokens, for testing a
/// relay with accounts (examples/server/relay's JWT_KEY) or a login service (see crates/gay-formats/src/auth.rs). A login
/// service would do the same as `new` once a player has signed in.
pub fn token(args: impl Iterator<Item = String>) -> Result<()> {
    let mut it = args;
    let cmd = it.next().context(TOKEN_USAGE)?;
    let mut opt: HashMap<String, String> = HashMap::new();
    let mut hs256 = false;
    let mut positional = vec![];
    while let Some(a) = it.next() {
        match a.as_str() {
            "--hs256" => hs256 = true,
            "--key" | "--id" | "--name" | "--hours" | "--issuer" | "--audience" => {
                let v = it.next().with_context(|| format!("{a} needs a value\n{TOKEN_USAGE}"))?;
                opt.insert(a[2..].to_string(), v);
            }
            other if !other.starts_with("--") => positional.push(other.to_string()),
            other => bail!("unknown argument {other}\n{TOKEN_USAGE}"),
        }
    }
    let key = || -> Result<String> {
        let k = opt.get("key").cloned().or_else(|| std::env::var("GAY_JWT_KEY").ok().filter(|k| !k.is_empty()));
        read_keys(&k.context("give the signing key with --key KEY|FILE or GAY_JWT_KEY (gay token keygen makes one)")?)
    };
    match cmd.as_str() {
        "keygen" => {
            let mut bytes = [0u8; 32];
            getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("no randomness: {e}"))?;
            use base64::Engine;
            let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes);
            let secret = if hs256 { format!("hs256:{b64}") } else { format!("ed25519-secret:{b64}") };
            let public = auth::Key::parse(&secret)?.public_text();
            println!("# Signs login tokens (gay token new --key, or a login service). Keep it secret.");
            println!("{secret}");
            if hs256 {
                println!("# An hs256 secret also checks tokens: the relay needs this same text as its JWT_KEY.");
            } else {
                println!("# Checks login tokens: give this to the relay (its JWT_KEY).");
                println!("{public}");
            }
        }
        "new" => {
            let keys = auth::parse_keys(&key()?)?;
            let id = opt.get("id").context("give the account id with --id (unique per player, such as test:ann)")?;
            let name = opt.get("name").cloned().unwrap_or_else(|| id.clone());
            let hours: f64 = opt.get("hours").map_or(Ok(24.0), |h| h.parse())?;
            let account = Account { id: id.clone(), name: auth::clean_name(&name) };
            let claims = auth::claims(
                &account,
                now_secs(),
                (hours * 3600.0) as u64,
                opt.get("issuer").map(String::as_str),
                opt.get("audience").map(String::as_str),
            );
            println!("{}", auth::issue(&keys[0], &claims)?);
        }
        "check" => {
            let token = positional.first().context(TOKEN_USAGE)?;
            let v = auth::Verifier::new(&key()?, opt.get("issuer").cloned(), opt.get("audience").cloned())?;
            let a = v.verify(token, now_secs())?;
            println!("ok: account {:?}, name {:?}", a.id, a.name);
        }
        other => bail!("unknown token command {other}\n{TOKEN_USAGE}"),
    }
    Ok(())
}
