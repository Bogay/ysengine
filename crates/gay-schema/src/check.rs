//! The checker itself, on JSON values only (serde_json), so gay-server can
//! check actor messages with it before any YS runs.
//!
//! A schema is data. A string names a type; a map gives the type and
//! what else the value must be:
//!
//! ```yaml
//! type: map                       # any nil bool number int string list map
//! keys:                           # a map's named keys (each required unless optional)
//!   name: {type: string, min: 1, max: 32}
//!   color: {type: string, enum: [red, green, blue], optional: true, default: red}
//!   hp: int                       # a type's name alone
//!   tags: {type: list, items: string, max: 8}
//! values: number                  # every other key's value (keys left out: any)
//! extra: false                    # no keys besides `keys` (default true)
//! ```
//!
//! `min` and `max` bound a number, a string's length (in characters), and a
//! list's or map's size. `enum` lists the values allowed. `any-of: [..]`
//! (in place of `type`) takes a value that fits one of the schemas. `doc`
//! is a note for people. `optional` and `default` count where the schema is
//! a map's key: a missing (or nil) key is fine, and [`Shape::fill`] puts
//! the default there.

use serde_json::{Map, Value as Json};

/// How deep a schema, or a value being checked, may nest.
pub const MAX_DEPTH: usize = 64;
/// The most problems one check gives back (it stops looking after that).
pub const MAX_PROBLEMS: usize = 50;
/// The most schemas one schema may hold, all its parts counted.
pub const MAX_PARTS: usize = 10_000;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Type {
    Any,
    Nil,
    Bool,
    Number,
    Int,
    String,
    List,
    Map,
}

const TYPES: &[(&str, Type)] = &[
    ("any", Type::Any),
    ("nil", Type::Nil),
    ("bool", Type::Bool),
    ("number", Type::Number),
    ("int", Type::Int),
    ("string", Type::String),
    ("list", Type::List),
    ("map", Type::Map),
];

const KEYS: &[&str] = &["type", "any-of", "keys", "values", "extra", "items", "min", "max", "enum", "optional", "default", "doc"];

/// A schema, read and checked once ([`Shape::read`]) and used for any
/// number of values.
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    of: Of,
    min: Option<f64>,
    max: Option<f64>,
    allowed: Option<Vec<Json>>,
    items: Option<Box<Shape>>,
    keys: Vec<(String, Shape)>,
    values: Option<Box<Shape>>,
    extra: bool,
    pub optional: bool,
    pub default: Option<Json>,
    doc: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
enum Of {
    Type(Type),
    AnyOf(Vec<Shape>),
}

/// One way a value doesn't fit: where (map keys and list indexes from
/// the top) and what is wrong. `{"path" [..] "message" ".."}`, as
/// `schema-check` gives it.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Problem {
    pub path: Vec<Json>,
    pub message: String,
}

/// A path as people read it: `keys.name[2]`, or `the value` for the top.
pub fn path_text(path: &[Json]) -> String {
    let mut s = String::new();
    for p in path {
        match p {
            Json::Number(n) => s.push_str(&format!("[{n}]")),
            Json::String(k) if s.is_empty() => s.push_str(k),
            Json::String(k) => {
                s.push('.');
                s.push_str(k);
            }
            other => s.push_str(&format!(".{other}")),
        }
    }
    if s.is_empty() { "the value".into() } else { s }
}

fn bound(v: &Json, key: &str, at: &str) -> Result<Option<f64>, String> {
    match v {
        Json::Null => Ok(None),
        n => n.as_f64().map(Some).ok_or(format!("{at}{key} wants a number, not {n}")),
    }
}

fn type_of(name: &str, at: &str) -> Result<Type, String> {
    TYPES.iter().find(|(n, _)| *n == name).map(|(_, t)| *t).ok_or(format!(
        "{at}type is one of {}, not {name:?}",
        TYPES.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", ")
    ))
}

/// A short form of a value for a message.
fn show(v: &Json) -> String {
    let s = v.to_string();
    if s.chars().count() <= 40 {
        return s;
    }
    let cut: String = s.chars().take(37).collect();
    format!("{cut}...")
}

