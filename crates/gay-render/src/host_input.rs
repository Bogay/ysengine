//! What a hosted game gets of its host's input (crates/gay/src/host.rs), and the shape
//! of a whole input map. Plain functions of JSON input maps, used by the
//! browser's engine module too (web/engine/src/host.rs), so a hosted
//! game sees the same input on the page as on the desktop.

use crate::draw::Placement;
use serde_json::{Map, Value, json};

/// Input that came while a hosted game was busy, and the input after it,
/// as one: what is held now, with every press, release, typed text and
/// wheel turn in between.
pub fn gather(old: Value, new: Value) -> Value {
    let mut out = new;
    for k in ["pressed", "released", "repeated"] {
        if let Some(Value::Object(was)) = old.get(k) {
            let m = out[k].as_object().cloned().unwrap_or_default();
            let mut m2 = was.clone();
            m2.extend(m);
            out[k] = Value::Object(m2);
        }
    }
    // The older input's update began earlier than this one, by about its `dt`.
    if let Some(Value::Object(was)) = old.get("press-times") {
        let dt = out.get("dt").and_then(Value::as_f64).unwrap_or(0.0);
        let mut times: Map<String, Value> = was.iter().filter_map(|(k, t)| Some((k.clone(), json!(t.as_f64()? - dt)))).collect();
        times.extend(out.get("press-times").and_then(Value::as_object).cloned().unwrap_or_default());
        out["press-times"] = Value::Object(times);
    }
    for k in ["text", "paste"] {
        let a = old.get(k).and_then(Value::as_str).unwrap_or("");
        let b = out.get(k).and_then(Value::as_str).unwrap_or("");
        if !a.is_empty() {
            out[k] = json!(format!("{a}{b}"));
        }
    }
    if let (Some(om), Some(m)) = (old.get("mouse").and_then(Value::as_object), out.get_mut("mouse").and_then(Value::as_object_mut)) {
        for k in ["pressed", "released"] {
            if om.get(k) == Some(&Value::Bool(true)) {
                m.insert(k.into(), json!(true));
            }
        }
        for k in ["wheel", "wheel-x", "dx", "dy"] {
            let a = om.get(k).and_then(Value::as_f64).unwrap_or(0.0);
            if a != 0.0 {
                let b = m.get(k).and_then(Value::as_f64).unwrap_or(0.0);
                m.insert(k.into(), json!(a + b));
            }
        }
        let c = om.get("clicks").and_then(Value::as_u64).unwrap_or(0);
        if c > m.get("clicks").and_then(Value::as_u64).unwrap_or(0) {
            m.insert("clicks".into(), json!(c));
        }
    }
    // Touches keep their presses and releases; one that ended in between
    // shows once, released.
    if let Some(Value::Array(was)) = old.get("touches") {
        let mut now = out.get("touches").and_then(Value::as_array).cloned().unwrap_or_default();
        for t in was {
            let id = t.get("id");
            match now.iter_mut().find(|n| n.get("id") == id) {
                Some(n) => {
                    for k in ["pressed", "released"] {
                        if t.get(k) == Some(&Value::Bool(true)) {
                            n[k] = json!(true);
                        }
                    }
                }
                None => {
                    let mut t = t.clone();
                    t["released"] = json!(true);
                    now.push(t);
                }
            }
        }
        now.sort_by_key(|t| t.get("id").and_then(Value::as_u64));
        out["touches"] = json!(now);
    }
    out
}

