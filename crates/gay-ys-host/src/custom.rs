//! Custom rules a game (or a downstream project) writes in its
//! `lint.yaml`, in the shape of ast-grep and Semgrep rules:
//!
//! ```yaml
//! custom:
//!   - id: my-game/no-raw-draw
//!     group: engine
//!     message: draw sprites with sprite-at so they sort by layer
//!     pattern: draw-image($$$)
//!     not-inside: defn sprite-at
//!     fix: sprite-at($$$)
//! ```
//!
//! A pattern is YS, compiled like the game's code and matched against the
//! Clojure each file compiles to, so it matches however the call is written
//! (`draw-image(a b)`, `a.draw-image(b)`, `draw-image: a b`). `$X` matches
//! any one form (the same one each time it appears), `$_` any one form, and
//! `$$$` any number of forms. `inside` and `not-inside` take a pattern, or
//! `defn NAME` for the body of that function. The message may name the
//! metavariables (`$X`). A fix is a YS template using them, offered as the
//! LSP's quick fix on a call written on one line; `gay-engine lint --fix`
//! doesn't make custom fixes, since nothing proves they keep the meaning.

use serde_json::Value as Json;
use std::collections::HashMap;
use std::rc::Rc;
use gay_ys::value::Value;

/// The keys a custom rule can have.
const KEYS: &[&str] = &["id", "group", "level", "message", "pattern", "function", "inside", "not-inside", "fix"];

/// What `$$$` and `$_` become, so that the front end reads the pattern.
const REST: &str = "$zzrest";
const ANY: &str = "$zzany";

/// Where a rule's matches must be, or must not be.
#[derive(Clone, Debug)]
enum Within {
    /// The body of `defn NAME`.
    Defn(String),
    Pattern(Value),
}

/// A custom rule from lint.yaml.
#[derive(Clone, Debug)]
pub struct Custom {
    pub id: String,
    pub group: String,
    /// Its level when nothing else sets it (`level:`, else the group's).
    pub level: Option<crate::rules::Level>,
    pub message: String,
    /// What it matches; none: every call (a `function` rule decides).
    pattern: Option<Value>,
    /// A YS rule function (`lint/*.ys`, rulefns.rs) that decides each match.
    pub function: Option<String>,
    /// The package whose lint.yaml it came from, or the native plugin
    /// (none: the game's).
    pub owner: Option<String>,
    /// A native plugin's check (gay-plugin `NativeRule`), which decides
    /// each match in place of a rule function.
    pub native: Option<NativeCheck>,
    inside: Option<Within>,
    not_inside: Option<Within>,
    pub fix: Option<String>,
}

/// One match: where (the Clojure offset of the list it is in) and what the
/// metavariables are.
pub struct Found {
    pub off: usize,
    pub rule: usize,
    pub msg: String,
    pub binds: HashMap<String, Value>,
    /// What to point at (a native rule's `LintHit::near`).
    pub near: Option<(String, usize)>,
}

/// A native rule's check.
pub type NativeCheck = fn(&Value, &gay_plugin::LintCtx) -> Option<gay_plugin::LintHit>;

/// A native plugin's rule as a custom rule: id `plugin/id`, owned by the
/// plugin. A pattern that doesn't compile is a bug in the plugin.
pub fn native(plugin: &str, r: &gay_plugin::NativeRule) -> Result<Custom, String> {
    let id = format!("{plugin}/{}", r.id);
    if crate::rules::group(r.group).is_none() {
        return Err(format!("{id}: no group is called {}", r.group));
    }
    let pattern = if r.pattern.is_empty() { None } else { Some(compile(r.pattern).map_err(|e| format!("{id}: the pattern doesn't compile: {e}"))?) };
    Ok(Custom {
        id,
        group: r.group.to_string(),
        level: None,
        message: r.summary.to_string(),
        pattern,
        function: None,
        owner: Some(plugin.to_string()),
        native: Some(r.check),
        inside: None,
        not_inside: None,
        fix: None,
    })
}