fn kind_name(v: &Json) -> &'static str {
    match v {
        Json::Null => "nil",
        Json::Bool(_) => "a bool",
        Json::Number(_) => "a number",
        Json::String(_) => "a string",
        Json::Array(_) => "a list",
        Json::Object(_) => "a map",
    }
}

impl Shape {
    /// Read a schema. An error says where it is wrong (`keys.name: ..`).
    pub fn read(v: &Json) -> Result<Shape, String> {
        let mut parts = 0;
        Shape::read_at(v, "", 0, &mut parts)
    }

    fn read_at(v: &Json, at: &str, depth: usize, parts: &mut usize) -> Result<Shape, String> {
        *parts += 1;
        if *parts > MAX_PARTS {
            return Err(format!("the schema has more than {MAX_PARTS} parts"));
        }
        if depth > MAX_DEPTH {
            return Err(format!("the schema nests deeper than {MAX_DEPTH}"));
        }
        let mut s = Shape { of: Of::Type(Type::Any), min: None, max: None, allowed: None, items: None, keys: Vec::new(), values: None, extra: true, optional: false, default: None, doc: None };
        let m = match v {
            Json::String(name) => {
                s.of = Of::Type(type_of(name, at)?);
                return Ok(s);
            }
            Json::Object(m) => m,
            other => return Err(format!("{}a schema is a type's name or a map like {{type: string, max: 32}}, not {}", at, show(other))),
        };
        if m.contains_key("type") && m.contains_key("any-of") {
            return Err(format!("{at}a schema has type or any-of, not both"));
        }
        for (k, v) in m {
            match k.as_str() {
                "type" => match v {
                    Json::String(n) => s.of = Of::Type(type_of(n, at)?),
                    other => return Err(format!("{at}type wants a type's name, not {}", show(other))),
                },
                "any-of" => {
                    let Json::Array(list) = v else { return Err(format!("{at}any-of wants a list of schemas, not {}", show(v))) };
                    if list.is_empty() {
                        return Err(format!("{at}any-of wants at least one schema"));
                    }
                    let mut all = Vec::new();
                    for (i, x) in list.iter().enumerate() {
                        all.push(Shape::read_at(x, &format!("{at}any-of[{i}]: "), depth + 1, parts)?);
                    }
                    s.of = Of::AnyOf(all);
                }
                "keys" => {
                    let Json::Object(keys) = v else { return Err(format!("{at}keys wants a map of key to schema, not {}", show(v))) };
                    for (name, x) in keys {
                        let at = if at.is_empty() { format!("keys.{name}: ") } else { format!("{}.keys.{name}: ", at.trim_end_matches(": ")) };
                        s.keys.push((name.clone(), Shape::read_at(x, &at, depth + 1, parts)?));
                    }
                }
                "values" => s.values = Some(Box::new(Shape::read_at(v, &format!("{at}values: "), depth + 1, parts)?)),
                "items" => s.items = Some(Box::new(Shape::read_at(v, &format!("{at}items: "), depth + 1, parts)?)),
                "extra" => s.extra = v.as_bool().ok_or(format!("{at}extra wants true or false, not {}", show(v)))?,
                "optional" => s.optional = v.as_bool().ok_or(format!("{at}optional wants true or false, not {}", show(v)))?,
                "min" => s.min = bound(v, "min", at)?,
                "max" => s.max = bound(v, "max", at)?,
                "enum" => match v {
                    Json::Array(a) if !a.is_empty() => s.allowed = Some(a.clone()),
                    other => return Err(format!("{at}enum wants a list of the values allowed, not {}", show(other))),
                },
                "default" => s.default = Some(v.clone()),
                "doc" => s.doc = v.as_str().map(str::to_string),
                k => return Err(format!("{at}a schema has no {k:?} (it has {})", KEYS.join(", "))),
            }
        }
        if let (Some(lo), Some(hi)) = (s.min, s.max)
            && lo > hi
        {
            return Err(format!("{at}min {lo} is more than max {hi}"));
        }
        let t = match &s.of {
            Of::Type(t) => Some(*t),
            Of::AnyOf(_) => None,
        };
        let only = |key: &str, ok: bool| if ok { Ok(()) } else { Err(format!("{at}{key} is for {}", match key { "keys" | "values" | "extra" => "a map", "items" => "a list", _ => "a number, string, list or map" })) };
        only("keys", s.keys.is_empty() || t == Some(Type::Map))?;
        only("values", s.values.is_none() || t == Some(Type::Map))?;
        only("extra", s.extra || t == Some(Type::Map))?;
        only("items", s.items.is_none() || t == Some(Type::List))?;
        let sized = matches!(t, Some(Type::Number | Type::Int | Type::String | Type::List | Type::Map));
        only("min", s.min.is_none() || sized)?;
        only("max", s.max.is_none() || sized)?;
        // A value that fits still fits once filled: fill only adds keys
        // that are required or have a default, so `max` must leave room
        // for them, and `enum` (whole values) can't sit beside parts that
        // fill changes.
        if t == Some(Type::Map)
            && let Some(hi) = s.max
        {
            let filled = s.keys.iter().filter(|(_, k)| !k.optional || k.default.is_some()).count();
            if (filled as f64) > hi {
                return Err(format!("{at}max {hi} leaves no room for the {filled} keys that are required or have a default"));
            }
        }
        if s.allowed.is_some() && (!s.keys.is_empty() || s.values.is_some() || s.items.is_some()) {
            return Err(format!("{at}enum lists whole values, so it goes without keys, values or items"));
        }
        if let Some(d) = &s.default {
            let mut p = Vec::new();
            s.check_at(d, &mut Vec::new(), &mut p, 0);
            if let Some(first) = p.first() {
                return Err(format!("{at}the default doesn't fit: {}: {}", path_text(&first.path), first.message));
            }
        }
        Ok(s)
    }

