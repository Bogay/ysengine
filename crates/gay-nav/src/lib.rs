//! Pathfinding, a native plugin: the cheapest way across a grid of square
//! cells or hexes (A*), one flow field that any number of chasers follow,
//! and every cell a unit can reach for so much movement.
//!
//! ```yaml
//! nav =: nav-grid(s.rows "." {})           # rows of tiles; "." is open floor
//! way =: nav-path(nav [1 1] [20 9])         # [[1 1] [2 1] ... [20 9]], or nil
//! flow =: nav-flow(nav [player-cell])        # once a tick, for every chaser:
//! step =: nav-step(flow chaser-cell)         # the next cell toward the player
//! ```
//!
//! A game asks for it with `requires: [nav]`. Nothing is kept between
//! calls: the grid (`nav-grid`) and a flow field (`nav-flow`) are plain YS
//! maps of a few flat vectors, so they go in the state, print, save,
//! replay and roll back like any other value.
//!
//! The searches are the prelude's, done in Rust: on square cells `nav-path`
//! gives the same cells as `tilemap-path` and `nav-flow` the same
//! distances and next cells as `tilemap-flow` (with `nav-step` as
//! `flow-step`), and on hexes `nav-path` gives the same hexes as the hex
//! package's `hex-path`. Ties break the same way, with the same number
//! maths (whole numbers stay whole, as in YS), so every machine and the
//! browser find the same paths, tick for tick. `examples/games/horde/tests` checks
//! the two against each other.
//!
//! Cells are `[x y]` on a square grid (x the column, y the row) and axial
//! hexes `[q r]` on a hex grid (as the hex package's), whose rows are stored
//! in offset coordinates (`odd-r`, `even-r`, `odd-q` or `even-q`, as
//! `hex-to-offset`).

use gay_plugin::{NativeFunction, NativePlugin};
use std::cmp::{Ordering, Reverse};
use std::collections::BinaryHeap;
use gay_ys::eval::{R, call, err};
use gay_ys::map::Map;
use gay_ys::value::{Value, pr_str};

/// The plugin, as `gay_ys_host::plugins` lists it.
pub struct Nav;

static FUNCTIONS: &[NativeFunction] = &[
    NativeFunction {
        name: "nav-grid",
        args: "rows passable? opts?",
        min_args: 1,
        doc: "A grid to find paths on, from rows of tiles (lists, or strings of one-letter tiles): passable? (a tile value, list, set, map or function; nil: every tile) says which tiles are open, opts \"cost\" (a map or function of the tile) what entering one costs, \"hex\" (odd-r even-r odd-q even-q) makes the cells hexes.",
        f: nav_grid,
    },
    NativeFunction {
        name: "nav-set",
        args: "nav cells cost",
        min_args: 3,
        doc: "The grid with the cell (or every cell in a list of cells) costing cost to enter; nil or false closes it.",
        f: nav_set,
    },
    NativeFunction {
        name: "nav-cost",
        args: "nav cell",
        min_args: 2,
        doc: "What entering the cell costs, or nil when it is closed or off the grid.",
        f: nav_cost,
    },
    NativeFunction {
        name: "nav-path",
        args: "nav from to opts?",
        min_args: 3,
        doc: "The cheapest way from cell from to cell to (A*), both included, or nil. Options: \"diagonal\" (square cells), \"blocked\" (cells to go around, never to), \"max\" (cells to look at, default 10000).",
        f: nav_path,
    },
    NativeFunction {
        name: "nav-flow",
        args: "nav goals opts?",
        min_args: 2,
        doc: "A flow field toward a goal cell or a list of them, for nav-step and nav-dist. Options: \"diagonal\" (square cells), \"blocked\" (cells left out), \"max\" (leave out cells costing more than that).",
        f: nav_flow,
    },
    NativeFunction {
        name: "nav-cuts?",
        args: "nav cells goals starts opts?",
        min_args: 4,
        doc: "Would closing cells (a cell or a list of them) cut any of starts (a cell or a list) off from every goal? Stops as soon as every start is reached. A start that is closed and not a goal counts as cut off, as nav-dist's nil does. Options: \"diagonal\" (square cells; a closed corner is never cut), \"blocked\" (cells left out).",
        f: nav_cuts,
    },
    NativeFunction {
        name: "nav-step",
        args: "flow cell blocked?",
        min_args: 2,
        doc: "The next cell from cell toward the flow field's goal (the cell itself at a goal), or nil when it can't get there. A blocked next cell is swapped for the best free neighbour still closer, or the cell itself (wait).",
        f: nav_step,
    },
    NativeFunction {
        name: "nav-move",
        args: "nav flow x y step opts",
        min_args: 6,
        doc: "One step of a unit at world point [x y] along a flow field, on square cells of opts \"cell\" pixels: toward the middle of nav-step's next cell, or straight to opts \"goal\" [x y] once within \"near\" pixels of it (default 1.5 cells), sliding along closed cells. \"slow\" true divides step by the cost of the cell it is on. Gives [x y], or nil when the field has no way from there.",
        f: nav_move,
    },
    NativeFunction {
        name: "nav-dist",
        args: "flow cell",
        min_args: 2,
        doc: "What getting from cell to the flow field's goal costs, or nil when it can't.",
        f: nav_dist,
    },
    NativeFunction {
        name: "nav-reach",
        args: "nav from budget opts?",
        min_args: 3,
        doc: "Every cell reachable from cell from for at most budget, from included, cheapest first. Options: \"diagonal\" (square cells), \"blocked\" (cells left out).",
        f: nav_reach,
    },
];

impl NativePlugin for Nav {
    fn name(&self) -> &'static str {
        "nav"
    }

    fn description(&self) -> &'static str {
        "Pathfinding on square and hex grids, in Rust: A* paths, flow fields, moving along them and reachable cells (nav-grid, nav-path, nav-flow, nav-step, nav-move, nav-reach, nav-cuts?)."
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

// ---------------------------------------------------------------- numbers

/// A number as YS keeps it: whole numbers stay whole until a float joins
/// in, so a distance is `3` where YS says `3`, and `2.414...` where YS does.
#[derive(Clone, Copy, Debug)]
enum Num {
    I(i64),
    F(f64),
}

use Num::{F, I};

