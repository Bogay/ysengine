//! The pathfinding plugin (crates/gay-nav) against the YS it does in Rust:
//! the prelude's tilemap-path, tilemap-flow and flow-step on square cells,
//! and the hex package's hex-path and hex-reachable on hexes. Random grids,
//! the same answers.
#![cfg(feature = "nav")]

use serde_json::{Value as Json, json};
use gay_ys_host::Instance;
use gay_ys_host::gay_ys::value::{Value, from_json, pr_str};

/// A runtime with the plugin, the prelude and the hex package, plus a few
/// helpers that call the YS versions the way the plugin is called.
fn runtime() -> Instance {
    let mut i = Instance::new();
    let mut files: Vec<_> = std::fs::read_dir("../gay-core/prelude")
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "ys"))
        .collect();
    files.sort();
    files.push("../../plugins/hex/05-hex.ys".into());
    for f in &files {
        let src = format!("!ys-0\n{}", std::fs::read_to_string(f).unwrap());
        i.eval_file(&f.file_name().unwrap().to_string_lossy(), &src).unwrap_or_else(|e| panic!("{}: {e}", f.display()));
    }
    i.eval(HELPERS).unwrap();
    i
}

const HELPERS: &str = r#"!ys-0
# hex-path over a map stored as rows: hexes on it whose tile is passable,
# entering one costing what the cost map says (1 when it says nothing).
defn ref-hex-path(g kind pass cost start goal max):
  ok =: fn([h] (and (hex-grid-in? g h kind) (contains? (set pass) (hex-grid-get g h kind))))
  costf =: fn([h] (get cost (hex-grid-get g h kind) 1))
  hex-path: start goal ok hash-map("cost" costf "max" max)

defn ref-hex-reach(g kind pass start n):
  ok =: fn([h] (and (hex-grid-in? g h kind) (contains? (set pass) (hex-grid-get g h kind))))
  hex-reachable: start n ok

# Every cell's flow-dist, flow-step and flow-step around blocked.
defn ref-flow-cells(flow cells blocked):
  mapv: \(vector(flow-dist(flow _) flow-step(flow _) flow-step(flow _ blocked))) cells

defn nav-flow-cells(flow cells blocked):
  mapv: \(vector(nav-dist(flow _) nav-step(flow _) nav-step(flow _ blocked))) cells

# What nav-cuts? answers natively: close the cells, make the flow, read each start.
defn ref-cuts(nav cells goals starts opts):
  flow =: nav-flow(nav-set(nav cells nil) goals opts)
  ss =: if(number?(first(starts)) [starts] starts)
  =>: not(empty?(filter(\(nil?(nav-dist(flow _))) ss)))
"#;

fn call(i: &mut Instance, f: &str, args: &[Value]) -> Value {
    i.call_values(f, args).unwrap_or_else(|e| panic!("{f}: {e}"))
}

fn rng(seed: u64) -> impl FnMut(u64) -> u64 {
    let mut s = seed;
    move |n| {
        s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (s >> 33) % n.max(1)
    }
}

/// A w x h grid of tiles: mostly floor, some walls, mud and water.
fn grid(r: &mut impl FnMut(u64) -> u64, w: u64, h: u64, walls: u64) -> Json {
    let rows: Vec<Json> = (0..h)
        .map(|_| {
            Json::Array(
                (0..w)
                    .map(|_| {
                        let k = r(100);
                        json!(if k < walls { "#" } else if k < walls + 10 { "~" } else if k < walls + 14 { "^" } else { "." })
                    })
                    .collect(),
            )
        })
        .collect();
    Json::Array(rows)
}

/// `hex-from-offset`, to pick hexes on a map.
fn from_offset(col: i64, row: i64, kind: &str) -> (i64, i64) {
    match kind {
        "odd-r" => (col - (row - (row & 1)) / 2, row),
        "even-r" => (col - (row + (row & 1)) / 2, row),
        "odd-q" => (col, row - (col - (col & 1)) / 2),
        _ => (col, row - (col + (col & 1)) / 2),
    }
}

