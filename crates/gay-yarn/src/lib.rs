//! Yarn-compatible dialogue, a native plugin (#317): `.yarn` scripts, as
//! written for [Yarn Spinner](https://yarnspinner.dev), parsed and
//! type-checked into plain data that the `yarn` package's YS runner plays.
//!
//! ```yaml
//! prog =: yarn-compile(env.dialogue)        # {name text} -> the program, or an error
//! line =: yarn-line("Mae: Hi {0}!" ["Ana"] "en")
//! #   {"full" "Mae: Hi Ana!" "text" "Hi Ana!" "speaker" "Mae" "rich" "Hi Ana!"}
//! cmd =: yarn-command("shake {0}" [0.5])    # {"name" "shake" "args" [0.5] "text" "shake 0.5"}
//! ```
//!
//! A game asks for it with `requires: [yarn]`, which also loads the YS half
//! (`packages/yarn/`): `dlg-start`, `dlg-step`, `dlg-choose` and the rest,
//! which keep every bit of the dialogue's state in the game's state map.
//! These functions keep nothing: compiling is a function from the files'
//! text to data, done at `init` and again when a file changes.
//!
//! This is a clean-room implementation from Yarn Spinner's public docs and
//! its (MIT) test scripts, which `tests/yarn.rs` and `crates/gay-yarn/tests/scripts.rs` run; it
//! copies no Yarn Spinner code. See docs/packages/yarn.md for the program's
//! shape and what is and isn't supported.

pub mod compile;
pub mod expr;
pub mod parse;
pub mod text;

use gay_plugin::{NativeFunction, NativePlugin};
use std::fmt;
use ysc::eval::{R, err};
use ysc::map::Map;
use ysc::value::{Value, from_json};

/// A problem in a script: the file, the line (1-based) and what is wrong.
#[derive(Debug, Clone, PartialEq)]
pub struct Error {
    pub file: String,
    pub line: usize,
    pub msg: String,
}

impl Error {
    pub fn at(line: usize, msg: impl Into<String>) -> Error {
        Error {
            file: String::new(),
            line,
            msg: msg.into(),
        }
    }

    pub fn in_file(mut self, file: &str) -> Error {
        if self.file.is_empty() {
            self.file = file.to_string();
        }
        self
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: {}", file_label(&self.file), self.line, self.msg)
    }
}

/// How errors name a file: `intro` is `dialogue/intro.yarn`.
pub fn file_label(name: &str) -> String {
    if name.contains('/') || name.ends_with(".yarn") {
        name.to_string()
    } else {
        format!("dialogue/{name}.yarn")
    }
}

/// The most errors one compile reports.
pub const MAX_ERRORS: usize = 10;

/// Compile files (`(name, text)`, in name order) into the program, as JSON.
pub fn compile(files: &[(String, String)]) -> Result<serde_json::Value, Vec<Error>> {
    let mut parsed = Vec::new();
    let mut errors = Vec::new();
    for (name, text) in files {
        match parse::file(name, text) {
            Ok(f) => parsed.push(f),
            Err(e) => errors.push(e.in_file(name)),
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    compile::program(&parsed)
}

/// Errors as one message.
pub fn report(errors: &[Error]) -> String {
    let mut s: Vec<String> = errors
        .iter()
        .take(MAX_ERRORS)
        .map(Error::to_string)
        .collect();
    if errors.len() > MAX_ERRORS {
        s.push(format!("... and {} more", errors.len() - MAX_ERRORS));
    }
    s.join("\n")
}

/// The plugin, as `ysc_host::plugins` lists it.
pub struct Yarn;

static FUNCTIONS: &[NativeFunction] = &[
    NativeFunction {
        name: "yarn-compile",
        args: "files",
        min_args: 1,
        doc: "Yarn scripts ({name text}, or one text) parsed and type-checked into the program the yarn package's dlg- functions play; an error names the file and line.",
        f: yarn_compile,
    },
    NativeFunction {
        name: "yarn-line",
        args: "template values locale?",
        min_args: 2,
        doc: "A line's text with its {0} values filled in and [select]/[plural]/[ordinal] replaced: {\"full\" \"text\" \"speaker\" \"rich\"}.",
        f: yarn_line,
    },
    NativeFunction {
        name: "yarn-command",
        args: "template values",
        min_args: 2,
        doc: "A command's text with its {0} values filled in: {\"name\" \"args\" \"text\"}, numbers and true/false among the args as values.",
        f: yarn_command,
    },
    NativeFunction {
        name: "yarn-str",
        args: "v",
        min_args: 1,
        doc: "A value as Yarn shows it: 3 for 3.0, True and False for booleans.",
        f: yarn_str,
    },
];

impl NativePlugin for Yarn {
    fn name(&self) -> &'static str {
        "yarn"
    }

    fn description(&self) -> &'static str {
        "Yarn-compatible dialogue: .yarn scripts compiled into data for the yarn package's runner (yarn-compile, yarn-line, yarn-command)."
    }

    fn functions(&self) -> &'static [NativeFunction] {
        FUNCTIONS
    }
}