impl Num {
    fn f(self) -> f64 {
        match self {
            I(i) => i as f64,
            F(f) => f,
        }
    }
    fn add(self, o: Num) -> Num {
        match (self, o) {
            (I(a), I(b)) => a.checked_add(b).map_or(F(a as f64 + b as f64), I),
            _ => F(self.f() + o.f()),
        }
    }
    fn sub(self, o: Num) -> Num {
        match (self, o) {
            (I(a), I(b)) => a.checked_sub(b).map_or(F(a as f64 - b as f64), I),
            _ => F(self.f() - o.f()),
        }
    }
    fn mul(self, o: Num) -> Num {
        match (self, o) {
            (I(a), I(b)) => a.checked_mul(b).map_or(F(a as f64 * b as f64), I),
            _ => F(self.f() * o.f()),
        }
    }
    fn cmp(self, o: Num) -> Ordering {
        match (self, o) {
            (I(a), I(b)) => a.cmp(&b),
            _ => self.f().partial_cmp(&o.f()).unwrap_or(Ordering::Equal),
        }
    }
    fn gt(self, o: Num) -> bool {
        self.cmp(o) == Ordering::Greater
    }
    fn value(self) -> Value {
        match self {
            I(i) => Value::Int(i),
            F(f) => Value::Float(f),
        }
    }
}

fn num(what: impl Fn() -> String, v: &Value) -> R<Num> {
    match v {
        Value::Int(i) => Ok(I(*i)),
        Value::Float(f) if f.is_finite() => Ok(F(*f)),
        Value::Float(f) => err(format!("{}: want a finite number, got {f}", what())),
        other => err(format!("{}: want a number, got {} ({})", what(), other.type_name(), show(other))),
    }
}

/// sqrt(2), the length of a diagonal step, as YS's `clojure::math/sqrt(2)`.
fn root2() -> Num {
    F(2f64.sqrt())
}

// ---------------------------------------------------------------- grids

/// How a hex grid's rows are shifted (the hex package's offset kinds).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Offset {
    OddR,
    EvenR,
    OddQ,
    EvenQ,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Shape {
    Square,
    Hex(Offset),
}

impl Shape {
    fn name(self) -> &'static str {
        match self {
            Shape::Square => "square",
            Shape::Hex(Offset::OddR) => "odd-r",
            Shape::Hex(Offset::EvenR) => "even-r",
            Shape::Hex(Offset::OddQ) => "odd-q",
            Shape::Hex(Offset::EvenQ) => "even-q",
        }
    }

    fn from_name(s: &str) -> Option<Shape> {
        [Shape::Square, Shape::Hex(Offset::OddR), Shape::Hex(Offset::EvenR), Shape::Hex(Offset::OddQ), Shape::Hex(Offset::EvenQ)]
            .into_iter()
            .find(|k| k.name() == s)
    }
}

/// The six steps to a hex's neighbours, in the hex package's order
/// (`hex-dirs`).
const HEX_DIRS: [(i64, i64); 6] = [(1, 0), (1, -1), (0, -1), (-1, 0), (-1, 1), (0, 1)];

/// Coordinates further out than this are off every grid (and can't
/// overflow the offset sums).
const FAR: u64 = 1 << 40;

/// Axial hex `(q, r)` to offset cell `(col, row)`, as `hex-to-offset`.
fn to_offset((q, r): (i64, i64), k: Offset) -> (i64, i64) {
    match k {
        Offset::OddR => (q + (r - (r & 1)) / 2, r),
        Offset::EvenR => (q + (r + (r & 1)) / 2, r),
        Offset::OddQ => (q, r + (q - (q & 1)) / 2),
        Offset::EvenQ => (q, r + (q + (q & 1)) / 2),
    }
}

/// Offset cell `(col, row)` to axial hex `(q, r)`, as `hex-from-offset`.
fn from_offset((col, row): (i64, i64), k: Offset) -> (i64, i64) {
    match k {
        Offset::OddR => (col - (row - (row & 1)) / 2, row),
        Offset::EvenR => (col - (row + (row & 1)) / 2, row),
        Offset::OddQ => (col, row - (col - (col & 1)) / 2),
        Offset::EvenQ => (col, row - (col + (col & 1)) / 2),
    }
}

/// `hex-distance`.
fn hex_distance(a: (i64, i64), b: (i64, i64)) -> i64 {
    let (dq, dr) = (a.0 - b.0, a.1 - b.1);
    dq.abs().max(dr.abs()).max((dq + dr).abs())
}

/// A grid: what entering each cell costs (None: closed), by row then
/// column (offset cells on a hex grid).
struct Field {
    w: i64,
    h: i64,
    shape: Shape,
    cost: Vec<Option<Num>>,
}

impl Field {
    fn len(&self) -> usize {
        self.cost.len()
    }

    /// The index of a cell (`[x y]`, or an axial hex), if it is on the grid.
    fn index(&self, c: (i64, i64)) -> Option<usize> {
        if c.0.unsigned_abs() > FAR || c.1.unsigned_abs() > FAR {
            return None;
        }
        let (x, y) = match self.shape {
            Shape::Square => c,
            Shape::Hex(k) => to_offset(c, k),
        };
        (x >= 0 && y >= 0 && x < self.w && y < self.h).then(|| (y * self.w + x) as usize)
    }

    /// The cell at an index: `[x y]`, or an axial hex.
    fn cell(&self, i: usize) -> (i64, i64) {
        let o = (i as i64 % self.w, i as i64 / self.w);
        match self.shape {
            Shape::Square => o,
            Shape::Hex(k) => from_offset(o, k),
        }
    }

    fn cell_value(&self, i: usize) -> Value {
        let (a, b) = self.cell(i);
        Value::vec(vec![Value::Int(a), Value::Int(b)])
    }

    /// The open neighbours of index `u` and the length of each step, in
    /// the prelude's order: up, right, down, left, then (with `diagonal`)
    /// the corners whose two sides are open too, clockwise from up-right;
    /// on hexes the six directions of `hex-dirs`.
    fn neighbours(&self, u: usize, diagonal: bool, open: &impl Fn(usize) -> bool, out: &mut Vec<(usize, Num)>) {
        out.clear();
        let (a, b) = self.cell(u);
        let at = |dx: i64, dy: i64| self.index((a + dx, b + dy)).filter(|&v| open(v));
        match self.shape {
            Shape::Square => {
                let up = at(0, -1);
                let rt = at(1, 0);
                let dn = at(0, 1);
                let lf = at(-1, 0);
                out.extend([up, rt, dn, lf].into_iter().flatten().map(|v| (v, I(1))));
                if diagonal {
                    for (side1, side2, dx, dy) in [(up, rt, 1, -1), (dn, rt, 1, 1), (dn, lf, -1, 1), (up, lf, -1, -1)] {
                        if side1.is_some() && side2.is_some()
                            && let Some(v) = at(dx, dy)
                        {
                            out.push((v, root2()));
                        }
                    }
                }
            }
            Shape::Hex(_) => out.extend(HEX_DIRS.iter().filter_map(|&(dq, dr)| at(dq, dr)).map(|v| (v, I(1)))),
        }
    }
}

