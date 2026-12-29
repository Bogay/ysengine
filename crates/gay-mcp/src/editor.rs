//! `gay mcp --edit`: the scene editor's commands (`gay edit --cmd`, docs/editor.md) as tools. Most
//! go through one tool, `run`, which takes a list of them; `commands` says what each does, from the
//! table in the docs. A command that an editor plugin describes with parameters is a tool itself.
//!
//! With `--window` the editor is one a person has open ([`Place::Window`]). It says which commands an
//! agent may use there, the window keeps its size, and a new link is made when the last one is gone.

use crate::game_tools::Declared;
use crate::tools::{Tool, check, takes};
use crate::{Answer, Caller, Host, Link, Place, Player};
use base64::Engine;
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

const DOCS: &str = include_str!("../../../docs/editor.md");
/// The most commands in one `run`.
const MOST: u64 = 200;

pub struct Editor {
    host: Box<dyn Host>,
    link: Option<Box<dyn Link>>,
    gone: String,
    /// The commands that send something out of this computer may do so.
    live: bool,
    tools: Vec<Tool>,
    /// The commands of plugins that say what they take.
    own: Vec<Declared>,
    problems: Vec<String>,
    /// Every command, as the editor lists them.
    commands: Vec<Value>,
    changed: bool,
    scenes: Value,
}

/// What every reply has.
fn reply(more: Value) -> Value {
    let mut props = json!({
        "scene": {"type": ["string", "null"], "description": "The open scene."},
        "dirty": {"type": "boolean", "description": "It has changes that `save` has not written yet."}
    });
    if let (Some(p), Value::Object(m)) = (props.as_object_mut(), more) {
        p.extend(m);
    }
    json!({"type": "object", "properties": props})
}

fn list(place: Place) -> Vec<Tool> {
    let mut tools = vec![
        Tool {
            name: "run".into(),
            about: "Run editor commands in order, stopping at the first that fails. Each is a map with its name in `cmd`: {\"cmd\": \"add\", \"entity\": {\"prefab\": \"gem\", \"pos\": [100, 50]}}. `commands` says which there are and what they take. Scene files are written only by {\"cmd\": \"save\"}, and {\"cmd\": \"undo\"} takes a change back. Send many commands in one call.".into(),
            looks: false,
            takes: takes(json!({
                "commands": {"type": "array", "items": {"type": "object"}, "minItems": 1, "maxItems": MOST}
            }), &["commands"]),
            gives: reply(json!({
                "replies": {"type": "array", "items": {"type": "object"}, "description": "What each command that ran replied, with `ok`."},
                "error": {"type": "string", "description": "Why it stopped. The commands with an ok reply are done, those after them did not run."}
            })),
        },
        Tool {
            name: "commands".into(),
            about: "What the editor's commands do and take. Without `names` it lists them all in short; ask for the ones you need by name.".into(),
            looks: true,
            takes: takes(json!({
                "names": {"type": "array", "items": {"type": "string"}, "description": "Commands to describe in full."}
            }), &[]),
            gives: reply(json!({"commands": {"type": "object", "additionalProperties": {"type": "string"}}})),
        },
        Tool {
            name: "picture".into(),
            about: "The editor's window as a PNG: the open scene with the changes so far, drawn by the game itself, and the panel of the picked tool.".into(),
            looks: true,
            takes: takes(json!({
                "size": {"type": "array", "items": {"type": "integer", "minimum": 64, "maximum": 4096}, "minItems": 2, "maxItems": 2, "description": "Its width and height; the last ones without it, 1200 x 720 at first."}
            }), &[]),
            gives: reply(json!({})),
        },
        Tool {
            name: "restart".into(),
            about: "Start the editor again, without the changes that were not saved. It then has the plugins as they are on disk now.".into(),
            looks: false,
            takes: takes(json!({}), &[]),
            gives: reply(json!({})),
        },
    ];
    if place == Place::Window {
        // The person's window is not the agent's to start again.
        tools.retain(|t| t.name != "restart");
        for t in &mut tools {
            match t.name.as_str() {
                "run" => t.about = "Run commands in the open editor in order, stopping at the first that fails. Each is a map with its name in `cmd`: {\"cmd\": \"view\"} tells what the person has selected and looks at, {\"cmd\": \"get\", \"id\": \"gem\"} gives an entity. `commands` says which there are and what they take. Send many commands in one call.".into(),
                "picture" => {
                    t.about = "The person's editor window as a PNG, as they see it now: their scene, camera, selection and panels.".into();
                    t.takes = takes(json!({}), &[]);
                }
                _ => {}
            }
        }
    }
    tools
}

