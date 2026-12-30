#![allow(clippy::approx_constant, reason = "the flat shorthand spells pi out, as the YS prelude writes it")]

use super::*;
use serde_json::json;

fn sys(v: Value) -> Sys {
    Sys::from_json(&v).unwrap()
}

fn at(s: &Sys, t: f64, seed: u64) -> Vec<Particle> {
    particles(s, &Instance { t, seed, x: 100.0, y: 100.0, ..Default::default() }, 1.0)
}

fn fire() -> Value {
    json!({
        "capacity": 300, "space": "world",
        "spawn": [{"rate": 40}],
        "init": [{"position": {"box": [30, 6]}}, {"velocity": {"angle": -1.5708, "spread": 0.7, "speed": [30, 70]}},
                 {"life": [0.6, 1]}, {"size": 16}, {"color": "#fff3b0"}, {"spin": [-2, 2]}],
        "update": [{"gravity": [0, -60]}, {"drag": 1}, {"noise": {"strength": 6, "freq": 2}},
                   {"size-over-life": {"stops": [1, 0.25], "ease": "out-quad"}},
                   {"color-over-life": ["#fff3b0", "#ff9a3d", "#e2321c", "#40101000"]}],
        "output": [{"shape": {"kind": "circle", "blend": "add"}}]
    })
}

#[test]
fn a_rate_keeps_about_rate_times_life_alive() {
    let s = sys(fire());
    let n = at(&s, 5.0, 1).len();
    // 40 a second living 0.6 to 1 s: about 32.
    assert!((24..=40).contains(&n), "{n}");
    // Nothing before it starts.
    assert!(at(&s, -1.0, 1).is_empty());
    // At t 0 the first particle is just born.
    assert_eq!(at(&s, 0.0, 1).len(), 1);
}

#[test]
fn the_same_input_draws_the_same_particles() {
    let s = sys(fire());
    let a = at(&s, 3.3, 9);
    assert_eq!(a, at(&s, 3.3, 9));
    assert_ne!(a, at(&s, 3.3, 10), "another seed, other particles");
    // Pinned: the picture of an effect must not change between versions or
    // machines without anyone noticing. (Update with care: recordings and
    // review screenshots show these numbers.)
    let sum: f64 = a.iter().map(|p| p.x * 3.0 + p.y * 5.0 + p.size * 7.0 + p.color[0] + p.rot).sum();
    assert_eq!(format!("{sum:.9} {:016x}", sum.to_bits()), PINNED_SUM, "particles changed");
}

const PINNED_SUM: &str = "24889.435831799 40d84e5be4ab0f3c";

#[test]
fn motion_is_the_solved_formula() {
    // No drag: p = v0 a + g a^2 / 2.
    let s = sys(json!({"spawn": [{"burst": 1}], "init": [{"velocity": {"angle": 0, "speed": 10}}, {"life": 5}],
                       "update": [{"gravity": 4}], "output": [{"shape": "circle"}]}));
    let p = &at(&s, 2.0, 1)[0];
    assert!((p.x - 120.0).abs() < 1e-9 && (p.y - 108.0).abs() < 1e-9, "{p:?}");
    assert!((p.vx - 10.0).abs() < 1e-9 && (p.vy - 8.0).abs() < 1e-9);
    // Drag: tends to g / d, and a tiny drag is close to none.
    let d = |drag: f64| sys(json!({"spawn": [{"burst": 1}], "init": [{"velocity": {"angle": 0, "speed": 10}}, {"life": 50}],
                       "update": [{"gravity": 4}, {"drag": drag}], "output": [{"shape": "circle"}]}));
    let far = &at(&d(2.0), 40.0, 1)[0];
    assert!((far.vy - 2.0).abs() < 1e-9 && far.vx.abs() < 1e-9, "{far:?}");
    let tiny = &at(&d(1e-7), 2.0, 1)[0];
    assert!((tiny.x - 120.0).abs() < 1e-4 && (tiny.y - 108.0).abs() < 1e-4, "{tiny:?}");
    // The order of motion blocks doesn't matter.
    let a = sys(json!({"spawn": [{"burst": 3}], "init": [{"velocity": {"speed": [10, 30]}}, {"life": 5}],
                       "update": [{"gravity": 4}, {"drag": 1}], "output": [{"shape": "circle"}]}));
    let b = sys(json!({"spawn": [{"burst": 3}], "init": [{"velocity": {"speed": [10, 30]}}, {"life": 5}],
                       "update": [{"drag": 1}, {"gravity": 4}], "output": [{"shape": "circle"}]}));
    assert_eq!(at(&a, 1.5, 4), at(&b, 1.5, 4));
}