    /// The problems with `v` (none: it fits), at most [`MAX_PROBLEMS`].
    pub fn check(&self, v: &Json) -> Vec<Problem> {
        let mut out = Vec::new();
        self.check_at(v, &mut Vec::new(), &mut out, 0);
        out
    }

    /// Does `v` fit?
    pub fn fits(&self, v: &Json) -> bool {
        self.check(v).is_empty()
    }

    fn check_at(&self, v: &Json, path: &mut Vec<Json>, out: &mut Vec<Problem>, depth: usize) {
        if out.len() >= MAX_PROBLEMS {
            return;
        }
        let mut problem = |path: &[Json], message: String| {
            if out.len() < MAX_PROBLEMS {
                out.push(Problem { path: path.to_vec(), message });
            }
        };
        if depth > MAX_DEPTH {
            problem(path, format!("nests deeper than {MAX_DEPTH}"));
            return;
        }
        match &self.of {
            Of::AnyOf(all) => {
                if !all.iter().any(|s| {
                    let mut p = Vec::new();
                    s.check_at(v, &mut path.clone(), &mut p, depth + 1);
                    p.is_empty()
                }) {
                    problem(path, format!("fits none of the {} schemas of any-of: {}", all.len(), show(v)));
                    return;
                }
            }
            Of::Type(t) => {
                let ok = match t {
                    Type::Any => true,
                    Type::Nil => v.is_null(),
                    Type::Bool => v.is_boolean(),
                    Type::Number => v.is_number(),
                    Type::Int => v.as_f64().is_some_and(|n| n.fract() == 0.0),
                    Type::String => v.is_string(),
                    Type::List => v.is_array(),
                    Type::Map => v.is_object(),
                };
                if !ok {
                    let want = match t {
                        Type::Int => "a whole number".to_string(),
                        Type::Any => unreachable!(),
                        t => kind_name(&match t {
                            Type::Nil => Json::Null,
                            Type::Bool => Json::Bool(true),
                            Type::Number => Json::from(0),
                            Type::String => Json::from(""),
                            Type::List => Json::Array(Vec::new()),
                            _ => Json::Object(Map::new()),
                        })
                        .to_string(),
                    };
                    problem(path, format!("wants {want}, not {}", if v.is_null() { "nil".into() } else { show(v) }));
                    return;
                }
            }
        }
        if let Some(allowed) = &self.allowed
            && !allowed.iter().any(|a| same(a, v))
        {
            let list: Vec<String> = allowed.iter().take(8).map(show).collect();
            let more = if allowed.len() > 8 { ", ..." } else { "" };
            problem(path, format!("is one of {}{more}, not {}", list.join(", "), show(v)));
        }
        let (size, unit) = match v {
            Json::Number(n) => (n.as_f64(), ""),
            Json::String(s) => (Some(s.chars().count() as f64), " characters"),
            Json::Array(a) => (Some(a.len() as f64), " items"),
            Json::Object(m) => (Some(m.len() as f64), " keys"),
            _ => (None, ""),
        };
        if let Some(n) = size
            && matches!(self.of, Of::Type(_))
        {
            let what = match unit {
                "" => show(v),
                u if n == 1.0 => format!("1{}", u.trim_end_matches('s')),
                u => format!("{n}{u}"),
            };
            if let Some(lo) = self.min
                && n < lo
            {
                problem(path, format!("wants at least {lo}{unit}, not {what}"));
            }
            if let Some(hi) = self.max
                && n > hi
            {
                problem(path, format!("wants at most {hi}{unit}, not {what}"));
            }
        }
        match v {
            Json::Array(a) => {
                if let Some(items) = &self.items {
                    for (i, x) in a.iter().enumerate() {
                        path.push(Json::from(i));
                        items.check_at(x, path, out, depth + 1);
                        path.pop();
                        if out.len() >= MAX_PROBLEMS {
                            return;
                        }
                    }
                }
            }
            Json::Object(m) => {
                for (k, s) in &self.keys {
                    path.push(Json::from(k.as_str()));
                    match m.get(k) {
                        None | Some(Json::Null) if s.optional => {}
                        None if out.len() < MAX_PROBLEMS => out.push(Problem { path: path.clone(), message: "is missing".into() }),
                        None => {}
                        Some(x) => s.check_at(x, path, out, depth + 1),
                    }
                    path.pop();
                }
                for (k, x) in m {
                    if self.keys.iter().any(|(n, _)| n == k) {
                        continue;
                    }
                    path.push(Json::from(k.as_str()));
                    match &self.values {
                        Some(s) => s.check_at(x, path, out, depth + 1),
                        None if !self.extra && out.len() < MAX_PROBLEMS => {
                            let known: Vec<&str> = self.keys.iter().map(|(n, _)| n.as_str()).collect();
                            out.push(Problem { path: path.clone(), message: format!("isn't a key here (known: {})", known.join(", ")) });
                        }
                        None => {}
                    }
                    path.pop();
                    if out.len() >= MAX_PROBLEMS {
                        return;
                    }
                }
            }
            _ => {}
        }
    }

