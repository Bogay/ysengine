//! Every state of a small piece of logic, a native plugin.
//!
//! ```yaml
//! r =: explore(start next {"goal" won? "always" sane?})
//! ```
//!
//! `next(state)` gives the moves from a state as `[label state]` pairs.
//! `explore` walks them breadth first from `start`, keeping every state it
//! has seen, and answers with what it found: whether it saw them all, the
//! shortest way to a state that breaks the `always` rule, the shortest way
//! to a `goal`, and how many states no goal can be reached from, with the
//! shortest way to one. A game asks for it with `requires: [explore]`,
//! mostly from its tests (docs/explore.md).
//!
//! The states and the moves stay YS values and YS functions; the plugin
//! does the bookkeeping, which is most of the time when the search is
//! written in YS (39 s against 5 s of moves for Halcyard's 55,324 states).
//! States are found in the order `next` gives them, so the same model
//! gives the same answer and the same paths on every machine.

use gay_plugin::{NativeFunction, NativePlugin};
use gay_ys::core::seq_vec;
use gay_ys::eval::{R, call, err};
use gay_ys::map::Map;
use gay_ys::value::Value;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

/// The plugin, as `gay_ys_host::plugins` lists it.
pub struct Explore;

static FUNCTIONS: &[NativeFunction] = &[NativeFunction {
    name: "explore",
    args: "start next opts?",
    min_args: 2,
    doc: "Every state the moves of next(state), [label state] pairs, lead to from start: {\"ended\" \"complete\" \"states\" \"edges\" \"depth\" \"broken\" \"goal\" \"goals\" \"stuck\" \"stuck-at\"}. Options: \"goal\", \"always\", \"allow\", \"key\" (functions of a state), \"max-states\" (100000), \"stop\" (\"goal\").",
    f: explore,
}];

impl NativePlugin for Explore {
    fn name(&self) -> &'static str {
        "explore"
    }

    fn description(&self) -> &'static str {
        "Exhaustive search for a game's small logic: every state the moves lead to, the shortest way to one that breaks a rule, and the states no goal can be reached from (explore)."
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

const F: &str = "explore";
/// The most states kept unless `max-states` says otherwise.
const MAX_STATES: usize = 100_000;
const TAKES: &[&str] = &["goal", "always", "allow", "key", "max-states", "stop"];

fn key(s: &str) -> Value {
    Value::str(s)
}

struct Opts {
    goal: Option<Value>,
    always: Option<Value>,
    allow: Option<Value>,
    key: Option<Value>,
    max: usize,
    stop_at_goal: bool,
}

fn opts(v: Option<&Value>) -> R<Opts> {
    let mut o = Opts { goal: None, always: None, allow: None, key: None, max: MAX_STATES, stop_at_goal: false };
    let m = match v {
        None | Some(Value::Nil) => return Ok(o),
        Some(Value::Map(m)) => m,
        Some(_) => return err(format!("{F}: opts must be a map")),
    };
    for (k, v) in m.iter() {
        let name = match k {
            Value::Str(s) | Value::Kw(s) if TAKES.contains(&&**s) => &**s,
            _ => return err(format!("{F}: opts takes {}, not {}", TAKES.join(", "), gay_ys::value::pr_str(k))),
        };
        let f = Some(v.clone()).filter(|v| !v.is_nil());
        match name {
            "goal" => o.goal = f,
            "always" => o.always = f,
            "allow" => o.allow = f,
            "key" => o.key = f,
            "max-states" => match v {
                Value::Int(n) if *n > 0 => o.max = *n as usize,
                _ => return err(format!("{F}: max-states must be a whole number above 0")),
            },
            _ => match v {
                Value::Nil => {}
                Value::Str(s) | Value::Kw(s) if &**s == "goal" => o.stop_at_goal = true,
                _ => return err(format!("{F}: stop takes \"goal\"")),
            },
        }
    }
    if o.stop_at_goal && o.goal.is_none() {
        return err(format!("{F}: stop \"goal\" needs a goal"));
    }
    Ok(o)
}

/// A state's identity in the table of states seen. A YS map's own hash adds
/// up a hash of each entry that is only multiplied at the end, so maps of
/// the same keys whose small numbers add up alike (flags of 0 and 1, the
/// usual state here) hash the same, and a table keyed by them slows to a
/// crawl: Halcyard's 55,324 states took 13 s to file. This one mixes every
/// entry's hash before adding it.
struct Key(Value);

impl PartialEq for Key {
    fn eq(&self, other: &Key) -> bool {
        self.0 == other.0
    }
}
impl Eq for Key {}
impl Hash for Key {
    fn hash<H: Hasher>(&self, h: &mut H) {
        h.write_u64(deep_hash(&self.0))
    }
}

