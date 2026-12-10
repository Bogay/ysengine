//! The spatial hash, a native plugin (#319): which entities are near a
//! point, and which pairs are near each other, without checking every
//! entity against every other.
//!
//! ```yaml
//! g =: spatial-grid(s.ents 16)        # once a tick: the entities in 16 px cells
//! near =: grid-near(g mx my 16)       # indexes into s.ents within 16 px of the mouse
//! hits =: grid-pairs(g 16)            # every pair [i j] (i < j) within 16 px
//! ```
//!
//! A game asks for it with `requires: [spatial]`. The functions are the
//! YS reference in `reference.ys` done in Rust: the same grid value, the same
//! cells and the same float maths, so they give identical lists, in the same
//! sorted order on every machine (lockstep and rollback peers agree tick for
//! tick). `crates/gay-ys-host/tests/spatial.rs` checks the two against each
//! other. A game can copy `reference.ys` into a plugin instead, to read or change it.
//!
//! Entity `i` (a map with `x` and `y`, a map with `pos` `[x y]`, or a
//! vector `[x y]`, as for the prelude's `nearest` and `within`) is in cell
//! `[floor(x / cell) floor(y / cell)]`. A query of radius `r` looks at the
//! cells within `ceil(r / cell)` of the point's cell (the 3x3 block when
//! `r <= cell`, the cheapest choice: make the cell the query radius) and
//! keeps the entities with `dx*dx + dy*dy <= r*r`.
//!
//! The grid is a plain YS map, so it can go in the state, print, and be
//! read by YS. It is flat, a few vectors however many cells there are,
//! because each YS vector costs a few KB on ysc:
//!
//! ```yaml
//! "cell"  16.0          the cell size
//! "xs"    [x ...]       each entity's position, as floats
//! "ys"    [y ...]
//! "order" [i ...]       the indexes, by cell key, then index
//! "keys"  [key ...]     the cell key of each index in order
//! "cells" {key slot}    each cell's first slot in order
//! ```
//!
//! A cell's key is `cx * 2^32 + cy`, one integer.

use gay_plugin::{NativeFunction, NativePlugin};
use std::collections::HashMap;
use gay_ys::eval::{R, err};
use gay_ys::map::Map;
use gay_ys::value::{Value, pr_str};

/// The plugin, as `gay_ys_host::plugins` lists it.
pub struct Spatial;

static FUNCTIONS: &[NativeFunction] = &[
    NativeFunction {
        name: "spatial-grid",
        args: "ents cell",
        min_args: 2,
        doc: "The entities (maps with x and y or pos, or [x y]) bucketed into square cells of side cell, for grid-near and grid-pairs.",
        f: spatial_grid,
    },
    NativeFunction {
        name: "grid-near",
        args: "g x y r",
        min_args: 4,
        doc: "The indexes of the grid's entities within r of [x y], lowest first.",
        f: grid_near,
    },
    NativeFunction {
        name: "grid-pairs",
        args: "g r?",
        min_args: 1,
        doc: "Every pair [i j] with i < j of the grid's entities within r of each other (r defaults to the cell size), sorted.",
        f: grid_pairs,
    },
    NativeFunction {
        name: "grid-separate",
        args: "g r opts?",
        min_args: 2,
        doc: "How far to push each of the grid's entities, [dx dy], away from the others within r: share (default 0.5) of the overlap r - d from each. Options: \"share\", \"nudge\" (two at one spot move this far apart along x, default r / 16), \"every\" [n k] (only entities whose index is k mod n move; the rest get [0 0]).",
        f: grid_separate,
    },
];

impl NativePlugin for Spatial {
    fn name(&self) -> &'static str {
        "spatial"
    }

    fn description(&self) -> &'static str {
        "A spatial hash: entities near a point and near each other, and pushing a crowd apart, in Rust (spatial-grid, grid-near, grid-pairs, grid-separate)."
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