#[test]
fn capacity_keeps_the_newest() {
    let mut v = fire();
    v["capacity"] = json!(5);
    let few = at(&sys(v), 5.0, 1);
    let all = at(&sys(fire()), 5.0, 1);
    assert_eq!(few.len(), 5);
    assert_eq!(few, all[all.len() - 5..]);
}

#[test]
fn quality_thins_evenly() {
    let mut v = fire();
    v["spawn"] = json!([{"rate": 2000}]);
    v["capacity"] = Value::Null;
    let s = sys(v);
    let inst = Instance { t: 3.0, seed: 5, ..Default::default() };
    let all = particles(&s, &inst, 1.0);
    let half = particles(&s, &inst, 0.5);
    let share = half.len() as f64 / all.len() as f64;
    assert!((0.45..0.55).contains(&share), "{share}");
    // The ones drawn at half are drawn the same at full.
    assert!(half.iter().all(|p| all.contains(p)));
    assert!(particles(&s, &inst, 0.0).is_empty());
}

#[test]
fn bursts_go_off_on_time() {
    let s = sys(json!({"spawn": [{"burst": {"count": [12, 18], "at": 0.5, "repeat": 3, "every": 1}}],
                       "init": [{"life": 0.4}], "output": [{"shape": "circle"}]}));
    assert!(at(&s, 0.4, 1).is_empty());
    let n = at(&s, 0.6, 1).len();
    assert!((12..=18).contains(&n), "{n}");
    assert!(at(&s, 1.0, 1).is_empty(), "the first burst died at 0.9");
    assert!(!at(&s, 2.5, 1).is_empty());
    assert!(at(&s, 3.5, 1).is_empty(), "three bursts only");
    // Counts in a range are whole and cover the range.
    let counts: std::collections::BTreeSet<usize> = (0..200).map(|seed| at(&s, 0.6, seed).len()).collect();
    assert_eq!(counts.first(), Some(&12));
    assert_eq!(counts.last(), Some(&18));
}

#[test]
fn for_stops_the_rate() {
    let s = sys(json!({"spawn": [{"rate": 10}, {"for": 1}], "init": [{"life": 5}], "output": [{"shape": "circle"}]}));
    assert_eq!(at(&s, 3.0, 1).len(), 10);
}

#[test]
fn kill_ends_a_particle_when_its_attr_runs_out() {
    let s = sys(json!({"attrs": {"heat": 1.0}, "spawn": [{"burst": 40}],
                       "init": [{"life": 3}, {"set": {"heat": [0.7, 1.0]}}],
                       "update": [{"rate-of": {"heat": -0.8}}, {"size-over": {"by": "heat", "stops": [2, 6]}}, {"kill": {"heat": 0}}],
                       "output": [{"shape": {"kind": "circle", "alpha": "heat"}}]}));
    let early = at(&s, 0.5, 2);
    assert_eq!(early.len(), 40);
    for p in &early {
        let heat = p.attrs[0];
        assert!((0.3..=0.6).contains(&heat), "{heat}");
        // size 1 (the default) times the stop for its heat
        assert!((p.size - (2.0 + 4.0 * heat)).abs() < 1e-9);
    }
    // heat starts at 0.7 to 1, so every one is gone by 1.25 s.
    assert!(at(&s, 1.26, 2).is_empty());
    assert!(!at(&s, 0.86, 2).is_empty());
    // alpha: heat reaches the drawn colour.
    let cmds = commands(&s, &early);
    let a = cmds[0]["colors"][0][3].as_f64().unwrap();
    assert!((a - early[0].attrs[0]).abs() < 1e-9);
}

#[test]
fn adding_a_block_keeps_the_others_numbers() {
    let base = json!({"spawn": [{"rate": 20}], "init": [{"velocity": {"speed": [10, 60]}}, {"life": [1, 2]}], "output": [{"shape": "circle"}]});
    let mut more = base.clone();
    more["init"].as_array_mut().unwrap().insert(0, json!({"size": [3, 9]}));
    more["init"].as_array_mut().unwrap().push(json!({"spin": 1, "off": true}));
    let (a, b) = (at(&sys(base), 2.0, 3), at(&sys(more), 2.0, 3));
    assert_eq!(a.len(), b.len());
    for (p, q) in a.iter().zip(&b) {
        assert_eq!((p.x, p.y, p.life), (q.x, q.y, q.life));
    }
}

