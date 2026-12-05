//! SPIKE (2026-12-05): the loader both Lua and WebAssembly plugins need.
//!
//! `gay_plugin::NativePlugin` lists `&'static` functions, fixed when the
//! engine is compiled, and a ysc native is a plain `fn` pointer with no
//! data. A plugin read from a game folder has functions known only at load
//! time. This crate bridges that with no change to ysc: every guest
//! function is `(partial guest-call <plugin-id> <export-index>)`, a ysc
//! partial over ONE native that looks the guest up in a table of this
//! thread. A hot reload puts the new guest in the same slot, so the names
//! a game already holds call the new code.

use gay_guest_abi::Val;
use std::cell::RefCell;
use std::rc::Rc;
use ysc::eval::{BoundKind, Function, R, err};
use ysc::value::Value;

/// One function a guest plugin gives YS.
#[derive(Clone, Debug)]
pub struct Export {
    /// The name YS calls it by (`noise-fbm`).
    pub name: String,
    /// Arguments as the editor shows them (`x y octaves?`).
    pub args: String,
    pub min_args: u8,
    pub doc: String,
}

/// A loaded guest: Lua chunk, WebAssembly module...
pub trait Guest {
    /// Call export number `index` (in the order [`install`] got them).
    fn call(&self, index: usize, args: &[Value]) -> R<Value>;
}

thread_local! {
    static GUESTS: RefCell<Vec<Rc<dyn Guest>>> = const { RefCell::new(Vec::new()) };
}

fn guest_call(args: &[Value]) -> R<Value> {
    let (Value::Int(id), Value::Int(index)) = (&args[0], &args[1]) else {
        return err("guest-call: bad plugin handle");
    };
    let g = GUESTS.with(|g| g.borrow().get(*id as usize).cloned());
    match g {
        Some(g) => g.call(*index as usize, &args[2..]),
        None => err("guest-call: plugin not loaded"),
    }
}

/// Register `guest` (a new slot, or `replace` an old one on hot reload) and
/// define each export in `rt`'s core names. Gives the slot.
pub fn install(rt: &mut ysc::Runtime, exports: &[Export], guest: Rc<dyn Guest>, replace: Option<usize>) -> usize {
    let id = GUESTS.with(|g| {
        let mut g = g.borrow_mut();
        match replace {
            Some(i) if i < g.len() => {
                g[i] = guest;
                i
            }
            _ => {
                g.push(guest);
                g.len() - 1
            }
        }
    });
    let native = Value::Fn(Rc::new(Function::Native("guest-call", guest_call, 2)));
    for (i, e) in exports.iter().enumerate() {
        // Leaked like a NativeFunction's &'static name: once per export per load.
        let f = Function::Bound(native.clone(), vec![Value::Int(id as i64), Value::Int(i as i64)], BoundKind::Partial);
        rt.define(&format!("clojure.core/{}", e.name), Value::Fn(Rc::new(f)));
    }
    id
}

// ------------------------------------------------------------ value mapping

/// A ysc value as plain data (functions, atoms... are an error).
pub fn to_val(v: &Value) -> R<Val> {
    Ok(match v {
        Value::Nil => Val::Nil,
        Value::Bool(b) => Val::Bool(*b),
        Value::Int(i) => Val::Int(*i),
        Value::Float(f) => Val::Float(*f),
        Value::Str(s) => Val::Str(s.to_string()),
        Value::Kw(s) => Val::Kw(s.to_string()),
        Value::Sym(s) => Val::Str(s.to_string()),
        Value::Vec(xs) => Val::Vec(xs.iter().map(to_val).collect::<R<_>>()?),
        Value::List(l) => Val::Vec(l.as_slice().iter().map(to_val).collect::<R<_>>()?),
        Value::Set(s) => Val::Vec(s.iter().map(to_val).collect::<R<_>>()?),
        Value::Map(m) => Val::Map(m.iter().map(|(k, x)| Ok((to_val(k)?, to_val(x)?))).collect::<R<_>>()?),
        other => return err(format!("a plugin can't take a {}", other.type_name())),
    })
}

pub fn from_val(v: Val) -> Value {
    match v {
        Val::Nil => Value::Nil,
        Val::Bool(b) => Value::Bool(b),
        Val::Int(i) => Value::Int(i),
        Val::Float(f) => Value::Float(f),
        Val::Str(s) => Value::str(&s),
        Val::Kw(s) => Value::kw(&s),
        Val::Vec(xs) => Value::vec(xs.into_iter().map(from_val).collect()),
        Val::Map(kv) => {
            let mut m = ysc::map::Map::default();
            for (k, x) in kv {
                m.insert(from_val(k), from_val(x));
            }
            Value::map(m)
        }
    }
}
