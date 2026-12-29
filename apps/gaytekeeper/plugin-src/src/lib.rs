//! conflict: a GAY Engine plugin in Rust, built to a WebAssembly module
//! (`kind: wasm`, docs/plugins.md "WebAssembly plugins"): where the merge of
//! two versions of a file conflicts. GAYtekeeper has no git to ask, as it
//! runs on Cloudflare Workers too.
//!
//! It follows git's own merge (xdiff/xmerge.c): each side's changes to the
//! base come from a histogram diff; changes that overlap or touch are one
//! place, which conflicts unless both sides have the same lines there.
//! tests/git.rs holds it against `git merge-tree`: 1 file in 1000 of random
//! edits among many equal lines comes out another way.

use std::ops::Range;

use gay_guest_abi::Val;
use imara_diff::{Algorithm, Diff, Hunk, InternedInput};

/// A side's changes to the base, in order.
fn changes(base: &str, side: &str) -> Vec<Hunk> {
    let input = InternedInput::new(base, side);
    let mut diff = Diff::compute(Algorithm::Histogram, &input);
    diff.postprocess_no_heuristic(&input);
    diff.hunks().collect()
}

/// Walks one side's changes along the base.
struct Side {
    hunks: std::iter::Peekable<std::vec::IntoIter<Hunk>>,
    /// Lines this side has more than the base, up to where the walk is.
    shift: i64,
}

impl Side {
    fn new(base: &str, side: &str) -> Side {
        Side { hunks: changes(base, side).into_iter().peekable(), shift: 0 }
    }

    /// The base line the next change starts at.
    fn next(&mut self) -> Option<u32> {
        self.hunks.peek().map(|h| h.before.start)
    }

    /// Take the next change when it overlaps or touches the base lines up to `end`: where it ends.
    fn take(&mut self, end: u32) -> Option<u32> {
        let h = self.hunks.next_if(|h| h.before.start <= end)?;
        self.shift += h.after.len() as i64 - h.before.len() as i64;
        Some(h.before.end)
    }
}

/// The places where the merge conflicts, as lines of `ours` from 0.
pub fn conflicts(base: &str, ours: &str, theirs: &str) -> Vec<Range<usize>> {
    let our_lines: Vec<&str> = ours.split_inclusive('\n').collect();
    let their_lines: Vec<&str> = theirs.split_inclusive('\n').collect();
    let (mut a, mut b) = (Side::new(base, ours), Side::new(base, theirs));
    let mut found = Vec::new();
    while let (Some(x), Some(y)) = (a.next(), b.next()) {
        let start = x.min(y);
        let before = (a.shift, b.shift);
        let mut end = start;
        let (mut from_a, mut from_b) = (false, false);
        loop {
            if let Some(e) = a.take(end) {
                (from_a, end) = (true, end.max(e));
            } else if let Some(e) = b.take(end) {
                (from_b, end) = (true, end.max(e));
            } else {
                break;
            }
        }
        if !(from_a && from_b) {
            continue;
        }
        let at = |shift: i64, line: u32| (i64::from(line) + shift) as usize;
        let mut mine = at(before.0, start)..at(a.shift, end);
        let other = &their_lines[at(before.1, start)..at(b.shift, end)];
        let lines = &our_lines[mine.clone()];
        if lines == other {
            continue;
        }
        // The lines both sides have at its ends are no part of it.
        let head = lines.iter().zip(other).take_while(|(l, o)| l == o).count();
        let tail = lines[head..].iter().rev().zip(other[head..].iter().rev()).take_while(|(l, o)| l == o).count();
        mine = mine.start + head..mine.end - tail;
        found.push(mine);
    }
    found
}

fn lines(args: &[Val]) -> Result<Val, String> {
    let [Val::Str(base), Val::Str(ours), Val::Str(theirs)] = args else {
        return Err(String::from("lines wants three texts: the base, ours and theirs"));
    };
    let pair = |r: Range<usize>| Val::Vec(vec![Val::Int(r.start as i64 + 1), Val::Int(r.end as i64)]);
    Ok(Val::Vec(conflicts(base, ours, theirs).into_iter().map(pair).collect()))
}

gay_guest_abi::plugin!(lines);