/// An entry of a search's heap: smallest `a`, then `b`, then cell first.
struct Entry {
    a: Num,
    b: Num,
    cell: (i64, i64),
    u: usize,
}

impl PartialEq for Entry {
    fn eq(&self, o: &Entry) -> bool {
        self.cmp(o) == Ordering::Equal
    }
}
impl Eq for Entry {}
impl PartialOrd for Entry {
    fn partial_cmp(&self, o: &Entry) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Entry {
    fn cmp(&self, o: &Entry) -> Ordering {
        self.a.cmp(o.a).then(self.b.cmp(o.b)).then(self.cell.cmp(&o.cell))
    }
}

type Heap = BinaryHeap<Reverse<Entry>>;

fn push(heap: &mut Heap, f: &Field, a: Num, b: Num, u: usize) {
    heap.push(Reverse(Entry { a, b, cell: f.cell(u), u }));
}

/// The indexes from `start` to `goal` along `came`.
fn trace(came: &[Option<usize>], goal: usize) -> Vec<usize> {
    let mut out = vec![goal];
    let mut c = goal;
    while let Some(p) = came[c] {
        out.push(p);
        c = p;
    }
    out.reverse();
    out
}

/// A* from `si` to `gi` (open, not the same cell), going around the
/// `blocked` cells (never the goal), giving up after `limit` cells. Square
/// cells search as `tilemap-impl-search`, hexes as `hex-impl-astar`.
fn astar(f: &Field, si: usize, gi: usize, blocked: &[bool], diagonal: bool, limit: Num) -> Option<Vec<usize>> {
    let open = |v: usize| f.cost[v].is_some() && (v == gi || !blocked[v]);
    let goal = f.cell(gi);
    let k = F(2f64.sqrt() - 1.0);
    let hf = |v: usize| -> Num {
        let c = f.cell(v);
        match f.shape {
            Shape::Hex(_) => I(hex_distance(c, goal)),
            Shape::Square => {
                let (dx, dy) = ((c.0 - goal.0).abs(), (c.1 - goal.1).abs());
                if diagonal { I(dx.max(dy)).add(k.mul(I(dx.min(dy)))) } else { I(dx + dy) }
            }
        }
    };
    let hex = matches!(f.shape, Shape::Hex(_));
    let mut g: Vec<Option<Num>> = vec![None; f.len()];
    let mut came: Vec<Option<usize>> = vec![None; f.len()];
    let mut heap = Heap::new();
    g[si] = Some(I(0));
    let h0 = hf(si);
    // Square: [f h cell]; hexes: [f g hex], as the YS searches keep them.
    push(&mut heap, f, h0, if hex { I(0) } else { h0 }, si);
    let mut near = Vec::with_capacity(8);
    let mut cnt: i64 = 0;
    loop {
        if I(cnt).gt(limit) {
            return None;
        }
        let Reverse(top) = heap.pop()?;
        let u = top.u;
        let gc = g[u].expect("a cell in the heap has a cost so far");
        if u == gi {
            return Some(trace(&came, gi));
        }
        let stale = if hex { top.b.gt(gc) } else { top.a.sub(top.b).gt(gc.add(F(0.000001))) };
        if stale {
            continue;
        }
        let gu = if hex { top.b } else { gc };
        f.neighbours(u, diagonal, &open, &mut near);
        for &(v, len) in &near {
            let step = f.cost[v].expect("open cells have a cost");
            let gv = if hex { gu.add(step) } else { gu.add(len.mul(step)) };
            if g[v].is_some_and(|old| gv.cmp(old) != Ordering::Less) {
                continue;
            }
            let hv = hf(v);
            push(&mut heap, f, gv.add(hv), if hex { gv } else { hv }, v);
            g[v] = Some(gv);
            came[v] = Some(u);
        }
        cnt += 1;
    }
}

/// Dijkstra outward from the `seeds`. `back`: a flow field, walking toward
/// the seeds (a cell's distance is what walking from it to the nearest seed
/// costs, and its next is the first cell on the way), as
/// `tilemap-impl-dijkstra`; otherwise walking out from them (what reaching
/// each cell costs). Cells costing more than `maxd` and the `blocked` ones
/// stay out.
fn dijkstra(f: &Field, seeds: &[usize], blocked: &[bool], diagonal: bool, maxd: Option<Num>, back: bool) -> (Vec<Option<Num>>, Vec<Option<usize>>) {
    let open = |v: usize| f.cost[v].is_some() && !blocked[v];
    let mut dist: Vec<Option<Num>> = vec![None; f.len()];
    let mut next: Vec<Option<usize>> = vec![None; f.len()];
    let mut heap = Heap::new();
    for &s in seeds {
        if dist[s].is_none() {
            dist[s] = Some(I(0));
            next[s] = Some(s);
            push(&mut heap, f, I(0), I(0), s);
        }
    }
    let mut near = Vec::with_capacity(8);
    while let Some(Reverse(top)) = heap.pop() {
        let (d, u) = (top.a, top.u);
        if d.gt(dist[u].expect("a cell in the heap has a distance")) {
            continue;
        }
        let into_u = f.cost[u].unwrap_or(I(1));
        f.neighbours(u, diagonal, &open, &mut near);
        for &(v, len) in &near {
            let step = if back { into_u } else { f.cost[v].expect("open cells have a cost") };
            let dv = d.add(len.mul(step));
            if dist[v].is_some_and(|old| dv.cmp(old) != Ordering::Less) || maxd.is_some_and(|m| dv.gt(m)) {
                continue;
            }
            push(&mut heap, f, dv, I(0), v);
            dist[v] = Some(dv);
            next[v] = Some(u);
        }
    }
    (dist, next)
}

// ---------------------------------------------------------------- YS values

/// A value as an error message shows it: the start of it when it is long.
fn show(v: &Value) -> String {
    let s = pr_str(v);
    match s.char_indices().nth(80) {
        Some((i, _)) => format!("{}...", &s[..i]),
        None => s,
    }
}

fn key(k: &str) -> Value {
    Value::str(k)
}

/// A cell `[a b]` of whole numbers.
fn cell_of(fname: &str, v: &Value) -> R<(i64, i64)> {
    let items: Vec<&Value> = match v {
        Value::Vec(x) => x.iter().collect(),
        Value::List(l) => l.as_slice().iter().collect(),
        other => return err(format!("{fname}: want a cell [x y], got {} ({})", other.type_name(), show(other))),
    };
    match items.as_slice() {
        [Value::Int(a), Value::Int(b), ..] => Ok((*a, *b)),
        _ => err(format!("{fname}: want a cell of two whole numbers [x y], got {}", show(v))),
    }
}

fn is_seq(v: &Value) -> bool {
    matches!(v, Value::Vec(_) | Value::List(_))
}

fn items(fname: &str, what: &str, v: &Value) -> R<Vec<Value>> {
    match v {
        Value::Nil | Value::Vec(_) | Value::List(_) | Value::Set(_) => gay_ys::core::seq_vec(v),
        other => err(format!("{fname}: want {what} as a list, got {} ({})", other.type_name(), show(other))),
    }
}

/// One cell, or a list of cells, as cells.
fn cells_of(fname: &str, v: &Value) -> R<Vec<(i64, i64)>> {
    let list = items(fname, "cells", v)?;
    if list.first().is_some_and(is_seq) {
        list.iter().map(|c| cell_of(fname, c)).collect()
    } else if list.is_empty() {
        Ok(vec![])
    } else {
        Ok(vec![cell_of(fname, v)?])
    }
}

/// A function's options: string (or keyword) keys, each one it takes.
struct Opts {
    diagonal: bool,
    blocked: Vec<(i64, i64)>,
    max: Option<Num>,
}

fn opts(fname: &str, v: Option<&Value>, takes: &[&str]) -> R<Opts> {
    let mut o = Opts { diagonal: false, blocked: vec![], max: None };
    let m = match v {
        None | Some(Value::Nil) => return Ok(o),
        Some(Value::Map(m)) => m,
        Some(other) => return err(format!("{fname}: want options as a map, got {} ({})", other.type_name(), show(other))),
    };
    for (k, v) in m.iter() {
        let name = match k {
            Value::Str(s) | Value::Kw(s) => &**s,
            _ => "",
        };
        match name {
            _ if !takes.contains(&name) => {
                return err(format!("{fname}: unknown option {} (it takes {})", show(k), takes.join(", ")));
            }
            "diagonal" => o.diagonal = v.truthy(),
            "blocked" => o.blocked = items(fname, "blocked cells", v)?.iter().map(|c| cell_of(fname, c)).collect::<R<_>>()?,
            "max" if !v.is_nil() => o.max = Some(num(|| format!("{fname}: max"), v)?),
            _ => {}
        }
    }
    Ok(o)
}

/// The cells in `cells` as a mask over the grid (cells off it are ignored).
fn mask(f: &Field, cells: &[(i64, i64)]) -> Vec<bool> {
    let mut m = vec![false; f.len()];
    for &c in cells {
        if let Some(i) = f.index(c) {
            m[i] = true;
        }
    }
    m
}

fn no_diagonal_on_hexes(fname: &str, f: &Field, o: &Opts) -> R<()> {
    if o.diagonal && f.shape != Shape::Square {
        return err(format!("{fname}: diagonal is for square cells; a hex grid's six neighbours are all one step"));
    }
    Ok(())
}

/// A cost as a grid keeps it: nil (or false) for closed, or a number.
fn cost_of(what: impl Fn() -> String, v: &Value) -> R<Option<Num>> {
    match v {
        Value::Nil | Value::Bool(false) => Ok(None),
        v => num(what, v).map(Some),
    }
}

/// A cost to enter a cell, as `nav-grid` and `nav-set` take it: nil (or
/// false) for closed, or a number not below 0 (two cells costing less than
/// 0 would make a loop that gets cheaper each time round, and the search
/// would never end).
fn step_cost(what: impl Fn() -> String, v: &Value) -> R<Option<Num>> {
    match cost_of(&what, v)? {
        Some(c) if c.cmp(I(0)) == Ordering::Less => err(format!("{}: want 0 or more, got {}", what(), show(v))),
        c => Ok(c),
    }
}

fn nav_grid(a: &[Value]) -> R<Value> {
    const F: &str = "nav-grid";
    // A row is a list of tiles, or a string of one-letter tiles.
    let row = |r: &Value| match r {
        Value::Str(s) => Ok(s.chars().map(|c| Value::str(c.encode_utf8(&mut [0; 4]))).collect()),
        r => items(F, "each row", r),
    };
    let rows = items(F, "rows of tiles", &a[0])?.iter().map(row).collect::<R<Vec<_>>>()?;
    let o = match a.get(2) {
        None | Some(Value::Nil) => None,
        Some(Value::Map(m)) => Some(m.clone()),
        Some(other) => return err(format!("{F}: want options as a map, got {} ({})", other.type_name(), show(other))),
    };
    let mut cost_opt = None;
    let mut shape = Shape::Square;
    if let Some(m) = &o {
        for (k, v) in m.iter() {
            match k {
                Value::Str(s) | Value::Kw(s) if &**s == "cost" => cost_opt = Some(v.clone()).filter(|v| !v.is_nil()),
                Value::Str(s) | Value::Kw(s) if &**s == "hex" => {
                    shape = match v {
                        Value::Nil => Shape::Square,
                        Value::Str(s) | Value::Kw(s) if &**s != "square" => match Shape::from_name(s) {
                            Some(k) => k,
                            None => return err(format!("{F}: hex is odd-r, even-r, odd-q or even-q, not {}", show(v))),
                        },
                        _ => return err(format!("{F}: hex is odd-r, even-r, odd-q or even-q, not {}", show(v))),
                    }
                }
                _ => return err(format!("{F}: unknown option {} (it takes cost, hex)", show(k))),
            }
        }
    }
    let passable = a.get(1).cloned().unwrap_or(Value::Nil);
    let open = |tile: &Value| -> R<bool> {
        Ok(match &passable {
            Value::Nil => true,
            Value::Vec(_) | Value::List(_) => gay_ys::core::seq_vec(&passable)?.contains(tile),
            p @ (Value::Fn(_) | Value::Map(_) | Value::Set(_) | Value::Var(_)) => call(p, std::slice::from_ref(tile))?.truthy(),
            p => p == tile,
        })
    };
    let one = |tile: &Value| -> R<Option<Num>> {
        let what = || format!("{F}: the cost of tile {}", show(tile));
        match &cost_opt {
            None => Ok(Some(I(1))),
            Some(Value::Map(m)) => match m.get(tile) {
                Some(c) => step_cost(what, c),
                None => Ok(Some(I(1))),
            },
            Some(c) => step_cost(what, &call(c, std::slice::from_ref(tile))?),
        }
    };
    let h = rows.len();
    let w = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut cost = Vec::with_capacity(w * h);
    for row in &rows {
        for x in 0..w {
            cost.push(match row.get(x) {
                Some(tile) if open(tile)? => one(tile)?.map_or(Value::Nil, Num::value),
                _ => Value::Nil,
            });
        }
    }
    Ok(grid_value(w as i64, h as i64, shape, Value::Vec(cost.into_iter().collect())))
}

fn grid_value(w: i64, h: i64, shape: Shape, cost: Value) -> Value {
    Value::map(Map::from_distinct(vec![
        (key("w"), Value::Int(w)),
        (key("h"), Value::Int(h)),
        (key("shape"), Value::str(shape.name())),
        (key("cost"), cost),
    ]))
}

/// A map's `w`, `h` and `shape`, as `nav-grid` and `nav-flow` make them.
fn dims(fname: &str, m: &Map, what: &str) -> R<(i64, i64, Shape)> {
    let bad = || err(format!("{fname}: want {what}"));
    let (Some(Value::Int(w)), Some(Value::Int(h)), Some(Value::Str(s))) = (m.get(&key("w")), m.get(&key("h")), m.get(&key("shape"))) else {
        return bad();
    };
    match Shape::from_name(s) {
        Some(shape) if *w >= 0 && *h >= 0 && w.checked_mul(*h).is_some() => Ok((*w, *h, shape)),
        _ => bad(),
    }
}

fn the_map<'a>(fname: &str, v: &'a Value, what: &str) -> R<&'a Map> {
    match v {
        Value::Map(m) => Ok(m),
        other => err(format!("{fname}: want {what}, got {} ({})", other.type_name(), show(other))),
    }
}