// ---------------------------------------------------------------- the maths

/// The furthest cell from 0 on either axis: past it a cell's key would not
/// fit in 64 bits.
const MAX_CELL: f64 = 2147483647.0;

/// The cell a coordinate is in, if it is not too far out.
fn cell_of(v: f64, cell: f64) -> Option<i64> {
    let c = (v / cell).floor();
    (c.abs() <= MAX_CELL).then_some(c as i64)
}

/// One integer for the cell `[cx cy]`.
fn key(cx: i64, cy: i64) -> i64 {
    // Wrapping only for the cells a query looks at past the furthest one,
    // which hold nothing, or another cell's entities that the distance
    // test then leaves out.
    cx.wrapping_mul(1 << 32).wrapping_add(cy)
}

/// How many cells out from the point's own a query of radius `r` looks, or
/// None when nothing can be that near (a negative radius).
fn reach(r: f64, cell: f64) -> Option<i64> {
    (r >= 0.0).then(|| (r / cell).ceil().min(MAX_CELL) as i64)
}

/// Is `(px, py)` within `r` of `(x, y)`? The one distance test, the same
/// float maths as reference.ys.
fn within(px: f64, py: f64, x: f64, y: f64, r: f64) -> bool {
    let dx = px - x;
    let dy = py - y;
    dx * dx + dy * dy <= r * r
}

/// Does the block of cells a query of reach `k` looks at hold more cells
/// than the grid has? Then looking at every entity is quicker, and gives
/// the same list (the distance test decides either way).
fn block_is_bigger(k: i64, cells: usize) -> bool {
    let side = 2.0 * k as f64 + 1.0;
    side * side > cells as f64
}

/// The grid: what the YS value holds, in Rust.
struct Grid {
    cell: f64,
    xs: Vec<f64>,
    ys: Vec<f64>,
    order: Vec<usize>,
    keys: Vec<i64>,
    /// Each cell's first slot in `order`.
    cells: HashMap<i64, usize>,
}

impl Grid {
    /// The grid of entities at `xs`, `ys`; None names an entity too far out.
    fn build(cell: f64, xs: Vec<f64>, ys: Vec<f64>) -> Result<Grid, usize> {
        let mut by_key = Vec::with_capacity(xs.len());
        for i in 0..xs.len() {
            match (cell_of(xs[i], cell), cell_of(ys[i], cell)) {
                (Some(cx), Some(cy)) => by_key.push((key(cx, cy), i)),
                _ => return Err(i),
            }
        }
        by_key.sort_unstable();
        let mut cells = HashMap::new();
        for (slot, (k, _)) in by_key.iter().enumerate() {
            cells.entry(*k).or_insert(slot);
        }
        let (keys, order) = by_key.into_iter().unzip();
        Ok(Grid { cell, xs, ys, order, keys, cells })
    }

    /// The indexes within `r` of `(x, y)`, lowest first.
    fn near(&self, x: f64, y: f64, r: f64) -> Vec<usize> {
        let mut out = Vec::new();
        let mut keep = |i: usize| {
            if within(self.xs[i], self.ys[i], x, y, r) {
                out.push(i);
            }
        };
        let Some(k) = reach(r, self.cell) else { return vec![] };
        if block_is_bigger(k, self.cells.len()) {
            // A radius many cells wide: every entity is a candidate anyway.
            (0..self.xs.len()).for_each(&mut keep);
        } else if let (Some(cx), Some(cy)) = (cell_of(x, self.cell), cell_of(y, self.cell)) {
            for i in cx - k..=cx + k {
                for j in cy - k..=cy + k {
                    let want = key(i, j);
                    if let Some(&s) = self.cells.get(&want) {
                        self.keys[s..].iter().take_while(|&&k| k == want).zip(&self.order[s..]).for_each(|(_, &i)| keep(i));
                    }
                }
            }
        }
        out.sort_unstable();
        out
    }

