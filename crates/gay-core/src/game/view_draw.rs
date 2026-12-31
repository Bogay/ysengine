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

/// One 64 x 16 sheet, `items`, with four regions named by their column, and a mesh.
struct Items;
impl crate::draw::Textures for Items {
    fn mesh(&mut self, _: &str) -> Result<u32, String> {
        Ok(0)
    }
    fn sprite(&mut self, name: &str) -> Option<(u32, f32, f32)> {
        (name == "items").then_some((2, 64.0, 16.0))
    }
    fn region(&mut self, _: &str, name: &str) -> Result<crate::draw::Region, String> {
        let col: f32 = name.parse().map_err(|_| format!("no region {name}"))?;
        Ok(crate::draw::Region { rect: [col * 16.0, 0.0, 16.0, 16.0], pivot: None, slice: None })
    }
}

/// Lists kept read from the frame before draw what reading them again does,
/// whatever changed in between.
#[test]
fn kept_lists_draw_what_the_view_says_now() {
    let ys = crate::ysc_backend::Ysc::new();
    let frames = ys
        .eval_value(
            r##"!ys-0
=>: !clj |
  (let [rects {"rects" (vec (range 80)) "colors" (vec (take 20 (cycle ["#f00" "#0f0" [0 0 1]])))}
        ride {"riders" [[0 9 2 8] [] [1 50 3 40 5 30]] "paths" [[0 0 20 0] [0 5 9 5] [0 9 0 40 30 40]]
              "regions" [["0" "1"] [] ["1" "1" "2"]] "speeds" [1 1 2.5] "sprite" "items" "size" 4 "now" 6}
        a [rects ride]]
    [a a
     [rects (assoc ride "now" 9)]
     [rects (assoc-in ride ["riders" 2] [4 50 5 40 6 30])]
     [rects (assoc-in ride ["riders" 1] [4 50]) ]
     [rects (assoc-in (assoc-in ride ["riders" 1] [4 50]) ["regions" 1] ["3"])]
     [rects (assoc-in ride ["paths" 0] [0 0 0 20])]
     [rects (assoc-in ride ["regions" 0] ["2" "nope"])]
     [rects (assoc ride "turn" true)]
     [rects (assoc-in ride ["riders" 0] [])]
     [rects (dissoc ride "regions")]
     [rects (assoc (dissoc ride "regions") "colors" [["#fff" "#00f"] [] ["#123" "#123" "#456"]])]
     a
     [ride rects ride]
     [(assoc-in rects ["rects" 3] 99) ride]
     [(dissoc rects "colors") ride]
     [(assoc rects "colors" ["#fff"]) ride]
     [(assoc rects "fill" false "color" "#0ff") ride]
     [] a])
"##,
        )
        .unwrap();
    let mut kept = crate::draw::KeptLists::default();
    let (mut drew, mut failed) = (0, 0);
    for (i, frame) in crate::node::Node::items(crate::view::YscNode(&frames)).unwrap().enumerate() {
        let draw = |b: &mut crate::draw::Builder, json: bool| {
            let mut problems = Vec::new();
            for cmd in crate::node::Node::items(frame).unwrap() {
                // JSON lists have no address, so they are always read.
                let done = if json { b.command(&crate::node::Node::to_json(cmd)) } else { b.command(cmd) };
                problems.extend(done.err());
            }
            let verts: Vec<_> = b.batches.iter().map(|x| (x.texture, bytemuck::cast_slice::<_, u8>(&x.verts).to_vec())).collect();
            (verts, problems)
        };
        let mut tex = Items;
        let mut b = crate::draw::Builder::new(&mut tex);
        b.kept = kept;
        let now = draw(&mut b, false);
        kept = b.kept;
        kept.end_frame();
        let mut tex = Items;
        assert_eq!(now, draw(&mut crate::draw::Builder::new(&mut tex), true), "frame {i}");
        drew += now.0.len();
        failed += now.1.len();
    }
    assert!(drew > 25, "{drew} batches");
    // An unknown region, one rider more than regions, one colour for 20.
    assert_eq!(failed, 3);
}

/// The same for `meshes`: its lists, what places the whole batch, and its group.
#[test]
fn kept_meshes_stand_where_the_view_says_now() {
    let ys = crate::ysc_backend::Ysc::new();
    let frames = ys
        .eval_value(
            r##"!ys-0
=>: !clj |
  (let [m {"meshes" (vec (range 60)) "mesh" "cube" "rots" (vec (range 20)) "scales" (vec (range 1 21))
           "colors" (vec (take 20 (cycle ["#f00" [0 0 1]])))}
        in (fn [pos & cs] {"group" (vec cs) "pos" pos})
        a [(in [1 2 3] m) m]]
    [a a
     [(in [1 2 4] m) m]
     [m (in [1 2 4] m)]
     [(assoc-in m ["meshes" 3] 99) (assoc-in m ["rots" 3] 2)]
     [(assoc-in m ["scales" 3] 9) (assoc-in m ["colors" 3] "#0f0")]
     [(dissoc m "rots") (dissoc m "scales")]
     [(assoc (dissoc m "rots") "rot" 1) (assoc (dissoc m "scales") "scale" 2)]
     [(assoc (dissoc m "rots") "rot" [1 2 0]) (assoc (dissoc m "scales") "scale" [2 1 1])]
     [(dissoc m "colors") (assoc (dissoc m "colors") "color" "#0ff")]
     [(assoc m "rots" (vec (range 60))) (assoc m "rots" (vec (range 80)))]
     [(assoc m "colors" ["#fff"]) m]
     [m (assoc m "pos" [0 0 0])]
     [{"group" [(in [0 1 0] m) {"post" "bloom"}]} m]
     [{"group" [(in [0 1 0] m) {"post" "bloom"}]} m]
     [] a])
"##,
        )
        .unwrap();
    let mut kept = crate::draw::KeptLists::default();
    let (mut drew, mut failed) = (0, 0);
    for (i, frame) in crate::node::Node::items(crate::view::YscNode(&frames)).unwrap().enumerate() {
        let draw = |b: &mut crate::draw::Builder, json: bool| {
            b.logical = Some((320, 200));
            let mut problems = Vec::new();
            for cmd in crate::node::Node::items(frame).unwrap() {
                let done = if json { b.command(&crate::node::Node::to_json(cmd)) } else { b.command(cmd) };
                problems.extend(done.err());
            }
            let layers = b.layers.iter().flat_map(|l| &l.scenes3d);
            let draws: Vec<_> = layers.chain([&b.scene]).flat_map(|s| s.draws.clone()).collect();
            (draws, problems)
        };
        let mut tex = Items;
        let mut b = crate::draw::Builder::new(&mut tex);
        b.kept = kept;
        let now = draw(&mut b, false);
        kept = b.kept;
        kept.end_frame();
        let mut tex = Items;
        assert_eq!(now, draw(&mut crate::draw::Builder::new(&mut tex), true), "frame {i}");
        drew += now.0.len();
        failed += now.1.len();
    }
    // One colour for 20, and a `pos` on the batch.
    assert_eq!((drew, failed), (30 * 20, 2));
}