/// pattern's `$$$` and `$_` spelled so the front end reads them.
fn spell(pattern: &str) -> String {
    let mut out = String::new();
    let cs: Vec<char> = pattern.chars().collect();
    let mut i = 0;
    while i < cs.len() {
        if cs[i..].starts_with(&['$', '$', '$']) {
            out.push_str(REST);
            i += 3;
        } else if cs[i..].starts_with(&['$', '_']) && cs.get(i + 2).is_none_or(|c| !(c.is_alphanumeric() || *c == '-' || *c == '_')) {
            out.push_str(ANY);
            i += 2;
        } else {
            out.push(cs[i]);
            i += 1;
        }
    }
    out
}

/// A YS pattern as the form it compiles to.
fn compile(pattern: &str) -> Result<Value, String> {
    let src = format!("!ys-0\n=>: {}\n", spell(pattern.trim()));
    let clj = gay_ys_front::compile(&src).map_err(|e| crate::front_message(&e.message, true))?;
    let (forms, _) = gay_ys::reader::read_all_with_offsets(&clj).map_err(|e| format!("{e:?}"))?;
    let last = forms.last().ok_or("an empty pattern")?;
    // `(+++ form)`: the front end's wrapper for the last top-level form.
    match last {
        Value::List(l) if l.as_slice().first().and_then(Value::as_sym) == Some("+++") && l.as_slice().len() == 2 => Ok(l.as_slice()[1].clone()),
        other => Ok(other.clone()),
    }
}

fn within(text: &str) -> Result<Within, String> {
    let t = text.trim();
    if let Some(name) = t.strip_prefix("defn ") {
        let name = name.split(['(', ' ', ':']).next().unwrap_or("").trim();
        if name.is_empty() {
            return Err("`defn` needs a name (`defn sprite-at`)".to_string());
        }
        return Ok(Within::Defn(name.to_string()));
    }
    compile(t).map(Within::Pattern)
}

/// lint.yaml's `custom` list: the rules, and what is wrong with any that
/// can't be read (each skipped).
pub fn parse(list: &Json, problems: &mut Vec<String>) -> Vec<Custom> {
    parse_for(list, problems, None)
}

/// [`parse`] for a package's lint.yaml (owner): its ids are `owner/...`,
/// and a bare id gets that prefix.
pub fn parse_for(list: &Json, problems: &mut Vec<String>, owner: Option<&str>) -> Vec<Custom> {
    let Some(items) = list.as_array() else {
        problems.push("custom should be a list of rules".to_string());
        return Vec::new();
    };
    let mut out: Vec<Custom> = Vec::new();
    for (i, it) in items.iter().enumerate() {
        let s = |k: &str| it.get(k).and_then(Json::as_str).map(str::to_string);
        let Some(mut id) = s("id") else {
            problems.push(format!("custom rule {}: it needs an id (game/rule-name)", i + 1));
            continue;
        };
        if let Some(o) = owner {
            if !id.contains('/') {
                id = format!("{o}/{id}");
            } else if !id.starts_with(&format!("{o}/")) {
                problems.push(format!("custom rule {id}: a package's rules are named {o}/..., so it is skipped"));
                continue;
            }
        }
        // Unknown keys first, so a misspelt `pattern` is named as such.
        for k in it.as_object().into_iter().flatten().map(|(k, _)| k) {
            if !KEYS.contains(&k.as_str()) {
                problems.push(format!("custom rule {id}: unknown key {k} ({})", KEYS.join(", ")));
            }
        }
        let mut bad = |m: String| problems.push(format!("custom rule {id}: {m}"));
        if !id.split_once('/').is_some_and(|(ns, name)| !ns.is_empty() && !name.is_empty()) || crate::rules::rule(&id).is_some() {
            bad("the id should be namespaced, like my-game/rule-name, so it can't clash with a built-in rule".to_string());
            continue;
        }
        if out.iter().any(|c| c.id == id) {
            bad("defined twice; the first one is used".to_string());
            continue;
        }
        let group = s("group").unwrap_or_else(|| "suspicious".to_string());
        if crate::rules::group(&group).is_none() {
            let all: Vec<&str> = crate::rules::GROUPS.iter().map(|g| g.id).collect();
            bad(format!("no group is called {group} ({})", all.join(", ")));
            continue;
        }
        let level = match it.get("level") {
            None => None,
            Some(l) => match l.as_str().and_then(crate::rules::Level::parse) {
                Some(l) => Some(l),
                None => {
                    bad(format!("{l} is not a level (off, info, warning, error)"));
                    continue;
                }
            },
        };
        let function = s("function");
        if function.as_ref().is_some_and(|f| f.is_empty() || !f.chars().all(name_char)) {
            bad(format!("function {} is not a YS name", function.as_deref().unwrap_or("")));
            continue;
        }
        let p = s("pattern").unwrap_or_default();
        if p.is_empty() && function.is_none() {
            bad("it needs a pattern, a function, or both".to_string());
            continue;
        }
        let pattern = if p.is_empty() {
            None
        } else {
            match compile(&p) {
                Ok(v) => Some(v),
                Err(e) => {
                    bad(format!("the pattern doesn't compile: {e}"));
                    continue;
                }
            }
        };
        let mut ctx = |k: &str| -> Result<Option<Within>, ()> {
            match s(k) {
                None => Ok(None),
                Some(t) => within(&t).map(Some).map_err(|e| problems.push(format!("custom rule {id}: {k} doesn't compile: {e}"))),
            }
        };
        let (Ok(inside), Ok(not_inside)) = (ctx("inside"), ctx("not-inside")) else { continue };
        let message = s("message").unwrap_or_else(|| if p.is_empty() { id.clone() } else { format!("matches {p}") });
        out.push(Custom { id, group, level, message, pattern, function, owner: owner.map(str::to_string), native: None, inside, not_inside, fix: s("fix") });
    }
    out
}