impl Editor {
    pub fn new(host: Box<dyn Host>, live: bool) -> Editor {
        let tools = list(host.place());
        let mut e = Editor { host, link: None, gone: String::new(), live, tools, own: Vec::new(), problems: Vec::new(), commands: Vec::new(), changed: false, scenes: Value::Null };
        e.start();
        e
    }

    fn start(&mut self) {
        self.link = None;
        match self.host.open(1, false) {
            Ok(l) => self.link = Some(l),
            Err(e) => self.gone = e,
        }
        self.scenes = self.ask(&json!({"cmd": "scenes"})).unwrap_or_else(|e| json!({"error": e}));
        // None there: an error the next call gets.
        let _ = self.learn();
    }

    /// Ask the editor for its commands.
    fn learn(&mut self) -> Result<(), String> {
        let listed = self.ask(&json!({"cmd": "commands"}));
        let (listed, gone) = listed.map_or_else(|e| (Value::Null, Err(e)), |l| (l, Ok(())));
        self.commands = listed["commands"].as_array().cloned().unwrap_or_default();
        let (mut own, mut problems) = (Vec::new(), Vec::new());
        for c in self.commands.iter().filter(|c| c.get("about").is_some() && c["sends"] != true) {
            let name = c["name"].as_str().unwrap_or("");
            match Declared::read(name, c, &self.tools, |r| reply(json!({"reply": r}))) {
                Ok(d) => own.push(d),
                Err(e) => problems.push(format!("The command {name} is no tool of its own: {e}.")),
            }
        }
        self.changed |= own != self.own;
        (self.own, self.problems) = (own, problems);
        gone
    }

    fn windowed(&self) -> bool {
        self.host.place() == Place::Window
    }

    fn ask(&mut self, cmd: &Value) -> Result<Value, String> {
        let Some(link) = &mut self.link else {
            let more = if self.windowed() { "" } else { "\n`restart` starts the editor again; changes that were not saved are lost." };
            return Err(format!("{}{more}", self.gone));
        };
        link.ask(cmd).or_else(|e| {
            (self.link, self.gone) = (None, e);
            self.ask(cmd)
        })
    }

    /// Run one command. Err: it did not reach the editor.
    fn send(&mut self, cmd: &Value) -> Result<Value, String> {
        let name = cmd["cmd"].as_str().unwrap_or("");
        if name == "shot" && Path::new(cmd["out"].as_str().unwrap_or("")).is_relative() {
            return Ok(json!({"ok": false, "cmd": name, "error": "the tool `picture` shows the window; a shot into a file wants a whole path in out"}));
        }
        if !self.live && self.commands.iter().any(|c| c["name"] == name && c["sends"] == true) {
            return Ok(json!({"ok": false, "cmd": name, "error": format!("{name} sends the game to a server, which needs `gay mcp --edit --live`")}));
        }
        self.ask(cmd)
    }

