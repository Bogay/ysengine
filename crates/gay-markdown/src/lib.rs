//! Markdown, a native plugin: CommonMark and GitHub's extensions parsed by
//! [pulldown-cmark](https://github.com/pulldown-cmark/pulldown-cmark) into
//! plain data a game draws, and the chores a notes app needs around it.
//!
//! ```yaml
//! doc =: md-parse(text)        # {"blocks" [...] "outline" [...] "links" [...]}
//! hits =: md-search(notes "garden 庭")
//! md-outline(text)             # the headings, with their lines
//! md-words(text)               # {"words" 12 "chars" 60 "cjk" 8 "lines" 3}
//! md-html(text)                # the note as HTML, for an export
//! ```
//!
//! A game asks for it with `requires: [markdown]`. Every function is a pure
//! function of its arguments, so a note's blocks can be kept in the state
//! and made again when the text changes. docs/markdown.md has the shapes.

pub mod parse;
pub mod search;

use gay_plugin::{NativeFunction, NativePlugin};
use serde_json::json;
use ysc::eval::{R, err};
use ysc::value::{Value, from_json};

/// The plugin, as `ysc_host::plugins` lists it.
pub struct Markdown;

static FUNCTIONS: &[NativeFunction] = &[
    NativeFunction {
        name: "md-parse",
        args: "text",
        min_args: 1,
        doc: "Markdown text as {\"blocks\" \"outline\" \"links\"}: blocks of styled spans (headings, paragraphs, list items, tasks, quotes, code, tables, rules), each with its source line.",
        f: md_parse,
    },
    NativeFunction {
        name: "md-outline",
        args: "text",
        min_args: 1,
        doc: "The headings of Markdown text: [{\"level\" \"text\" \"line\" \"id\"}].",
        f: md_outline,
    },
    NativeFunction {
        name: "md-plain",
        args: "text",
        min_args: 1,
        doc: "Markdown text without its markup, a line per block.",
        f: md_plain,
    },
    NativeFunction {
        name: "md-html",
        args: "text",
        min_args: 1,
        doc: "Markdown text as HTML (pulldown-cmark's writer), for an export.",
        f: md_html,
    },
    NativeFunction {
        name: "md-search",
        args: "notes query opts?",
        min_args: 2,
        doc: "The notes ({name text}) holding every word of query, best first: [{\"name\" \"score\" \"title\" \"count\" \"hits\"}]; a hit is {\"line\" \"col\" \"len\" \"snippet\" \"at\"}. Case and full-width letters fold; no spaces needed between CJK words.",
        f: md_search,
    },
    NativeFunction {
        name: "md-words",
        args: "text",
        min_args: 1,
        doc: "{\"words\" \"chars\" \"cjk\" \"lines\"} of a text: each CJK character counts as a word.",
        f: md_words,
    },
];

impl NativePlugin for Markdown {
    fn name(&self) -> &'static str {
        "markdown"
    }

    fn description(&self) -> &'static str {
        "Markdown with pulldown-cmark: md-parse into blocks of styled spans, md-search across notes, md-outline, md-words, md-html."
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

fn text_of(f: &str, v: &Value) -> R<String> {
    match v {
        Value::Str(s) => Ok(s.to_string()),
        Value::Nil => Ok(String::new()),
        other => err(format!("{f}: want a string, got {}", other.type_name())),
    }
}

fn md_parse(a: &[Value]) -> R<Value> {
    let t = text_of("md-parse", &a[0])?;
    let blocks = parse::blocks(&t);
    let j = json!({"outline": parse::outline(&blocks), "links": parse::links(&blocks), "blocks": blocks});
    Ok(from_json(&j))
}

fn md_outline(a: &[Value]) -> R<Value> {
    let t = text_of("md-outline", &a[0])?;
    Ok(from_json(&serde_json::Value::Array(parse::outline(&parse::blocks(&t)))))
}

fn md_plain(a: &[Value]) -> R<Value> {
    let t = text_of("md-plain", &a[0])?;
    Ok(Value::str(&parse::plain(&parse::blocks(&t))))
}

fn md_html(a: &[Value]) -> R<Value> {
    let t = text_of("md-html", &a[0])?;
    Ok(Value::str(&parse::html(&t)))
}

fn md_words(a: &[Value]) -> R<Value> {
    let t = text_of("md-words", &a[0])?;
    Ok(from_json(&search::words(&t)))
}

fn opt_int(opts: Option<&Value>, key: &str, default: usize) -> R<usize> {
    let Some(Value::Map(m)) = opts else { return Ok(default) };
    match m.get(&Value::str(key)) {
        None | Some(Value::Nil) => Ok(default),
        Some(Value::Int(i)) if *i >= 0 => Ok(*i as usize),
        Some(Value::Float(f)) if *f >= 0.0 && f.is_finite() => Ok(*f as usize),
        Some(other) => err(format!("md-search: opts \"{key}\" wants a number 0 or more, got {}", ysc::value::pr_str(other))),
    }
}

fn md_search(a: &[Value]) -> R<Value> {
    const F: &str = "md-search";
    let mut docs = vec![];
    match &a[0] {
        Value::Map(m) => {
            for (k, v) in m.iter() {
                let name = match k {
                    Value::Str(s) | Value::Kw(s) => s.to_string(),
                    other => return err(format!("{F}: want note names as keys, got {}", other.type_name())),
                };
                docs.push((name.clone(), text_of(&format!("{F}: note {name}"), v)?));
            }
        }
        Value::Nil => {}
        other => return err(format!("{F}: want a map of note names to text, got {}", other.type_name())),
    }
    let q = text_of(F, &a[1])?;
    let o = search::Opts {
        max_hits: opt_int(a.get(2), "max-hits", 5)?,
        limit: opt_int(a.get(2), "limit", 50)?,
        context: opt_int(a.get(2), "context", 24)?,
    };
    Ok(from_json(&serde_json::Value::Array(search::search(&docs, &q, &o))))
}
