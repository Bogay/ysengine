//! IR types: the op stream as Typst emits it, and the linked story.ir.json.

use crate::expr::{Expr, Value, VarType};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use std::collections::BTreeMap;

pub const IR_VERSION: &str = "1.1-poc";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChoiceOpt {
    /// Rich-text AST (plan §3.5).
    pub text: Json,
    pub to: String,
    #[serde(default)]
    pub when: Option<Expr>,
    /// Writer-pinned id; overrides the hash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default)]
    pub line_id: String,
    #[serde(default)]
    pub plain: String,
    /// Terms the option's text mentions (filled by the linker).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub terms: Vec<TermRef>,
}

/// One mention of a term, found by the linker.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TermRef {
    pub term: String,
    /// The text as written (a name, or the body of a `#t`).
    pub text: String,
    /// How it was found: `marked` (`#t`), `speaker`, or `text` (auto-detected).
    pub how: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    Declare {
        name: String,
        #[serde(rename = "type")]
        ty: VarType,
        init: Value,
    },
    /// A character the engine can put on stage, with an image per pose.
    Character {
        id: String,
        name: String,
        #[serde(default)]
        color: Option<String>,
        poses: BTreeMap<String, String>,
        /// When the player may hear this character's name: makes the
        /// character a term (see `Term`) named by `name` and `aliases`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        known: Option<Expr>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        aliases: Vec<String>,
    },
    /// A term the player must learn before the story may mention it: a
    /// name, place, item or mechanic. Every mention (a `#t` mark, a speaker
    /// name, or one of `names` found in shown text) must happen where
    /// `known` holds; the verifier proves it, debug VMs assert it.
    Term {
        id: String,
        names: Vec<String>,
        known: Expr,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<String>,
        /// Match Latin names case-sensitively. By default "soot" also
        /// matches "Soot" (ASCII letters only).
        #[serde(default, rename = "match-case", skip_serializing_if = "std::ops::Not::not")]
        match_case: bool,
    },
    /// A rule: for each subject, a condition that must hold at every site
    /// of the listed kinds that concerns that subject. Site selectors:
    /// `speak` (the subject, a character, speaks), `stage` (`show`, `move`
    /// or `pose` of the subject), `stage-arg:<kind>.<arg>` (a `<kind>`
    /// stage command whose `<arg>` is or lists the subject), `mention`
    /// (the subject, a term, is shown).
    Rule {
        name: String,
        subjects: BTreeMap<String, Expr>,
        sites: Vec<String>,
    },
    /// A sprite-sheet animation: `frames` equal frames side by side.
    Animation {
        id: String,
        sheet: String,
        frames: u32,
        #[serde(default = "default_fps")]
        fps: u32,
        #[serde(default, rename = "loop")]
        looped: bool,
    },
    /// A variable only the engine writes, at `input` ops (plan §3.2).
    External {
        name: String,
        #[serde(rename = "type")]
        ty: VarType,
        init: Value,
        /// Values the engine may write; all of the type's values if absent.
        /// Lets `init` be a "not yet" value the engine never produces.
        #[serde(default)]
        writes: Option<Vec<Value>>,
    },
    SceneBegin {
        name: String,
        #[serde(default)]
        requires: Option<Expr>,
        #[serde(default)]
        ensures: Option<Expr>,
        /// This scene is an event the engine can fire at a `dispatch`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        event: Option<EventMeta>,
        /// This scene is an ending chosen by `finale`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ending: Option<EndingMeta>,
        /// Warning codes silenced in this scene (`#scene(suppress: ...)`);
        /// the verifier counts them, and warns about one that matches nothing.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        suppress: Vec<String>,
    },
    SceneEnd {
        name: String,
    },
    Label {
        name: String,
    },
    Say {
        speaker: String,
        /// The speaker as a character (or term) id; the linker fills in
        /// `speaker` from it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        speaker_ref: Option<String>,
        #[serde(default)]
        mood: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default)]
        line_id: String,
        #[serde(default)]
        plain: String,
        text: Json,
        /// Terms the line mentions, its speaker included (filled by the linker).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        terms: Vec<TermRef>,
    },
    Narrate {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default)]
        line_id: String,
        #[serde(default)]
        plain: String,
        text: Json,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        terms: Vec<TermRef>,
    },
    Set {
        var: String,
        expr: Expr,
    },
    Jump {
        target: String,
        #[serde(default)]
        when: Option<Expr>,
    },
    Branch {
        cond: Expr,
        then: String,
        #[serde(rename = "else")]
        otherwise: String,
    },
    Choice {
        options: Vec<ChoiceOpt>,
        /// Writer-pinned op id; overrides the hash.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default)]
        op_id: String,
    },
    Stage {
        kind: String,
        #[serde(default)]
        args: Json,
        #[serde(default)]
        wait: bool,
        /// Terms its text arguments (e.g. a dice `title`) mention, filled
        /// by the linker; each must be known when the command runs.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        terms: Vec<TermRef>,
        /// Op id for saves (filled by the linker, waiting commands only).
        #[serde(default, skip_serializing_if = "String::is_empty")]
        op_id: String,
    },
    Assume {
        expr: Expr,
    },
    /// An obligation stated directly: `expr` must hold here. Unlike
    /// `assume` (a fact the verifier takes), the verifier proves it on
    /// every path, and debug VMs assert it. `rule` names it in messages.
    Check {
        expr: Expr,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rule: Option<String>,
    },
    /// `#unreachable()`: the verifier proves no path gets here (E250, with
    /// the path when one does); a VM that gets here stops with an error.
    Unreachable,
    /// Suspend until the engine writes the external `var` (e.g. a minigame result).
    Input {
        var: String,
        /// Op id for saves (filled by the linker): where a snapshot stops.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        op_id: String,
    },
    /// Hand control to the engine, which fires one available event of
    /// `hook` (or, with `idle`, none). The event's `back` returns here.
    Dispatch {
        hook: String,
        #[serde(default)]
        idle: bool,
        /// What the engine shows for this moment (e.g. "江湖"); opaque.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        /// Terms the title mentions (filled by the linker).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        terms: Vec<TermRef>,
        /// Op id for saves (filled by the linker): where a snapshot stops.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        op_id: String,
    },
    /// End an event: return to just after the `dispatch` that fired it.
    Back,
    /// Go to the highest-priority ending whose condition holds.
    Finale,
    End {
        #[serde(default)]
        ending: Option<String>,
        /// Op id for saves (filled by the linker): where a snapshot stops.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        op_id: String,
    },
}

