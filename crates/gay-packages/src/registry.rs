//! Package registries for `gay pkg`: `reg:` sources, `pkg search`,
//! `pkg publish` and `pkg login` (docs/plugins.md, "Registries").
//!
//! A registry is a gay-server app (examples/server/registry) at an `https://` URL,
//! or a folder with the same layout, which `pkg publish` can write and any
//! static host can serve:
//!
//! Packages go by their full id, `<owner's domain>/<name>`
//! (`bogay.dev/trail`); names without an owner are the built-in plugins'.
//!
//! - `index/<owner>/<name>.json`: the package's versions ([`package::RegIndex`]);
//! - `files/<owner>/<name>/<version>.gay`: each version's `.gay` (an index entry's
//!   `file`, from the registry's top, or a full URL);
//! - `index.json`: every package with its newest version ([`package::Listed`]),
//!   which `pkg publish` to a folder keeps;
//! - `search?q=`: `{"packages" [{"name" "version" "description"}]}` (a
//!   static host has none and is searched by its `index.json`, a folder by
//!   its index files);
//! - `PUT packages/<owner>/<name>`: publish a signed `.gay`, with `Authorization: Bearer
//!   <token>` and the version and tree hash in `x-gay-version` and
//!   `x-gay-hash`; answers `{"ok" true ..}` or `{"error" ..}`.
//!
//! The lock keeps the registry beside each `reg:` package (`registry:`) and
//! its resolved file URL, so `pkg install` never asks the registry again.

use gay_formats::load::{load, Json, Yaml};
use gay_formats::package::{self, Published, RegIndex, Source};
use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

/// The most bytes an index or a search answer may be.
const MAX_ANSWER: u64 = 8 << 20;

/// Where a registry is.
#[derive(Debug, Clone, PartialEq)]
pub enum Reg {
    /// Its top URL, without a trailing `/`.
    Http(String),
    /// A folder on this machine (absolute).
    Folder(PathBuf),
}

impl Reg {
    /// `https://host/path` (or `http://` to this machine), or a folder.
    pub fn parse(text: &str) -> Result<Reg> {
        let t = text.trim();
        if t.is_empty() {
            bail!("an empty registry");
        }
        if t.starts_with("https://") || t.starts_with("http://") {
            crate::pkg::check_https(t)?;
            return Ok(Reg::Http(t.trim_end_matches('/').to_string()));
        }
        let p = Path::new(t.strip_prefix("path:").unwrap_or(t));
        let abs = fs::canonicalize(p).with_context(|| format!("registry {t}: no such folder"))?;
        if !abs.is_dir() {
            bail!("registry {t}: not a folder");
        }
        Ok(Reg::Folder(abs))
    }

    /// As the lock keeps it.
    pub fn text(&self) -> String {
        match self {
            Reg::Http(u) => u.clone(),
            Reg::Folder(p) => p.to_string_lossy().into_owned(),
        }
    }

    /// The keychain entry of this registry's API token.
    fn key_id(&self) -> String {
        format!("registry {}", self.text())
    }
}

