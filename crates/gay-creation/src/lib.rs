//! Creations, a native plugin: what a player made (a blueprint, a level, a pattern) as one `.gay`
//! file to share, and such a file opened again.
//!
//! ```yaml
//! made =: creation/pack({"game" GAME "kind" "works" "version" 1 "type" "json" "data" text})
//! got =: creation/open(answer.bytes {"games" [GAME] "kinds" {"works" 1}})   # an fs read "as" "bytes"
//! ```
//!
//! The file may come from anyone: it is read in crates/gay-formats/src/creation.rs, with a fuzz case.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use gay_formats::creation::{self, About, Code, Creation, Credit, DataType, Refused, Source};
use gay_formats::package::Files;
use gay_plugin::{NativeFunction, NativePlugin};
use gay_ys::eval::{R, err};
use gay_ys::map::Map;
use gay_ys::value::{Value, pr_str};

/// The plugin, as `gay_ys_host::plugins` lists it.
pub struct CreationPlugin;

static FUNCTIONS: &[NativeFunction] = &[
    NativeFunction {
        name: "creation/pack",
        args: "work",
        min_args: 1,
        doc: "What a player made as a .gay file: {\"ok\" true \"bytes\" base64 \"size\" n \"content\" hash \"file\" hash}, or {\"ok\" false \"code\" c \"why\" text} when a text is too long (\"text\") or the data or the pictures are (\"too-big\"). work has \"game\" (its package id), \"kind\", \"version\", \"type\" (\"json\", \"yaml\" or \"txt\") and \"data\" (text), and may have \"title\", \"about\", \"author\", \"license\" (an SPDX id), \"from\" (creation/from) and \"pictures\" ({name {\"bytes\" base64}}, each as fs-open-picture gives it).",
        f: pack,
    },
    NativeFunction {
        name: "creation/open",
        args: "bytes accepts",
        min_args: 2,
        doc: "Reads a creation's .gay, given as base64 (as an fs read's \"bytes\"): {\"ok\" true} with creation/pack's keys, \"content\", \"file\" and \"size\", or {\"ok\" false \"code\" c \"why\" text}. accepts says what the game takes: {\"games\" [ids] \"kinds\" {kind newest-version}}; a kind that takes pictures has {\"version\" v \"pictures\" most \"side\" longest} instead of the version.",
        f: open,
    },
    NativeFunction {
        name: "creation/from",
        args: "opened",
        min_args: 1,
        doc: "The \"from\" for creation/pack of a work made out of others: a list of what creation/open gave, the main one first.",
        f: from,
    },
];

impl NativePlugin for CreationPlugin {
    fn name(&self) -> &'static str {
        "creation"
    }

    fn description(&self) -> &'static str {
        "Players' creations: a blueprint or a level as a .gay file to share, and one opened again (creation/pack, creation/open, creation/from)."
    }

    gay_plugin::crate_info!();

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

/// What creation/pack reads, and what creation/open adds to it: an opened work can be packed again.
const KEYS: [&str; 15] = ["game", "kind", "version", "type", "data", "title", "about", "author", "license", "from", "pictures", "ok", "size", "content", "file"];