    /// Every pair `(i, j)`, `i < j`, within `r` of each other, sorted.
    fn pairs(&self, r: f64) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        for i in 0..self.xs.len() {
            for j in self.near(self.xs[i], self.ys[i], r) {
                if j > i {
                    out.push((i, j));
                }
            }
        }
        out
    }
}

// ---------------------------------------------------------------- YS values

/// A number as a float; `what` names it in the error (made only then).
fn num(what: impl Fn() -> String, v: &Value) -> R<f64> {
    let f = match v {
        Value::Int(i) => *i as f64,
        Value::Float(f) => *f,
        other => return err(format!("{}: want a number, got {} ({})", what(), other.type_name(), pr_str(other))),
    };
    if !f.is_finite() {
        return err(format!("{}: want a finite number, got {f}", what()));
    }
    Ok(f)
}

/// The string keys the functions read, made once a call.
struct Keys {
    x: Value,
    y: Value,
    pos: Value,
}

impl Keys {
    fn new() -> Keys {
        Keys { x: Value::str("x"), y: Value::str("y"), pos: Value::str("pos") }
    }
}

/// An entity's position, as the prelude's `nearest` and `within` read it:
/// a vector `[x y]`, a map with `pos` `[x y]`, or a map with `x` and `y`
/// (string keys, as `get(e "x")` reads them).
fn position(fname: &str, keys: &Keys, i: usize, e: &Value) -> R<(f64, f64)> {
    let what = |c: &'static str| move || format!("{fname}: entity {i}'s {c}");
    // Any sequence of two numbers, as the reference's `sequential?` takes.
    let pair = |v: &Value| -> R<(f64, f64)> {
        let (x, y) = match v {
            Value::Vec(v) => (v.get(0), v.get(1)),
            Value::List(l) => (l.as_slice().first(), l.as_slice().get(1)),
            _ => (None, None),
        };
        match (x, y) {
            (Some(x), Some(y)) => Ok((num(what("x"), x)?, num(what("y"), y)?)),
            _ => err(format!("{fname}: entity {i} is a position with fewer than 2 numbers")),
        }
    };
    match e {
        Value::Vec(_) | Value::List(_) => pair(e),
        Value::Map(m) => match m.get(&keys.pos) {
            Some(v @ (Value::Vec(_) | Value::List(_))) => pair(v),
            Some(other) => err(format!("{fname}: entity {i}'s pos is a {}, not [x y]", other.type_name())),
            None => match (m.get(&keys.x), m.get(&keys.y)) {
                (Some(x), Some(y)) => Ok((num(what("x"), x)?, num(what("y"), y)?)),
                _ => err(format!("{fname}: entity {i} has no x and y ({})", pr_str(e))),
            },
        },
        other => err(format!("{fname}: entity {i} is a {}, not a map with x and y or a vector [x y]", other.type_name())),
    }
}

fn cell_size(fname: &str, v: &Value) -> R<f64> {
    let cell = num(|| format!("{fname}: cell"), v)?;
    if cell <= 0.0 {
        return err(format!("{fname}: cell must be more than 0, got {cell}"));
    }
    Ok(cell)
}

fn ints(v: impl Iterator<Item = i64>) -> Value {
    Value::Vec(v.map(Value::Int).collect())
}

fn floats(v: &[f64]) -> Value {
    Value::Vec(v.iter().map(|f| Value::Float(*f)).collect())
}

