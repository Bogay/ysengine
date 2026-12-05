//! The loader for plugins whose functions are only known when a game loads
//! (WebAssembly modules, see gay-wasm), as opposed to the compiled-in
//! native plugins of `gay-plugin`.
//!
//! A ysc native is a plain `fn` with no data, and `NativePlugin` lists
//! `&'static` functions fixed when the engine is built. This crate bridges
//! that with no change to ysc: every guest function is `(partial guest-call
//! <slot> <export-index>)`, a ysc partial over ONE native that looks the
//! guest up in a table of this thread. A hot reload puts the new guest in
//! the same slot ([`install`] with `replace`), so the functions a game
//! already holds call the new code.
//!
//! Guest functions must be pure: rollback and time travel run a tick again,
//! and a function that keeps state between calls (in a module's memory)
//! would answer differently the second time. [`same_twice`] is the check.

use gay_guest_abi::Val;
use std::cell::RefCell;
use std::rc::Rc;
use ysc::eval::{BoundKind, Function, R, err};
use ysc::value::Value;

/// One function a guest plugin gives YS.
#[derive(Clone, Debug, Default)]
pub struct Export {
    /// The name YS calls it by (`noise-fbm`).
    pub name: String,
    /// Arguments as the editor shows them (`x y octaves`).
    pub args: String,
    /// What it does, for the editor.
    pub doc: String,
}

/// A loaded guest (a WebAssembly module...).
pub trait Guest {
    /// Call export number `index` (in the order [`install`] got them).
    fn call(&self, index: usize, args: &[Value]) -> R<Value>;
}

thread_local! {
    static GUESTS: RefCell<Vec<Option<Rc<dyn Guest>>>> = const { RefCell::new(Vec::new()) };
}

fn guest_call(args: &[Value]) -> R<Value> {
    let (Value::Int(slot), Value::Int(index)) = (&args[0], &args[1]) else {
        return err("guest-call: bad plugin handle");
    };
    // Cloned out first: the guest may call back into code that loads one.
    let g = GUESTS.with(|g| g.borrow().get(*slot as usize).cloned().flatten());
    match g {
        Some(g) => g.call(*index as usize, &args[2..]),
        None => err("guest-call: that plugin was unloaded"),
    }
}

/// Register `guest` in a new slot, or in slot `replace` on a hot reload,
/// and define each of `exports` in `rt`'s core names. Gives the slot.
pub fn install(rt: &mut ysc::Runtime, exports: &[Export], guest: Rc<dyn Guest>, replace: Option<usize>) -> usize {
    let slot = GUESTS.with(|g| {
        let mut g = g.borrow_mut();
        match replace {
            Some(i) if i < g.len() => {
                g[i] = Some(guest);
                i
            }
            _ => {
                g.push(Some(guest));
                g.len() - 1
            }
        }
    });
    let native = Value::Fn(Rc::new(Function::Native("guest-call", guest_call, 2)));
    for (i, e) in exports.iter().enumerate() {
        let f = Function::Bound(native.clone(), vec![Value::Int(slot as i64), Value::Int(i as i64)], BoundKind::Partial);
        rt.define(&format!("clojure.core/{}", e.name), Value::Fn(Rc::new(f)));
    }
    slot
}

/// Drop the guest in `slot` (its game is gone): its functions answer an
/// error from now on. The slot is not given out again.
pub fn unload(slot: usize) {
    let old = GUESTS.with(|g| g.borrow_mut().get_mut(slot).and_then(Option::take));
    drop(old);
}

/// The purity check: call `f` twice with `args` and say whether it gave the
/// same answer (`=`) both times. A function that keeps state between calls
/// usually doesn't, and that would desync rollback and time travel.
pub fn same_twice(guest: &dyn Guest, index: usize, args: &[Value]) -> R<bool> {
    let a = guest.call(index, args)?;
    let b = guest.call(index, args)?;
    Ok(a == b)
}

// ------------------------------------------------------------ value mapping

/// A ysc value as plain data. Functions, atoms and the like are an error;
/// a symbol goes as a string, a list or set as a vector.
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

/// Plain data as a ysc value (keywords stay keywords, maps keep their order).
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// Export 0 adds its numbers (plus `bump`), export 1 counts its calls.
    struct Fake {
        bump: i64,
        calls: Cell<i64>,
    }

    impl Guest for Fake {
        fn call(&self, index: usize, args: &[Value]) -> R<Value> {
            match index {
                0 => Ok(Value::Int(args.iter().map(|a| if let Value::Int(i) = a { *i } else { 0 }).sum::<i64>() + self.bump)),
                _ => {
                    self.calls.set(self.calls.get() + 1);
                    Ok(Value::Int(self.calls.get()))
                }
            }
        }
    }

    fn fake(bump: i64) -> Rc<Fake> {
        Rc::new(Fake { bump, calls: Cell::new(0) })
    }

    fn exports() -> Vec<Export> {
        ["fake-add", "fake-count"].map(|n| Export { name: n.into(), ..Export::default() }).to_vec()
    }

    #[test]
    fn exports_are_functions_and_reload_swaps_the_code() {
        let mut rt = ysc::Runtime::new();
        let slot = install(&mut rt, &exports(), fake(0), None);
        rt.load("(def held fake-add)").unwrap();
        assert_eq!(rt.load("(fake-add 1 2 3)").unwrap(), Value::Int(6));
        assert_eq!(rt.load("(map fake-add [1 2])").unwrap(), Value::vec(vec![Value::Int(1), Value::Int(2)]));
        // Hot reload: the function the game kept calls the new code.
        assert_eq!(install(&mut rt, &exports(), fake(100), Some(slot)), slot);
        assert_eq!(rt.load("(held 1)").unwrap(), Value::Int(101));
        unload(slot);
        let e = rt.load("(held 1)").unwrap_err();
        assert!(e.to_string().contains("unloaded"), "{e}");
    }

    #[test]
    fn same_twice_tells_pure_from_stateful() {
        let g = fake(0);
        assert!(same_twice(&*g, 0, &[Value::Int(2)]).ok().unwrap());
        assert!(!same_twice(&*g, 1, &[]).ok().unwrap());
    }

    #[test]
    fn values_map_both_ways() {
        let mut rt = ysc::Runtime::new();
        let v = rt.load(r#"{:k [1 2.5 "s" nil true] "m" {:x 'sym} :l (list 1) :s #{3}}"#).unwrap();
        let back = from_val(to_val(&v).ok().unwrap());
        let want = rt.load(r#"{:k [1 2.5 "s" nil true] "m" {:x "sym"} :l [1] :s [3]}"#).unwrap();
        assert_eq!(back, want);
        let f = rt.load("inc").unwrap();
        assert!(to_val(&f).is_err());
    }
}
