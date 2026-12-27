//! Creations, a native plugin: what a player made (a blueprint, a level, a pattern) as one `.gay`
//! file to share, and such a file opened again.
//!
//! ```yaml
//! made =: creation-pack({"game" GAME "kind" "works" "version" 1 "type" "json" "data" text})
//! got =: creation-open(answer.bytes {"games" [GAME] "kinds" {"works" 1}})   # an fs read "as" "bytes"
//! ```
//!
//! The file may come from anyone: it is read in crates/gay-formats/src/creation.rs, with a fuzz case.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use gay_formats::creation::{self, About, Code, Creation, Credit, DataType, Refused, Source};
use gay_plugin::{NativeFunction, NativePlugin};
use gay_ys::eval::{R, err};
use gay_ys::map::Map;
use gay_ys::value::{Value, pr_str};

/// The plugin, as `gay_ys_host::plugins` lists it.
pub struct CreationPlugin;

static FUNCTIONS: &[NativeFunction] = &[
    NativeFunction {
        name: "creation-pack",
        args: "work",
        min_args: 1,
        doc: "What a player made as a .gay file: {\"ok\" true \"bytes\" base64 \"size\" n \"content\" hash \"file\" hash}, or {\"ok\" false \"code\" c \"why\" text} when a text is too long (\"text\") or the data is (\"too-big\"). work has \"game\" (its package id), \"kind\", \"version\", \"type\" (\"json\", \"yaml\" or \"txt\") and \"data\" (text), and may have \"title\", \"about\", \"author\", \"license\" (an SPDX id) and \"from\" (creation-from).",
        f: pack,
    },
    NativeFunction {
        name: "creation-open",
        args: "bytes accepts",
        min_args: 2,
        doc: "Reads a creation's .gay, given as base64 (as an fs read's \"bytes\"): {\"ok\" true} with creation-pack's keys, \"content\", \"file\" and \"size\", or {\"ok\" false \"code\" c \"why\" text}. accepts says what the game takes: {\"games\" [ids] \"kinds\" {kind newest-version}}.",
        f: open,
    },
    NativeFunction {
        name: "creation-from",
        args: "opened",
        min_args: 1,
        doc: "The \"from\" for creation-pack of a work made out of others: a list of what creation-open gave, the main one first.",
        f: from,
    },
];

impl NativePlugin for CreationPlugin {
    fn name(&self) -> &'static str {
        "creation"
    }

    fn description(&self) -> &'static str {
        "Players' creations: a blueprint or a level as a .gay file to share, and one opened again (creation-pack, creation-open, creation-from)."
    }

    fn version(&self) -> Option<&'static str> {
        Some(env!("CARGO_PKG_VERSION"))
    }

    fn license(&self) -> Option<&'static str> {
        Some(env!("CARGO_PKG_LICENSE"))
    }

    fn functions(&self) -> &'static [NativeFunction] {
        FUNCTIONS
    }
}

fn map_arg<'a>(f: &str, what: &str, v: &'a Value) -> R<&'a Map> {
    match v {
        Value::Map(m) => Ok(m),
        other => err(format!("{f}: {what} should be a map, got {}", other.type_name())),
    }
}

fn list_arg<'a>(f: &str, what: &str, v: &'a Value) -> R<Vec<&'a Value>> {
    match v {
        Value::Vec(v) => Ok(v.iter().collect()),
        other => err(format!("{f}: {what} should be a vector, got {}", other.type_name())),
    }
}

fn get<'a>(m: &'a Map, key: &str) -> Option<&'a Value> {
    m.get(&Value::str(key)).filter(|v| !matches!(v, Value::Nil))
}

fn text(f: &str, m: &Map, key: &str) -> R<Option<String>> {
    match get(m, key) {
        None => Ok(None),
        Some(Value::Str(s)) => Ok(Some(s.to_string()).filter(|s| !s.is_empty())),
        Some(other) => err(format!("{f}: {key:?} should be text, got {}", other.type_name())),
    }
}

