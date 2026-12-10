//! How much the desync check's state hash costs on ysc: a state of N entities
//! (default 5000) changed four ways, each timed without and then with hashing
//! after every step.
//!
//!   cargo run --release -p gay-ys --example hashbench [N]

use std::time::Instant;
fn main() {
    let n: usize = std::env::args()
        .nth(1)
        .map(|s| s.parse().unwrap())
        .unwrap_or(5000);
    for hashing in [false, true] {
        let mut rt = gay_ys::Runtime::new();
        rt.load(&format!(r#"
(def st (atom {{"tick" 0 "ents" (vec (for [i (range {n})] {{"id" i "x" (* 1.5 i) "y" 2.0 "vx" 1.0 "vy" 0.5 "kind" "boid" "hp" 3}}))}}))
(defn step [] (swap! st (fn [s] (-> s (update "tick" inc) (update "ents" (fn [es] (mapv (fn [e] (assoc e "x" (+ (get e "x") (get e "vx")))) es)))))) nil)
(defn step1 [] (swap! st (fn [s] (-> s (update "tick" inc) (update-in ["ents" 7 "x"] inc)))) nil)
(defn step2 [] (swap! st (fn [s] (-> s (update "tick" inc) (update "ents" (fn [es] (mapv (fn [e] {{"id" (get e "id") "x" (+ (get e "x") 1.0) "y" (get e "y") "vx" 1.0 "vy" 0.5 "kind" "boid" "hp" 3 "pos" [(get e "x") 2.0]}}) es)))))) nil)
(defn step3 [] (swap! st (fn [s] (reduce (fn [s i] (update-in s ["ents" i "x"] inc)) s (range 0 {n} 10)))) nil)
(defn h [] (hash (deref st)))
"#)).unwrap();
        for (name, stepf) in [
            ("all move", "step"),
            ("one moves", "step1"),
            ("rebuilt literals", "step2"),
            ("update-in each 10th", "step3"),
        ] {
            let (mut ts, mut th) = (0f64, 0f64);
            for _ in 0..50 {
                let t = Instant::now();
                rt.call(stepf, &[]).unwrap();
                ts += t.elapsed().as_secs_f64();
                if hashing {
                    let t = Instant::now();
                    rt.call("h", &[]).unwrap();
                    th += t.elapsed().as_secs_f64();
                }
            }
            println!(
                "hashing={hashing} {n} ents, {name}: step {:.3} ms, hash {:.3} ms",
                ts * 20.0,
                th * 20.0
            );
        }
    }
}