    /// `v` with the defaults of its maps' missing (or nil) keys put in,
    /// all the way down. A part that isn't the schema's type stays as it is.
    pub fn fill(&self, v: &Json) -> Json {
        self.fill_at(v, 0)
    }

    fn fill_at(&self, v: &Json, depth: usize) -> Json {
        if depth > MAX_DEPTH {
            return v.clone();
        }
        match v {
            Json::Object(m) if !self.keys.is_empty() || self.values.is_some() => {
                let mut out = m.clone();
                for (k, s) in &self.keys {
                    match m.get(k) {
                        None | Some(Json::Null) => {
                            if let Some(d) = &s.default {
                                out.insert(k.clone(), s.fill_at(d, depth + 1));
                            }
                        }
                        Some(x) => {
                            out.insert(k.clone(), s.fill_at(x, depth + 1));
                        }
                    }
                }
                if let Some(s) = &self.values {
                    for (k, x) in m {
                        if !self.keys.iter().any(|(n, _)| n == k) {
                            out.insert(k.clone(), s.fill_at(x, depth + 1));
                        }
                    }
                }
                Json::Object(out)
            }
            Json::Array(a) => match &self.items {
                Some(s) => Json::Array(a.iter().map(|x| s.fill_at(x, depth + 1)).collect()),
                None => v.clone(),
            },
            _ => v.clone(),
        }
    }
}

