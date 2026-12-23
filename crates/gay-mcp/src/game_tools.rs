//! The tools a game adds for agents: `plugins: agent:` in its config (docs/plugins/agent.md). Their
//! parameters are the engine's own schemas (`schema-check`), which agents get as JSON Schema.

use crate::tools::{self, Tool, reply};
use gay_schema::check::{Shape, path_text};
use serde_json::{Map, Value, json};

/// Updates a tool may take before it is told to stop, unless its `ticks` says another number.
const TICKS: u64 = 600;
/// The most `ticks` can say.
const MOST_TICKS: u64 = 36_000;

/// A tool as its author declared it: a game's, or an editor plugin's command.
#[derive(Debug, PartialEq)]
pub struct Declared {
    pub tool: Tool,
    params: Shape,
}

#[derive(Debug, PartialEq)]
pub struct GameTool {
    pub tool: Declared,
    pub ticks: usize,
}

#[derive(Debug, Default, PartialEq)]
pub struct GameTools {
    /// What the game says to an agent before it plays.
    pub guide: String,
    pub tools: Vec<GameTool>,
    /// What is wrong with the tools left out.
    pub problems: Vec<String>,
}

impl GameTools {
    /// Read the config of the `agent` package. A tool with a mistake is left out, with the reason.
    pub fn read(config: &Value) -> GameTools {
        let mut all = GameTools { guide: config["guide"].as_str().unwrap_or("").trim().to_string(), ..Default::default() };
        match &config["tools"] {
            Value::Null => {}
            Value::Object(m) => {
                for (name, t) in m {
                    match GameTool::read(name, t) {
                        Ok(t) => all.tools.push(t),
                        Err(e) => all.problems.push(format!("The game's tool {name} is left out: {e}.")),
                    }
                }
            }
            other => all.problems.push(format!("The game's tools are a map of name to tool, not {other}.")),
        }
        all
    }
}

impl Declared {
    /// Read `about`, `params` and `returns`. `taken`: the names that are not free. `gives` puts the
    /// schema of what it returns in that of the whole reply.
    pub fn read(name: &str, t: &Value, taken: &[Tool], gives: impl Fn(Value) -> Value) -> Result<Declared, String> {
        let named = name.len() <= 64 && name.starts_with(|c: char| c.is_ascii_alphabetic()) && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        if !named {
            return Err("a name is up to 64 letters, digits, - and _".into());
        }
        if taken.iter().any(|t| t.name == name) {
            return Err("gay mcp has a tool of this name".into());
        }
        let about = t["about"].as_str().map(str::trim).filter(|s| !s.is_empty()).ok_or("it wants an about, which tells the agent what it does")?;
        let params = match &t["params"] {
            Value::Null => json!({}),
            p => p.clone(),
        };
        let params = Shape::read(&json!({"type": "map", "extra": false, "keys": params})).map_err(|e| format!("params: {}", e.trim_start_matches("keys.")))?;
        let returns = match &t["returns"] {
            Value::Null => json!({}),
            r => Shape::read(r).map_err(|e| format!("returns: {e}"))?.json_schema(),
        };
        Ok(Declared { tool: Tool { name: name.into(), about: about.into(), looks: false, takes: params.json_schema(), gives: gives(returns) }, params })
    }

    /// The arguments as the author gets them, with the defaults filled in.
    pub fn args(&self, args: &Map<String, Value>) -> Result<Value, String> {
        let args = Value::Object(args.clone());
        let wrong: Vec<String> = self.params.check(&args).iter().map(|p| format!("{} {}", path_text(&p.path), p.message)).collect();
        if wrong.is_empty() { Ok(self.params.fill(&args)) } else { Err(format!("{}: {}", self.tool.name, wrong.join("; "))) }
    }
}

impl GameTool {
    fn read(name: &str, t: &Value) -> Result<GameTool, String> {
        let m = t.as_object().ok_or("it wants a map with about and params")?;
        if let Some(k) = m.keys().find(|k| !["about", "params", "returns", "ticks"].contains(&k.as_str())) {
            return Err(format!("it has no key {k}, only about, params, returns and ticks"));
        }
        let gives = |returns| reply(json!({"ran": {"type": "integer", "description": "Updates that ran until the answer."}, "value": returns}));
        let tool = Declared::read(name, t, &tools::list(false), gives)?;
        let ticks = match &t["ticks"] {
            Value::Null => TICKS,
            n => n.as_u64().filter(|n| (1..=MOST_TICKS).contains(n)).ok_or(format!("ticks is 1 to {MOST_TICKS}, not {n}"))?,
        };
        Ok(GameTool { tool, ticks: ticks as usize })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tool_is_read_checked_and_filled() {
        let all = GameTools::read(&json!({"guide": " Reach the flag. ", "tools": {
            "go": {"about": "Walk.", "params": {"x": "int", "how": {"type": "string", "optional": true, "default": "walk"}}, "returns": "bool", "ticks": 90}
        }}));
        assert_eq!((all.guide.as_str(), all.problems.len()), ("Reach the flag.", 0));
        let go = &all.tools[0];
        assert_eq!((go.ticks, &go.tool.tool.gives["properties"]["value"]), (90, &json!({"type": "boolean"})));
        assert_eq!(go.tool.args(json!({"x": 3}).as_object().unwrap()).unwrap(), json!({"x": 3, "how": "walk"}));
        assert_eq!(go.tool.args(json!({"y": 3}).as_object().unwrap()).unwrap_err().matches("go: ").count(), 1);
    }

    #[test]
    fn a_tool_with_a_mistake_is_left_out_with_the_reason() {
        let why = |name: &str, t: Value| {
            let all = GameTools::read(&json!({"tools": {name: t}}));
            assert!(all.tools.is_empty());
            all.problems[0].clone()
        };
        assert!(why("step", json!({"about": "a"})).contains("has a tool of this name"));
        assert!(why("go there", json!({"about": "a"})).contains("letters, digits"));
        assert!(why("go", json!({})).contains("wants an about"));
        assert!(why("go", json!({"about": "a", "param": {}})).contains("no key param"));
        assert!(why("go", json!({"about": "a", "params": {"x": "integer"}})).contains("params: x: type is one of"));
        assert!(why("go", json!({"about": "a", "ticks": 0})).contains("ticks is 1 to 36000"));
    }
}