/// Whether v matches pattern p, adding to binds.
fn matches(p: &Value, v: &Value, binds: &mut HashMap<String, Value>) -> bool {
    match p {
        Value::Sym(s) if &**s == ANY => true,
        Value::Sym(s) if s.starts_with('$') && s.len() > 1 && &**s != REST => match binds.get(&**s) {
            Some(b) => b == v,
            None => {
                binds.insert(s.to_string(), v.clone());
                true
            }
        },
        Value::List(pl) => match v {
            Value::List(vl) => seq(pl.as_slice(), vl.as_slice(), binds),
            _ => false,
        },
        Value::Vec(pv) => match v {
            Value::Vec(vv) => seq(&pv.iter().cloned().collect::<Vec<_>>(), &vv.iter().cloned().collect::<Vec<_>>(), binds),
            _ => false,
        },
        _ => p == v,
    }
}

/// Items ps match items vs, `$$$` taking any run.
fn seq(ps: &[Value], vs: &[Value], binds: &mut HashMap<String, Value>) -> bool {
    match ps.first() {
        None => vs.is_empty(),
        Some(Value::Sym(s)) if &**s == REST => (0..=vs.len()).any(|k| {
            let mut b = binds.clone();
            if seq(&ps[1..], &vs[k..], &mut b) {
                *binds = b;
                true
            } else {
                false
            }
        }),
        Some(p) => {
            let Some(v) = vs.first() else { return false };
            let mut b = binds.clone();
            if matches(p, v, &mut b) && seq(&ps[1..], &vs[1..], &mut b) {
                *binds = b;
                true
            } else {
                false
            }
        }
    }
}

fn is_within(w: &Within, v: &Value) -> bool {
    match w {
        Within::Defn(name) => match v {
            Value::List(l) => {
                let xs = l.as_slice();
                matches!(xs.first().and_then(Value::as_sym), Some("defn" | "defn-")) && xs.get(1).and_then(Value::as_sym) == Some(name.as_str())
            }
            _ => false,
        },
        Within::Pattern(p) => matches(p, v, &mut HashMap::new()),
    }
}

/// The matches of rules in clj.
pub fn find(clj: &str, rules: &[Custom]) -> Vec<Found> {
    find_with(clj, "", rules, &mut |_, _, _, _| Some(None))
}

/// What a rule function says about a match: no problem (None), the rule's
/// message (Some(None)), or its own (Some(Some(msg))). It is given the rule,
/// the form, the metavariables and the top-level `defn` the form is in.
pub type Decide<'a> = dyn FnMut(&Custom, &Value, &HashMap<String, Value>, &str) -> Option<Option<String>> + 'a;