fn spatial_grid(a: &[Value]) -> R<Value> {
    const F: &str = "spatial-grid";
    let ents: Vec<&Value> = match &a[0] {
        Value::Nil => vec![],
        Value::Vec(x) => x.iter().collect(),
        Value::List(l) => l.as_slice().iter().collect(),
        other => return err(format!("{F}: want a vector of entities, got {}", other.type_name())),
    };
    let cell = cell_size(F, &a[1])?;
    let keys = Keys::new();
    let (mut xs, mut ys) = (Vec::with_capacity(ents.len()), Vec::with_capacity(ents.len()));
    for (i, e) in ents.iter().enumerate() {
        let (x, y) = position(F, &keys, i, e)?;
        xs.push(x);
        ys.push(y);
    }
    let g = match Grid::build(cell, xs, ys) {
        Ok(g) => g,
        Err(i) => return err(format!("{F}: entity {i} is too far out for cells of {cell}")),
    };
    let mut cells: Vec<(i64, usize)> = g.cells.iter().map(|(k, s)| (*k, *s)).collect();
    cells.sort_unstable_by_key(|&(_, s)| s);
    let cells = cells.into_iter().map(|(k, s)| (Value::Int(k), Value::Int(s as i64))).collect();
    Ok(Value::map(Map::from_distinct(vec![
        (Value::str("cell"), Value::Float(cell)),
        (Value::str("xs"), floats(&g.xs)),
        (Value::str("ys"), floats(&g.ys)),
        (Value::str("order"), ints(g.order.iter().map(|&i| i as i64))),
        (Value::str("keys"), ints(g.keys.iter().copied())),
        (Value::str("cells"), Value::map(Map::from_distinct(cells))),
    ])))
}

/// A grid value's parts, checked, read in place.
struct GridValue<'a> {
    cell: f64,
    xs: &'a gay_ys::Vector,
    ys: &'a gay_ys::Vector,
    order: &'a gay_ys::Vector,
    keys: &'a gay_ys::Vector,
    cells: &'a Map,
}

fn grid_value<'a>(fname: &str, g: &'a Value) -> R<GridValue<'a>> {
    let bad = || err(format!("{fname}: want a grid from spatial-grid, got {}", g.type_name()));
    let Value::Map(m) = g else { return bad() };
    let get = |k: &str| m.get(&Value::str(k));
    let (Some(cell), Some(Value::Vec(xs)), Some(Value::Vec(ys)), Some(Value::Vec(order)), Some(Value::Vec(keys)), Some(Value::Map(cells))) =
        (get("cell"), get("xs"), get("ys"), get("order"), get("keys"), get("cells"))
    else {
        return bad();
    };
    if xs.len() != ys.len() || order.len() != xs.len() || keys.len() != xs.len() {
        return bad();
    }
    Ok(GridValue { cell: cell_size(fname, cell)?, xs, ys, order, keys, cells })
}

fn int(fname: &str, v: Option<&Value>) -> R<i64> {
    match v {
        Some(Value::Int(i)) => Ok(*i),
        _ => err(format!("{fname}: the grid is not one spatial-grid made")),
    }
}

impl GridValue<'_> {
    fn pos(&self, fname: &str, i: usize) -> R<(f64, f64)> {
        match (self.xs.get(i), self.ys.get(i)) {
            (Some(x), Some(y)) => Ok((num(|| fname.to_string(), x)?, num(|| fname.to_string(), y)?)),
            _ => err(format!("{fname}: the grid has no entity {i}")),
        }
    }

    /// The whole grid in Rust, from the positions.
    fn grid(&self, fname: &str) -> R<Grid> {
        let xs = self.xs.iter().map(|v| num(|| fname.to_string(), v)).collect::<R<Vec<_>>>()?;
        let ys = self.ys.iter().map(|v| num(|| fname.to_string(), v)).collect::<R<Vec<_>>>()?;
        Grid::build(self.cell, xs, ys).or_else(|i| err(format!("{fname}: entity {i} is too far out for cells of {}", self.cell)))
    }
}