fn need(f: &str, m: &Map, key: &str) -> R<String> {
    text(f, m, key)?.map_or_else(|| err(format!("{f}: {key:?} is missing")), Ok)
}

fn version_arg(f: &str, what: &str, v: Option<&Value>) -> R<u32> {
    match v {
        Some(Value::Int(n)) if (1..=i64::from(creation::MAX_VERSION)).contains(n) => Ok(*n as u32),
        other => err(format!("{f}: {what} should be a whole number from 1 to {}, got {}", creation::MAX_VERSION, other.map_or("nothing".into(), pr_str))),
    }
}

fn credit(f: &str, m: &Map) -> R<Credit> {
    Ok(Credit { title: text(f, m, "title")?, author: text(f, m, "author")?, license: text(f, m, "license")? })
}

fn sources(f: &str, m: &Map) -> R<Vec<Source>> {
    let Some(v) = get(m, "from") else { return Ok(Vec::new()) };
    list_arg(f, "\"from\"", v)?.into_iter().map(|v| source(f, map_arg(f, "each of \"from\"", v)?, "hash")).collect()
}

fn source(f: &str, m: &Map, hash: &str) -> R<Source> {
    let h = need(f, m, hash)?;
    if !creation::is_hash(&h) {
        return err(format!("{f}: {hash:?} should be a content hash, sha256-..., got {h:?}"));
    }
    Ok(Source { hash: h, credit: credit(f, m)? })
}

/// What creation-pack reads, and what creation-open adds to it: an opened work can be packed again.
const KEYS: [&str; 14] = ["game", "kind", "version", "type", "data", "title", "about", "author", "license", "from", "ok", "size", "content", "file"];

fn pack(a: &[Value]) -> R<Value> {
    const F: &str = "creation-pack";
    let m = map_arg(F, "the work", &a[0])?;
    for (k, _) in m.iter() {
        if !matches!(k, Value::Str(s) if KEYS.contains(&s.as_ref())) {
            return err(format!("{F}: a work has no {}: it has {}", pr_str(k), KEYS[..10].join(", ")));
        }
    }
    let (game, kind) = (need(F, m, "game")?, need(F, m, "kind")?);
    creation::check_game(&game).or_else(|e| err(format!("{F}: {e}")))?;
    creation::check_kind(&kind).or_else(|e| err(format!("{F}: {e}")))?;
    let version = version_arg(F, "\"version\"", get(m, "version"))?;
    let t = need(F, m, "type")?;
    let Some(data_type) = DataType::from_name(&t) else { return err(format!("{F}: \"type\" is \"json\", \"yaml\" or \"txt\", got {t:?}")) };
    let data = match get(m, "data") {
        Some(Value::Str(s)) => s.to_string(),
        _ => return err(format!("{F}: \"data\" should be text (json/dump gives a value's)")),
    };
    let about = About { game, kind, version, credit: credit(F, m)?, about: text(F, m, "about")?, from: sources(F, m)? };
    Ok(match creation::pack(&about, data_type, &data, &Vec::new()) {
        // What breaks the rules here is a text that the player gave.
        Err(e) => no(if e.code == Code::NotCreation { "text" } else { e.code.name() }, &e.why),
        Ok((bytes, c)) => answer(vec![
            ("bytes", Value::str(&STANDARD.encode(&bytes))),
            ("size", Value::Int(bytes.len() as i64)),
            ("content", Value::str(&c.content)),
            ("file", Value::str(&c.file)),
        ]),
    })
}