const A_GRID: &str = "a grid from nav-grid";

/// A grid value, checked, with its costs read.
fn field(fname: &str, v: &Value) -> R<Field> {
    let m = the_map(fname, v, A_GRID)?;
    let (w, h, shape) = dims(fname, m, A_GRID)?;
    let Some(Value::Vec(cv)) = m.get(&key("cost")) else { return err(format!("{fname}: want {A_GRID}")) };
    if cv.len() as i64 != w * h {
        return err(format!("{fname}: want {A_GRID} (its cost list is not w x h long)"));
    }
    let cost = cv.iter().enumerate().map(|(i, c)| step_cost(|| format!("{fname}: the grid's cost {i}"), c)).collect::<R<_>>()?;
    Ok(Field { w, h, shape, cost })
}

fn nav_set(a: &[Value]) -> R<Value> {
    const F: &str = "nav-set";
    let f = field(F, &a[0])?;
    let cost = step_cost(|| format!("{F}: cost"), &a[2])?.map_or(Value::Nil, Num::value);
    let m = the_map(F, &a[0], A_GRID)?;
    let Some(Value::Vec(cv)) = m.get(&key("cost")) else { unreachable!("field checked it") };
    let mut cv = cv.clone();
    for c in cells_of(F, &a[1])? {
        if let Some(i) = f.index(c) {
            cv.set(i, cost.clone());
        }
    }
    let mut m = m.clone();
    m.insert(key("cost"), Value::Vec(cv));
    Ok(Value::map(m))
}

