//! How long working out particles takes: `cargo run --release -p gay-particles --example speed`.
use serde_json::json;
use std::time::Instant;

fn main() {
    let sys = gay_particles::Sys::from_json(&json!({
        "spawn": [{"rate": 5000}],
        "init": [{"position": {"circle": 20}}, {"velocity": {"speed": [30, 90]}}, {"life": [0.8, 1.2]}, {"size": 6}, {"spin": [-2, 2]}],
        "update": [{"gravity": 40}, {"drag": 0.5}, {"noise": {"strength": 6, "freq": 2}}, {"size-over-life": [1, 0.2]}, {"color-over-life": ["#fff3b0", "#ff9a3d", "#40101000"]}],
        "output": [{"sprite": {"image": "spark", "blend": "add", "facing": "velocity"}}]}))
    .unwrap();
    let frames = 200;
    let (mut eval, mut cmds, mut n) = (0.0, 0.0, 0);
    for i in 0..frames {
        let inst = gay_particles::Instance {
            t: 5.0 + i as f64 / 60.0,
            seed: 1,
            ..Default::default()
        };
        let t = Instant::now();
        let ps = gay_particles::particles(&sys, &inst, 1.0);
        eval += t.elapsed().as_secs_f64();
        let t = Instant::now();
        let c = gay_particles::commands(&sys, &ps);
        cmds += t.elapsed().as_secs_f64();
        n += ps.len();
        std::hint::black_box(c);
    }
    let per = n as f64 / frames as f64;
    println!(
        "{per:.0} particles a frame: work out {:.3} ms ({:.0} ns each), commands {:.3} ms",
        eval * 1000.0 / frames as f64,
        eval * 1e9 / n as f64,
        cmds * 1000.0 / frames as f64
    );
}