fn open(a: &[Value]) -> R<Value> {
    const F: &str = "creation-open";
    let accepts = map_arg(F, "what the game accepts", &a[1])?;
    let nil = Value::Nil;
    let mut games = Vec::new();
    for g in list_arg(F, "\"games\"", get(accepts, "games").unwrap_or(&nil))? {
        match g {
            Value::Str(s) => games.push(s.as_ref()),
            other => return err(format!("{F}: \"games\" should list package ids, got {}", pr_str(other))),
        }
    }
    let kinds = map_arg(F, "\"kinds\"", get(accepts, "kinds").unwrap_or(&nil))?;
    let bytes = match &a[0] {
        // Read no further than a file may be long.
        Value::Str(s) if s.len() / 4 * 3 > creation::MAX_FILE + 3 => return Ok(no("too-big", &format!("the file is over {} bytes", creation::MAX_FILE))),
        Value::Str(s) => match STANDARD.decode(s.as_bytes()) {
            Ok(b) => b,
            Err(_) => return err(format!("{F}: the text isn't base64")),
        },
        other => return err(format!("{F}: the file should be base64 text, got {}", other.type_name())),
    };
    let c = match creation::check(&bytes) {
        Ok(c) => c,
        Err(e) => return Ok(refused(&e)),
    };
    let what = &c.about;
    if !games.contains(&what.game.as_str()) {
        return Ok(with(no("game", "it is another game's"), "game", Value::str(&what.game)));
    }
    let Some(newest) = get(kinds, &what.kind) else { return Ok(with(no("kind", "the game takes no such kind"), "kind", Value::str(&what.kind))) };
    let newest = version_arg(F, "a kind's newest version", Some(newest))?;
    if what.version > newest {
        return Ok(no("newer", &format!("its content is version {}, the game reads up to {newest}", what.version)));
    }
    if let Some((p, _)) = c.assets.first() {
        return Ok(no("files", &format!("it brings files ({p}), which the game doesn't take")));
    }
    Ok(opened(&c, bytes.len()))
}

fn opened(c: &Creation, size: usize) -> Value {
    let a = &c.about;
    let mut out = vec![
        ("game", Value::str(&a.game)),
        ("kind", Value::str(&a.kind)),
        ("version", Value::Int(i64::from(a.version))),
        ("type", Value::str(c.data_type.name())),
        ("data", Value::str(&c.data)),
        ("size", Value::Int(size as i64)),
        ("content", Value::str(&c.content)),
        ("file", Value::str(&c.file)),
        ("from", from_value(&a.from)),
    ];
    if let Some(t) = a.about.as_deref().map(creation::shown).filter(|t| !t.is_empty()) {
        out.push(("about", Value::str(&t)));
    }
    out.extend(credit_values(&a.credit));
    answer(out)
}

fn credit_values(c: &Credit) -> Vec<(&'static str, Value)> {
    [("title", &c.title), ("author", &c.author), ("license", &c.license)]
        .into_iter()
        .filter_map(|(k, v)| Some((k, creation::shown(v.as_deref()?))))
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, v)| (k, Value::str(&v)))
        .collect()
}

fn from_value(from: &[Source]) -> Value {
    let one = |s: &Source| to_map(std::iter::once(("hash", Value::str(&s.hash))).chain(credit_values(&s.credit)));
    Value::vec(from.iter().map(one).collect())
}

fn from(a: &[Value]) -> R<Value> {
    const F: &str = "creation-from";
    let mut works = Vec::new();
    for v in list_arg(F, "the works", &a[0])? {
        let m = map_arg(F, "each work", v)?;
        works.push((source(F, m, "content")?, sources(F, m)?));
    }
    Ok(from_value(&creation::from_sources(&works)))
}

fn to_map(pairs: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    let mut m = Map::new();
    for (k, v) in pairs {
        m.insert(Value::str(k), v);
    }
    Value::map(m)
}

fn answer(pairs: Vec<(&'static str, Value)>) -> Value {
    to_map(std::iter::once(("ok", Value::Bool(true))).chain(pairs))
}

fn no(code: &str, why: &str) -> Value {
    to_map([("ok", Value::Bool(false)), ("code", Value::str(code)), ("why", Value::str(why))])
}

fn with(v: Value, key: &'static str, to: Value) -> Value {
    let Value::Map(m) = &v else { return v };
    let mut m = Map::clone(m);
    m.insert(Value::str(key), to);
    Value::map(m)
}

fn refused(e: &Refused) -> Value {
    no(e.code.name(), &e.why)
}