#[test]
fn world_particles_stay_where_they_were_born_and_local_ones_follow() {
    let v = |space: &str| json!({"space": space, "spawn": [{"burst": 1}], "init": [{"life": 5}], "output": [{"shape": "circle"}]});
    let moved = Instance { t: 2.0, x: 50.0, y: 0.0, path: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]], ..Default::default() };
    let w = &particles(&sys(v("world")), &moved, 1.0)[0];
    assert_eq!((w.x, w.y), (0.0, 0.0));
    let l = &particles(&sys(v("local")), &moved, 1.0)[0];
    assert_eq!((l.x, l.y), (50.0, 0.0));
    // A rate along a path: spawns in between are interpolated.
    let r = sys(json!({"spawn": [{"rate": 4}], "init": [{"life": 5}], "output": [{"shape": "circle"}]}));
    let along = Instance { t: 1.0, x: 100.0, y: 0.0, path: vec![[0.0, 0.0, 0.0]], ..Default::default() };
    let xs: Vec<f64> = particles(&r, &along, 1.0).iter().map(|p| p.x).collect();
    assert_eq!(xs, vec![0.0, 25.0, 50.0, 75.0, 100.0]);
}

#[test]
fn rot_and_scale_turn_and_grow_the_emission() {
    let s = sys(json!({"spawn": [{"burst": 1}], "init": [{"velocity": {"angle": 0, "speed": 10}}, {"life": 5}, {"size": 4}], "output": [{"shape": "circle"}]}));
    let inst = Instance { t: 1.0, rot: std::f64::consts::FRAC_PI_2, scale: 2.0, ..Default::default() };
    let p = &particles(&s, &inst, 1.0)[0];
    assert!(p.x.abs() < 1e-9 && (p.y - 20.0).abs() < 1e-9, "{p:?}");
    assert_eq!(p.size, 8.0);
}

#[test]
fn orbit_turns_around_the_birth_point() {
    let s = sys(json!({"spawn": [{"burst": 1}], "init": [{"position": {"point": [10, 0]}}, {"life": 5}],
                       "update": [{"orbit": std::f64::consts::PI}], "output": [{"shape": "circle"}]}));
    let p = &particles(&s, &Instance { t: 0.5, ..Default::default() }, 1.0)[0];
    assert!(p.x.abs() < 1e-9 && (p.y - 10.0).abs() < 1e-9, "{p:?}");
}

#[test]
fn params_come_from_with_or_their_defaults() {
    let mut lib = Library::new();
    let systems = json!({
        "spark": {"params": {"c": "#ff0000", "glow": {"value": 0.5, "live": true}},
                  "spawn": [{"burst": 2}], "init": [{"color": "$c"}, {"size": 2}],
                  "output": [{"shape": {"kind": "circle", "alpha": "$glow"}}]},
        "bad": {"error": "init block 1 (size): size should be 0 or more"}
    });
    assert!(lib.set(&systems));
    assert!(!lib.set(&systems), "unchanged");
    let cmd = |with: Value| json!({"particles": "spark", "t": 0.1, "seed": 1, "with": with});
    let plain = lib.expand(&cmd(json!({})), 1.0).unwrap();
    assert_eq!(plain[0]["colors"][0], json!([1.0, 0.0, 0.0, 0.5]));
    let blue = lib.expand(&cmd(json!({"c": "#0000ff", "glow": 1})), 1.0).unwrap();
    assert_eq!(blue[0]["colors"][0], json!([0.0, 0.0, 1.0, 1.0]));
    let e = lib.expand(&json!({"particles": "bad"}), 1.0).unwrap_err();
    assert!(e.contains("particles/bad.yaml") && e.contains("size should be"), "{e}");
    let e = lib.expand(&json!({"particles": "nope"}), 1.0).unwrap_err();
    assert!(e.contains("no particle system \"nope\""), "{e}");
}