fn same(what: &str, a: &Value, b: &Value) {
    assert!(a == b, "{what}: native and YS differ\nnative: {}\nYS:     {}", pr_str(a), pr_str(b));
}

fn v(j: Json) -> Value {
    from_json(&j)
}

#[test]
fn square_paths_and_flows_match_the_prelude() {
    let mut i = runtime();
    let mut r = rng(7);
    let costs = [json!(null), json!({"~": 3}), json!({"~": 2.5, "^": 7}), json!({"~": null})];
    let mut paths = 0;
    for case in 0..160 {
        let (w, h) = (1 + r(24), 1 + r(18));
        let walls = r(45);
        let g = grid(&mut r, w, h, walls);
        let pass = if case % 3 == 0 { json!([".", "~"]) } else { json!([".", "~", "^"]) };
        let cost = costs[case % costs.len()].clone();
        let nav = call(&mut i, "nav-grid", &[v(g.clone()), v(pass.clone()), v(json!({"cost": cost}))]);
        let cell = |r: &mut dyn FnMut(u64) -> u64| json!([r(w + 2) as i64 - 1, r(h + 2) as i64 - 1]);
        let blocked: Vec<Json> = (0..r(6)).map(|_| cell(&mut r)).collect();
        for diagonal in [false, true] {
            for _ in 0..6 {
                let (from, to) = (cell(&mut r), cell(&mut r));
                let max = if r(5) == 0 { json!(r(20)) } else { json!(10000) };
                let opts = json!({"diagonal": diagonal, "blocked": blocked, "max": max});
                let mut ref_opts = opts.clone();
                ref_opts["cost"] = cost.clone();
                let a = call(&mut i, "nav-path", &[nav.clone(), v(from.clone()), v(to.clone()), v(opts)]);
                let b = call(&mut i, "tilemap-path", &[v(g.clone()), v(from.clone()), v(to.clone()), v(pass.clone()), v(ref_opts)]);
                same(&format!("case {case} path {from} -> {to} diagonal {diagonal} cost {cost} blocked {blocked:?} "), &a, &b);
                paths += usize::from(!a.is_nil());
            }
            // One goal or several, sometimes with a distance cap.
            let goals = if r(2) == 0 { cell(&mut r) } else { Json::Array((0..1 + r(3)).map(|_| cell(&mut r)).collect()) };
            let maxd = if r(3) == 0 { json!(r(12)) } else { json!(null) };
            let opts = json!({"diagonal": diagonal, "blocked": blocked, "max": maxd});
            let mut ref_opts = opts.clone();
            ref_opts["cost"] = cost.clone();
            let flow = call(&mut i, "nav-flow", &[nav.clone(), v(goals.clone()), v(opts)]);
            let ref_flow = call(&mut i, "tilemap-flow", &[v(g.clone()), v(goals.clone()), v(pass.clone()), v(ref_opts)]);
            // Every cell (and a ring outside), and others in the way.
            let cells: Vec<Json> = (-1..=h as i64).flat_map(|y| (-1..=w as i64).map(move |x| json!([x, y]))).collect();
            let taken: Vec<Json> = (0..r(8)).map(|_| cell(&mut r)).collect();
            let a = call(&mut i, "nav-flow-cells", &[flow, v(json!(cells)), v(json!(taken))]);
            let b = call(&mut i, "ref-flow-cells", &[ref_flow, v(json!(cells)), v(json!(taken))]);
            same(&format!("case {case} flow to {goals} diagonal {diagonal} cost {cost} max {maxd}"), &a, &b);
        }
    }
    assert!(paths > 300, "only {paths} paths found: the grids are too closed to test much");
}