impl Shape {
    /// The same schema as a JSON Schema, for tools that speak that (`gay mcp`).
    pub fn json_schema(&self) -> Json {
        let mut m = serde_json::Map::new();
        let (least, most) = match &self.of {
            Of::Type(Type::String) => ("minLength", "maxLength"),
            Of::Type(Type::List) => ("minItems", "maxItems"),
            Of::Type(Type::Map) => ("minProperties", "maxProperties"),
            _ => ("minimum", "maximum"),
        };
        match &self.of {
            Of::AnyOf(all) => {
                m.insert("anyOf".into(), all.iter().map(Shape::json_schema).collect());
            }
            Of::Type(Type::Any) => {}
            Of::Type(t) => {
                let name = match t {
                    Type::Nil => "null",
                    Type::Bool => "boolean",
                    Type::Number => "number",
                    Type::Int => "integer",
                    Type::String => "string",
                    Type::List => "array",
                    _ => "object",
                };
                m.insert("type".into(), name.into());
            }
        }
        for (key, bound) in [(least, self.min), (most, self.max)] {
            if let Some(n) = bound {
                m.insert(key.into(), if n.fract() == 0.0 && n.abs() < 1e15 { Json::from(n as i64) } else { Json::from(n) });
            }
        }
        if let Some(all) = &self.allowed {
            m.insert("enum".into(), Json::Array(all.clone()));
        }
        if let Some(s) = &self.items {
            m.insert("items".into(), s.json_schema());
        }
        if self.of == Of::Type(Type::Map) {
            m.insert("properties".into(), Json::Object(self.keys.iter().map(|(k, s)| (k.clone(), s.json_schema())).collect()));
            m.insert("required".into(), self.keys.iter().filter(|(_, s)| !s.optional).map(|(k, _)| Json::from(k.as_str())).collect());
            m.insert("additionalProperties".into(), self.values.as_ref().map_or(Json::Bool(self.extra), |s| s.json_schema()));
        }
        if let Some(d) = &self.doc {
            m.insert("description".into(), d.as_str().into());
        }
        if let Some(d) = &self.default {
            m.insert("default".into(), d.clone());
        }
        Json::Object(m)
    }
}