#[test]
fn outputs_become_batches() {
    let s = sys(json!({"spawn": [{"burst": 3}], "init": [{"velocity": {"angle": 0, "speed": 100}}, {"life": 1}, {"size": 8}],
        "output": [{"shape": "rect"}, {"sprite": {"image": "spark", "clip": {"frames": ["a", "b"], "fps": 10}, "blend": "add", "facing": "velocity"}},
                   {"line": {"width": 2, "stretch": 0.1}}, {"shape": {"kind": "circle", "size": [{"t": 0, "v": 1}, {"t": 1, "v": 0}]}}]}));
    let ps = particles(&s, &Instance { t: 0.15, ..Default::default() }, 1.0);
    let c = commands(&s, &ps);
    assert_eq!(c.len(), 4);
    assert_eq!(c[0]["rects"].as_array().unwrap().len(), 12);
    assert_eq!(c[1]["sprite"], "spark");
    assert_eq!(c[1]["blend"], "add");
    assert_eq!(c[1]["regions"], json!(["b", "b", "b"]));
    assert_eq!(c[1]["rots"][0], 0.0);
    // The line: 10 px long (100 px/s for 0.1 s), 2 wide, ending at the particle.
    let r: Vec<f64> = c[2]["rects"].as_array().unwrap()[..4].iter().map(|x| x.as_f64().unwrap()).collect();
    assert!((r[2] - 10.0).abs() < 1e-9 && r[3] == 2.0 && (r[0] + r[2] - 15.0).abs() < 1e-9, "{r:?}");
    // size keys over life: 0.85 of 8 across, 3.4 radius.
    assert!((c[3]["circles"][2].as_f64().unwrap() - 3.4).abs() < 1e-9);
}

#[test]
fn flat_style_stages_draw() {
    // What particle-stages makes of examples/games/sparks/particles/boom.yaml.
    let s = sys(json!({"capacity": 400, "space": "world", "spawn": [],
        "init": [{"velocity": {"angle": -1.5707963267948966, "spread": 6.283185307179586, "speed": [40, 160]}},
                 {"life": [0.7, 1.2]}, {"size": 1}, {"color": "#ffffff"}],
        "update": [{"gravity": [0, 120]}, {"drag": 1.5}, {"size-over-life": [4, 1]}, {"color-over-life": ["#ffffff", "#ffd23d", "#ff4fa3", "#7a3dff00"]}],
        "output": [{"shape": "rect"}], "events": []}));
    assert!(at(&s, 0.5, 1).is_empty(), "no spawn blocks, no particles");
}

#[test]
fn a_command_can_add_a_burst() {
    let mut lib = Library::new();
    lib.set(&json!({"boom": {"spawn": [], "init": [{"life": 1}, {"size": 2}], "output": [{"shape": "circle"}]}}));
    assert!(lib.expand(&json!({"particles": "boom", "t": 0.5}), 1.0).unwrap().is_empty());
    let c = lib.expand(&json!({"particles": "boom", "t": 0.5, "burst": 40}), 1.0).unwrap();
    assert_eq!(c[0]["circles"].as_array().unwrap().len(), 120);
    assert!(lib.expand(&json!({"particles": "boom", "burst": "x"}), 1.0).is_err());
}

#[test]
fn a_command_can_add_a_rate_and_stop_spawning() {
    let mut lib = Library::new();
    lib.set(&json!({"puff": {"spawn": [], "init": [{"life": 1}, {"size": 2}], "output": [{"shape": "circle"}]},
                    "fire": {"spawn": [{"rate": 10}, {"burst": {"count": 5, "at": 0.5}}], "init": [{"life": 10}, {"size": 2}], "output": [{"shape": "circle"}]}}));
    let n = |cmd: Value| lib.expand(&cmd, 1.0).unwrap().first().map_or(0, |c| c["circles"].as_array().unwrap().len() / 3);
    // rate: 20 a second for 0.5 s, each living 1 s.
    assert_eq!(n(json!({"particles": "puff", "t": 0.5, "rate": 20})), 11);
    // until stops every spawn block: the rate at 0.3 s and the burst at 0.5 never comes.
    assert_eq!(n(json!({"particles": "fire", "t": 2, "until": 0.3})), 4);
    assert_eq!(n(json!({"particles": "fire", "t": 2})), 26);
    assert!(lib.expand(&json!({"particles": "puff", "rate": -1}), 1.0).is_err());
}

#[test]
fn systems_made_for_commands_are_kept() {
    let mut lib = Library::new();
    lib.set(&json!({"spark": {"params": {"c": "#ff0000"}, "spawn": [{"burst": 1}], "init": [{"color": "$c"}], "output": [{"shape": "circle"}]}}));
    let cmd = json!({"particles": "spark", "with": {"c": "#00ff00"}, "burst": 3});
    let a = lib.system_for(&cmd).unwrap();
    let b = lib.system_for(&cmd).unwrap();
    assert!(Arc::ptr_eq(&a, &b), "the same command reads the system once");
    let other = lib.system_for(&json!({"particles": "spark", "with": {"c": "#0000ff"}})).unwrap();
    assert!(!Arc::ptr_eq(&a, &other));
    // New systems forget what was made from the old ones.
    lib.set(&json!({"spark": {"params": {"c": "#ff0000"}, "spawn": [{"burst": 2}], "init": [{"color": "$c"}], "output": [{"shape": "circle"}]}}));
    assert_eq!(lib.system_for(&cmd).unwrap().spawn.len(), 2);
    assert!(!Arc::ptr_eq(&a, &lib.system_for(&cmd).unwrap()));
}