fn grid_near(a: &[Value]) -> R<Value> {
    const F: &str = "grid-near";
    let g = grid_value(F, &a[0])?;
    let (x, y, r) = (num(|| format!("{F}: x"), &a[1])?, num(|| format!("{F}: y"), &a[2])?, num(|| format!("{F}: r"), &a[3])?);
    let mut out = Vec::new();
    let mut keep = |i: usize| -> R<()> {
        let (px, py) = g.pos(F, i)?;
        if within(px, py, x, y, r) {
            out.push(i);
        }
        Ok(())
    };
    let Some(k) = reach(r, g.cell) else { return Ok(Value::vec(vec![])) };
    if block_is_bigger(k, g.cells.len()) {
        for i in 0..g.xs.len() {
            keep(i)?;
        }
    } else if let (Some(cx), Some(cy)) = (cell_of(x, g.cell), cell_of(y, g.cell)) {
        for i in cx - k..=cx + k {
            for j in cy - k..=cy + k {
                let want = key(i, j);
                let Some(s) = g.cells.get(&Value::Int(want)) else { continue };
                let mut s = int(F, Some(s))? as usize;
                while s < g.keys.len() && int(F, g.keys.get(s))? == want {
                    keep(int(F, g.order.get(s))? as usize)?;
                    s += 1;
                }
            }
        }
    }
    out.sort_unstable();
    Ok(ints(out.into_iter().map(|i| i as i64)))
}

fn grid_pairs(a: &[Value]) -> R<Value> {
    const F: &str = "grid-pairs";
    let gv = grid_value(F, &a[0])?;
    let r = match a.get(1) {
        None | Some(Value::Nil) => gv.cell,
        Some(r) => num(|| format!("{F}: r"), r)?,
    };
    let g = gv.grid(F)?;
    Ok(Value::Vec(
        g.pairs(r)
            .into_iter()
            .map(|(i, j)| Value::vec(vec![Value::Int(i as i64), Value::Int(j as i64)]))
            .collect(),
    ))
}

/// Pushes that move entities apart: each entity `i` (of those `pick`
/// takes) gets, for every other `j` within `r`, `share` of the overlap
/// `r - d` along the line from `j` to `i`. Two at one spot (closer than
/// 0.01) move `nudge` along x, the lower index left. The same sums, in the
/// same order, as reference.ys.
fn separate(g: &Grid, r: f64, share: f64, nudge: f64, pick: impl Fn(usize) -> bool) -> Vec<(f64, f64)> {
    (0..g.xs.len())
        .map(|i| {
            if !pick(i) {
                return (0.0, 0.0);
            }
            let (x, y) = (g.xs[i], g.ys[i]);
            let mut acc = (0.0, 0.0);
            for j in g.near(x, y, r) {
                if j == i {
                    continue;
                }
                let (dx, dy) = (x - g.xs[j], y - g.ys[j]);
                let d = (dx * dx + dy * dy).sqrt();
                if d < 0.01 {
                    acc.0 += if i < j { -nudge } else { nudge };
                } else {
                    let k = ((r - d) / d) * share;
                    acc = (acc.0 + dx * k, acc.1 + dy * k);
                }
            }
            acc
        })
        .collect()
}