fn text_of(f: &str, v: &Value) -> R<String> {
    match v {
        Value::Str(s) => Ok(s.to_string()),
        other => err(format!("{f}: want a string, got {}", other.type_name())),
    }
}

fn yarn_compile(a: &[Value]) -> R<Value> {
    const F: &str = "yarn-compile";
    let mut files = Vec::new();
    match &a[0] {
        Value::Str(s) => files.push(("main".to_string(), s.to_string())),
        Value::Map(m) => {
            for (k, v) in m.iter() {
                let name = match k {
                    Value::Str(s) | Value::Kw(s) => s.to_string(),
                    other => {
                        return err(format!(
                            "{F}: want file names as keys, got {}",
                            other.type_name()
                        ));
                    }
                };
                files.push((
                    name.clone(),
                    text_of(&format!("{F}: {}", file_label(&name)), v)?,
                ));
            }
        }
        Value::Nil => {}
        other => {
            return err(format!(
                "{F}: want a map of file names to text, got {}",
                other.type_name()
            ));
        }
    }
    files.sort();
    match compile(&files) {
        Ok(j) => Ok(from_json(&j)),
        Err(e) => err(report(&e)),
    }
}

/// A value as Yarn's text shows it.
pub fn display(v: &Value) -> String {
    match v {
        Value::Nil => String::new(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => text::num(*f),
        Value::Str(s) => s.to_string(),
        other => ysc::value::pr_str(other),
    }
}

fn values(f: &str, v: &Value) -> R<Vec<String>> {
    match v {
        Value::Nil => Ok(vec![]),
        Value::Vec(x) => Ok(x.iter().map(display).collect()),
        Value::List(l) => Ok(l.as_slice().iter().map(display).collect()),
        other => err(format!(
            "{f}: want a vector of values, got {}",
            other.type_name()
        )),
    }
}

fn yarn_line(a: &[Value]) -> R<Value> {
    const F: &str = "yarn-line";
    let t = text_of(F, &a[0])?;
    let vals = values(F, &a[1])?;
    let locale = match a.get(2) {
        Some(Value::Str(s)) => s.to_string(),
        _ => "en".to_string(),
    };
    let l = text::line(&text::fill(&t, &vals), &locale);
    Ok(Value::map(Map::from_distinct(vec![
        (Value::str("full"), Value::str(&l.full)),
        (Value::str("text"), Value::str(&l.text)),
        (Value::str("speaker"), Value::str(&l.speaker)),
        (Value::str("rich"), Value::str(&l.rich)),
    ])))
}

fn arg(w: &str) -> Value {
    match w {
        "true" => Value::Bool(true),
        "false" => Value::Bool(false),
        _ => match w.parse::<f64>() {
            Ok(f) if f.is_finite() && !w.starts_with('+') => Value::Float(f),
            _ => Value::str(w),
        },
    }
}

fn yarn_command(a: &[Value]) -> R<Value> {
    const F: &str = "yarn-command";
    let t = text_of(F, &a[0])?;
    let filled = text::fill(&t, &values(F, &a[1])?);
    let words = text::words(&filled);
    let name = words.first().cloned().unwrap_or_default();
    let args = words.iter().skip(1).map(|w| arg(w)).collect();
    Ok(Value::map(Map::from_distinct(vec![
        (Value::str("name"), Value::str(&name)),
        (Value::str("args"), Value::Vec(args)),
        (Value::str("text"), Value::str(&words.join(" "))),
    ])))
}

fn yarn_str(a: &[Value]) -> R<Value> {
    Ok(Value::str(&display(&a[0])))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prog(src: &str) -> serde_json::Value {
        compile(&[("t".into(), src.into())]).unwrap_or_else(|e| panic!("{}", report(&e)))
    }

    fn fails(src: &str) -> String {
        match compile(&[("t".into(), src.into())]) {
            Ok(p) => panic!("compiled: {p}"),
            Err(e) => report(&e),
        }
    }

    #[test]
    fn a_program() {
        let p = prog(
            "title: Start\n---\n<<declare $gold = 5>>\nMae: Hi! #line:a1\n-> Buy <<if $gold > 2>>\n    <<set $gold -= 3>>\n-> Leave\n<<jump End>>\n===\ntitle: End\n---\nBye.\n===\n",
        );
        assert_eq!(p["vars"]["$gold"], 5.0);
        assert_eq!(p["types"]["$gold"], "number");
        let code = &p["nodes"]["Start"]["code"];
        assert_eq!(code[0]["op"], "line");
        assert_eq!(code[0]["key"], "dialogue.t.a1");
        assert_eq!(code[1]["op"], "options");
        assert_eq!(
            code[1]["items"][0]["cond"],
            serde_json::json!([">", ["var", "$gold"], 2.0])
        );
        assert_eq!(p["lines"]["line:a1"]["text"], "Mae: Hi!");
    }

    #[test]
    fn inference_and_errors() {
        let p = prog(
            "title: Start\n---\n<<set $n = 1>>\n<<if $flag>>\n<<endif>>\n{$s + \"x\"}\n<<set $s = \"a\">>\n===\n",
        );
        assert_eq!(p["types"]["$n"], "number");
        assert_eq!(p["types"]["$flag"], "bool");
        assert_eq!(p["vars"]["$s"], "");
        assert!(
            fails("title: Start\n---\n<<set $n = 1>>\n<<set $n = \"a\">>\n===\n")
                .contains("dialogue/t.yarn:4")
        );
        assert!(
            fails("title: Start\n---\n{$what}\n===\n").contains("can't tell what type $what is")
        );
        assert!(
            fails("title: Start\n---\n<<jump Nowhere>>\n===\n").contains("no node called Nowhere")
        );
        assert!(
            fails("title: A\n---\nx\n===\ntitle: A\n---\ny\n===\n").contains("two nodes called A")
        );
        assert!(
            fails("title: Start\n---\n<<declare $a = $b>>\n<<declare $b = $a>>\n===\n")
                .contains("loop")
        );
    }

    #[test]
    fn enums() {
        let p = prog(
            "title: Start\n---\n<<enum Food>>\n<<case Apple>>\n<<case Pear>>\n<<endenum>>\n<<declare $f = .Pear>>\n<<if $f == Food.Apple>>\n<<endif>>\n===\n",
        );
        assert_eq!(p["vars"]["$f"], "Pear");
        assert_eq!(p["types"]["$f"], "Food");
        assert!(fails("title: Start\n---\n<<enum A>>\n<<case X>>\n<<endenum>>\n<<enum B>>\n<<case X>>\n<<endenum>>\n<<set $a = .X>>\n===\n").contains("could be"));
    }
}
