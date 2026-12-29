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
//! would answer differently the second time. [`check_twice`] turns on the
//! check `gay test` runs: every call runs twice, and a different
//! second answer is an error.

use gay_guest_abi::Val;
use std::cell::RefCell;
use std::rc::Rc;
use gay_ys::eval::{BoundKind, Function, R, err};
use gay_ys::value::Value;

/// One function a guest plugin gives YS.
#[derive(Clone, Debug, Default)]
pub struct Export {
    /// The name YS calls it by (`noise/fbm`).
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

/// The type of a number a WebAssembly function takes or gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NumType {
    I32,
    I64,
    F32,
    F64,
}

/// A number on its way into or out of a WebAssembly function.
#[derive(Clone, Copy, Debug)]
pub enum Num {
    I32(i32),
    I64(i64),
    F32(f32),
    F64(f64),
}

/// The argument `v` as a function that takes a `t` gets it, the same on
/// every runtime; or what is wrong with it.
pub fn number(v: &Value, t: NumType) -> Result<Num, String> {
    Ok(match (t, v) {
        (NumType::I32, Value::Int(i)) => Num::I32(i32::try_from(*i).map_err(|_| format!("{i} doesn't fit a 32-bit int"))?),
        (NumType::I64, Value::Int(i)) => Num::I64(*i),
        (NumType::F32, Value::Int(i)) => Num::F32(*i as f32),
        (NumType::F32, Value::Float(x)) => Num::F32(*x as f32),
        (NumType::F64, Value::Int(i)) => Num::F64(*i as f64),
        (NumType::F64, Value::Float(x)) => Num::F64(*x),
        (NumType::I32 | NumType::I64, other) => return Err(format!("wants an int, got a {}", other.type_name())),
        (_, other) => return Err(format!("wants a number, got a {}", other.type_name())),
    })
}

impl Num {
    /// The YS value. What a NaN is made of differs from one runtime to the
    /// next, so a NaN is made the usual one.
    pub fn value(self) -> Value {
        let float = |x: f64| Value::Float(if x.is_nan() { f64::NAN } else { x });
        match self {
            Num::I32(i) => Value::Int(i64::from(i)),
            Num::I64(i) => Value::Int(i),
            Num::F32(x) => float(f64::from(x)),
            Num::F64(x) => float(x),
        }
    }
}

/// A loaded guest and the YS names of its functions.
type Loaded = (Rc<dyn Guest>, Rc<[String]>);

thread_local! {
    static GUESTS: RefCell<Vec<Option<Loaded>>> = const { RefCell::new(Vec::new()) };
    static TWICE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn guest_call(args: &[Value]) -> R<Value> {
    let (Value::Int(slot), Value::Int(index)) = (&args[0], &args[1]) else {
        return err("guest-call: bad plugin handle");
    };
    let index = *index as usize;
    // Cloned out first: the guest may call back into code that loads one.
    let Some((g, names)) = GUESTS.with(|g| g.borrow().get(*slot as usize).cloned().flatten()) else {
        return err("guest-call: that plugin was unloaded");
    };
    let a = g.call(index, &args[2..])?;
    if TWICE.with(|t| t.get()) {
        let b = g.call(index, &args[2..])?;
        // (Printed too: NaN is not = to itself, but the same NaN twice is pure.)
        if a != b && gay_ys::value::pr_str(&a) != gay_ys::value::pr_str(&b) {
            let name = names.get(index).map_or("?", String::as_str);
            return err(format!(
                "plugin function {name} gave {} and then {} for the same arguments: plugin functions must not keep \
                 state between calls, because rollback and time travel call them again",
                short(&a),
                short(&b)
            ));
        }
    }
    Ok(a)
}

/// A value for an error message, cut short.
fn short(v: &Value) -> String {
    let s = gay_ys::value::pr_str(v);
    match s.char_indices().nth(60) {
        Some((i, _)) => format!("{}...", &s[..i]),
        None => s,
    }
}

/// Run every guest call twice and make a different second answer an error
/// (on this thread), as `gay test` does; gives what it was.
pub fn check_twice(on: bool) -> bool {
    TWICE.with(|t| t.replace(on))
}

/// Register `guest` in a new slot, or in slot `replace` on a hot reload,
/// and define each of `exports` in `rt`'s core names. Gives the slot.
pub fn install(rt: &mut gay_ys::Runtime, exports: &[Export], guest: Rc<dyn Guest>, replace: Option<usize>) -> usize {
    let loaded: Loaded = (guest, exports.iter().map(|e| e.name.clone()).collect());
    let slot = GUESTS.with(|g| {
        let mut g = g.borrow_mut();
        match replace {
            Some(i) if i < g.len() => {
                g[i] = Some(loaded);
                i
            }
            _ => {
                g.push(Some(loaded));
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
/// An error when there are bytes in it, which YS has no value for.
pub fn from_val(v: Val) -> R<Value> {
    Ok(match v {
        Val::Nil => Value::Nil,
        Val::Bool(b) => Value::Bool(b),
        Val::Int(i) => Value::Int(i),
        Val::Float(f) => Value::Float(f),
        Val::Str(s) => Value::str(&s),
        Val::Kw(s) => Value::kw(&s),
        Val::Vec(xs) => Value::vec(xs.into_iter().map(from_val).collect::<R<_>>()?),
        Val::Map(kv) => {
            let mut m = gay_ys::map::Map::default();
            for (k, x) in kv {
                m.insert(from_val(k)?, from_val(x)?);
            }
            Value::map(m)
        }
        Val::Bytes(_) => return err("a plugin function gave a file's bytes: gay-server's plugin-file keeps those"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// Export 0 adds its numbers (plus `bump`), export 1 counts its calls,
    /// export 2 gives `[NaN]`.
    struct Fake {
        bump: i64,
        calls: Cell<i64>,
    }

    impl Guest for Fake {
        fn call(&self, index: usize, args: &[Value]) -> R<Value> {
            match index {
                0 => Ok(Value::Int(args.iter().map(|a| if let Value::Int(i) = a { *i } else { 0 }).sum::<i64>() + self.bump)),
                2 => Ok(Value::vec(vec![Value::Float(f64::NAN)])),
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
        ["fake-add", "fake-count", "fake-nan"].map(|n| Export { name: n.into(), ..Export::default() }).to_vec()
    }

    #[test]
    fn exports_are_functions_and_reload_swaps_the_code() {
        let mut rt = gay_ys::Runtime::new();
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
    fn check_twice_catches_state_between_calls() {
        let mut rt = gay_ys::Runtime::new();
        install(&mut rt, &exports(), fake(0), None);
        let was = check_twice(true);
        assert_eq!(rt.load("(fake-add 1 2)").unwrap(), Value::Int(3));
        let e = rt.load("(fake-count)").unwrap_err().to_string();
        assert!(e.contains("fake-count gave 1 and then 2"), "{e}");
        check_twice(was);
        assert_eq!(rt.load("(fake-count)").unwrap(), Value::Int(3));
    }

    #[test]
    fn values_map_both_ways() {
        let mut rt = gay_ys::Runtime::new();
        let v = rt.load(r#"{:k [1 2.5 "s" nil true] "m" {:x 'sym} :l (list 1) :s #{3}}"#).unwrap();
        let back = from_val(to_val(&v).ok().unwrap()).ok().unwrap();
        let want = rt.load(r#"{:k [1 2.5 "s" nil true] "m" {:x "sym"} :l [1] :s [3]}"#).unwrap();
        assert_eq!(back, want);
        let f = rt.load("inc").unwrap();
        assert!(to_val(&f).is_err());
    }
}