/// [`find`], asking decide about the matches of rules with a `function`
/// and native rules' checks about theirs; file is the file clj is.
pub fn find_with(clj: &str, file: &str, rules: &[Custom], decide: &mut Decide) -> Vec<Found> {
    if rules.is_empty() {
        return Vec::new();
    }
    let Ok((forms, lists)) = gay_ys::reader::read_all_with_offsets(clj) else { return Vec::new() };
    let at: HashMap<usize, usize> = lists.into_iter().collect();
    let mut out = Vec::new();
    let mut stack: Vec<Value> = Vec::new();
    #[allow(clippy::too_many_arguments)]
    fn walk(v: &Value, off: usize, at: &HashMap<usize, usize>, file: &str, rules: &[Custom], stack: &mut Vec<Value>, out: &mut Vec<Found>, decide: &mut Decide) {
        let off = match v {
            Value::List(l) => at.get(&(Rc::as_ptr(&l.items) as usize)).copied().unwrap_or(off),
            _ => off,
        };
        for (i, r) in rules.iter().enumerate() {
            let mut binds = HashMap::new();
            let hit = match &r.pattern {
                Some(p) => matches(p, v, &mut binds),
                // A native rule with no pattern sees every form.
                None => r.native.is_some() || matches!(v, Value::List(_)),
            };
            if !hit {
                continue;
            }
            if r.inside.as_ref().is_some_and(|w| !stack.iter().any(|a| is_within(w, a))) || r.not_inside.as_ref().is_some_and(|w| stack.iter().any(|a| is_within(w, a))) {
                continue;
            }
            let mut near = None;
            let own = if let Some(check) = r.native {
                let defn = stack.first().and_then(top_defn).unwrap_or_default();
                match check(v, &gay_plugin::LintCtx { file, defn: &defn, binds: &binds }) {
                    None => continue,
                    Some(h) => {
                        near = h.near;
                        Some(h.message)
                    }
                }
            } else if r.function.is_some() {
                let defn = stack.first().and_then(top_defn).unwrap_or_default();
                match decide(r, v, &binds, &defn) {
                    None => continue,
                    Some(m) => m,
                }
            } else {
                None
            };
            let mut msg = own.unwrap_or_else(|| r.message.clone());
            let mut names: Vec<&String> = binds.keys().collect();
            // `$AB` before `$A`.
            names.sort_by_key(|n| std::cmp::Reverse(n.len()));
            for n in names {
                msg = msg.replace(n.as_str(), &gay_ys::value::pr_str(&binds[n]));
            }
            out.push(Found { off, rule: i, msg, binds, near });
        }
        let kids: Vec<Value> = match v {
            Value::List(l) => l.as_slice().to_vec(),
            Value::Vec(xs) => xs.iter().cloned().collect(),
            Value::Map(m) => m.iter().flat_map(|(k, x)| [k.clone(), x.clone()]).collect(),
            Value::Set(s) => s.iter().cloned().collect(),
            _ => return,
        };
        stack.push(v.clone());
        for k in &kids {
            walk(k, off, at, file, rules, stack, out, decide);
        }
        stack.pop();
    }
    for f in &forms {
        walk(f, 0, &at, file, rules, &mut stack, &mut out, decide);
    }
    out
}

/// The name a top-level form defines with `defn` (inside `(+++ ...)` too).
fn top_defn(v: &Value) -> Option<String> {
    let Value::List(l) = v else { return None };
    let xs = l.as_slice();
    match xs.first().and_then(Value::as_sym)? {
        "defn" | "defn-" => xs.get(1).and_then(Value::as_sym).map(str::to_string),
        "+++" | "do" => xs.iter().skip(1).find_map(top_defn),
        _ => None,
    }
}

/// A character a YS name can have.
fn name_char(c: char) -> bool {
    c.is_alphanumeric() || "-_?!*<>=/+'".contains(c)
}