fn pack(a: &[Value]) -> R<Value> {
    const F: &str = "creation/pack";
    let m = map_arg(F, "the work", &a[0])?;
    for (k, _) in m.iter() {
        if !matches!(k, Value::Str(s) if KEYS.contains(&s.as_ref())) {
            return err(format!("{F}: a work has no {}: it has {}", pr_str(k), KEYS[..11].join(", ")));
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
    let pictures = pictures(F, m)?;
    Ok(match creation::pack(&about, data_type, &data, &pictures) {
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

/// The work's `"pictures"` as files: `{name {"bytes" base64}}`.
fn pictures(f: &str, m: &Map) -> R<Files> {
    let Some(v) = get(m, "pictures") else { return Ok(Files::new()) };
    let mut out = Files::new();
    for (name, v) in map_arg(f, "\"pictures\"", v)?.iter() {
        let name = match name {
            Value::Str(s) if is_picture_name(s) => s,
            other => return err(format!("{f}: a picture's name is at most {} of a-z, 0-9, - and _, a letter or digit first, got {}", creation::MAX_PICTURE_NAME, pr_str(other))),
        };
        let what = format!("the picture {name:?}");
        let Some(Value::Str(b64)) = get(map_arg(f, &what, v)?, "bytes") else { return err(format!("{f}: {what} has no \"bytes\" (base64)")) };
        let Ok(png) = STANDARD.decode(b64.as_bytes()) else { return err(format!("{f}: {what} isn't base64")) };
        if let Err(e) = creation::check_picture(&png) {
            return err(format!("{f}: {what} {e}. fs-open-picture and fs-read-picture give one that a work takes"));
        }
        out.push((creation::Picture::path(name), png));
    }
    Ok(out)
}

fn is_picture_name(s: &str) -> bool {
    let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    s.len() <= creation::MAX_PICTURE_NAME && s.bytes().next().is_some_and(plain) && s.bytes().all(|b| plain(b) || b == b'-' || b == b'_')
}

/// What the game takes of a kind: the newest version, how many pictures and their longest side.
struct Takes {
    kind: String,
    newest: u32,
    pictures: usize,
    side: u32,
}

/// The longest side of the pictures of a kind that says none, as fs-open-picture gives them.
const SIDE: u32 = 512;

fn takes(f: &str, kind: &Value, v: &Value) -> R<Takes> {
    let Value::Str(kind) = kind else { return err(format!("{f}: \"kinds\" should have the kinds' names as keys, got {}", pr_str(kind))) };
    let mut t = Takes { kind: kind.to_string(), newest: 0, pictures: 0, side: SIDE };
    let Value::Map(m) = v else {
        t.newest = version_arg(f, "a kind's newest version", Some(v))?;
        return Ok(t);
    };
    for (k, v) in m.iter() {
        let number = |max: usize| match v {
            Value::Int(n) if (1..=max as i64).contains(n) => Ok(*n),
            other => err(format!("{f}: a kind's {} should be a whole number from 1 to {max}, got {}", pr_str(k), pr_str(other))),
        };
        match k {
            Value::Str(s) if &**s == "version" => {}
            Value::Str(s) if &**s == "pictures" => t.pictures = number(creation::MAX_PICTURES)? as usize,
            Value::Str(s) if &**s == "side" => t.side = number(creation::MAX_PICTURE_SIDE as usize)? as u32,
            other => return err(format!("{f}: a kind has \"version\", \"pictures\" and \"side\", not {}", pr_str(other))),
        }
    }
    t.newest = version_arg(f, "a kind's \"version\"", get(m, "version"))?;
    Ok(t)
}

/// What creation/open answers for a work that it doesn't open.
struct No(Value);

impl From<Refused> for No {
    fn from(e: Refused) -> No {
        No(no(e.code.name(), &e.why))
    }
}

/// Whether the game takes this work. Its pictures aren't unpacked yet.
fn taken(c: &Creation, games: &[&str], kinds: &[Takes]) -> Result<(), No> {
    let what = &c.about;
    if !games.contains(&what.game.as_str()) {
        return Err(No(with(no("game", "it is another game's"), "game", Value::str(&what.game))));
    }
    let Some(t) = kinds.iter().find(|t| t.kind == what.kind) else { return Err(No(with(no("kind", "the game takes no such kind"), "kind", Value::str(&what.kind)))) };
    if what.version > t.newest {
        return Err(No(no("newer", &format!("its content is version {}, the game reads up to {}", what.version, t.newest))));
    }
    if let Some((p, _)) = c.assets.iter().find(|(p, _)| !p.ends_with(".png")) {
        return Err(No(no("files", &format!("it brings files ({p}), which no game takes"))));
    }
    if c.pictures.len() > t.pictures {
        return Err(No(no("files", &format!("it has {} pictures, the game takes {}", c.pictures.len(), t.pictures))));
    }
    if let Some(p) = c.pictures.iter().find(|p| p.size.0.max(p.size.1) > t.side) {
        return Err(No(no("files", &format!("its picture {} is {} x {}, the game takes {} a side", p.name, p.size.0, p.size.1, t.side))));
    }
    Ok(())
}

fn open(a: &[Value]) -> R<Value> {
    const F: &str = "creation/open";
    let accepts = map_arg(F, "what the game accepts", &a[1])?;
    let nil = Value::Nil;
    let mut games = Vec::new();
    for g in list_arg(F, "\"games\"", get(accepts, "games").unwrap_or(&nil))? {
        match g {
            Value::Str(s) => games.push(s.as_ref()),
            other => return err(format!("{F}: \"games\" should list package ids, got {}", pr_str(other))),
        }
    }
    let kinds = map_arg(F, "\"kinds\"", get(accepts, "kinds").unwrap_or(&nil))?.iter().map(|(k, v)| takes(F, k, v)).collect::<R<Vec<_>>>()?;
    let bytes = match &a[0] {
        // Read no further than a file may be long.
        Value::Str(s) if s.len() / 4 * 3 > creation::MAX_FILE + 3 => return Ok(no("too-big", &format!("the file is over {} bytes", creation::MAX_FILE))),
        Value::Str(s) => match STANDARD.decode(s.as_bytes()) {
            Ok(b) => b,
            Err(_) => return err(format!("{F}: the text isn't base64")),
        },
        other => return err(format!("{F}: the file should be base64 text, got {}", other.type_name())),
    };
    Ok(match creation::check_if(&bytes, |c| taken(c, &games, &kinds)) {
        Ok(c) => opened(&c, bytes.len()),
        Err(No(v)) => v,
    })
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
    if !c.pictures.is_empty() {
        // The two lists are in one order: all the files are pictures (`taken`).
        let one = |(p, (_, png)): (&creation::Picture, &(String, Vec<u8>))| {
            let size = Value::vec([p.size.0, p.size.1].map(|n| Value::Int(i64::from(n))).to_vec());
            (Value::str(&p.name), to_map([("bytes", Value::str(&STANDARD.encode(png))), ("size", size)]))
        };
        out.push(("pictures", Value::map(c.pictures.iter().zip(&c.assets).map(one).collect())));
    }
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
    const F: &str = "creation/from";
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