fn nav_cost(a: &[Value]) -> R<Value> {
    const F: &str = "nav-cost";
    let m = the_map(F, &a[0], A_GRID)?;
    let (w, h, shape) = dims(F, m, A_GRID)?;
    let at = Field { w, h, shape, cost: vec![] }.index(cell_of(F, &a[1])?);
    Ok(match (at, m.get(&key("cost"))) {
        (Some(i), Some(Value::Vec(cv))) => cv.get(i).cloned().unwrap_or(Value::Nil),
        _ => Value::Nil,
    })
}

fn cells_value(f: &Field, path: impl IntoIterator<Item = usize>) -> Value {
    Value::Vec(path.into_iter().map(|i| f.cell_value(i)).collect())
}

fn nav_path(a: &[Value]) -> R<Value> {
    const F: &str = "nav-path";
    let f = field(F, &a[0])?;
    let (from, to) = (cell_of(F, &a[1])?, cell_of(F, &a[2])?);
    let o = opts(F, a.get(3), &["diagonal", "blocked", "max"])?;
    no_diagonal_on_hexes(F, &f, &o)?;
    if from == to {
        return Ok(Value::vec(vec![Value::vec(vec![Value::Int(from.0), Value::Int(from.1)])]));
    }
    let (Some(si), Some(gi)) = (f.index(from), f.index(to)) else { return Ok(Value::Nil) };
    if f.cost[gi].is_none() {
        return Ok(Value::Nil);
    }
    let blocked = mask(&f, &o.blocked);
    Ok(match astar(&f, si, gi, &blocked, o.diagonal, o.max.unwrap_or(I(10000))) {
        Some(path) => cells_value(&f, path),
        None => Value::Nil,
    })
}

fn nav_flow(a: &[Value]) -> R<Value> {
    const F: &str = "nav-flow";
    let f = field(F, &a[0])?;
    let o = opts(F, a.get(2), &["diagonal", "blocked", "max"])?;
    no_diagonal_on_hexes(F, &f, &o)?;
    let seeds: Vec<usize> = cells_of(F, &a[1])?.into_iter().filter_map(|c| f.index(c)).collect();
    let (dist, next) = dijkstra(&f, &seeds, &mask(&f, &o.blocked), o.diagonal, o.max, true);
    Ok(Value::map(Map::from_distinct(vec![
        (key("w"), Value::Int(f.w)),
        (key("h"), Value::Int(f.h)),
        (key("shape"), Value::str(f.shape.name())),
        (key("diagonal"), Value::Bool(o.diagonal)),
        (key("dist"), Value::Vec(dist.into_iter().map(|d| d.map_or(Value::Nil, Num::value)).collect())),
        (key("next"), Value::Vec(next.into_iter().map(|n| n.map_or(Value::Nil, |n| Value::Int(n as i64))).collect())),
    ])))
}