fn grid_separate(a: &[Value]) -> R<Value> {
    const F: &str = "grid-separate";
    let gv = grid_value(F, &a[0])?;
    let r = num(|| format!("{F}: r"), &a[1])?;
    let o = match a.get(2) {
        None | Some(Value::Nil) => None,
        Some(Value::Map(m)) => Some(m),
        Some(other) => return err(format!("{F}: opts must be a map, got {}", other.type_name())),
    };
    let opt = |k: &str| o.and_then(|m| m.get(&Value::str(k)));
    let share = opt("share").map(|v| num(|| format!("{F}: share"), v)).transpose()?.unwrap_or(0.5);
    let nudge = opt("nudge").map(|v| num(|| format!("{F}: nudge"), v)).transpose()?.unwrap_or(r / 16.0);
    let bad_every = || err(format!("{F}: every must be [n k], whole numbers with n above 0"));
    let (n, k) = match opt("every") {
        None | Some(Value::Nil) => (1, 0),
        Some(Value::Vec(v)) if v.len() == 2 => match (v.get(0), v.get(1)) {
            (Some(Value::Int(n)), Some(Value::Int(k))) if *n > 0 => (*n as usize, k.rem_euclid(*n) as usize),
            _ => return bad_every(),
        },
        Some(_) => return bad_every(),
    };
    let g = gv.grid(F)?;
    let out = separate(&g, r, share, nudge, |i| i % n == k);
    Ok(Value::Vec(out.into_iter().map(|(x, y)| Value::vec(vec![Value::Float(x), Value::Float(y)])).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every entity checked against every other: what the grid must agree with.
    fn brute(xs: &[f64], ys: &[f64], r: f64) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        for i in 0..xs.len() {
            for j in i + 1..xs.len() {
                if within(xs[j], ys[j], xs[i], ys[i], r) {
                    out.push((i, j));
                }
            }
        }
        out
    }

    fn scatter(n: usize, seed: u64, w: f64) -> (Vec<f64>, Vec<f64>) {
        let mut s = seed;
        let mut next = || {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((s >> 11) as f64 / (1u64 << 53) as f64) * w - w / 4.0
        };
        (0..n).map(|_| (next(), next())).unzip()
    }

    #[test]
    fn pairs_match_checking_every_pair() {
        for (n, cell, r) in [(300, 16.0, 16.0), (300, 32.0, 16.0), (200, 8.0, 30.0), (50, 16.0, 0.0), (100, 5.0, 1000.0)] {
            let (xs, ys) = scatter(n, n as u64 + cell as u64, 400.0);
            let g = Grid::build(cell, xs.clone(), ys.clone()).unwrap();
            assert_eq!(g.pairs(r), brute(&xs, &ys, r), "n {n} cell {cell} r {r}");
        }
    }

    #[test]
    fn near_is_sorted_and_complete() {
        let (xs, ys) = scatter(500, 7, 300.0);
        let g = Grid::build(20.0, xs.clone(), ys.clone()).unwrap();
        for (x, y, r) in [(0.0, 0.0, 20.0), (150.0, -30.0, 45.0), (-75.0, 220.0, 5.0)] {
            let want: Vec<usize> = (0..xs.len()).filter(|&i| within(xs[i], ys[i], x, y, r)).collect();
            assert_eq!(g.near(x, y, r), want);
        }
        assert!(g.near(xs[0], ys[0], -1.0).is_empty());
    }

    #[test]
    fn separate_pushes_apart() {
        // Two 4 apart with r 8: each moves half the overlap, 2, away.
        let g = Grid::build(8.0, vec![0.0, 4.0, 100.0], vec![0.0, 0.0, 0.0]).unwrap();
        assert_eq!(separate(&g, 8.0, 0.5, 0.5, |_| true), vec![(-2.0, 0.0), (2.0, 0.0), (0.0, 0.0)]);
        // Only the odd ones move.
        assert_eq!(separate(&g, 8.0, 0.5, 0.5, |i| i % 2 == 1), vec![(0.0, 0.0), (2.0, 0.0), (0.0, 0.0)]);
        // Two at one spot: the lower index goes left.
        let g = Grid::build(8.0, vec![3.0, 3.0], vec![1.0, 1.0]).unwrap();
        assert_eq!(separate(&g, 8.0, 0.5, 0.5, |_| true), vec![(-0.5, 0.0), (0.5, 0.0)]);
    }

    #[test]
    fn cells_round_down_and_keys_differ() {
        assert_eq!(cell_of(-0.5, 16.0), Some(-1));
        assert_eq!(cell_of(-16.0, 16.0), Some(-1));
        assert_eq!(cell_of(15.9, 16.0), Some(0));
        assert_eq!(cell_of(1e300, 1.0), None);
        assert_ne!(key(0, -1), key(-1, 0));
    }
}
