//! The shape plugin (crates/gay-shape) called from YS.
#![cfg(feature = "shape")]

use gay_ys_host::Instance;
use serde_json::{Value as Json, json};

fn run(src: &str) -> Json {
    Instance::new().eval(&format!("!ys-0\n=>: {src}\n")).unwrap_or_else(|e| panic!("{src}: {e}"))
}

fn fails(src: &str) -> String {
    Instance::new().eval(&format!("!ys-0\n=>: {src}\n")).unwrap_err().to_string()
}

fn count(m: &Json, key: &str) -> usize {
    m[key].as_array().map_or(0, Vec::len)
}

#[test]
fn a_mesh_is_a_mesh_make_map() {
    let m = run("shape/lathe([[0 1] [2 1]] {\"sides\" 4 \"caps\" false \"color\" [1 0 0] \"uv-at\" [0 16.5]})");
    let n = count(&m, "positions") / 3;
    assert_eq!((n, count(&m, "normals"), count(&m, "colors"), count(&m, "uvs"), count(&m, "indices")), (16, 48, 64, 32, 24));
    assert_eq!(m["colors"][3], json!(1.0));
    assert!(m["uvs"].as_array().unwrap().iter().skip(1).step_by(2).all(|v| (16.5..=18.5).contains(&v.as_f64().unwrap())));
}

#[test]
fn parts_are_placed_and_joined() {
    let highest = |src: &str| {
        let m = run(src);
        m["positions"].as_array().unwrap().iter().skip(1).step_by(3).map(|y| y.as_f64().unwrap()).fold(f64::MIN, f64::max)
    };
    let box_ = "shape/extrude([[[0 0] [1 0] [1 1] [0 1]]] 2 {\"bevel\" 0.1})";
    assert_eq!(highest(&format!("shape/join([{box_} nil [{box_} {{\"pos\" [0 3 0]}}]])")), 5.0);
    assert_eq!(highest(&format!("shape/move({box_} {{\"scale\" [1 -1 1]}})")), 0.0);
    assert_eq!(count(&run("shape/join([])"), "indices"), 0);
    // A cut plugin's mesh and back.
    assert_eq!(highest(&format!("shape/move(slice/mesh({box_} [0 1 0] [0 1 0]).back {{\"pos\" [0 1 0]}})")), 2.0);
}

#[test]
fn solids_melt() {
    let m = run("shape/blend([\"smooth-union\" 0.3 [\"color\" [1 0 0] [\"sphere\" 1]] [\"move\" [1.5 0 0] [\"rotate\" 0.5 [\"box\" 1 1 1]]] [\"capsule\" [0 0 0] 0.4 [0 2 0]]] {\"cell\" 0.2 \"uv-at\" [0 16]})");
    let n = count(&m, "positions") / 3;
    assert!(n > 200);
    assert_eq!((count(&m, "normals"), count(&m, "colors"), count(&m, "uvs")), (3 * n, 4 * n, 2 * n));
    assert!(m["uvs"].as_array().unwrap().iter().skip(1).step_by(2).all(|v| v.as_f64().unwrap() >= 16.0));
}

#[test]
fn mistakes_are_errors_that_say_where() {
    for (src, want) in [
        ("shape/lathe([[0 1]])", "profile has 1 points, needs 2"),
        ("shape/lathe([[0 1] [1]])", "profile 1 is 2 numbers, not 1"),
        ("shape/lathe([[0 1] [1 1]] {\"side\" 5})", "no option \"side\", only sides, caps"),
        ("shape/lathe([[0 1] [1 1]] {\"sides\" 100000})", "sides is 100000, not a whole number from 3 to 256"),
        ("shape/lathe(vec(map(\\(vector(_ 1)) range(1000))) {\"sides\" 256})", "more than 200000"),
        ("shape/sweep([[0 0 0] [0 0 0]] 1)", "two different points"),
        ("shape/sweep([[0 0 0] [1 0 0]] 1 {\"scale\" [1]})", "scale has 1 entries for 2 points"),
        ("shape/loft([[[0 0 0] [1 0 0] [0 1 0]] [[0 0 1] [1 0 1]]])", "ring 1 has 2 points"),
        ("shape/extrude([] 1)", "outlines is empty"),
        ("shape/extrude([[[0 0] [1 0] [1 1] [0 1]]] 4 {\"bevel\" 0.6})", "bevel is too wide"),
        ("shape/extrude([[[0 0] [1 1] [1 0] [0 1]]] 1)", "no area"),
        ("shape/extrude([[[0 0] [3 0] [3 2] [1 -1] [0 2]]] 1)", "an end can't be filled"),
        ("shape/blend([])", "a solid starts with its name: sphere, box"),
        ("shape/blend([\"ball\" 1])", "no solid \"ball\", only sphere, box"),
        ("shape/blend([\"sphere\"])", "sphere is [\"sphere\" r]"),
        ("shape/blend([\"sphere\" -1])", "sphere's radius is less than 0"),
        ("shape/blend([\"scale\" [1 0 1] [\"sphere\" 1]])", "scale is not more than 0"),
        ("shape/blend([\"sphere\" 1] {\"cell\" 0.001})", "take a larger cell"),
        ("shape/blend([\"sphere\" 1] {\"cell\" 0})", "cell is not more than 0"),
        ("shape/blend(reduce(\\(vector(\"round\" 0 _1)) [\"sphere\" 1] range(100)))", "operations deep"),
        ("shape/blend(reduce(\\(vector(\"union\" _1 _1)) [\"sphere\" 1] range(40)))", "more than 10000 solids"),
        ("shape/join([[1 2 3]])", "a part is a mesh or [mesh opts]"),
        ("shape/move({} {\"rot\" [1 2]})", "rot is a yaw"),
    ] {
        let got = fails(src);
        assert!(got.contains(want), "{src}\n  got: {got}\n  want: {want}");
    }
}