/// What a hosted game gets of its host's input: the keys and text, and
/// the mouse in its own canvas, when it is shown with `input: true`;
/// otherwise nothing pressed and the mouse at 0, 0.
pub fn routed(input: &Value, place: Option<&Placement>) -> Value {
    let Some(p) = place else { return json!({}) };
    let mut out = Map::new();
    for k in ["keys", "pressed", "released", "repeated", "press-times", "text", "paste", "pads"] {
        if let Some(v) = input.get(k) {
            out.insert(k.into(), v.clone());
        }
    }
    let m = input.get("mouse").cloned().unwrap_or(json!({}));
    let at = [
        m.get("x").and_then(Value::as_f64).unwrap_or(0.0) as f32,
        m.get("y").and_then(Value::as_f64).unwrap_or(0.0) as f32,
    ];
    let [gx, gy] = p.to_game(at);
    let mut mouse = json!({"x": gx, "y": gy});
    if p.contains(at) {
        for k in ["down", "pressed", "released", "wheel", "wheel-x", "clicks"] {
            if let Some(v) = m.get(k) {
                mouse[k] = v.clone();
            }
        }
        // The motion in its own canvas pixels (a hosted game can't lock the pointer).
        let d = |k: &str| m.get(k).and_then(Value::as_f64).unwrap_or(0.0) as f32;
        let (dx, dy) = (d("dx"), d("dy"));
        if dx != 0.0 || dy != 0.0 {
            let [px, py] = p.to_game([at[0] - dx, at[1] - dy]);
            mouse["dx"] = json!(gx - px);
            mouse["dy"] = json!(gy - py);
        }
    } else {
        // Mouse buttons are keys too ("mouse-left"); outside, they are up.
        for k in ["keys", "pressed", "released", "repeated", "press-times"] {
            if let Some(Value::Object(set)) = out.get_mut(k) {
                set.retain(|name, _| !name.starts_with("mouse-"));
            }
        }
    }
    out.insert("mouse".into(), mouse);
    // Fingers on its canvas, in its coordinates (one that slides off is gone).
    let touches: Vec<Value> = input
        .get("touches")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|t| {
            let at = [t.get("x")?.as_f64()? as f32, t.get("y")?.as_f64()? as f32];
            p.contains(at).then(|| {
                let [gx, gy] = p.to_game(at);
                let mut t = t.clone();
                t["x"] = json!(gx);
                t["y"] = json!(gy);
                t
            })
        })
        .collect();
    out.insert("touches".into(), json!(touches));
    Value::Object(out)
}

/// The same input with nothing just pressed, released or typed (the second
/// and later updates in one step of the host).
pub fn without_edges(input: &Value) -> Value {
    let mut i = input.clone();
    for k in ["pressed", "released", "repeated"] {
        i[k] = json!({});
    }
    i["text"] = json!("");
    if let Some(m) = i.as_object_mut() {
        m.remove("paste");
        m.remove("press-times");
    }
    if let Some(Value::Array(ts)) = i.get_mut("touches") {
        ts.retain(|t| t.get("released") != Some(&Value::Bool(true)));
        for t in ts.iter_mut() {
            t["pressed"] = json!(false);
        }
    }
    if let Some(m) = i.get_mut("mouse").and_then(Value::as_object_mut) {
        for k in ["pressed", "released"] {
            if m.contains_key(k) {
                m.insert(k.into(), json!(false));
            }
        }
        for k in ["wheel", "wheel-x", "clicks", "dx", "dy"] {
            if m.contains_key(k) {
                m.insert(k.into(), json!(0));
            }
        }
    }
    i
}

/// The inputs of a `step` of n updates: `input` on the first, the rest hold
/// its keys and mouse down; without one, nothing pressed.
pub fn step_inputs(n: usize, dt: f64, input: Option<&Value>) -> Vec<Value> {
    let none = json!({});
    let first = input.filter(|i| i.is_object());
    let rest = first.map(without_edges).unwrap_or(json!({}));
    let mut inputs = vec![rest; n];
    if let Some(i) = inputs.first_mut() {
        *i = first.unwrap_or(&none).clone();
    }
    inputs.iter_mut().for_each(|i| i["dt"] = json!(dt));
    inputs
}

/// The most updates that `update-again` effects add after one input sent to a turn-based game: one
/// that always asks for one more would never let a step end.
pub const MOST_AGAIN: usize = 16;

/// The input of an update that a turn-based game asked for (`update-again`) in the one on `input`:
/// what was held then still is.
pub fn again_after(input: &Value) -> Value {
    let m = &input["mouse"];
    json!({"keys": input["keys"], "mouse": {"x": m["x"], "y": m["y"], "down": m["down"]}, "woke": "again"})
}