/// Would closing `a[1]` leave a start in `a[3]` with no way to any goal in
/// `a[2]`? One search from the goals over the grid with those cells closed
/// (the same steps as `nav-flow`, costs aside), stopping once every start
/// is reached.
fn nav_cuts(a: &[Value]) -> R<Value> {
    const F: &str = "nav-cuts?";
    let f = field(F, &a[0])?;
    let o = opts(F, a.get(4), &["diagonal", "blocked"])?;
    no_diagonal_on_hexes(F, &f, &o)?;
    let mut blocked = mask(&f, &o.blocked);
    let mut closed = mask(&f, &cells_of(F, &a[1])?);
    for (b, c) in blocked.iter_mut().zip(closed.drain(..)) {
        *b |= c;
    }
    let seeds: Vec<usize> = cells_of(F, &a[2])?.into_iter().filter_map(|c| f.index(c)).collect();
    let mut want = vec![false; f.len()];
    let mut wanted = 0;
    for c in cells_of(F, &a[3])? {
        let Some(i) = f.index(c) else { return Ok(Value::Bool(true)) };
        if !std::mem::replace(&mut want[i], true) {
            wanted += 1;
        }
    }
    let open = |v: usize| f.cost[v].is_some() && !blocked[v];
    let mut seen = vec![false; f.len()];
    let mut stack = Vec::new();
    for s in seeds {
        if !std::mem::replace(&mut seen[s], true) {
            wanted -= usize::from(want[s]);
            stack.push(s);
        }
    }
    let mut near = Vec::with_capacity(8);
    while wanted > 0 {
        let Some(u) = stack.pop() else { break };
        f.neighbours(u, o.diagonal, &open, &mut near);
        for &(v, _) in &near {
            if !std::mem::replace(&mut seen[v], true) {
                wanted -= usize::from(want[v]);
                stack.push(v);
            }
        }
    }
    Ok(Value::Bool(wanted > 0))
}

const A_FLOW: &str = "a flow field from nav-flow";

/// A flow field value, read in place (a step looks at a few cells only).
struct Flow<'a> {
    at: Field,
    diagonal: bool,
    dist: &'a gay_ys::Vector,
    next: &'a gay_ys::Vector,
}

fn flow<'a>(fname: &str, v: &'a Value) -> R<Flow<'a>> {
    let m = the_map(fname, v, A_FLOW)?;
    let (w, h, shape) = dims(fname, m, A_FLOW)?;
    let (Some(Value::Vec(dist)), Some(Value::Vec(next))) = (m.get(&key("dist")), m.get(&key("next"))) else {
        return err(format!("{fname}: want {A_FLOW}"));
    };
    if dist.len() as i64 != w * h || next.len() != dist.len() {
        return err(format!("{fname}: want {A_FLOW} (its lists are not w x h long)"));
    }
    let diagonal = m.get(&key("diagonal")).is_some_and(Value::truthy);
    Ok(Flow { at: Field { w, h, shape, cost: vec![] }, diagonal, dist, next })
}

impl Flow<'_> {
    fn dist(&self, fname: &str, c: (i64, i64)) -> R<Option<Num>> {
        match self.at.index(c) {
            Some(i) => cost_of(|| format!("{fname}: the flow field's distance {i}"), &self.dist[i]),
            None => Ok(None),
        }
    }
}

enum Taken<'a> {
    Cells(Vec<(i64, i64)>),
    Set(&'a gay_ys::value::Set),
}

impl Taken<'_> {
    fn has(&self, c: (i64, i64)) -> bool {
        match self {
            Taken::Cells(v) => v.contains(&c),
            Taken::Set(s) => s.contains(&Value::vec(vec![Value::Int(c.0), Value::Int(c.1)])),
        }
    }
}

fn nav_dist(a: &[Value]) -> R<Value> {
    const F: &str = "nav-dist";
    let fl = flow(F, &a[0])?;
    Ok(fl.dist(F, cell_of(F, &a[1])?)?.map_or(Value::Nil, Num::value))
}

fn nav_step(a: &[Value]) -> R<Value> {
    const F: &str = "nav-step";
    let fl = flow(F, &a[0])?;
    let c = cell_of(F, &a[1])?;
    let Some(i) = fl.at.index(c) else { return Ok(Value::Nil) };
    let n = match &fl.next[i] {
        Value::Nil => return Ok(Value::Nil),
        Value::Int(n) if *n >= 0 && (*n as usize) < fl.next.len() => *n as usize,
        other => return err(format!("{F}: want {A_FLOW} (its next {i} is {})", show(other))),
    };
    // The cells in the way: a list, or a set (quicker to look in when it
    // holds every chaser's cell).
    let taken = match a.get(2) {
        None | Some(Value::Nil) => Taken::Cells(vec![]),
        Some(Value::Set(set)) => Taken::Set(set),
        Some(b) => Taken::Cells(items(F, "blocked cells", b)?.iter().map(|c| cell_of(F, c)).collect::<R<Vec<_>>>()?),
    };
    let next = fl.at.cell(n);
    if n == i || !taken.has(next) {
        return Ok(fl.at.cell_value(n));
    }
    // The next cell is taken: the free neighbour closest to the goal and
    // closer than this one, as flow-step's detour, or wait here.
    let here = fl.dist(F, c)?;
    let (x, y) = c;
    let mut near: Vec<(i64, i64)> = match fl.at.shape {
        Shape::Square => vec![(x, y - 1), (x + 1, y), (x, y + 1), (x - 1, y)],
        Shape::Hex(_) => HEX_DIRS.iter().map(|(dq, dr)| (x + dq, y + dr)).collect(),
    };
    if fl.diagonal && fl.at.shape == Shape::Square {
        for (dx, dy) in [(1, -1), (1, 1), (-1, 1), (-1, -1)] {
            if fl.dist(F, (x + dx, y + dy))?.is_some() && fl.dist(F, (x + dx, y))?.is_some() && fl.dist(F, (x, y + dy))?.is_some() {
                near.push((x + dx, y + dy));
            }
        }
    }
    let mut best: Option<(Num, (i64, i64))> = None;
    for v in near {
        let Some(d) = fl.dist(F, v)? else { continue };
        if taken.has(v) || !here.is_some_and(|h| d.cmp(h) == Ordering::Less) {
            continue;
        }
        if best.is_none_or(|(bd, bv)| d.cmp(bd).then(v.cmp(&bv)) == Ordering::Less) {
            best = Some((d, v));
        }
    }
    let (bx, by) = best.map_or(c, |(_, v)| v);
    Ok(Value::vec(vec![Value::Int(bx), Value::Int(by)]))
}

