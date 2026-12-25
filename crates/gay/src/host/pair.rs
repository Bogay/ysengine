//! The pair of pictures a viewport's `between` mixes: a hosted game's last
//! view and the view of the update before it (gay-render's draw/shown.rs).

use super::Host;
use gay_core::game::Game;
use serde_json::{Map, Value};
use std::sync::Arc;

/// Which view came before the one a reply carries, as its `before` says.
#[derive(Default)]
pub(super) enum Before {
    /// The view didn't change: nothing in the reply.
    #[default]
    Same,
    /// The view of the reply before (`true`): one update ran.
    Last,
    /// This one: more than one update ran.
    View(Vec<Value>),
    /// None (`false`): the game started, or its state was replaced.
    Cut,
}

impl Before {
    /// Before update `i` (from 0) of `n`: keep the view the last one follows.
    pub(super) fn update(&mut self, i: usize, n: usize, g: &Game) {
        if i + 1 == n {
            *self = if n == 1 { Before::Last } else { Before::View(g.view.to_json()) };
        }
    }

    pub(super) fn reply(self, extra: &mut Map<String, Value>) {
        let v = match self {
            Before::Same => return,
            Before::Last => Value::Bool(true),
            Before::View(v) => Value::Array(v),
            Before::Cut => Value::Bool(false),
        };
        extra.insert("before".into(), v);
    }
}

impl Host {
    /// The view before the one in reply `r`, which takes the place of the
    /// view shown now.
    pub(super) fn before(&self, r: &Value) -> Option<Arc<Vec<Value>>> {
        match r.get("before") {
            None => self.view.before.clone(),
            Some(Value::Bool(true)) => Some(self.view.view.clone()),
            Some(Value::Array(v)) => Some(Arc::new(v.clone())),
            Some(_) => None,
        }
    }
}