/// Something a turn-based game updates on.
pub fn has_edge(input: &Value) -> bool {
    let nonempty = |k: &str| input.get(k).and_then(Value::as_object).is_some_and(|m| !m.is_empty());
    nonempty("pressed")
        || nonempty("repeated")
        || input.get("text").and_then(Value::as_str).is_some_and(|t| !t.is_empty())
        || touch_edge(input)
}

// A touch went down or came up (gay-formats' netcode, which the relay's rules share).
pub use crate::netcode::touch_edge;

/// Fill in what a recorded or hand-written input leaves out (`dt`, the key
/// sets, every mouse field, `text`, `pads`, `touches`), so it has the shape of a live
/// run's input. `tick` is always set to the game's.
pub fn fill_input(input: &mut Value, dt: f64, tick: u64) {
    if let Value::Object(m) = input {
        m.entry("dt").or_insert(json!(dt));
        m.insert("tick".into(), json!(tick));
        for k in ["keys", "pressed", "released", "repeated"] {
            m.entry(k).or_insert(json!({}));
        }
        // Fill each missing mouse field, so hand-written and older input
        // files have the same shape as a live run.
        let mouse = m.entry("mouse").or_insert(json!({}));
        if let Value::Object(mm) = mouse {
            for (k, v) in [("x", json!(0)), ("y", json!(0)), ("down", json!(false)), ("pressed", json!(false)),
                ("released", json!(false)), ("wheel", json!(0)), ("wheel-x", json!(0)), ("clicks", json!(0)),
                ("dx", json!(0)), ("dy", json!(0)), ("locked", json!(false))]
            {
                mm.entry(k).or_insert(v);
            }
        }
        m.entry("text").or_insert(json!(""));
        m.entry("pads").or_insert(json!([]));
        m.entry("touches").or_insert(json!([]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw;

    fn place() -> Placement {
        let m = draw::viewport_transform::<&Value>([100.0, 50.0, 200.0, 100.0], (400, 200), "fit", None);
        Placement { id: "g".into(), rect: [100.0, 50.0, 200.0, 100.0], outer: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], game: m, input: true, camera3d: None, view3d: Default::default() }
    }

    #[test]
    fn routing_the_mouse() {
        let input = json!({
            "keys": {"a": true, "mouse-left": true}, "pressed": {"mouse-left": true}, "released": {}, "repeated": {},
            "text": "a", "pads": [],
            "mouse": {"x": 150, "y": 75, "down": true, "pressed": true, "released": false, "wheel": 1, "wheel-x": 0},
        });
        let r = routed(&input, Some(&place()));
        // 200x100 shows the 400x200 canvas at half size.
        assert_eq!(r["mouse"]["x"], json!(100.0));
        assert_eq!(r["mouse"]["y"], json!(50.0));
        assert_eq!(r["mouse"]["down"], true);
        assert_eq!(r["keys"]["mouse-left"], true);
        assert_eq!(r["text"], "a");
        let mut outside = input.clone();
        outside["mouse"]["x"] = json!(20);
        let r = routed(&outside, Some(&place()));
        assert_eq!(r["mouse"]["x"], json!(-160.0));
        assert!(r["mouse"].get("down").is_none());
        assert_eq!(r["keys"], json!({"a": true}));
        assert_eq!(r["pressed"], json!({}));
        assert_eq!(routed(&input, None), json!({}));
        let later = without_edges(&routed(&input, Some(&place())));
        assert_eq!(later["text"], "");
        assert_eq!(later["mouse"]["pressed"], false);
        assert_eq!(later["mouse"]["down"], true);
        assert!(!has_edge(&later));
        assert!(has_edge(&routed(&input, Some(&place()))));
    }

    #[test]
    fn routing_press_times() {
        let input = json!({"dt": 0.02, "press-times": {"a": 0.003, "mouse-left": 0.004}, "mouse": {"x": 150, "y": 75}});
        let r = routed(&input, Some(&place()));
        assert_eq!(r["press-times"], input["press-times"]);
        assert!(without_edges(&r).get("press-times").is_none());
        // Outside its canvas the mouse's buttons are not its own.
        let mut outside = input.clone();
        outside["mouse"]["x"] = json!(20);
        assert_eq!(routed(&outside, Some(&place()))["press-times"], json!({"a": 0.003}));
        // A press from the update before came earlier by that update's time.
        let g = gather(input, json!({"dt": 0.02, "press-times": {"b": 0.001}}));
        assert_eq!(g["press-times"], json!({"a": -0.017, "mouse-left": -0.016, "b": 0.001}));
    }

    #[test]
    fn routing_mouse_motion() {
        // 200x100 shows the 400x200 canvas at half size, so motion doubles.
        let input = json!({"mouse": {"x": 150, "y": 75, "dx": 20, "dy": -5}});
        let r = routed(&input, Some(&place()));
        assert_eq!((r["mouse"]["dx"].as_f64(), r["mouse"]["dy"].as_f64()), (Some(40.0), Some(-10.0)));
        // Only once per step, and summed while the hosted game was busy.
        assert_eq!(without_edges(&r)["mouse"]["dx"], 0);
        let g = gather(json!({"mouse": {"dx": 3, "dy": 1}}), json!({"mouse": {"dx": 4}}));
        assert_eq!((g["mouse"]["dx"].as_f64(), g["mouse"]["dy"].as_f64()), (Some(7.0), Some(1.0)));
        // Outside its canvas it sees no motion.
        let outside = json!({"mouse": {"x": 20, "y": 75, "dx": 20, "dy": -5}});
        assert!(routed(&outside, Some(&place()))["mouse"].get("dx").is_none());
    }

    #[test]
    fn routing_touches() {
        let t = |id: u64, x: f64, pressed: bool, released: bool| json!({"id": id, "x": x, "y": 75, "pressed": pressed, "released": released});
        let input = json!({"touches": [t(0, 150.0, true, false), t(1, 20.0, true, false)]});
        let r = routed(&input, Some(&place()));
        // Only the finger on the hosted canvas, in its coordinates.
        assert_eq!(r["touches"], json!([{"id": 0, "x": 100.0, "y": 50.0, "pressed": true, "released": false}]));
        assert!(has_edge(&r));
        let later = without_edges(&r);
        assert_eq!(later["touches"][0]["pressed"], false);
        assert!(!has_edge(&later));
        // Gathered while busy: the press is kept, and a finger that went
        // away in between shows released.
        let g = gather(json!({"touches": [t(0, 1.0, true, false), t(2, 3.0, false, false)]}), json!({"touches": [t(0, 2.0, false, false)]}));
        assert_eq!(g["touches"], json!([t(0, 2.0, true, false), t(2, 3.0, false, true)]));
        assert_eq!(without_edges(&g)["touches"], json!([t(0, 2.0, false, false)]));
    }

    #[test]
    fn input_gathered_while_busy() {
        let a = json!({"keys": {"a": true}, "pressed": {"a": true}, "text": "a",
            "mouse": {"x": 1, "y": 1, "pressed": true, "wheel": 1, "clicks": 2}});
        let b = json!({"keys": {"b": true}, "pressed": {"b": true}, "text": "b",
            "mouse": {"x": 5, "y": 6, "pressed": false, "wheel": 1, "clicks": 0}});
        let g = gather(a, b);
        assert_eq!(g["keys"], json!({"b": true}));
        assert_eq!(g["pressed"], json!({"a": true, "b": true}));
        assert_eq!(g["text"], "ab");
        assert_eq!(g["mouse"], json!({"x": 5, "y": 6, "pressed": true, "wheel": 2.0, "clicks": 2}));
    }

    #[test]
    fn a_step_holds_its_input_down() {
        assert_eq!(step_inputs(2, 0.5, None), vec![json!({"dt": 0.5}); 2]);
        assert!(step_inputs(0, 0.5, Some(&json!({"keys": {"z": true}}))).is_empty());
        let i = step_inputs(3, 0.5, Some(&json!({"keys": {"z": true}, "pressed": {"z": true}, "text": "z"})));
        assert_eq!(i[0], json!({"dt": 0.5, "keys": {"z": true}, "pressed": {"z": true}, "text": "z"}));
        assert_eq!((&i[1]["keys"], &i[1]["pressed"], &i[1]["text"]), (&json!({"z": true}), &json!({}), &json!("")));
        assert_eq!(i[1], i[2]);
    }
}