impl Op {
    pub fn name(&self) -> &'static str {
        match self {
            Op::Declare { .. } => "declare",
            Op::Character { .. } => "character",
            Op::Animation { .. } => "animation",
            Op::Term { .. } => "term",
            Op::Rule { .. } => "rule",
            Op::External { .. } => "external",
            Op::Input { .. } => "input",
            Op::Dispatch { .. } => "dispatch",
            Op::Back => "back",
            Op::Finale => "finale",
            Op::SceneBegin { .. } => "scene_begin",
            Op::SceneEnd { .. } => "scene_end",
            Op::Label { .. } => "label",
            Op::Say { .. } => "say",
            Op::Narrate { .. } => "narrate",
            Op::Set { .. } => "set",
            Op::Jump { .. } => "jump",
            Op::Branch { .. } => "branch",
            Op::Choice { .. } => "choice",
            Op::Stage { .. } => "stage",
            Op::Assume { .. } => "assume",
            Op::Check { .. } => "check",
            Op::Unreachable => "unreachable",
            Op::End { .. } => "end",
        }
    }

    /// The op's id if the VM can stop here (a line, a choice, a waiting
    /// stage command, an input, a dispatch or an end): a snapshot names
    /// its position by this id, never by pc.
    pub fn op_id(&self) -> Option<&str> {
        let id = match self {
            Op::Say { line_id, .. } | Op::Narrate { line_id, .. } => line_id,
            Op::Choice { op_id, .. } => op_id,
            Op::Stage { wait: true, op_id, .. } | Op::Input { op_id, .. } | Op::Dispatch { op_id, .. } | Op::End { op_id, .. } => op_id,
            _ => return None,
        };
        (!id.is_empty()).then_some(id.as_str())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VarDecl {
    #[serde(rename = "type")]
    pub ty: VarType,
    pub init: Value,
    /// Written only by the engine at `input` ops.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub external: bool,
    /// For externals: the values the engine may write (None: the whole type).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub writes: Option<Vec<Value>>,
}

fn default_fps() -> u32 {
    12
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CharacterInfo {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Pose name -> image path (relative to the game's asset folder).
    pub poses: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AnimationInfo {
    pub sheet: String,
    pub frames: u32,
    pub fps: u32,
    #[serde(default, rename = "loop")]
    pub looped: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TermInfo {
    pub names: Vec<String>,
    pub known: Expr,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Names match case-sensitively. Character names always do; other
    /// terms match ASCII letters case-insensitively unless this is set.
    #[serde(default, rename = "match-case", skip_serializing_if = "std::ops::Not::not")]
    pub match_case: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RuleInfo {
    pub subjects: BTreeMap<String, Expr>,
    pub sites: Vec<String>,
}

/// One place where a rule applies to a subject (resolved by the linker).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RuleSite {
    pub rule: String,
    pub subject: String,
    /// Applies only when this holds (a choice option's or menu event's `when`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guard: Option<Expr>,
    /// Applies only when this hook's dispatch menu is shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub menu: Option<String>,
    /// Where, for messages.
    pub site: String,
}

/// Where characters and animations can stand.
pub const POSITIONS: [&str; 5] = ["far-left", "left", "center", "right", "far-right"];
pub const TRANSITIONS: [&str; 3] = ["none", "fade", "slide"];

/// Trigger data of an event scene (plan: "Level A" engine-driven events).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EventMeta {
    pub hook: String,
    /// Where the engine shows it (a map location); opaque to the VM.
    #[serde(default)]
    pub at: Option<String>,
    /// What the engine shows for it.
    #[serde(default)]
    pub title: Option<String>,
    /// When it can fire (`once` is already folded in by the DSL).
    #[serde(default)]
    pub when: Option<Expr>,
    /// Fires by itself, before the player gets a choice.
    #[serde(default)]
    pub auto: bool,
    /// For an `auto` event: its `back` returns to the dispatch itself, not
    /// past it, so the player still gets the menu (or the next forced
    /// event fires) instead of the interruption using up the dispatch.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub then_choose: bool,
    #[serde(default)]
    pub priority: i64,
    /// Terms its `title` and `at` mention, shown on the dispatch menu
    /// (filled by the linker).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub terms: Vec<TermRef>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EndingMeta {
    #[serde(default)]
    pub when: Option<Expr>,
    #[serde(default)]
    pub priority: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EventInfo {
    pub name: String,
    #[serde(flatten)]
    pub meta: EventMeta,
    /// pc of the event's scene_begin.
    pub entry: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EndingInfo {
    pub name: String,
    #[serde(flatten)]
    pub meta: EndingMeta,
    pub entry: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SceneInfo {
    pub name: String,
    pub begin: usize,
    pub end: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Ir {
    pub ir_version: String,
    pub script_id: String,
    pub content_hash: String,
    pub vars: BTreeMap<String, VarDecl>,
    pub ops: Vec<Op>,
    pub labels: BTreeMap<String, usize>,
    pub op_ids: BTreeMap<String, usize>,
    pub scenes: Vec<SceneInfo>,
    /// Event scenes, in script order.
    #[serde(default)]
    pub events: Vec<EventInfo>,
    /// Ending scenes, in script order.
    #[serde(default)]
    pub endings: Vec<EndingInfo>,
    /// Characters for `show`/`hide`/`move`/`pose` stage commands, by id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub characters: BTreeMap<String, CharacterInfo>,
    /// Animations for `anim` stage commands, by id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub animations: BTreeMap<String, AnimationInfo>,
    /// Terms the story may mention only once they are known, by id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub terms: BTreeMap<String, TermInfo>,
    /// Rules, by name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub rules: BTreeMap<String, RuleInfo>,
    /// Where rules apply, by op (pc), in a fixed order per op.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub rule_sites: BTreeMap<usize, Vec<RuleSite>>,
}

impl Ir {
    /// Variables in a fixed order; VM and analysis states index into this.
    pub fn var_names(&self) -> Vec<String> {
        self.vars.keys().cloned().collect()
    }
    pub fn scene_of(&self, pc: usize) -> Option<usize> {
        self.scenes.iter().position(|s| s.begin <= pc && pc <= s.end)
    }
    pub fn target(&self, name: &str) -> usize {
        self.labels[name]
    }
    /// Events of a hook, highest priority first, then script order.
    pub fn events_of(&self, hook: &str) -> Vec<&EventInfo> {
        let mut v: Vec<&EventInfo> = self.events.iter().filter(|e| e.meta.hook == hook).collect();
        v.sort_by_key(|e| std::cmp::Reverse(e.meta.priority));
        v
    }
    /// Endings, highest priority first, then script order.
    pub fn endings_by_priority(&self) -> Vec<&EndingInfo> {
        let mut v: Vec<&EndingInfo> = self.endings.iter().collect();
        v.sort_by_key(|e| std::cmp::Reverse(e.meta.priority));
        v
    }
    /// The event scene a pc belongs to, if any.
    pub fn event_of(&self, pc: usize) -> Option<&EventInfo> {
        let si = self.scene_of(pc)?;
        self.events.iter().find(|e| e.entry == self.scenes[si].begin)
    }
}

/// The `with` expressions of a stage command's arguments: values the script
/// computes from its state and hands to the engine, e.g.
/// `#stage("battle", wait: true, with: (atk: add(10, v("sword"))))`.
/// Everything else in `args` is opaque data for the engine.
pub fn stage_with(args: &Json) -> Result<Vec<(String, Expr)>, String> {
    match args.get("with") {
        None | Some(Json::Null) => Ok(Vec::new()),
        Some(Json::Object(m)) => m
            .iter()
            .map(|(k, v)| Expr::try_from(v.clone()).map(|e| (k.clone(), e)).map_err(|e| format!("stage `with.{k}`: {e}")))
            .collect(),
        Some(_) => Err("stage `with` must be a dictionary of expressions".into()),
    }
}

/// Flatten a rich-text AST to a plain string (for hashing and CSV export).
pub fn plain_text(node: &Json) -> String {
    let mut s = String::new();
    fn go(n: &Json, s: &mut String) {
        match n.get("t").and_then(|t| t.as_str()) {
            Some("text") => s.push_str(n["s"].as_str().unwrap_or("")),
            Some("var") => {
                s.push('{');
                s.push_str(n["name"].as_str().unwrap_or("?"));
                s.push('}')
            }
            Some("br") => s.push('\n'),
            Some("pause") => {}
            _ => {
                if let Some(cs) = n.get("c").and_then(|c| c.as_array()) {
                    cs.iter().for_each(|c| go(c, s))
                }
            }
        }
    }
    go(node, &mut s);
    s
}
