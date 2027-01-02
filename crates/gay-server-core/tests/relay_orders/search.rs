//! Walk every state, nearest first, so that the way to a failure is the shortest there is.

use crate::Setup;
use crate::world::{Move, State, World, sum};
use std::collections::{HashMap, VecDeque};
use std::fmt;

/// A setup this big is a mistake: it would take minutes and gigabytes.
const MAX_STATES: usize = 1_000_000;

pub enum Found {
    Nothing { states: usize, finished: usize },
    /// A state that breaks a rule.
    Broken { why: String, story: Vec<String> },
    /// States from which no move leads to an end.
    Stuck { states: usize, story: Vec<String> },
}

impl fmt::Display for Found {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Found::Nothing { states, finished } => write!(f, "{states} states, {finished} of them an end"),
            Found::Broken { why, story } => write!(f, "{why}\n  {}", story.join("\n  ")),
            Found::Stuck { states, story } => write!(f, "{states} states with no way to an end; the first:\n  {}", story.join("\n  ")),
        }
    }
}

/// A state that was reached: how, from where, and the states that lead here.
struct Seen {
    by: Option<(usize, Move)>,
    from: Vec<usize>,
    done: bool,
}

pub fn search(setup: Setup) -> Found {
    let (mut world, start) = World::new(setup);
    let mut index = HashMap::from([(sum(&start), 0)]);
    let mut seen = vec![Seen { by: None, from: vec![], done: world.done(&start) }];
    let mut todo = VecDeque::from([(0, start.clone())]);
    while let Some((i, s)) = todo.pop_front() {
        if seen[i].done {
            continue;
        }
        for m in world.moves(&s) {
            let next = world.step(&s, m);
            let n = seen.len();
            let j = *index.entry(sum(&next)).or_insert(n);
            if j < n {
                seen[j].from.push(i);
                continue;
            }
            assert!(n < MAX_STATES, "more than {MAX_STATES} states");
            seen.push(Seen { by: Some((i, m)), from: vec![i], done: world.done(&next) });
            if let Some(why) = next.broken {
                return Found::Broken { why, story: story(&mut world, start, &seen, j) };
            }
            todo.push_back((j, next));
        }
    }
    let mut ends: Vec<bool> = seen.iter().map(|s| s.done).collect();
    let mut back: Vec<usize> = (0..seen.len()).filter(|&i| ends[i]).collect();
    let finished = back.len();
    while let Some(i) = back.pop() {
        for &p in &seen[i].from {
            if !std::mem::replace(&mut ends[p], true) {
                back.push(p);
            }
        }
    }
    match ends.iter().position(|end| !end) {
        None => Found::Nothing { states: seen.len(), finished },
        Some(first) => Found::Stuck { states: ends.iter().filter(|end| !**end).count(), story: story(&mut world, start, &seen, first) },
    }
}

/// The steps to state `j`, and that state.
fn story(world: &mut World, start: State, seen: &[Seen], mut j: usize) -> Vec<String> {
    let mut moves = vec![];
    while let Some((i, m)) = seen[j].by {
        moves.push(m);
        j = i;
    }
    let mut s = start;
    let mut out = vec![];
    for m in moves.into_iter().rev() {
        out.push(s.about(m));
        s = world.step(&s, m);
    }
    out.push(format!("then {s:?}"));
    out
}