/// The 64-bit finalizer of MurmurHash3: every bit of the input changes
/// about half the bits of the output.
fn mix(mut x: u64) -> u64 {
    x ^= x >> 33;
    x = x.wrapping_mul(0xff51_afd7_ed55_8ccd);
    x ^= x >> 33;
    x = x.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    x ^ (x >> 33)
}

/// A hash that agrees with `==` on YS values: maps and sets whatever the
/// order of their entries, a vector and a list of the same items alike.
fn deep_hash(v: &Value) -> u64 {
    let pair = |a: u64, b: u64| mix(a.rotate_left(27) ^ mix(b));
    match v {
        Value::Map(m) => m.iter().fold(9, |acc: u64, (k, v)| acc.wrapping_add(pair(deep_hash(k), deep_hash(v)))),
        Value::Set(s) => s.iter().fold(10, |acc: u64, k| acc.wrapping_add(mix(deep_hash(k)))),
        Value::Vec(x) => x.iter().fold(8, |acc, i| pair(acc, deep_hash(i))),
        Value::List(l) => l.as_slice().iter().fold(8, |acc, i| pair(acc, deep_hash(i))),
        other => {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            other.hash(&mut h);
            h.finish()
        }
    }
}

/// What the search keeps of each state it has seen.
struct Seen {
    state: Value,
    /// The state it was first reached from, and the label of that move.
    from: Option<(u32, Value)>,
    depth: u32,
    goal: bool,
}

struct Search {
    o: Opts,
    seen: Vec<Seen>,
    index: HashMap<Key, u32>,
    /// For each state, the states with a move to it: kept only when the
    /// stuck states are asked for.
    back: Option<Vec<Vec<u32>>>,
    edges: u64,
    broken: Option<u32>,
    first_goal: Option<u32>,
}

/// What made the search end.
#[derive(PartialEq)]
enum Ended {
    All,
    Goal,
    Broken,
    Limit,
}

/// What adding a state did.
enum Added {
    /// Already seen, or not allowed.
    No,
    Yes,
    Full,
}

impl Search {
    fn ask(f: &Option<Value>, state: &Value) -> R<Option<bool>> {
        Ok(match f {
            Some(f) => Some(call(f, std::slice::from_ref(state))?.truthy()),
            None => None,
        })
    }

    fn add(&mut self, state: Value, from: Option<(u32, Value)>) -> R<Added> {
        let k = match &self.o.key {
            Some(f) => call(f, std::slice::from_ref(&state))?,
            None => state.clone(),
        };
        let k = Key(k);
        if let Some(&i) = self.index.get(&k) {
            if let (Some(back), Some((p, _))) = (&mut self.back, &from) {
                back[i as usize].push(*p);
            }
            return Ok(Added::No);
        }
        if Self::ask(&self.o.allow, &state)? == Some(false) {
            return Ok(Added::No);
        }
        if self.seen.len() >= self.o.max {
            return Ok(Added::Full);
        }
        let i = self.seen.len() as u32;
        let depth = from.as_ref().map_or(0, |(p, _)| self.seen[*p as usize].depth + 1);
        if Self::ask(&self.o.always, &state)? == Some(false) && self.broken.is_none() {
            self.broken = Some(i);
        }
        let goal = Self::ask(&self.o.goal, &state)? == Some(true);
        if goal && self.first_goal.is_none() {
            self.first_goal = Some(i);
        }
        if let Some(back) = &mut self.back {
            back.push(from.iter().map(|(p, _)| *p).collect());
        }
        self.index.insert(k, i);
        self.seen.push(Seen { state, from, depth, goal });
        Ok(Added::Yes)
    }

    /// The labels of the moves from the start to state `i`, and the state.
    fn way(&self, i: u32) -> Value {
        let mut path = Vec::new();
        let mut at = i as usize;
        while let Some((p, label)) = &self.seen[at].from {
            path.push(label.clone());
            at = *p as usize;
        }
        path.reverse();
        Value::map(Map::from_distinct(vec![(key("path"), Value::vec(path)), (key("state"), self.seen[i as usize].state.clone())]))
    }

    /// How many states no goal can be reached from, and the first of them
    /// (so the nearest to the start).
    fn stuck(&self) -> (usize, Option<u32>) {
        let back = self.back.as_ref().expect("kept when asked for");
        let mut ok: Vec<bool> = self.seen.iter().map(|s| s.goal).collect();
        let mut todo: Vec<u32> = (0..self.seen.len() as u32).filter(|&i| ok[i as usize]).collect();
        while let Some(i) = todo.pop() {
            for &p in &back[i as usize] {
                if !ok[p as usize] {
                    ok[p as usize] = true;
                    todo.push(p);
                }
            }
        }
        (ok.iter().filter(|&&b| !b).count(), ok.iter().position(|&b| !b).map(|i| i as u32))
    }
}