#[test]
fn nav_cuts_matches_closing_the_cells_and_reading_the_flow() {
    let mut i = runtime();
    let mut r = rng(11);
    let (mut cut, mut kept) = (0, 0);
    for case in 0..200 {
        let (w, h) = (1 + r(20), 1 + r(14));
        let walls = r(35);
        let g = grid(&mut r, w, h, walls);
        let nav = call(&mut i, "nav-grid", &[v(g), v(json!([".", "~"])), v(json!({}))]);
        let cell = |r: &mut dyn FnMut(u64) -> u64| json!([r(w + 2) as i64 - 1, r(h + 2) as i64 - 1]);
        let list = |r: &mut dyn FnMut(u64) -> u64, n: u64| Json::Array((0..n).map(|_| cell(r)).collect());
        for diagonal in [false, true] {
            let (nc, ng, ns, nb) = (1 + r(10), 1 + r(3), 1 + r(4), r(4));
            let cells = if r(2) == 0 { list(&mut r, nc) } else { cell(&mut r) };
            let goals = list(&mut r, ng);
            let starts = if r(2) == 0 { list(&mut r, ns) } else { cell(&mut r) };
            let opts = json!({"diagonal": diagonal, "blocked": list(&mut r, nb)});
            let args = [nav.clone(), v(cells.clone()), v(goals.clone()), v(starts.clone()), v(opts)];
            let a = call(&mut i, "nav-cuts?", &args);
            let b = call(&mut i, "ref-cuts", &args);
            same(&format!("case {case} close {cells} goals {goals} starts {starts} diagonal {diagonal}"), &a, &b);
            if a.truthy() { cut += 1 } else { kept += 1 }
        }
    }
    assert!(cut > 40 && kept > 40, "{cut} cut, {kept} kept: the cases are too one-sided");
}

#[test]
fn nav_cuts_matches_closing_the_cells_on_hexes() {
    let mut i = runtime();
    let mut r = rng(13);
    let (mut cut, mut kept) = (0, 0);
    for case in 0..120 {
        let kind = ["odd-r", "even-r", "odd-q", "even-q"][r(4) as usize];
        let (w, h) = (1 + r(16), 1 + r(12));
        let walls = r(35);
        let g = grid(&mut r, w, h, walls);
        let nav = call(&mut i, "nav-grid", &[v(g), v(json!([".", "~"])), v(json!({"hex": kind}))]);
        // A hex on the map most of the time, now and then one just off it.
        let hex = |r: &mut dyn FnMut(u64) -> u64| {
            let (q, rr) = from_offset(r(w + 2) as i64 - 1, r(h + 2) as i64 - 1, kind);
            json!([q, rr])
        };
        let list = |r: &mut dyn FnMut(u64) -> u64, n: u64| Json::Array((0..n).map(|_| hex(r)).collect());
        let (nc, ng, ns, nb) = (1 + r(10), 1 + r(3), 1 + r(4), r(4));
        let cells = if r(2) == 0 { list(&mut r, nc) } else { hex(&mut r) };
        let goals = list(&mut r, ng);
        let starts = if r(2) == 0 { list(&mut r, ns) } else { hex(&mut r) };
        let opts = json!({"blocked": list(&mut r, nb)});
        let args = [nav.clone(), v(cells.clone()), v(goals.clone()), v(starts.clone()), v(opts)];
        let a = call(&mut i, "nav-cuts?", &args);
        let b = call(&mut i, "ref-cuts", &args);
        same(&format!("case {case} {kind} close {cells} goals {goals} starts {starts}"), &a, &b);
        if a.truthy() { cut += 1 } else { kept += 1 }
    }
    assert!(cut > 20 && kept > 20, "{cut} cut, {kept} kept: the cases are too one-sided");
}