/// Where needle is written in text, at or after line and col (1-based),
/// skipping the first `skip` times: (line, col, end), end inclusive.
pub fn locate_text(text: &str, needle: &str, skip: usize, line: u32, col: u32) -> Option<(u32, u32, u32)> {
    let n: Vec<char> = needle.chars().collect();
    if n.is_empty() {
        return None;
    }
    let mut left = skip;
    for (li, l) in text.split('\n').enumerate().skip(line.saturating_sub(1) as usize) {
        let li = li as u32 + 1;
        let chars: Vec<char> = l.trim_end_matches('\r').chars().collect();
        let from = if li == line { col.saturating_sub(1) as usize } else { 0 };
        for i in from..chars.len() {
            if chars[i..].starts_with(&n) {
                if left == 0 {
                    return Some((li, i as u32 + 1, (i + n.len()) as u32));
                }
                left -= 1;
            }
        }
    }
    None
}

/// Where a match of rule is in text: the first place, at or after line and
/// col (1-based; where the list holding the match starts), that the
/// pattern's call name is written, however it is called (`name(`,
/// `.name(`, `name:`). As (line, col, end), end inclusive, for a pattern
/// that is a call; None otherwise or when it isn't found nearby.
pub fn locate(text: &str, rule: &Custom, line: u32, col: u32) -> Option<(u32, u32, u32)> {
    let Some(Value::List(pl)) = &rule.pattern else { return None };
    let n: Vec<char> = pl.as_slice().first()?.as_sym()?.chars().collect();
    let lines: Vec<&str> = text.split('\n').collect();
    for li in line..(line + 6).min(lines.len() as u32 + 1) {
        let chars: Vec<char> = lines[li as usize - 1].trim_end_matches('\r').chars().collect();
        let from = if li == line { col.saturating_sub(1) as usize } else { 0 };
        for i in from..chars.len() {
            if chars[i..].starts_with(&n) && (i == 0 || !name_char(chars[i - 1])) && chars.get(i + n.len()).is_none_or(|c| !name_char(*c)) {
                return Some((li, i as u32 + 1, (i + n.len()) as u32));
            }
        }
    }
    None
}

/// The quick fix for a match of rule at line and col (1-based) of text: the
/// pattern's call as written there or after it on that line or the few
/// below, rewritten by the rule's fix with each metavariable replaced by the
/// source it matched. Only a pattern that is a call (`name($A $$$)`) has one.
pub fn fix_for(text: &str, rule: &Custom, line: u32, col: u32) -> Option<crate::style::Fix> {
    let template = rule.fix.as_ref()?;
    let Some(Value::List(pl)) = &rule.pattern else { return None };
    let ps = pl.as_slice();
    let name = ps.first()?.as_sym()?.to_string();
    let lines: Vec<&str> = text.split('\n').collect();
    for li in line..(line + 6).min(lines.len() as u32 + 1) {
        let chars: Vec<char> = lines[li as usize - 1].trim_end_matches('\r').chars().collect();
        let n: Vec<char> = name.chars().collect();
        let from = if li == line { col.saturating_sub(1) as usize } else { 0 };
        for i in from..chars.len() {
            if !(chars[i..].starts_with(&n) && chars.get(i + n.len()) == Some(&'(') && (i == 0 || !(name_char(chars[i - 1]) || chars[i - 1] == '.'))) {
                continue;
            }
            let Some((close, args)) = crate::style::args_at(&chars, i + n.len()) else { continue };
            let Some(sub) = source_binds(&ps[1..], &args) else { continue };
            let mut out = spell(template);
            let mut keys: Vec<&String> = sub.keys().collect();
            keys.sort_by_key(|k| std::cmp::Reverse(k.len()));
            for k in keys {
                out = out.replace(k.as_str(), &sub[k]);
            }
            return Some(crate::style::Fix { line: li, col: i as u32 + 1, end: close as u32 + 2, text: out });
        }
    }
    None
}