fn explore(args: &[Value]) -> R<Value> {
    let (start, next) = (&args[0], &args[1]);
    let o = opts(args.get(2))?;
    let back = (o.goal.is_some() && !o.stop_at_goal).then(Vec::new);
    let mut s = Search { o, seen: Vec::new(), index: HashMap::new(), back, edges: 0, broken: None, first_goal: None };
    if let Added::No = s.add(start.clone(), None)? {
        return err(format!("{F}: allow is false for the start, so there is nothing to look at"));
    }
    let mut ended = Ended::All;
    // Every state fewer than `depth` moves from the start has had its moves
    // looked at, so every state within `depth` moves has been seen.
    let mut depth = 0;
    let mut at = 0;
    'all: while at < s.seen.len() {
        if s.broken.is_some() {
            ended = Ended::Broken;
            break;
        }
        if s.o.stop_at_goal && s.first_goal.is_some() {
            ended = Ended::Goal;
            break;
        }
        depth = s.seen[at].depth;
        let state = s.seen[at].state.clone();
        for m in seq_vec(&call(next, std::slice::from_ref(&state))?)? {
            let pair = seq_vec(&m).ok().filter(|p| p.len() == 2);
            let Some([label, to]) = pair.as_deref() else {
                return err(format!("{F}: next must give [label state] pairs, not {}", gay_ys::value::pr_str(&m)));
            };
            s.edges += 1;
            if let Added::Full = s.add(to.clone(), Some((at as u32, label.clone())))? {
                ended = Ended::Limit;
                break 'all;
            }
        }
        at += 1;
        if at == s.seen.len() {
            depth = s.seen.last().map_or(0, |l| l.depth);
        }
    }
    // Found among the moves of the last state looked at, whether they were
    // the last there are or `max-states` was reached at one of them.
    if s.broken.is_some() {
        ended = Ended::Broken;
    } else if s.o.stop_at_goal && s.first_goal.is_some() {
        ended = Ended::Goal;
    }
    let complete = ended == Ended::All;
    // Only a whole graph says which states are stuck: in a part of one, a
    // state whose way to the goal was not walked yet would look stuck.
    let stuck = (complete && s.back.is_some()).then(|| s.stuck());
    let way = |i: Option<u32>| i.map_or(Value::Nil, |i| s.way(i));
    Ok(Value::map(Map::from_distinct(vec![
        (key("ended"), Value::str(match ended {
            Ended::All => "all",
            Ended::Goal => "goal",
            Ended::Broken => "broken",
            Ended::Limit => "limit",
        })),
        (key("complete"), Value::Bool(complete)),
        (key("states"), Value::Int(s.seen.len() as i64)),
        (key("edges"), Value::Int(s.edges as i64)),
        (key("depth"), Value::Int(depth as i64)),
        (key("broken"), way(s.broken)),
        (key("goal"), way(s.first_goal)),
        (key("goals"), if s.o.goal.is_some() { Value::Int(s.seen.iter().filter(|x| x.goal).count() as i64) } else { Value::Nil }),
        (key("stuck"), stuck.map_or(Value::Nil, |(n, _)| Value::Int(n as i64))),
        (key("stuck-at"), way(stuck.and_then(|(_, i)| i))),
    ])))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flags(a: i64, b: i64) -> Value {
        Value::map(Map::from_distinct(vec![(key("a"), Value::Int(a)), (key("b"), Value::Int(b))]))
    }

    #[test]
    fn flags_that_add_up_alike_hash_apart() {
        // The YS map's own hash gives these two the same number.
        assert_ne!(deep_hash(&flags(1, 0)), deep_hash(&flags(0, 1)));
        assert_ne!(deep_hash(&flags(2, 0)), deep_hash(&flags(1, 1)));
    }

    #[test]
    fn equal_values_hash_alike() {
        let other_order = Value::map(Map::from_distinct(vec![(key("b"), Value::Int(0)), (key("a"), Value::Int(1))]));
        assert!(flags(1, 0) == other_order);
        assert_eq!(deep_hash(&flags(1, 0)), deep_hash(&other_order));
        let (v, l) = (Value::vec(vec![Value::Int(1), flags(1, 0)]), Value::list(vec![Value::Int(1), flags(1, 0)]));
        assert!(v == l);
        assert_eq!(deep_hash(&v), deep_hash(&l));
    }
}