#[test]
fn hex_paths_match_the_hex_package() {
    let mut i = runtime();
    let mut r = rng(11);
    let kinds = ["odd-r", "even-r", "odd-q", "even-q"];
    let mut paths = 0;
    for case in 0..120 {
        let kind = kinds[case % 4];
        let (w, h) = (1 + r(16), 1 + r(14));
        let walls = r(40);
        let g = grid(&mut r, w, h, walls);
        let pass = json!([".", "~", "^"]);
        let cost = if case % 2 == 0 { json!({}) } else { json!({"~": 3, "^": 1.5}) };
        let nav = call(&mut i, "nav-grid", &[v(g.clone()), v(pass.clone()), v(json!({"cost": cost, "hex": kind}))]);
        // Hexes on the map, from its offset cells.
        let hex = |r: &mut dyn FnMut(u64) -> u64| -> Json {
            let (col, row) = (r(w) as i64, r(h) as i64);
            let (q, r) = from_offset(col, row, kind);
            json!([q, r])
        };
        for _ in 0..8 {
            let (from, to) = (hex(&mut r), hex(&mut r));
            let max = if r(6) == 0 { r(15) } else { 10000 };
            let a = call(&mut i, "nav-path", &[nav.clone(), v(from.clone()), v(to.clone()), v(json!({"max": max}))]);
            let b = call(&mut i, "ref-hex-path", &[v(g.clone()), Value::str(kind), v(pass.clone()), v(cost.clone()), v(from.clone()), v(to.clone()), v(json!(max))]);
            same(&format!("case {case} {kind} hex path {from} -> {to} cost {cost}"), &a, &b);
            paths += usize::from(!a.is_nil());
        }
        // Reachable hexes with every step costing 1 are hex-reachable's,
        // as a set (it lists them ring by ring, nav-reach cheapest first).
        if case % 2 == 0 {
            let (from, n) = (hex(&mut r), r(6) as i64);
            let a = call(&mut i, "nav-reach", &[nav.clone(), v(from.clone()), Value::Int(n)]);
            let b = call(&mut i, "ref-hex-reach", &[v(g.clone()), Value::str(kind), v(pass.clone()), v(from.clone()), Value::Int(n)]);
            let set = |x: &Value| {
                let mut s: Vec<String> = gay_ys_host::gay_ys::core::seq_vec(x).ok().unwrap().iter().map(pr_str).collect();
                s.sort();
                s
            };
            assert_eq!(set(&a), set(&b), "case {case} {kind} reach {from} {n}");
        }
    }
    assert!(paths > 300, "only {paths} paths found");
}

#[test]
fn games_call_it_from_ys() {
    let mut i = Instance::new();
    let got = i
        .eval(
            "!ys-0\nnav =: nav-grid([\"....\" \".##.\" \"....\"] \".\")\n\
             flow =: nav-flow(nav [3 2])\n\
             =>: vector(nav-path(nav [0 0] [3 2]) nav-dist(flow [0 0]) nav-step(flow [0 0]) nav-reach(nav [0 0] 1) \
             nav-cost(nav [1 1]) nav-path(nav-set(nav [[1 0] [1 2]] nil) [0 0] [3 2]) nav-path(nav [0 0] [1 1]))\n",
        )
        .unwrap();
    assert_eq!(got, json!([[[0, 0], [0, 1], [0, 2], [1, 2], [2, 2], [3, 2]], 5, [0, 1], [[0, 0], [0, 1], [1, 0]], null, null, null]));
    // The grid and the flow field are plain values: they print and compare.
    let g = i.eval("!ys-0\n=>: nav-grid([[1 nil]] nil hash-map(\"cost\" identity))\n").unwrap();
    assert_eq!(g, json!({"w": 2, "h": 1, "shape": "square", "cost": [1, null]}));
}

