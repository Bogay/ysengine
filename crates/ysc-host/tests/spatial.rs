//! The spatial hash plugin (crates/gay-spatial) against its YS reference
//! (crates/gay-spatial/reference.ys): the same grid value and the same
//! lists, for the same entities (#319).
#![cfg(feature = "spatial")]

use serde_json::{Value as Json, json};
use ysc_host::Instance;
use ysc_host::ysc::value::{Value, from_json, pr_str};

const REFERENCE: &str = include_str!("../../gay-spatial/reference.ys");

/// A runtime with the natives, and one where the reference's YS functions
/// of the same names replace them.
fn both() -> (Instance, Instance) {
    let native = Instance::new();
    let mut reference = Instance::new();
    reference.eval(REFERENCE).unwrap();
    (native, reference)
}

fn call(i: &mut Instance, f: &str, args: &[Value]) -> Value {
    i.call_values(f, args)
        .unwrap_or_else(|e| panic!("{f}: {e}"))
}

/// Pseudo-random numbers in [lo, hi), the same every run.
fn rng(seed: u64) -> impl FnMut(f64, f64) -> f64 {
    let mut s = seed;
    move |lo, hi| {
        s = s
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        lo + ((s >> 11) as f64 / (1u64 << 53) as f64) * (hi - lo)
    }
}

/// Entities in every shape positions come in: maps with x and y (floats
/// and integers), with pos, and [x y] vectors, some on cell edges, some
/// on the same spot, some at negative coordinates.
fn entities(n: usize, seed: u64, w: f64) -> Json {
    let mut r = rng(seed);
    let ents: Vec<Json> = (0..n)
        .map(|i| {
            let (x, y) = (r(-w / 4.0, w), r(-w / 4.0, w));
            match i % 6 {
                0 => json!({"x": x, "y": y, "id": i}),
                1 => json!({"x": x.round() as i64, "y": y.round() as i64}),
                2 => json!({"pos": [x, y]}),
                3 => json!([x, y]),
                // On a cell edge for cells of 16 and 32.
                4 => json!({"x": (x / 32.0).round() * 32.0, "y": (y / 16.0).round() * 16.0}),
                _ => json!({"x": 64, "y": -48}),
            }
        })
        .collect();
    Json::Array(ents)
}

fn same(what: &str, a: &Value, b: &Value) {
    assert!(
        a == b,
        "{what}: native and reference differ\nnative:    {}\nreference: {}",
        pr_str(a),
        pr_str(b)
    );
}

#[test]
fn native_and_reference_give_the_same_lists() {
    let (mut native, mut reference) = both();
    let mut r = rng(99);
    for (n, seed, w, cell) in [
        (0, 1, 100.0, json!(16.0)),
        (1, 2, 100.0, json!(16)),
        (60, 3, 200.0, json!(16)),
        (300, 4, 400.0, json!(16.0)),
        (300, 5, 400.0, json!(32)),
        (200, 6, 300.0, json!(7.5)),
        (120, 7, 50.0, json!(3)),
    ] {
        let ents = from_json(&entities(n, seed, w));
        let args = [ents, from_json(&cell)];
        let g = call(&mut native, "spatial-grid", &args);
        same(
            &format!("spatial-grid n {n} cell {cell}"),
            &g,
            &call(&mut reference, "spatial-grid", &args),
        );
        // Radii under, at and over the cell size, zero, negative, and one
        // wide enough to look at every entity.
        for q in 0..12 {
            let rad = match q {
                0 => json!(0),
                1 => json!(-5),
                2 => json!(10_000),
                3 => cell.clone(),
                _ => json!(r(0.0, 60.0)),
            };
            let at = [json!(r(-w / 4.0, w)), json!(r(-w / 4.0, w).round() as i64)];
            let args = [
                g.clone(),
                from_json(&at[0]),
                from_json(&at[1]),
                from_json(&rad),
            ];
            let a = call(&mut native, "grid-near", &args);
            same(
                &format!("grid-near n {n} r {rad}"),
                &a,
                &call(&mut reference, "grid-near", &args),
            );
        }
        let a = call(&mut native, "grid-pairs", std::slice::from_ref(&g));
        same(
            &format!("grid-pairs n {n}"),
            &a,
            &call(&mut reference, "grid-pairs", std::slice::from_ref(&g)),
        );
        for rad in [json!(5), json!(24.5), json!(0)] {
            let args = [g.clone(), from_json(&rad)];
            let a = call(&mut native, "grid-pairs", &args);
            same(
                &format!("grid-pairs n {n} r {rad}"),
                &a,
                &call(&mut reference, "grid-pairs", &args),
            );
        }
    }
}

#[test]
fn games_call_it_from_ys() {
    let mut i = Instance::new();
    let v = i
        .eval(
            "!ys-0\nents =:: [{x: 0, y: 0}, {x: 10, y: 0}, {x: 100, y: 100}, [12, 3]]\n\
             g =: spatial-grid(ents 16)\n=>: vector(grid-near(g 0 0 11) grid-pairs(g) grid-pairs(g 4))\n",
        )
        .unwrap();
    assert_eq!(v, json!([[0, 1], [[0, 1], [0, 3], [1, 3]], [[1, 3]]]));
    // A hot reload forgets the game's names, not the plugin's.
    i.unbind_vars(&["spatial-grid"]);
    assert!(
        i.eval("!ys-0\n=>: grid-near(spatial-grid([[1 1]] 4) 0 0 2)\n")
            .is_ok()
    );
    // A game's own function of the same name wins, for that game.
    let v = i
        .eval("!ys-0\ndefn grid-near(g x y r): :mine\n=>: grid-near(nil 0 0 0)\n")
        .unwrap();
    assert_eq!(v, json!("mine"));
}

#[test]
fn bad_arguments_are_errors_that_say_what() {
    let mut i = Instance::new();
    for (src, says) in [
        (
            "spatial-grid([hash-map(\"x\" 1)] 16)",
            "entity 0 has no x and y",
        ),
        ("spatial-grid([[1 2]] 0)", "cell must be more than 0"),
        ("spatial-grid([[\"a\" 2]] 4)", "entity 0's x: want a number"),
        ("grid-near({} 0 0 4)", "want a grid from spatial-grid"),
        ("grid-near(spatial-grid([] 4) 0 0)", "wrong number of args"),
    ] {
        let e = i
            .eval(&format!("!ys-0\n=>: {src}\n"))
            .unwrap_err()
            .to_string();
        assert!(e.contains(says), "{src}: {e}");
    }
}

/// Lists of positions, which YS code makes with list() or map(), work as
/// vectors do, in the plugin and the reference alike.
#[test]
fn lists_are_positions_too() {
    let (mut native, mut reference) = both();
    let src = "!ys-0\n=>: spatial-grid(list(list(1 2) hash-map(\"pos\" list(30 4)) [5 6]) 4)\n";
    let (a, b) = (native.eval(src).unwrap(), reference.eval(src).unwrap());
    assert_eq!(a, b);
    assert_eq!(a["xs"], json!([1.0, 30.0, 5.0]));
}