/// The cost of entering the cell under a world point, read from the grid's
/// cost vector in place (None: closed or off the grid).
fn cost_at(fname: &str, at: &Field, cv: &gay_ys::Vector, cell: f64, x: f64, y: f64) -> R<Option<Num>> {
    let c = ((x / cell).floor(), (y / cell).floor());
    if !(c.0.abs() < FAR as f64 && c.1.abs() < FAR as f64) {
        return Ok(None);
    }
    match at.index((c.0 as i64, c.1 as i64)) {
        Some(i) => step_cost(|| format!("{fname}: the grid's cost {i}"), &cv[i]),
        None => Ok(None),
    }
}

fn nav_move(a: &[Value]) -> R<Value> {
    const F: &str = "nav-move";
    let m = the_map(F, &a[0], A_GRID)?;
    let (w, h, shape) = dims(F, m, A_GRID)?;
    if shape != Shape::Square {
        return err(format!("{F}: works on square cells only"));
    }
    let Some(Value::Vec(cv)) = m.get(&key("cost")) else { return err(format!("{F}: want {A_GRID}")) };
    if cv.len() as i64 != w * h {
        return err(format!("{F}: want {A_GRID} (its cost list is not w x h long)"));
    }
    let at = Field { w, h, shape, cost: vec![] };
    let fl = flow(F, &a[1])?;
    if (fl.at.w, fl.at.h) != (w, h) || fl.at.shape != shape {
        return err(format!("{F}: the flow field is not the grid's size and shape"));
    }
    let f = |what: &'static str, v: &Value| -> R<f64> { Ok(num(|| format!("{F}: {what}"), v)?.f()) };
    let (x, y, step) = (f("x", &a[2])?, f("y", &a[3])?, f("step", &a[4])?);
    let o = the_map(F, &a[5], "an options map")?;
    const TAKES: [&str; 4] = ["cell", "goal", "near", "slow"];
    for k in o.keys() {
        if !matches!(k, Value::Str(k) if TAKES.contains(&k.as_ref())) {
            return err(format!("{F}: unknown option {} (it takes {})", show(k), TAKES.join(", ")));
        }
    }
    let cell = match o.get(&key("cell")) {
        Some(c) => f("cell", c)?,
        None => return err(format!("{F}: opts needs \"cell\", a cell's size in pixels")),
    };
    if cell.is_nan() || cell <= 0.0 {
        return err(format!("{F}: cell must be more than 0"));
    }
    let open = |x: f64, y: f64| -> R<bool> { Ok(cost_at(F, &at, cv, cell, x, y)?.is_some()) };
    let step = match (o.get(&key("slow")).is_some_and(Value::truthy), cost_at(F, &at, cv, cell, x, y)?) {
        (true, Some(c)) if c.f() > 0.0 => step / c.f(),
        _ => step,
    };
    let near = match o.get(&key("near")) {
        Some(n) => f("near", n)?,
        None => cell * 1.5,
    };
    let goal = match o.get(&key("goal")) {
        None | Some(Value::Nil) => None,
        Some(g) => {
            let g = items(F, "goal", g)?;
            let [gx, gy] = g.as_slice() else { return err(format!("{F}: goal must be [x y]")) };
            Some((f("goal x", gx)?, f("goal y", gy)?))
        }
    };
    let target = match goal {
        Some((gx, gy)) if (gx - x).powi(2) + (gy - y).powi(2) < near * near => (gx, gy),
        _ => {
            let c = ((x / cell).floor() as i64, (y / cell).floor() as i64);
            let Some(i) = fl.at.index(c) else { return Ok(Value::Nil) };
            let n = match &fl.next[i] {
                Value::Nil => return Ok(Value::Nil),
                Value::Int(n) if *n >= 0 && (*n as usize) < fl.next.len() => *n as usize,
                other => return err(format!("{F}: want {A_FLOW} (its next {i} is {})", show(other))),
            };
            let (nx, ny) = fl.at.cell(n);
            ((nx as f64 + 0.5) * cell, (ny as f64 + 0.5) * cell)
        }
    };
    // Toward the target, then along x or y alone when the way is closed.
    let (dx, dy) = (target.0 - x, target.1 - y);
    let d = (dx * dx + dy * dy).sqrt().max(0.001);
    let k = (step / d).min(1.0);
    let (nx, ny) = (x + dx * k, y + dy * k);
    let (rx, ry) = if open(nx, ny)? {
        (nx, ny)
    } else if open(nx, y)? {
        (nx, y)
    } else if open(x, ny)? {
        (x, ny)
    } else {
        (x, y)
    };
    Ok(Value::vec(vec![Value::Float(rx), Value::Float(ry)]))
}