#[test]
fn nav_move_follows_the_field() {
    let mut i = Instance::new();
    // 10 px cells; the goal is the top right cell, around the wall in the middle row.
    let got = i
        .eval(
            "!ys-0\nnav =: nav-grid([\"....\" \"##..\" \"....\"] nil hash-map(\"cost\" hash-map(\".\" 1 \"#\" nil)))\n\
             flow =: nav-flow(nav [3 0])\nO =: hash-map(\"cell\" 10)\n\
             =>: vector(nav-move(nav flow 5 25 4 O) nav-move(nav flow 5 25 100 O) nav-move(nav flow 31 5 2 assoc(O \"goal\" [35 5])) \
             nav-move(nav-set(nav [[1 2]] 2) flow 15 25 4 assoc(O \"slow\" true)) nav-move(nav flow 15 15 4 O) nav-move(nav flow 5 25 4 assoc(O \"near\" 0)))\n",
        )
        .unwrap();
    assert_eq!(
        got,
        json!([
            [9.0, 25.0],  // toward the middle of the next cell, [1 2]
            [15.0, 25.0], // a long step stops at that middle
            [33.0, 5.0],  // near the goal point: straight to it
            [17.0, 25.0], // a cell costing 2 halves the step
            null,         // in a closed cell: the field has no way
            [9.0, 25.0]
        ])
    );
    // Sliding: a step toward a goal point past a closed cell keeps the part along x.
    let got = i
        .eval("!ys-0\nnav =: nav-grid([\"..\" \"#.\"] \".\")\n=>: nav-move(nav nav-flow(nav [1 1]) 3 9 2 hash-map(\"cell\" 10 \"goal\" [7 15] \"near\" 100))\n")
        .unwrap();
    assert!(
        got[1] == json!(9.0) && got[0].as_f64().unwrap() > 3.0,
        "{got}"
    );
    let e = i.eval("!ys-0\n=>: nav-move(nav-grid([\"..\"]) nav-flow(nav-grid([\"..\"]) [0 0]) 0 0 1 hash-map(\"size\" 4))\n").unwrap_err().to_string();
    assert!(
        e.contains("unknown option \"size\" (it takes cell, goal, near, slow)"),
        "{e}"
    );
    let e = i
        .eval(
            "!ys-0\n=>: nav-move(nav-grid([\"..\"]) nav-flow(nav-grid([\"..\"]) [0 0]) 0 0 1 {})\n",
        )
        .unwrap_err()
        .to_string();
    assert!(e.contains("opts needs \"cell\""), "{e}");
}

#[test]
fn whole_numbers_stay_whole() {
    let mut i = Instance::new();
    let got = i.eval("!ys-0\nnav =: nav-grid([\"...\" \"...\"] nil hash-map(\"cost\" hash-map(\".\" 2)))\n=>: vector(nav-dist(nav-flow(nav [0 0]) [2 1]) nav-dist(nav-flow(nav [0 0] hash-map(\"diagonal\" true)) [2 1]))\n").unwrap();
    assert_eq!(got[0], json!(6));
    assert!(got[1].is_f64(), "{got}");
}

#[test]
fn bad_arguments_are_errors_that_say_what() {
    let mut i = Instance::new();
    for (src, says) in [
        ("nav-grid(5)", "want rows of tiles as a list"),
        ("nav-grid([\"..\"] nil hash-map(\"hex\" \"odd\"))", "hex is odd-r, even-r, odd-q or even-q"),
        ("nav-grid([\"..\"] nil hash-map(\"costs\" {}))", "unknown option \"costs\""),
        ("nav-grid([\"..\"] nil hash-map(\"cost\" hash-map(\".\" \"x\")))", "the cost of tile \".\": want a number"),
        ("nav-path({} [0 0] [1 0])", "want a grid from nav-grid"),
        ("nav-path(nav-grid([\"..\"]) [0 0] [1.5 0])", "want a cell of two whole numbers"),
        ("nav-path(nav-grid([\"..\"]) [0 0] [1 0] hash-map(\"diagnal\" true))", "unknown option \"diagnal\" (it takes diagonal, blocked, max)"),
        ("nav-path(nav-grid([\"..\"] nil hash-map(\"hex\" \"odd-r\")) [0 0] [1 0] hash-map(\"diagonal\" true))", "diagonal is for square cells"),
        ("nav-step(nav-grid([\"..\"]) [0 0])", "want a flow field from nav-flow"),
        ("nav-reach(nav-grid([\"..\"]) [0 0] 1 hash-map(\"max\" 3))", "unknown option \"max\" (it takes diagonal, blocked)"),
        ("nav-path(nav-grid([\"..\"]) [0 0])", "wrong number of args"),
    ] {
        let e = i.eval(&format!("!ys-0\n=>: {src}\n")).unwrap_err().to_string();
        assert!(e.contains(says), "{src}: {e}");
    }
}

#[test]
fn a_game_s_own_definition_wins() {
    let mut i = Instance::new();
    i.unbind_vars(&["nav-path"]);
    assert!(i.eval("!ys-0\n=>: nav-path(nav-grid([\"..\"]) [0 0] [1 0])\n").is_ok());
    let v = i.eval("!ys-0\ndefn nav-path(n a b): :mine\n=>: nav-path(nil 0 0)\n").unwrap();
    assert_eq!(v, json!("mine"));
}