/// The source text each metavariable of ps takes in args (`$$$` as the
/// rest joined), when the call's argument count fits.
fn source_binds(ps: &[Value], args: &[String]) -> Option<HashMap<String, String>> {
    let mut out = HashMap::new();
    let mut ai = 0;
    for (k, p) in ps.iter().enumerate() {
        match p {
            Value::Sym(s) if &**s == REST => {
                let left = ps.len() - k - 1;
                let take = args.len().checked_sub(ai + left)?;
                out.insert(REST.to_string(), args[ai..ai + take].join(" "));
                ai += take;
            }
            Value::Sym(s) if s.starts_with('$') => {
                out.insert(s.to_string(), args.get(ai)?.clone());
                ai += 1;
            }
            _ => ai += 1,
        }
    }
    (ai == args.len()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rules(yaml: Json) -> (Vec<Custom>, Vec<String>) {
        let mut probs = Vec::new();
        (parse(&yaml, &mut probs), probs)
    }

    fn found(ys: &str, rs: &[Custom]) -> Vec<(String, String)> {
        let clj = gay_ys_front::compile(&format!("!ys-0\n{ys}\n")).unwrap();
        find(&clj, rs).into_iter().map(|f| (rs[f.rule].id.clone(), f.msg)).collect()
    }

    #[test]
    fn patterns_match_however_the_call_is_written() {
        let (rs, probs) = rules(json!([
            {"id": "g/no-raw-draw", "message": "use sprite-at", "pattern": "draw-image($$$)", "not-inside": "defn sprite-at"},
            {"id": "g/same", "pattern": "max($X $X)", "message": "max of $X with itself"},
            {"id": "g/in-update", "pattern": "rand()", "inside": "defn update", "group": "engine", "level": "error"},
        ]));
        assert!(probs.is_empty(), "{probs:?}");
        assert_eq!(rs[2].group, "engine");
        assert_eq!(found("x =: draw-image(a b)", &rs), [("g/no-raw-draw".to_string(), "use sprite-at".to_string())]);
        assert_eq!(found("x =: a.draw-image(b)", &rs).len(), 1);
        assert_eq!(found("x =: draw-image()", &rs).len(), 1);
        assert!(found("defn sprite-at(a): draw-image(a 1)", &rs).is_empty());
        assert_eq!(found("x =: max(y y)", &rs)[0].1, "max of y with itself");
        assert_eq!(found("x =: max(s.y s.y)", &rs).len(), 1);
        assert!(found("x =: max(a b)", &rs).is_empty());
        assert_eq!(found("defn update(s in): rand()", &rs).len(), 1);
        assert!(found("defn init(env): rand()", &rs).is_empty());
    }

    #[test]
    fn mistakes_are_said_and_skipped() {
        let (rs, probs) = rules(json!([
            {"pattern": "f()"},
            {"id": "no-slash", "pattern": "f()"},
            {"id": "/no-namespace", "pattern": "f()"},
            {"id": "g/bad", "pattern": "f(("},
            {"id": "g/grp", "pattern": "f()", "group": "nope"},
            {"id": "g/ok", "pattern": "f()", "colour": 1},
            {"id": "g/ok", "pattern": "f()"},
        ]));
        assert_eq!(rs.len(), 1, "{probs:?}");
        assert_eq!(probs.len(), 7, "{probs:?}");
        assert!(probs.iter().any(|p| p.contains("g/bad: the pattern doesn't compile")), "{probs:?}");
        assert!(probs.iter().any(|p| p.contains("unknown key colour")), "{probs:?}");
    }

    #[test]
    fn a_fix_fills_the_template_from_the_source() {
        let (rs, _) = rules(json!([{"id": "g/sprite", "pattern": "draw-image($IMG $$$)", "fix": "sprite-at($$$ $IMG)"}]));
        let text = "!ys-0\nx =: vector(draw-image(\"hero\" 1 f(2)))\n";
        let f = fix_for(text, &rs[0], 2, 1).unwrap();
        assert_eq!(crate::style::apply(text, &[f]), "!ys-0\nx =: vector(sprite-at(1 f(2) \"hero\"))\n");
        assert!(fix_for("!ys-0\nx =: a.draw-image(1)\n", &rs[0], 2, 1).is_none(), "a chained call isn't rewritten");
        // Two on a line: each match gets the call at or after where it is.
        let two = "!ys-0\nx =: vector(draw-image(a) draw-image(b))\n";
        assert_eq!(locate(two, &rs[0], 2, 1), Some((2, 13, 22)));
        assert_eq!(fix_for(two, &rs[0], 2, 26).unwrap().text, "sprite-at( b)");
    }
}