    fn run(&mut self, commands: &[Value], caller: &dyn Caller) -> Result<Answer, String> {
        let mut data = json!({"replies": []});
        for (i, c) in commands.iter().enumerate() {
            if caller.cancelled() {
                data["error"] = json!("cancelled");
                break;
            }
            let r = match self.send(c) {
                Ok(r) => r,
                // Those before it are done, and saved if one of them was `save`.
                Err(e) if data["replies"].as_array().is_some_and(|a| !a.is_empty()) => {
                    data["error"] = json!(e);
                    break;
                }
                Err(e) => return Err(e),
            };
            for k in ["scene", "dirty"] {
                if let Some(v) = r.get(k) {
                    data[k] = v.clone();
                }
            }
            let failed = r["ok"] != true;
            if failed {
                data["error"] = r["error"].clone();
            }
            if let Some(a) = data["replies"].as_array_mut() {
                a.push(r);
            }
            caller.at(i + 1, commands.len());
            if failed {
                break;
            }
        }
        Ok(Answer { data, picture: None })
    }

    fn picture(&mut self, size: Option<&Value>) -> Result<Answer, String> {
        let out = Scratch::new();
        let mut cmd = json!({"cmd": "shot", "out": out.0});
        if let Some(s) = size {
            cmd["size"] = s.clone();
        }
        let r = self.ask(&cmd)?;
        if r["ok"] != true {
            return Err(r["error"].as_str().unwrap_or("no picture came").to_string());
        }
        let png = std::fs::read(&out.0).map_err(|e| format!("the picture: {e}"))?;
        let now = self.ask(&json!({"cmd": "scenes"}))?;
        Ok(Answer { data: json!({"scene": now["scene"], "dirty": now["dirty"]}), picture: Some(base64::engine::general_purpose::STANDARD.encode(png)) })
    }

    /// The commands in short, or the named ones in full.
    fn describe(&self, names: Option<&Vec<Value>>) -> Result<Answer, String> {
        let known = |name: &str| self.commands.iter().find(|c| c["name"] == name);
        let mut all = Map::new();
        match names {
            Some(names) => {
                for n in names.iter().filter_map(Value::as_str) {
                    let c = known(n).ok_or(format!("there is no command {n}"))?;
                    all.insert(n.into(), json!(in_full(n).unwrap_or_else(|| declared(c))));
                }
            }
            None => {
                for c in &self.commands {
                    let name = c["name"].as_str().unwrap_or("");
                    let text = c["about"].as_str().map(str::to_string).or_else(|| row(name).map(|(forms, text)| clause(name, forms, text).to_string())).unwrap_or_default();
                    all.insert(name.into(), json!(short(&text)));
                }
            }
        }
        Ok(Answer { data: json!({"commands": all}), picture: None })
    }
}

/// A file for one picture, gone with it.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Scratch {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Scratch(std::env::temp_dir().join(format!("gay-mcp-{}-{n}.png", std::process::id())))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The forms and the text of the table row in docs/editor.md that has `{cmd: name`.
fn row(name: &str) -> Option<(&'static str, &'static str)> {
    let has = |cell: &str| cell.match_indices("{cmd: ").any(|(i, m)| cell[i + m.len()..].strip_prefix(name).is_some_and(|r| r.starts_with([',', '}'])));
    let rows = || DOCS.lines().filter_map(|l| l.strip_prefix("| ")?.strip_suffix(" |")?.split_once("` | ")).filter(|(forms, _)| forms.starts_with("`{cmd: "));
    // A command can also be told of in the row of another.
    rows().find(|(forms, _)| has(forms)).or_else(|| rows().find(|(_, text)| has(text)))
}

fn in_full(name: &str) -> Option<String> {
    row(name).map(|(forms, text)| format!("{forms}`: {text}"))
}

/// A plugin's own words, for a command the docs don't have.
fn declared(c: &Value) -> String {
    match c["about"].as_str() {
        Some(a) => format!("{a} Takes {}.", c.get("params").unwrap_or(&json!({}))),
        None => "Its plugin does not describe it.".into(),
    }
}

