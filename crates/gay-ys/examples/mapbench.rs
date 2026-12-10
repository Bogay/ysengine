//! Per-map cost of `assoc` (two keys, on a shared map) and reads, by map size
//! (issue #397): `cargo run --release -p gay-ys --example mapbench`.
use std::time::Instant;
use gay_ys::map::{Map, SMALL};
use gay_ys::value::Value;

fn main() {
    println!("SMALL = {SMALL}");
    println!("keys  small?  assoc2 ns  4 reads ns");
    for n in [4usize, 8, 9, 12, 16, 21, 32, 33, 48] {
        let names: Vec<Value> = (0..n).map(|i| Value::kw(&format!("key{i}"))).collect();
        let pairs: Vec<_> = names
            .iter()
            .enumerate()
            .map(|(i, k)| (k.clone(), Value::Int(i as i64)))
            .collect();
        let maps: Vec<Map> = (0..1500)
            .map(|_| Map::from_distinct(pairs.clone()))
            .collect();
        let reps = 200;
        let t = Instant::now();
        let mut sink = 0usize;
        for _ in 0..reps {
            for m in &maps {
                let mut m2 = m.clone();
                m2.insert(names[0].clone(), Value::Int(1));
                m2.insert(names[n - 1].clone(), Value::Int(2));
                sink += m2.len();
            }
        }
        let assoc = t.elapsed().as_nanos() as f64 / (reps * maps.len()) as f64;
        let t = Instant::now();
        for _ in 0..reps {
            for m in &maps {
                for k in [0, n / 3, 2 * n / 3, n - 1] {
                    if let Some(Value::Int(i)) = m.get(&names[k]) {
                        sink += *i as usize;
                    }
                }
            }
        }
        let read = t.elapsed().as_nanos() as f64 / (reps * maps.len()) as f64;
        println!(
            "{n:4}  {:6}  {assoc:9.0}  {read:9.0}  ({sink})",
            maps[0].is_small()
        );
    }
}