fn nav_reach(a: &[Value]) -> R<Value> {
    const F: &str = "nav-reach";
    let f = field(F, &a[0])?;
    let from = cell_of(F, &a[1])?;
    let budget = num(|| format!("{F}: budget"), &a[2])?;
    let o = opts(F, a.get(3), &["diagonal", "blocked"])?;
    no_diagonal_on_hexes(F, &f, &o)?;
    let Some(s) = f.index(from) else { return Ok(Value::vec(vec![])) };
    if budget.cmp(I(0)) == Ordering::Less {
        return Ok(Value::vec(vec![]));
    }
    let (dist, _) = dijkstra(&f, &[s], &mask(&f, &o.blocked), o.diagonal, Some(budget), false);
    let mut got: Vec<(Num, (i64, i64), usize)> = dist.iter().enumerate().filter_map(|(i, d)| d.map(|d| (d, f.cell(i), i))).collect();
    got.sort_by(|a, b| a.0.cmp(b.0).then(a.1.cmp(&b.1)));
    Ok(cells_value(&f, got.into_iter().map(|(_, _, i)| i)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(rows: &[&str]) -> Field {
        let w = rows[0].len() as i64;
        let cost = rows.iter().flat_map(|r| r.chars()).map(|c| (c != '#').then_some(if c == '~' { I(5) } else { I(1) })).collect();
        Field { w, h: rows.len() as i64, shape: Shape::Square, cost }
    }

    fn path_cost(f: &Field, path: &[usize], diagonal: bool) -> f64 {
        path.windows(2)
            .map(|w| {
                let (a, b) = (f.cell(w[0]), f.cell(w[1]));
                let len = if diagonal && a.0 != b.0 && a.1 != b.1 { 2f64.sqrt() } else { 1.0 };
                len * f.cost[w[1]].unwrap().f()
            })
            .sum()
    }

    #[test]
    fn a_star_finds_the_cheapest_way() {
        let f = square(&["..........", ".########.", ".#......#.", ".#.####.#.", "...#~~#...", "####..##..", ".........."]);
        let none = vec![false; f.len()];
        for diagonal in [false, true] {
            for (from, to) in [((0, 0), (9, 6)), ((2, 2), (5, 5)), ((0, 6), (9, 0))] {
                let (si, gi) = (f.index(from).unwrap(), f.index(to).unwrap());
                let path = astar(&f, si, gi, &none, diagonal, I(10000)).unwrap();
                assert_eq!((path[0], *path.last().unwrap()), (si, gi));
                // Forward Dijkstra from the start gives the cheapest cost.
                let (dist, _) = dijkstra(&f, &[si], &none, diagonal, None, false);
                let best = dist[gi].unwrap().f();
                assert!((path_cost(&f, &path, diagonal) - best).abs() < 1e-9, "{from:?} -> {to:?} diagonal {diagonal}");
            }
        }
    }

    #[test]
    fn hex_offsets_round_trip() {
        for k in [Offset::OddR, Offset::EvenR, Offset::OddQ, Offset::EvenQ] {
            for q in -5..5 {
                for r in -5..5 {
                    assert_eq!(from_offset(to_offset((q, r), k), k), (q, r), "{k:?}");
                }
            }
        }
        let f = Field { w: 7, h: 5, shape: Shape::Hex(Offset::OddR), cost: vec![Some(I(1)); 35] };
        for i in 0..35 {
            assert_eq!(f.index(f.cell(i)), Some(i));
        }
    }

    #[test]
    fn numbers_stay_whole_until_a_float_joins() {
        assert!(matches!(I(2).add(I(3)), I(5)));
        assert!(matches!(I(2).mul(root2()), F(_)));
        assert!(matches!(I(i64::MAX).add(I(1)), F(_)));
        assert_eq!(I(3).cmp(F(3.0)), Ordering::Equal);
    }

    #[test]
    fn costs_below_zero_and_far_cells_are_refused() {
        let rows = Value::vec(vec![Value::str("..")]);
        let opts = Value::map(Map::from_distinct(vec![(key("cost"), Value::map(Map::from_distinct(vec![(Value::str("."), Value::Int(-1))])))]));
        assert!(nav_grid(&[rows.clone(), Value::Nil, opts]).is_err());
        let Ok(grid) = nav_grid(&[rows, Value::Nil]) else { panic!("a grid") };
        let cell = Value::vec(vec![Value::Int(0), Value::Int(0)]);
        assert!(nav_set(&[grid.clone(), cell, Value::Float(-0.5)]).is_err());
        let far = Value::vec(vec![Value::Int(i64::MIN), Value::Int(i64::MIN)]);
        assert!(nav_cost(&[grid, far]).is_ok_and(|v| v.is_nil()));
    }

    fn grid(rows: &[&str]) -> Value {
        let rows = Value::vec(rows.iter().map(|r| Value::str(r)).collect());
        let passable = Value::str(".");
        nav_grid(&[rows, passable]).ok().expect("a grid")
    }

    fn cell(x: i64, y: i64) -> Value {
        Value::vec(vec![Value::Int(x), Value::Int(y)])
    }

    fn cuts(g: &Value, cells: Vec<Value>, goals: Value, starts: Value, diagonal: bool) -> bool {
        let o = Value::map(Map::from_distinct(vec![(key("diagonal"), Value::Bool(diagonal))]));
        let r = nav_cuts(&[g.clone(), Value::vec(cells), goals, starts, o]).ok().expect("nav-cuts?");
        r.truthy()
    }

    #[test]
    fn closing_a_wall_cuts_and_a_gap_does_not() {
        let g = grid(&["...", "...", "..."]);
        let col = vec![cell(1, 0), cell(1, 1), cell(1, 2)];
        assert!(cuts(&g, col.clone(), cell(2, 1), cell(0, 1), false));
        assert!(!cuts(&g, col[..2].to_vec(), cell(2, 1), cell(0, 1), false));
        // Two starts: one stays connected, the other is walled off.
        let starts = Value::vec(vec![cell(2, 0), cell(0, 1)]);
        assert!(cuts(&g, col, cell(2, 2), starts, false));
    }

    #[test]
    fn closing_both_corner_cells_cuts_a_diagonal_step() {
        // The diagonal step (0,0)-(1,1) is also closed by closing its two corners.
        let t = grid(&["..", ".."]);
        let (from, to) = (cell(0, 0), cell(1, 1));
        assert!(!cuts(&t, vec![cell(1, 0)], to.clone(), from.clone(), true));
        assert!(cuts(&t, vec![cell(1, 0), cell(0, 1)], to.clone(), from.clone(), true));
        assert!(cuts(&t, vec![cell(1, 0), cell(0, 1)], to, from, false));
    }

    #[test]
    fn a_closed_start_or_one_off_the_grid_is_cut_off() {
        let g = grid(&["..", ".."]);
        assert!(cuts(&g, vec![cell(0, 0)], cell(1, 1), cell(0, 0), true));
        assert!(!cuts(&g, vec![cell(0, 0)], cell(0, 0), cell(0, 0), true));
        assert!(cuts(&g, vec![], cell(1, 1), cell(5, 5), true));
    }

    #[test]
    fn walls_and_limits_give_no_path() {
        let f = square(&["..#..", "..#..", "..#.."]);
        let none = vec![false; f.len()];
        assert!(astar(&f, 0, 4, &none, true, I(10000)).is_none());
        let f = square(&["..........", ".........."]);
        assert!(astar(&f, 0, 9, &[false; 20], false, I(3)).is_none());
        assert!(astar(&f, 0, 9, &[false; 20], false, I(100)).is_some());
    }
}