/// The part of a row's text for one command: a row with two, `anim-revert` and `anim-rename`, says
/// what each does between semicolons.
fn clause<'a>(name: &str, forms: &str, text: &'a str) -> &'a str {
    let mut names: Vec<&str> = forms.split("{cmd: ").skip(1).filter_map(|f| f.split([',', '}']).next()).collect();
    names.dedup();
    let at = names.iter().position(|n| *n == name).unwrap_or(0);
    text.split("; ").nth(at).unwrap_or(text)
}

/// The first sentence, up to 120 letters.
fn short(text: &str) -> String {
    let end = [". ", "; ", ": ", " ("].iter().filter_map(|m| text.find(m)).min().unwrap_or(text.len());
    let first = text[..end].trim().trim_end_matches('.');
    if first.chars().count() <= 120 { first.into() } else { first.chars().take(117).chain("...".chars()).collect() }
}

impl Player for Editor {
    fn tools(&self) -> Vec<&Tool> {
        self.tools.iter().chain(self.own.iter().map(|d| &d.tool)).collect()
    }

    fn call(&mut self, name: &str, args: &Map<String, Value>, caller: &dyn Caller) -> Result<Answer, String> {
        // The window may have opened, or opened again, since the last call.
        if self.link.is_none() && self.windowed() {
            self.start();
        }
        if let Some(link) = &mut self.link {
            link.begin();
        }
        if let Some(d) = self.own.iter().find(|d| d.tool.name == name) {
            let mut cmd = d.args(args)?;
            cmd["cmd"] = json!(name);
            let r = self.send(&cmd)?;
            if r["ok"] != true {
                return Err(r["error"].as_str().unwrap_or("it failed").to_string());
            }
            return Ok(Answer { data: json!({"scene": r["scene"], "dirty": r["dirty"], "reply": r}), picture: None });
        }
        let Some(tool) = self.tools.iter().find(|t| t.name == name) else {
            return Err(format!("there is no tool \"{name}\""));
        };
        check(tool, args)?;
        let list = |k: &str| args.get(k).and_then(Value::as_array);
        match name {
            "run" => self.run(list("commands").map_or(&[][..], Vec::as_slice), caller),
            "commands" => {
                // What an agent may do in a window is its person's choice, which changes.
                if self.windowed() {
                    self.learn()?;
                }
                self.describe(list("names"))
            }
            "picture" => self.picture(args.get("size")),
            _ => {
                self.start();
                match &self.link {
                    Some(_) => Ok(Answer { data: json!({"scene": self.scenes["scene"], "dirty": false}), picture: None }),
                    None => Err(self.gone.clone()),
                }
            }
        }
    }

    fn tools_changed(&mut self) -> Option<Vec<String>> {
        if !std::mem::take(&mut self.changed) {
            return None;
        }
        let names: Vec<&str> = self.own.iter().map(|d| d.tool.name.as_str()).collect();
        let mut notes = vec![format!("The plugins' tools are now {}.", if names.is_empty() { "none".into() } else { names.join(", ") })];
        notes.extend(self.problems.iter().cloned());
        Some(notes)
    }

    fn instructions(&self) -> String {
        let mut s = String::from(if self.windowed() { "The scene editor of one GAY Engine game, in the window a person has open. {\"cmd\": \"view\"} in `run` tells what they have selected and look at: that is what they mean by \"this\". `commands` lists what you may do there, and `picture` shows their window. They choose whether you may only look or also edit. What one call changes is one undo step for them, so put changes that belong together in one `run`. You can't save: tell them to. Change what they have open, selected or in view only when they ask." } else { "The scene editor of one GAY Engine game, without its window. `run` takes the editor's commands, `commands` describes them and `picture` shows the scene. Nothing is written to a scene file before {\"cmd\": \"save\"}; look at a picture first." });
        match self.scenes["error"].as_str() {
            Some(e) if self.windowed() => s += &format!("\n{e}"),
            Some(e) => s += &format!("\nIt does not start: {e}"),
            None => {
                let names = |k: &str| self.scenes[k].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(", ");
                s += &format!("\nOpen scene: {}. Scenes: {}. Prefabs: {}.", self.scenes["scene"].as_str().unwrap_or("none"), names("scenes"), names("prefabs"));
            }
        }
        for p in &self.problems {
            s += &format!("\n{p}");
        }
        s
    }

