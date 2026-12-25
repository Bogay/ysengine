//! The meshes a hosted game makes (`mesh-make`, `mesh-free`). Its process has
//! no renderer, so the one that draws its view makes them (host/shown.rs).
//! A kept state remembers the ones there were, and a recall sends what
//! changed since.

use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

/// The `mesh-make` effects of the meshes there are at some moment, by name.
pub(super) type Made = BTreeMap<String, Arc<Value>>;

#[derive(Default)]
pub(super) struct Meshes {
    /// The effects since the last reply.
    out: Vec<Value>,
    now: Made,
}

impl Meshes {
    /// Take the mesh effects among `effects`.
    pub(super) fn take<'a>(&mut self, effects: impl IntoIterator<Item = &'a Value>) {
        for e in effects {
            if let Some(name) = e.get("mesh-make") {
                if let Some(name) = name.as_str() {
                    self.now.insert(name.into(), Arc::new(e.clone()));
                }
            } else if let Some(name) = e.get("mesh-free") {
                name.as_str().and_then(|n| self.now.remove(n));
            } else {
                continue;
            }
            self.out.push(e.clone());
        }
    }

    pub(super) fn now(&self) -> Made {
        self.now.clone()
    }

    /// Go back to the meshes of a kept state: free the ones made since, and
    /// make the ones freed or made anew.
    pub(super) fn back_to(&mut self, kept: &Made) {
        self.out.extend(self.now.keys().filter(|n| !kept.contains_key(*n)).map(|n| json!({"mesh-free": n})));
        self.out.extend(kept.iter().filter(|(n, e)| !self.now.get(*n).is_some_and(|m| Arc::ptr_eq(m, e))).map(|(_, e)| (**e).clone()));
        self.now = kept.clone();
    }

    /// The effects for the next reply.
    pub(super) fn send(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.out)
    }
}

#[test]
fn a_recall_brings_the_meshes_back() {
    let make = |n: &str, k: i32| json!({"mesh-make": n, "positions": [k]});
    let mut m = Meshes::default();
    m.take(&[make("house", 1), make("tree", 1), json!({"log": "x"})]);
    assert_eq!(m.send().len(), 2);
    let kept = m.now();
    m.take(&[json!({"mesh-free": "house"}), make("tree", 2), make("shed", 1)]);
    m.send();
    m.back_to(&kept);
    assert_eq!(m.send(), [json!({"mesh-free": "shed"}), make("house", 1), make("tree", 1)]);
    // Nothing changed since: nothing to send.
    m.back_to(&kept);
    assert!(m.send().is_empty());
}