/// Equal as data: numbers by value (1 and 1.0 are the same).
fn same(a: &Json, b: &Json) -> bool {
    match (a, b) {
        (Json::Number(x), Json::Number(y)) => x.as_f64() == y.as_f64(),
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn shape(v: Json) -> Shape {
        Shape::read(&v).unwrap()
    }

    /// Sorted: map keys come in the order serde_json keeps them, which a
    /// build with preserve_order (gay-server) changes.
    fn messages(s: &Shape, v: Json) -> Vec<String> {
        let mut m: Vec<String> = s.check(&v).iter().map(|p| format!("{}: {}", path_text(&p.path), p.message)).collect();
        m.sort();
        m
    }

    #[test]
    fn the_issue_example() {
        let s = shape(json!({"type": "map", "keys": {
            "name": {"type": "string", "max": 32},
            "color": {"type": "string", "enum": ["red", "green", "blue"], "optional": true},
        }}));
        assert!(s.fits(&json!({"name": "Bo"})));
        assert!(s.fits(&json!({"name": "Bo", "color": "red", "other": 1})));
        assert_eq!(messages(&s, json!({"color": "pink"})), vec![
            "color: is one of \"red\", \"green\", \"blue\", not \"pink\"",
            "name: is missing",
        ]);
        assert_eq!(messages(&s, json!({"name": "x".repeat(33)})), vec!["name: wants at most 32 characters, not 33 characters"]);
        assert_eq!(messages(&s, json!(3)), vec!["the value: wants a map, not 3"]);
    }

    #[test]
    fn types_lists_and_closed_maps() {
        let s = shape(json!({"type": "map", "extra": false, "keys": {
            "hp": "int",
            "tags": {"type": "list", "items": "string", "max": 2},
            "at": {"type": "list", "items": "number", "min": 2, "max": 2},
        }}));
        assert!(s.fits(&json!({"hp": 3, "tags": ["a"], "at": [1.5, 2]})));
        assert!(s.fits(&json!({"hp": 3.0, "tags": [], "at": [0, 0]})));
        let m = messages(&s, json!({"hp": 1.5, "tags": ["a", 2, "c"], "at": [1], "x": 1}));
        assert_eq!(&m[..4], &[
            "at: wants at least 2 items, not 1 item",
            "hp: wants a whole number, not 1.5",
            "tags: wants at most 2 items, not 3 items",
            "tags[1]: wants a string, not 2",
        ]);
        assert!(m[4].starts_with("x: isn't a key here (known: "), "{m:?}");
        let m = shape(json!({"type": "map", "values": {"type": "string", "max": 3}, "max": 2}));
        assert_eq!(messages(&m, json!({"a": "abcd", "b": "x", "c": "y"})), vec!["a: wants at most 3 characters, not 4 characters", "the value: wants at most 2 keys, not 3 keys"]);
    }

    #[test]
    fn any_of_nil_and_numbers() {
        let s = shape(json!({"any-of": ["nil", {"type": "number", "min": 0, "max": 1}]}));
        assert!(s.fits(&json!(null)) && s.fits(&json!(0.5)));
        assert_eq!(messages(&s, json!(2)), vec!["the value: fits none of the 2 schemas of any-of: 2"]);
        let n = shape(json!({"type": "int", "enum": [1, 2]}));
        assert!(n.fits(&json!(1.0)));
        assert!(!n.fits(&json!(3)));
    }

    #[test]
    fn fill_puts_defaults_in() {
        let s = shape(json!({"type": "map", "keys": {
            "name": "string",
            "opts": {"type": "map", "optional": true, "default": {}, "keys": {"speed": {"type": "number", "optional": true, "default": 1}}},
            "list": {"type": "list", "items": {"type": "map", "keys": {"n": {"type": "int", "optional": true, "default": 0}}}},
        }}));
        assert_eq!(s.fill(&json!({"name": "a", "list": [{}, {"n": 2}]})), json!({"name": "a", "opts": {"speed": 1}, "list": [{"n": 0}, {"n": 2}]}));
    }

    #[test]
    fn bad_schemas_say_where() {
        for (bad, says) in [
            (json!("text"), "type is one of"),
            (json!({"type": "map", "keys": {"a": {"type": "string", "max": "x"}}}), "keys.a: max wants a number"),
            (json!({"type": "string", "items": "int"}), "items is for a list"),
            (json!({"type": "int", "min": 3, "max": 1}), "min 3 is more than max 1"),
            (json!({"type": "int", "default": "x"}), "the default doesn't fit"),
            (json!({"type": "int", "colour": 1}), "a schema has no \"colour\""),
            (json!({"type": "int", "any-of": ["int"]}), "not both"),
            (json!({"type": "map", "max": 1, "keys": {"a": "int", "b": {"type": "int", "optional": true, "default": 2}}}), "leaves no room for the 2 keys"),
            (json!({"type": "list", "items": "int", "enum": [[1]]}), "enum lists whole values"),
            (json!(5), "a schema is a type's name"),
        ] {
            let e = Shape::read(&bad).unwrap_err();
            assert!(e.contains(says), "{bad}: {e}");
        }
    }

    #[test]
    fn deep_values_and_schemas_stop() {
        let mut v = json!(1);
        for _ in 0..200 {
            v = json!([v]);
        }
        let mut s = json!("any");
        for _ in 0..80 {
            s = json!({"type": "list", "items": s});
        }
        assert!(Shape::read(&s).unwrap_err().contains("deeper"));
        let list = shape(json!({"type": "list", "items": {"type": "list", "items": {"type": "list"}}}));
        assert!(list.check(&v).len() <= MAX_PROBLEMS);
        let many = shape(json!({"type": "list", "items": "string"}));
        assert_eq!(many.check(&json!(vec![1; 500])).len(), MAX_PROBLEMS);
    }

    #[test]
    fn it_reads_as_a_json_schema() {
        let s = shape(json!({"type": "map", "extra": false, "keys": {
            "to": {"type": "list", "items": "int", "min": 2, "max": 2, "doc": "Column and row."},
            "how": {"type": "string", "enum": ["walk", "run"], "optional": true, "default": "walk"},
            "what": {"any-of": ["nil", "bool"], "optional": true}
        }}));
        assert_eq!(s.json_schema(), json!({"type": "object", "additionalProperties": false, "required": ["to"], "properties": {
            "to": {"type": "array", "items": {"type": "integer"}, "minItems": 2, "maxItems": 2, "description": "Column and row."},
            "how": {"type": "string", "enum": ["walk", "run"], "default": "walk"},
            "what": {"anyOf": [{"type": "null"}, {"type": "boolean"}]}
        }}));
    }
}
