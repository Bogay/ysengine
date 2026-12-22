//! What a view draws, game by game, timed.

use super::*;
use std::time::Instant;
/// What a view draws, with no textures: (texture, shader, clip, vertex
/// bytes) per batch, and the problems.
fn drawn<'v, N: crate::node::Node<'v>>(view: impl IntoIterator<Item = N>) -> (Vec<(u32, u32, Option<[f32; 4]>, Vec<u8>)>, Vec<String>) {
    let mut tex = crate::draw::NoTextures;
    let mut b = crate::draw::Builder::new(&mut tex);
    b.record_ids();
    let problems = view.into_iter().filter_map(|c| b.command(c).err()).collect();
    let batches = b
        .batches
        .iter()
        .map(|x| (x.texture, x.shader, x.clip, bytemuck::cast_slice(&x.verts).to_vec()))
        .collect();
    (batches, problems)
}

/// Every game draws the same from its ysc view as from that view's JSON.
#[test]
fn games_draw_the_same_from_ysc_values_as_from_json() {
    let _g = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut dirs: Vec<_> = std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/games")).unwrap().flatten().map(|e| e.path()).filter(|p| p.join("main.ys").exists()).collect();
    dirs.sort();
    let mut checked = 0;
    for dir in dirs {
        let mut game = Game::open_net(&dir, 1, Saves::default(), Value::Null).unwrap();
        assert!(game.error.is_none(), "{}: {:?}", dir.display(), game.error);
        let mut input = Input::default();
        for tick in 0..20 {
            input.move_mouse(10.0 * tick as f32, 5.0 * tick as f32);
            game.update_input(&input, 1.0 / 60.0);
        }
        assert!(game.error.is_none(), "{}: {:?}", dir.display(), game.error);
        let View::Ysc(_) = &game.view else { panic!("{}: not a ysc view", dir.display()) };
        let json = game.view.to_json();
        assert_eq!(drawn(game.view.nodes()), drawn(json.iter()), "{}", dir.display());
        // And from the bytes the browser's renderer gets (crates/gay-render/src/packed.rs).
        let View::Ysc(v) = &game.view else { unreachable!() };
        let mut bytes = Vec::new();
        gay_ys_host::pack::pack(v, &mut bytes);
        assert_eq!(drawn(crate::packed::commands(&bytes)), drawn(json.iter()), "{} packed", dir.display());
        checked += 1;
    }
    assert!(checked >= 20, "{checked} games");
}

#[test]
#[ignore]
fn view_breakdown() {
    let _g = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let ys = Ys::open().unwrap();
    let ysc = ys.ysc();
    let game = "defn update(s i): clojure::core/update(s \"tick\" inc)\ndefn view(s): mapv(fn([e] {\"rect\" [e.x e.y 4 4] \"color\" \"red\"}) s.ents)\n";
    ys.eval(&format!("!ys-0\n{PRELUDE}{game}{DRIVER}\n=>: nil\n")).unwrap();
    for n in [1000usize, 5000] {
        let ents: Vec<Value> = (0..n).map(|i| json!({"x": i as f64 * 1.5, "y": 2.0, "vx": 1.0, "vy": -1.0, "hp": 10, "kind": "slime"})).collect();
        let quoted = serde_json::to_string(&json!({"tick": 0, "seed": 1, "ents": ents}).to_string()).unwrap();
        ys.eval(&format!("!ys-0\n=>: engine-set-state(ys::v0::json/load({quoted}))\n")).unwrap();
        let mut input = json!({});
        crate::fill_input(&mut input, 1.0 / 60.0, 0);
        let inp = gay_ys_host::gay_ys::value::from_json(&input);
        let (mut tc, mut tj, mut td, mut tv) = (0.0, 0.0, 0.0, 0.0);
        let reps = 200;
        for _ in 0..reps {
            let t = Instant::now();
            let r = ysc.call_values("engine-tick", std::slice::from_ref(&inp)).unwrap();
            tc += t.elapsed().as_secs_f64();
            let t = Instant::now();
            let j = ysc_to_json(&r);
            tj += t.elapsed().as_secs_f64();
            let t = Instant::now();
            let mut tex = crate::draw::NoTextures;
            let mut b = crate::draw::Builder::new(&mut tex);
            for c in j["view"].as_array().unwrap() { let _ = b.command(c); }
            drop(b);
            drop(j);
            td += t.elapsed().as_secs_f64();
            let t = Instant::now();
            let YscValue::Map(m) = &r else { panic!() };
            let view = crate::view::View::Ysc(m.get(&YscValue::str("view")).unwrap().clone());
            let mut b = crate::draw::Builder::new(&mut tex);
            for c in view.nodes() { let _ = b.command(c); }
            drop(b);
            tv += t.elapsed().as_secs_f64();
        }
        let k = 1000.0 / reps as f64;
        crate::note!("n={n} call {:.2} ms  to_json {:.2} ms  draw json {:.2} ms  draw ysc {:.2} ms", tc * k, tj * k, td * k, tv * k);
    }
}