/// The registry to use: `--registry`, else `GAY_REGISTRY`, else the
/// game's `plugins.yaml` `registry:`.
pub fn choose(flag: Option<&str>, game: Option<&Path>) -> Result<Reg> {
    if let Some(f) = flag {
        return Reg::parse(f);
    }
    if let Ok(e) = std::env::var("GAY_REGISTRY")
        && !e.trim().is_empty()
    {
        return Reg::parse(&e);
    }
    if let Some(g) = game {
        let p = g.join("plugins.yaml");
        match fs::read_to_string(&p) {
            Ok(text) => {
                let Yaml(v) = load::<Yaml>(&text).map_err(|e| anyhow!("{}: {e}", p.display()))?;
                if let Some(r) = v.get("registry").and_then(Value::as_str) {
                    // A folder there is from the game's folder.
                    let here = if r.contains("://") || Path::new(r).is_absolute() { PathBuf::from(r) } else { g.join(r) };
                    return Reg::parse(&here.to_string_lossy());
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).with_context(|| format!("reading {}", p.display())),
        }
    }
    bail!("which registry? give --registry URL, set GAY_REGISTRY, or write registry: URL in the game's plugins.yaml")
}

/// A GET's status and body (at most [`MAX_ANSWER`] bytes).
fn get(url: &str) -> Result<(u16, Vec<u8>)> {
    let mut r = crate::pkg::agent(url, 300, false)?.get(url).call().map_err(|e| anyhow!("{url}: {e}"))?;
    let status = r.status().as_u16();
    let body = r.body_mut().with_config().limit(MAX_ANSWER).read_to_vec().map_err(|e| anyhow!("{url}: {e}"))?;
    Ok((status, body))
}

/// The `error` of a registry's JSON answer, or the start of its body.
fn why(body: &[u8]) -> String {
    match load::<Json>(body) {
        Ok(Json(v)) if v.get("error").is_some_and(Value::is_string) => v["error"].as_str().unwrap_or_default().to_string(),
        _ => String::from_utf8_lossy(&body[..body.len().min(200)]).trim().to_string(),
    }
}

/// A package's index in the registry, by its full id (`bogay.dev/trail`).
pub fn index(reg: &Reg, name: &str) -> Result<RegIndex> {
    package::parse_id(name).map_err(|e| anyhow!("{e}"))?;
    let (body, at) = match reg {
        Reg::Http(base) => {
            let url = format!("{base}/index/{name}.json");
            let (status, body) = get(&url)?;
            match status {
                200 => (body, url),
                404 => bail!("{name}: no such package in the registry {base}"),
                s => bail!("{url}: {s} {}", why(&body)),
            }
        }
        Reg::Folder(dir) => {
            let p = dir.join("index").join(format!("{name}.json"));
            match fs::read(&p) {
                Ok(b) => (b, p.display().to_string()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => bail!("{name}: no such package in the registry {}", dir.display()),
                Err(e) => return Err(e).with_context(|| format!("reading {}", p.display())),
            }
        }
    };
    let Json(v) = load::<Json>(&body).map_err(|e| anyhow!("{at}: {e}"))?;
    let i = package::reg_index_from(&v).map_err(|e| anyhow!("{at}: {e}"))?;
    if i.name != name {
        bail!("{at}: the index is for {}, not {name}", i.name);
    }
    Ok(i)
}

/// Where a version's `.gay` is, as a source `pkg` fetches.
pub fn file_source(reg: &Reg, p: &Published) -> Result<Source> {
    if p.file.starts_with("https://") || p.file.starts_with("http://") {
        crate::pkg::check_https(&p.file)?;
        return Ok(Source::Archive { url: p.file.clone() });
    }
    let rel = p.file.trim_start_matches('/');
    if !gay_formats::load_archive::safe_path(rel) {
        bail!("the registry names the file {:?}, outside it", p.file);
    }
    Ok(match reg {
        Reg::Http(base) => Source::Archive { url: format!("{base}/{rel}") },
        Reg::Folder(dir) => Source::Path { path: dir.join(rel).to_string_lossy().into_owned() },
    })
}

/// Percent-encode a query value.
fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

/// `pkg search`: packages whose name or description has `q`, each with its
/// newest version. A registry without a search of its own (a static host)
/// is searched by its `index.json`.
pub fn search(reg: &Reg, q: &str) -> Result<Vec<(String, String, String)>> {
    let list = match reg {
        Reg::Http(base) => {
            let url = format!("{base}/search?q={}", encode(q));
            let (status, body) = get(&url)?;
            if status == 200 {
                let Json(v) = load::<Json>(&body).map_err(|e| anyhow!("{url}: {e}"))?;
                let text = |p: &Value, k: &str| p.get(k).and_then(Value::as_str).unwrap_or("").to_string();
                return Ok(v.get("packages").and_then(Value::as_array).into_iter().flatten().map(|p| (text(p, "name"), text(p, "version"), text(p, "description"))).collect());
            }
            let at = format!("{base}/{LIST}");
            match get(&at)? {
                (200, list) if status == 404 => {
                    let Json(v) = load::<Json>(&list).map_err(|e| anyhow!("{at}: {e}"))?;
                    package::reg_list_from(&v).map_err(|e| anyhow!("{at}: {e}"))?
                }
                _ => bail!("{url}: {status} {}", why(&body)),
            }
        }
        Reg::Folder(dir) => listed(dir)?,
    };
    let q = q.to_lowercase();
    Ok(list.into_iter().filter(|p| p.name.to_lowercase().contains(&q) || p.description.to_lowercase().contains(&q)).map(|p| (p.name, p.version.to_string(), p.description)).collect())
}

/// The list of a registry's packages, from its top.
const LIST: &str = "index.json";

/// The packages of a folder registry, from its `index/<owner>/<name>.json`
/// files, by id.
fn listed(dir: &Path) -> Result<Vec<package::Listed>> {
    let mut ids: Vec<String> = Vec::new();
    for owner in fs::read_dir(dir.join("index")).into_iter().flatten().flatten() {
        let o = owner.file_name().to_string_lossy().into_owned();
        for f in fs::read_dir(owner.path()).into_iter().flatten().flatten() {
            if let Some(n) = f.file_name().to_str().and_then(|n| n.strip_suffix(".json")) {
                ids.push(format!("{o}/{n}"));
            }
        }
    }
    ids.sort();
    let reg = Reg::Folder(dir.to_path_buf());
    let all = ids.iter().map(|id| Ok(index(&reg, id)?.listed())).collect::<Result<Vec<_>>>()?;
    Ok(all.into_iter().flatten().collect())
}

/// `pkg index`: write a folder registry's `index.json` from its index files.
/// `publish` and `yank` do it too; this is for after a merge of two
/// branches that both published. How many packages it lists.
pub fn write_list(dir: &Path) -> Result<usize> {
    let list = listed(dir)?;
    let p = dir.join(LIST);
    fs::write(&p, serde_json::to_string_pretty(&package::reg_list_json(&list))? + "\n").with_context(|| format!("writing {}", p.display()))?;
    Ok(list.len())
}

/// `gay pkg index <folder>`.
pub fn index_cmd(args: &[String]) -> Result<()> {
    let [dir] = args else { bail!("pkg index: give the registry's folder") };
    let Reg::Folder(dir) = Reg::parse(dir)? else { bail!("{dir}: only a folder registry's {LIST} is written here") };
    if !dir.join("index").is_dir() {
        bail!("{}: not a registry (no index/ folder)", dir.display());
    }
    println!("{}: {} packages", dir.join(LIST).display(), write_list(&dir)?);
    Ok(())
}

/// `gay pkg search <words>` in `reg`, printed.
pub fn search_cmd(words: &[String], reg: &Reg) -> Result<()> {
    let found = search(reg, &words.join(" "))?;
    if found.is_empty() {
        println!("nothing found in {}", reg.text());
    }
    let w = found.iter().map(|(n, v, _)| n.len() + v.len() + 1).max().unwrap_or(0);
    for (n, v, d) in found {
        println!("{:w$}  {d}", format!("{n} {v}"));
    }
    Ok(())
}

/// A packed `.gay` ready to publish.
pub struct Packed {
    /// Its full id, `<owner>/<name>`.
    pub name: String,
    pub version: String,
    pub hash: String,
    pub bytes: Vec<u8>,
    pub requires: Vec<(String, Option<String>)>,
    pub engine: Option<String>,
    pub description: Option<String>,
    pub opens: Vec<String>,
}

/// The token to publish with: `GAY_REGISTRY_TOKEN`, else the one `pkg
/// login` kept in the OS keychain.
pub fn token(reg: &Reg) -> Result<String> {
    if let Ok(t) = std::env::var("GAY_REGISTRY_TOKEN")
        && !t.trim().is_empty()
    {
        return Ok(t.trim().to_string());
    }
    let keys = gay_desktop::secrets::os_keys().map_err(|e| anyhow!("no API token: set GAY_REGISTRY_TOKEN (the OS keychain can't be reached: {e})"))?;
    match keys.get(&reg.key_id()) {
        Ok(Some(t)) => Ok(t),
        Ok(None) => bail!("no API token for {}: run `gay pkg login {}` (or set GAY_REGISTRY_TOKEN)", reg.text(), reg.text()),
        Err(e) => bail!("the OS keychain: {e} (or set GAY_REGISTRY_TOKEN)"),
    }
}

/// The token the editor's `{"op" "upload"}` (src/pkg/pack.rs) sends to `reg`, a
/// server an editor plugin names: the one `gay pkg login <reg>` kept.
/// `GAY_REGISTRY_TOKEN` is used only when `GAY_REGISTRY` names this same
/// server, so a plugin can't send that token anywhere else.
pub fn upload_token(reg: &Reg) -> Result<String> {
    if let (Ok(t), Ok(r)) = (std::env::var("GAY_REGISTRY_TOKEN"), std::env::var("GAY_REGISTRY"))
        && !t.trim().is_empty()
        && Reg::parse(r.trim()).is_ok_and(|r| r.text() == reg.text())
    {
        return Ok(t.trim().to_string());
    }
    let keys = gay_desktop::secrets::os_keys().map_err(|e| anyhow!("no API token for {}: the OS keychain can't be reached ({e}); set GAY_REGISTRY to it and GAY_REGISTRY_TOKEN", reg.text()))?;
    match keys.get(&reg.key_id()) {
        Ok(Some(t)) => Ok(t),
        Ok(None) => bail!("no API token for {}: run `gay pkg login {}` (or set GAY_REGISTRY to it and GAY_REGISTRY_TOKEN)", reg.text(), reg.text()),
        Err(e) => bail!("the OS keychain: {e}"),
    }
}

/// `pkg login`: keep the registry's API token in the OS keychain.
pub fn login(reg: &Reg, token: &str) -> Result<()> {
    if let Reg::Folder(d) = reg {
        bail!("{}: a folder registry needs no token", d.display());
    }
    let t = token.trim();
    if t.is_empty() || t.contains(char::is_whitespace) {
        bail!("give the registry's API token on standard input (one line)");
    }
    let keys = gay_desktop::secrets::os_keys().map_err(|e| anyhow!("the OS keychain can't be reached: {e}; set GAY_REGISTRY_TOKEN instead"))?;
    keys.set(&reg.key_id(), t).map_err(|e| anyhow!("the OS keychain: {e}"))?;
    Ok(())
}

/// POST `bytes` to `url` with `token` as `Authorization: Bearer`: the
/// status and the body, as JSON when it is, else as text (the editor's
/// `{"fs" "pkg" "op" "upload"}`, src/pkg/pack.rs).
pub fn upload(url: &str, token: &str, bytes: &[u8]) -> Result<(u16, Value)> {
    let mut r = crate::pkg::agent(url, 300, false)?
        .post(url)
        .header("authorization", &format!("Bearer {token}"))
        .header("content-type", "application/octet-stream")
        .send(bytes)
        .map_err(|e| anyhow!("{url}: {e}"))?;
    let status = r.status().as_u16();
    let body = r.body_mut().with_config().limit(MAX_ANSWER).read_to_vec().map_err(|e| anyhow!("{url}: {e}"))?;
    let body = match load::<Json>(&body[..]) {
        Ok(Json(v)) => v,
        Err(_) => Value::String(String::from_utf8_lossy(&body[..body.len().min(2000)]).into_owned()),
    };
    Ok((status, body))
}

/// `pkg publish`: send a packed package. A folder registry gets the file
/// and its index entry written; a version already there is refused either
/// way. `token` is for an https registry ([`token`]). What the registry
/// answered, for people.
pub fn publish(reg: &Reg, p: &Packed, token: Option<&str>) -> Result<String> {
    match reg {
        Reg::Http(base) => {
            let tok = token.ok_or_else(|| anyhow!("publishing to {base} needs an API token"))?;
            let url = format!("{base}/packages/{}", p.name);
            let mut r = crate::pkg::agent(&url, 300, false)?
                .put(&url)
                .header("authorization", &format!("Bearer {tok}"))
                .header("content-type", "application/octet-stream")
                .header("x-gay-version", &p.version)
                .header("x-gay-hash", &p.hash)
                .send(&p.bytes[..])
                .map_err(|e| anyhow!("{url}: {e}"))?;
            let status = r.status().as_u16();
            let body = r.body_mut().with_config().limit(MAX_ANSWER).read_to_vec().map_err(|e| anyhow!("{url}: {e}"))?;
            if !(200..300).contains(&status) {
                bail!("the registry refused {} {}: {status} {}", p.name, p.version, why(&body));
            }
            Ok(format!("published {} {} to {base}", p.name, p.version))
        }
        Reg::Folder(dir) => {
            let file = format!("files/{}/{}.gay", p.name, p.version);
            let ip = dir.join("index").join(format!("{}.json", p.name));
            fs::create_dir_all(ip.parent().unwrap_or(dir))?;
            let mut v = if ip.exists() {
                let i = index(reg, &p.name)?;
                if i.versions.iter().any(|x| x.version.to_string() == p.version) {
                    bail!("{} {} is in the registry already: publish a new version", p.name, p.version);
                }
                let Json(v) = load::<Json>(&fs::read(&ip)?).map_err(|e| anyhow!("{}: {e}", ip.display()))?;
                v
            } else {
                json!({"name": p.name, "versions": []})
            };
            if let Some(d) = &p.description {
                v["description"] = json!(d);
            }
            let requires: Vec<Value> = p.requires.iter().map(|(n, ver)| match ver {
                Some(ver) => json!({"name": n, "version": ver}),
                None => json!(n),
            }).collect();
            let mut entry = json!({"version": p.version, "file": file, "hash": p.hash, "requires": requires});
            if let Some(e) = &p.engine {
                entry["engine"] = json!(e);
            }
            if !p.opens.is_empty() {
                entry["opens"] = json!(p.opens);
            }
            v["versions"].as_array_mut().ok_or_else(|| anyhow!("{}: no versions list", ip.display()))?.push(entry);
            let out = dir.join(&file);
            fs::create_dir_all(out.parent().unwrap_or(dir)).with_context(|| format!("making {}", out.display()))?;
            fs::write(&out, &p.bytes).with_context(|| format!("writing {}", out.display()))?;
            fs::write(&ip, serde_json::to_string_pretty(&v)? + "\n").with_context(|| format!("writing {}", ip.display()))?;
            write_list(dir)?;
            Ok(format!("published {} {} to {}", p.name, p.version, dir.display()))
        }
    }
}

/// `pkg yank`: take a version back (`yanked` false: put it back). An
/// https registry gets the owner's signature (`signed`: the token and
/// the body, [`crate::pkg`]'s `yank_signature`); a folder registry's index
/// is written. What happened, for people.
pub fn yank(reg: &Reg, id: &str, version: &str, yanked: bool, signed: Option<(String, Value)>) -> Result<String> {
    let what = if yanked { "yanked" } else { "put back" };
    match reg {
        Reg::Http(base) => {
            let (tok, body) = signed.ok_or_else(|| anyhow!("yanking at {base} needs an API token and the owner's signature"))?;
            let url = format!("{base}/packages/{id}/{version}/yank");
            let mut r = crate::pkg::agent(&url, 300, false)?
                .post(&url)
                .header("authorization", &format!("Bearer {tok}"))
                .header("content-type", "application/json")
                .send(body.to_string().as_bytes())
                .map_err(|e| anyhow!("{url}: {e}"))?;
            let status = r.status().as_u16();
            let answer = r.body_mut().with_config().limit(MAX_ANSWER).read_to_vec().map_err(|e| anyhow!("{url}: {e}"))?;
            if !(200..300).contains(&status) {
                bail!("the registry refused to yank {id} {version}: {status} {}", why(&answer));
            }
            Ok(format!("{what} {id} {version} at {base}"))
        }
        Reg::Folder(dir) => {
            index(reg, id)?;
            let ip = dir.join("index").join(format!("{id}.json"));
            let Json(mut v) = load::<Json>(&fs::read(&ip)?).map_err(|e| anyhow!("{}: {e}", ip.display()))?;
            let entry = v["versions"].as_array_mut().and_then(|vs| vs.iter_mut().find(|e| e["version"] == version)).ok_or_else(|| anyhow!("{id} has no version {version} in {}", dir.display()))?;
            entry["yanked"] = json!(yanked);
            fs::write(&ip, serde_json::to_string_pretty(&v)? + "\n").with_context(|| format!("writing {}", ip.display()))?;
            write_list(dir)?;
            Ok(format!("{what} {id} {version} in {}", dir.display()))
        }
    }
}