    /// The server that plays the game has them; from both, an agent would see each twice.
    fn skills_in(&self) -> Option<&Path> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An editor that ends at the third command it is given after those of the start.
    struct Dies(u32);

    impl Host for Dies {
        fn open(&mut self, _: u64, _: bool) -> Result<Box<dyn Link>, String> {
            Ok(Box::new(Dies(5)))
        }
        fn dir(&self) -> &Path {
            Path::new(".")
        }
    }

    impl Link for Dies {
        fn ask(&mut self, _: &Value) -> Result<Value, String> {
            self.0 -= 1;
            if self.0 == 0 { Err("the editor's process ended".into()) } else { Ok(json!({"ok": true, "scene": "main", "dirty": false})) }
        }
    }

    #[test]
    fn a_run_tells_what_was_done_before_the_editor_ended() {
        let mut e = Editor::new(Box::new(Dies(0)), false);
        let list = vec![json!({"cmd": "save"}); 4];
        let r = e.run(&list, &crate::Nobody).unwrap().data;
        assert_eq!((r["replies"].as_array().unwrap().len(), &r["dirty"]), (2, &json!(false)), "{r}");
        assert!(r["error"].as_str().unwrap().contains("`restart`"), "{r}");
        assert!(e.run(&list, &crate::Nobody).unwrap_err().contains("process ended"), "nothing ran");
    }

    /// A window that is open every second time it is looked for, and answers three commands.
    struct Reopens(u32);

    impl Host for Reopens {
        fn open(&mut self, _: u64, _: bool) -> Result<Box<dyn Link>, String> {
            self.0 += 1;
            if self.0.is_multiple_of(2) { Ok(Box::new(Dies(4))) } else { Err("no window lets an agent in".into()) }
        }
        fn dir(&self) -> &Path {
            Path::new(".")
        }
        fn place(&self) -> Place {
            Place::Window
        }
    }

    #[test]
    fn a_window_is_looked_for_again_and_no_command_is_sent_twice() {
        let mut e = Editor::new(Box::new(Reopens(0)), false);
        assert!(e.instructions().contains("no window lets an agent in"));
        assert!(!e.tools().iter().any(|t| t.name == "restart"));
        let one = json!({"commands": [{"cmd": "view"}]});
        let mut call = || e.call("run", one.as_object().unwrap(), &crate::Nobody);
        assert_eq!(call().unwrap().data["replies"].as_array().unwrap().len(), 1, "it opened");
        assert!(call().unwrap_err().contains("ended"), "the command that found it closed is not sent again");
        assert!(call().unwrap_err().contains("no window"));
        assert!(call().is_ok());
    }

    #[test]
    fn the_docs_say_what_a_command_does() {
        assert!(in_full("add").unwrap().starts_with("`{cmd: add, entity: {...}}`: add an entity"));
        assert!(in_full("redo").unwrap().contains("one step"));
        assert!(in_full("path-close").unwrap().contains("closes the path"), "told of in another's row");
        assert!(row("ad").is_none());
        assert_eq!(short("add an entity; its id is made free"), "add an entity");
        assert_eq!(short("write `animations/<clip>.yaml` (replies once)"), "write `animations/<clip>.yaml`");
        let (forms, text) = row("anim-rename").unwrap();
        assert!(clause("anim-rename", forms, text).starts_with("rename the clip"));
        assert!(list(Place::Here).iter().all(|t| include_str!("../../../docs/mcp.md").contains(&format!("| `{}` |", t.name))));
    }
}