#[test]
fn the_pinned_command_draws_the_pinned_particles() {
    let pin: Value = serde_json::from_str(include_str!("../tests/pinned.json")).unwrap();
    let mut lib = Library::new();
    lib.set(&pin["systems"]);
    // Keys sorted, so the text is the same with serde_json's preserve_order (a
    // workspace-wide `cargo test` turns it on through gay-server).
    fn sorted(v: &Value) -> Value {
        match v {
            Value::Object(m) => {
                let mut keys: Vec<_> = m.keys().collect();
                keys.sort();
                Value::Object(keys.into_iter().map(|k| (k.clone(), sorted(&m[k]))).collect())
            }
            Value::Array(a) => Value::Array(a.iter().map(sorted).collect()),
            v => v.clone(),
        }
    }
    let out = sorted(&Value::Array(lib.expand(&pin["command"], pin["quality"].as_f64().unwrap()).unwrap())).to_string();
    assert!(out.len() > 1000, "{out}");
    assert_eq!(format!("{:016x}", math::name_hash(&out)), pin["fnv"].as_str().unwrap(), "the pinned particles changed");
}

#[test]
fn info_counts_live_particles_at_each_time() {
    let mut lib = Library::new();
    lib.set(&json!({"fire": fire()}));
    let v = lib.info(&json!({"particles": "fire", "t": 5.0, "seed": 1}), &[0.0, 0.5, 5.0]).unwrap();
    let live = v["live"].as_u64().unwrap();
    assert_eq!(v["counts"][0], 1);
    assert_eq!(v["counts"][2].as_u64().unwrap(), live);
    assert_eq!(v["peak"].as_u64().unwrap(), v["counts"].as_array().unwrap().iter().filter_map(Value::as_u64).max().unwrap().max(live));
    assert_eq!(v["outputs"], 1);
    assert!(lib.info(&json!({"particles": "nope"}), &[]).is_err());
}

#[test]
fn a_trail_follows_where_the_particle_was() {
    // One particle at 100 px/s along x, a 0.2 s trail of 5 points.
    let s = sys(json!({"spawn": [{"burst": 1}], "init": [{"velocity": {"angle": 0, "speed": 100}}, {"life": 2}, {"size": 4}],
        "output": [{"trail": {"length": 0.2, "points": 5, "width": 2, "taper": 0.5}}, {"shape": "circle"}]}));
    let ps = particles(&s, &Instance { t: 1.0, ..Default::default() }, 1.0);
    let tr = &ps[0].trails[0];
    assert_eq!(tr.len(), 5);
    for (k, p) in tr.iter().enumerate() {
        assert!((p[0] - (100.0 - 5.0 * k as f64)).abs() < 1e-9 && p[1].abs() < 1e-9, "{tr:?}");
    }
    let c = commands(&s, &ps);
    assert_eq!(c.len(), 2);
    // Four segments, each 5 px long, narrowing from 2 towards 1 and fading.
    let r: Vec<f64> = c[0]["rects"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect();
    assert_eq!(r.len(), 16);
    assert!((r[2] - 5.0).abs() < 1e-9 && (r[3] - 1.875).abs() < 1e-9 && (r[15] - 1.125).abs() < 1e-9, "{r:?}");
    let alpha = |i: usize| c[0]["colors"][i][3].as_f64().unwrap();
    assert!(alpha(0) > alpha(3) && (alpha(0) - 0.875).abs() < 1e-9);
    // A newborn particle has no past: its trail stops at its birth.
    let young = particles(&s, &Instance { t: 0.06, ..Default::default() }, 1.0);
    assert_eq!(young[0].trails[0].len(), 3);
    assert_eq!(*young[0].trails[0].last().unwrap(), [0.0, 0.0, 0.0]);
    // Without a trail output, particles carry none.
    assert!(at(&sys(fire()), 1.0, 1).iter().all(|p| p.trails.is_empty()));
    assert!(Sys::from_json(&json!({"output": [{"trail": {"points": 1}}]})).is_err());
}

#[test]
fn on_death_plays_a_system_where_each_particle_died() {
    let mut lib = Library::new();
    lib.set(&json!({
        "shell": {"spawn": [{"burst": 2}], "init": [{"velocity": {"angle": 0, "speed": [50, 100]}}, {"life": 1}, {"size": 2}],
                  "output": [{"shape": "circle"}], "events": [{"on-death": {"particles": "spark", "burst": 5, "with": {"c": "#00ff00"}}}]},
        "spark": {"params": {"c": "#ff0000"}, "spawn": [], "init": [{"life": 0.5}, {"size": 1}, {"color": "$c"}], "output": [{"shape": "rect"}]},
    }));
    let draw = |t: f64| lib.expand(&json!({"particles": "shell", "t": t, "x": 10, "y": 20, "seed": 3}), 1.0).unwrap();
    // Before the shells die: only the shells.
    let c = draw(0.9);
    assert_eq!(c.len(), 1);
    assert_eq!(c[0]["circles"].as_array().unwrap().len(), 6);
    // After: 5 sparks at each shell's last place, green from the event's with.
    let shells: Vec<[f64; 2]> = {
        let c = draw(0.999_999);
        c[0]["circles"].as_array().unwrap().chunks(3).map(|p| [p[0].as_f64().unwrap(), p[1].as_f64().unwrap()]).collect()
    };
    let c = draw(1.2);
    assert_eq!(c.len(), 1, "the shells are gone");
    let sparks: Vec<f64> = c[0]["rects"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect();
    assert_eq!(sparks.len(), 40);
    for s in sparks.chunks(4) {
        let (x, y) = (s[0] + s[2] / 2.0, s[1] + s[3] / 2.0);
        assert!(shells.iter().any(|p| (p[0] - x).abs() < 1e-3 && (p[1] - y).abs() < 1e-3), "{x} {y} {shells:?}");
    }
    assert_eq!(c[0]["colors"][0], json!([0.0, 1.0, 0.0, 1.0]));
    // Each death gets its own seed, the same every time.
    assert_eq!(draw(1.2), c);
    // The sparks are gone half a second after.
    assert!(draw(1.6).is_empty());
    // A missing system is an error that says where.
    lib.set(&json!({"shell": {"spawn": [{"burst": 1}], "output": [{"shape": "circle"}], "events": [{"on-death": {"particles": "nope"}}]}}));
    assert!(lib.expand(&json!({"particles": "shell", "t": 2}), 1.0).unwrap_err().contains("on-death in shell"));
}

#[test]
fn a_hosted_games_on_death_plays_its_own_system() {
    let mut lib = Library::new();
    lib.set(&json!({
        "\u{1}g\u{1}shell": {"spawn": [{"burst": 1}], "init": [{"life": 1}], "output": [{"shape": "circle"}], "events": [{"on-death": {"particles": "spark", "burst": [2, 2]}}]},
        "\u{1}g\u{1}spark": {"init": [{"life": 1}], "output": [{"shape": "rect"}]},
    }));
    let c = lib.expand(&json!({"particles": "\u{1}g\u{1}shell", "t": 1.5}), 1.0).unwrap();
    assert_eq!(c[0]["rects"].as_array().unwrap().len(), 8);
}

#[test]
fn info_says_whether_each_output_fits_a_gpu_draw() {
    let mut lib = Library::new();
    let mut two = fire();
    two["output"] = json!([{"shape": {"kind": "circle", "blend": "add"}}, {"sprite": {"image": "glow", "clip": {"frames": ["a", "b"], "fps": 8}}}]);
    let mut trail = fire();
    trail["output"] = json!([{"trail": {"width": 2}}]);
    let mut many = fire();
    many["spawn"] = json!([{"rate": 40}, {"burst": 5}]);
    many["output"] = json!([{"shape": {"kind": "circle", "blend": "add"}}, {"shape": {"kind": "rect"}}]);
    lib.set(&json!({"fire": fire(), "two": two, "trail": trail, "many": many}));
    let v = lib.info(&json!({"particles": "fire", "t": 5.0}), &[0.0, 1.0]).unwrap();
    let g = &v["gpu"][0];
    assert_eq!(g["ok"], true, "{g}");
    assert_eq!(g["runs"], 1);
    assert_eq!(g["limits"]["runs"], gpu::MAX_RUNS);
    assert!(g["words"].as_u64().unwrap() > 0 && g["words"].as_u64().unwrap() <= gpu::MAX_WORDS as u64);
    // One entry per output; a two-frame clip needs two texture rects.
    let v = lib.info(&json!({"particles": "two", "t": 1.0}), &[]).unwrap();
    assert_eq!(v["gpu"].as_array().unwrap().len(), 2);
    assert_eq!(v["gpu"][1]["ok"], true, "{}", v["gpu"][1]);
    // Trails always draw on the CPU, with the engine's own reason.
    let v = lib.info(&json!({"particles": "trail", "t": 1.0}), &[]).unwrap();
    assert_eq!(v["gpu"][0]["ok"], false);
    assert!(v["gpu"][0]["why"].as_str().unwrap().contains("trail"));
    // Several spawn blocks only fit under additive blending.
    let v = lib.info(&json!({"particles": "many", "t": 1.0}), &[]).unwrap();
    assert_eq!(v["gpu"][0]["ok"], true, "{}", v["gpu"][0]);
    assert_eq!(v["gpu"][1]["ok"], false);
    // An output without its own blend takes the command's, as drawn.
    let v = lib.info(&json!({"particles": "many", "t": 1.0, "blend": "add"}), &[]).unwrap();
    assert_eq!(v["gpu"][1]["ok"], true, "{}", v["gpu"][1]);
}

fn at3(s: &Sys, t: f64, pos: [f64; 3]) -> Vec<Particle> {
    particles(s, &Instance { t, seed: 5, x: pos[0], y: pos[1], z: pos[2], ..Default::default() }, 1.0)
}

/// `3d: true`: shapes in x y z, a cone of velocity, gravity down -y, z
/// moving like x and y; a 2D system never leaves z 0.
#[test]
fn three_d_systems_move_in_z() {
    let shell = sys(json!({"3d": true, "spawn": [{"burst": {"count": 200}}], "init": [{"position": {"shell": 2}}, {"life": 5}],
        "output": [{"shape": "circle"}]}));
    let ps = at3(&shell, 0.0, [1.0, 2.0, 3.0]);
    assert_eq!(ps.len(), 200);
    for p in &ps {
        let d = ((p.x - 1.0).powi(2) + (p.y - 2.0).powi(2) + (p.z - 3.0).powi(2)).sqrt();
        assert!((d - 2.0).abs() < 1e-9, "on the shell: {d}");
    }
    // Spread over the sphere: some above, below, in front, behind.
    assert!(ps.iter().any(|p| p.z > 4.0) && ps.iter().any(|p| p.z < 2.0) && ps.iter().any(|p| p.y > 3.0) && ps.iter().any(|p| p.y < 1.0));
    let sphere = sys(json!({"3d": true, "spawn": [{"burst": {"count": 100}}], "init": [{"position": {"sphere": 1}}], "output": [{"shape": "circle"}]}));
    assert!(at3(&sphere, 0.0, [0.0; 3]).iter().all(|p| (p.x * p.x + p.y * p.y + p.z * p.z).sqrt() <= 1.0 + 1e-9));
    // A circle lies on the ground.
    let ground = sys(json!({"3d": true, "spawn": [{"burst": {"count": 50}}], "init": [{"position": {"ring": 1}}], "output": [{"shape": "circle"}]}));
    assert!(at3(&ground, 0.0, [0.0; 3]).iter().all(|p| p.y == 0.0 && ((p.x * p.x + p.z * p.z).sqrt() - 1.0).abs() < 1e-9));
    // Up a cone 0.4 wide (0.2 either side of up), at speed 2, gravity pulling down.
    let cone = sys(json!({"3d": true, "spawn": [{"burst": {"count": 100}}],
        "init": [{"velocity": {"dir": [0, 1, 0], "spread": 0.4, "speed": 2}}, {"life": 5}], "update": [{"gravity": 1}], "output": [{"shape": "circle"}]}));
    let ps = at3(&cone, 1.0, [0.0; 3]);
    for p in &ps {
        let sp = (p.vx * p.vx + (p.vy + 1.0).powi(2) + p.vz * p.vz).sqrt();
        assert!((sp - 2.0).abs() < 1e-9, "speed before gravity: {sp}");
        let up = (p.vy + 1.0) / sp;
        assert!(up >= 0.2f64.cos() - 1e-9, "inside the cone: {up}");
        // y = vy0 t - g t^2 / 2: half a unit lower than without gravity.
        assert!((p.y - ((p.vy + 1.0) - 0.5)).abs() < 1e-9);
    }
    assert!(ps.iter().any(|p| p.vz > 0.05) && ps.iter().any(|p| p.vz < -0.05), "the cone goes all the way round");
    // Radial: straight out from the emitter in 3D.
    let radial = sys(json!({"3d": true, "spawn": [{"burst": {"count": 30}}], "init": [{"position": {"shell": 1}}, {"velocity": {"radial": 3}}], "output": [{"shape": "circle"}]}));
    for p in at3(&radial, 0.5, [0.0; 3]) {
        let d = (p.x * p.x + p.y * p.y + p.z * p.z).sqrt();
        assert!((d - 2.5).abs() < 1e-9, "{d}");
    }
    // A yaw turns 3D velocities about y (x toward -z).
    let east = sys(json!({"3d": true, "spawn": [{"burst": {"count": 1}}], "init": [{"velocity": {"dir": [1, 0, 0], "speed": 1}}], "output": [{"shape": "circle"}]}));
    let p = &particles(&east, &Instance { t: 0.5, rot: std::f64::consts::FRAC_PI_2, ..Default::default() }, 1.0)[0];
    assert!(p.x.abs() < 1e-9 && (p.z + 0.5).abs() < 1e-9, "{p:?}");
    // 2D systems: z stays 0.
    assert!(at(&sys(fire()), 2.0, 1).iter().all(|p| p.z == 0.0 && p.vz == 0.0));
    // Errors: 2D keys in a 3D system.
    let bad = |v: Value| Sys::from_json(&v).unwrap_err();
    assert!(bad(json!({"3d": true, "init": [{"velocity": {"angle": 1, "speed": 1}}]})).contains("dir"));
    assert!(bad(json!({"3d": true, "init": [{"position": {"point": [1, 2]}}]})).contains("[x y z]"));
    assert!(bad(json!({"3d": true, "update": [{"force": [1, 2]}]})).contains("[x y z]"));
    assert!(bad(json!({"3d": "yes"})).contains("true or false"));
}

/// A 3D system's commands are 3D draws: meshes, billboards and ribbons;
/// `pos` and a 4-number path place it. 3D systems never go to the GPU.
#[test]
fn three_d_systems_draw_3d_commands() {
    let mut lib = Library::new();
    lib.set(&json!({
        "orbs": {"3d": true, "spawn": [{"burst": {"count": 5}}], "init": [{"velocity": {"speed": 1}}, {"size": 0.5}, {"life": 2}],
                 "output": [{"shape": {"kind": "circle", "blend": "add"}}, {"shape": "rect"}, {"sprite": "spark"}, {"line": {"width": 0.1}}, {"trail": {"length": 0.5, "points": 4}}]}
    }));
    let cmds = lib.expand(&json!({"particles": "orbs", "t": 1.0, "pos": [0, 2, 0]}), 1.0).unwrap();
    let kinds: Vec<&str> = cmds.iter().map(|c| ["meshes", "billboards", "ribbon"].into_iter().find(|k| c.get(*k).is_some()).unwrap()).collect();
    assert_eq!(kinds, ["meshes", "meshes", "billboards", "ribbon", "ribbon", "ribbon", "ribbon", "ribbon", "ribbon", "ribbon", "ribbon", "ribbon", "ribbon"]);
    assert_eq!((cmds[0]["mesh"].as_str(), cmds[0]["blend"].as_str(), cmds[1]["mesh"].as_str()), (Some("sphere"), Some("add"), Some("cube")));
    assert_eq!(cmds[0]["meshes"].as_array().unwrap().len(), 15);
    // Every one 1 unit from pos (speed 1 for 1 second).
    let m = cmds[0]["meshes"].as_array().unwrap();
    for c in m.chunks(3) {
        let (x, y, z) = (c[0].as_f64().unwrap(), c[1].as_f64().unwrap() - 2.0, c[2].as_f64().unwrap());
        assert!(((x * x + y * y + z * z).sqrt() - 1.0).abs() < 1e-9);
    }
    // A trail has a point per sample, narrowing to nothing at the tail.
    let tr = cmds.iter().find(|c| c.get("widths").is_some()).unwrap();
    assert_eq!(tr["ribbon"].as_array().unwrap().len(), 12);
    assert_eq!(tr["widths"].as_array().unwrap().last().unwrap().as_f64(), Some(0.0));
    let sys = lib.system("orbs", None).unwrap();
    let inst = instance(&json!({"t": 1.0, "pos": [0, 0, 0], "path": [0, 0, 0, 0, 0.5, 1, 1, 1]})).unwrap();
    assert_eq!((inst.path.len(), inst.path_z.clone(), inst.at3(0.25)), (2, vec![0.0, 1.0], [0.5, 0.5, 0.5]));
    assert!(gpu::plan(&sys, &inst).unwrap_err().contains("CPU"));
    assert!(instance(&json!({"pos": [1, 2]})).unwrap_err().contains("[x y z]"));
}
