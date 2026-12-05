//! SPIKE (2026-12-05): Lua plugin functions on piccolo, installed with
//! gay-guest. A plugin is a Lua chunk that returns a table of functions:
//!
//! ```lua
//! local M = {}
//! function M.fbm(x, y, octaves) ... end
//! return M
//! ```
//!
//! Each export `fbm` of plugin `noise` becomes the YS function `noise-fbm`.
//!
//! The rules the engine needs (feasibility.md "Determinism"):
//! - no `io`, `os`, `load`, `require` (Lua::core() has none of them);
//! - `math.sin` & co. go through `libm`, as ysc does, so desktop and
//!   browser agree to the bit; `math.random`/`randomseed` are removed (a
//!   game passes its own seed);
//! - globals are frozen once the chunk has run: setting one is an error;
//! - every 4096 Lua steps the call looks at ysc's time and memory limits.
//! - Lua tables have no key order, so a table that comes back as a map has
//!   its keys sorted (numbers first, then strings).

use gay_guest::{Export, Guest};
use piccolo::{
    Callback, CallbackReturn, Closure, Context, Executor, Fuel, Function, IntoValue, Lua, StashedExecutor,
    StashedFunction, Table, Value as LValue, Variadic,
};
use std::cell::RefCell;
use std::rc::Rc;
use ysc::eval::{R, err};
use ysc::value::Value;

/// Lua steps between looks at ysc's time and memory limits.
const FUEL_PER_SLICE: i32 = 4096;

pub struct LuaGuest {
    lua: RefCell<Lua>,
    exec: StashedExecutor,
    fns: Vec<StashedFunction>,
    plugin: String,
}

/// Compile and run `source` (plugin `plugin`), and find `exports` in the
/// table it returns.
pub fn load(plugin: &str, source: &str, exports: &[&str]) -> Result<LuaGuest, String> {
    let mut lua = Lua::core();
    lua.enter(|ctx| sandbox(ctx));
    let exec = lua
        .try_enter(|ctx| {
            let closure = Closure::load(ctx, Some(&format!("{plugin}.lua")), source.as_bytes())?;
            Ok(ctx.stash(Executor::start(ctx, closure.into(), ())))
        })
        .map_err(|e| format!("{plugin}.lua: {e}"))?;
    if run(&mut lua, &exec).is_err() {
        return Err(format!("{plugin}.lua: stopped while loading (time or memory limit)"));
    }
    let fns = lua
        .try_enter(|ctx| {
            let module: LValue = ctx.fetch(&exec).take_result::<LValue>(ctx)??;
            let LValue::Table(t) = module else {
                return Err(anyhow_err(ctx, "the plugin must return a table of functions"));
            };
            let mut fns = Vec::new();
            for name in exports {
                match t.get(ctx, ctx.intern(name.as_bytes())) {
                    LValue::Function(f) => fns.push(ctx.stash(f)),
                    _ => return Err(anyhow_err(ctx, &format!("it exports no function {name}"))),
                }
            }
            freeze_globals(ctx);
            Ok(fns)
        })
        .map_err(|e| format!("{plugin}.lua: {e}"))?;
    Ok(LuaGuest { lua: RefCell::new(lua), exec, fns, plugin: plugin.to_string() })
}

fn anyhow_err<'gc>(ctx: Context<'gc>, msg: &str) -> piccolo::Error<'gc> {
    piccolo::Error::from(ctx.intern(msg.as_bytes()).into_value(ctx))
}

/// Run `exec` to its end in slices, looking at ysc's limits between them:
/// past one, the call stops with ysc's own error (which `try` can't catch).
fn run(lua: &mut Lua, exec: &StashedExecutor) -> R<()> {
    loop {
        let mut fuel = Fuel::with(FUEL_PER_SLICE);
        if lua.enter(|ctx| ctx.fetch(exec).step(ctx, &mut fuel)) {
            return Ok(());
        }
        ysc::eval::look_now();
        if let Err(e) = ysc::eval::spend() {
            lua.enter(|ctx| ctx.fetch(exec).stop(&ctx));
            return Err(e);
        }
    }
}

/// Take out what would make answers differ between machines or runs.
fn sandbox(ctx: Context<'_>) {
    let math: Table = match ctx.get_global("math") {
        LValue::Table(t) => t,
        _ => return,
    };
    macro_rules! f1 {
        ($($name:literal => $f:path),*) => {$(
            math.set(ctx, $name, Callback::from_fn(&ctx, |ctx, _, mut stack| {
                let x: f64 = stack.consume(ctx)?;
                stack.replace(ctx, $f(x));
                Ok(CallbackReturn::Return)
            })).unwrap();
        )*};
    }
    f1!("sin" => libm::sin, "cos" => libm::cos, "tan" => libm::tan, "asin" => libm::asin,
        "acos" => libm::acos, "exp" => libm::exp, "sqrt" => libm::sqrt);
    math.set(ctx, "atan", Callback::from_fn(&ctx, |ctx, _, mut stack| {
        let (y, x): (f64, Option<f64>) = stack.consume(ctx)?;
        stack.replace(ctx, libm::atan2(y, x.unwrap_or(1.0)));
        Ok(CallbackReturn::Return)
    })).unwrap();
    math.set(ctx, "log", Callback::from_fn(&ctx, |ctx, _, mut stack| {
        let (x, b): (f64, Option<f64>) = stack.consume(ctx)?;
        let v = match b { None => libm::log(x), Some(2.0) => libm::log2(x), Some(10.0) => libm::log10(x), Some(b) => libm::log(x) / libm::log(b) };
        stack.replace(ctx, v);
        Ok(CallbackReturn::Return)
    })).unwrap();
    math.set(ctx, "random", LValue::Nil).unwrap();
    math.set(ctx, "randomseed", LValue::Nil).unwrap();
    for g in ["print", "collectgarbage", "getmetatable", "setmetatable", "rawset"] {
        if g == "print" || g == "collectgarbage" {
            ctx.set_global(g, LValue::Nil).unwrap();
        }
    }
}

/// After the chunk has run: setting a global is an error, so nothing a
/// call sets outlives it through the globals.
fn freeze_globals(ctx: Context<'_>) {
    let meta = Table::new(&ctx);
    meta.set(ctx, "__newindex", Callback::from_fn(&ctx, |ctx, _, stack| {
        let name = match stack.get(1) { LValue::String(s) => s.to_str_lossy().to_string(), _ => "?".into() };
        Err(anyhow_err(ctx, &format!("a plugin can't set the global {name} (globals are frozen after load)")))
    })).unwrap();
    ctx.globals().set_metatable(&ctx, Some(meta));
}

impl Guest for LuaGuest {
    fn call(&self, index: usize, args: &[Value]) -> R<Value> {
        let mut lua = self.lua.borrow_mut();
        let ok = lua.try_enter(|ctx| {
            let f: Function = ctx.fetch(&self.fns[index]);
            let mut largs = Vec::with_capacity(args.len());
            for a in args {
                largs.push(to_lua(ctx, a).map_err(|m| anyhow_err(ctx, &m))?);
            }
            ctx.fetch(&self.exec).restart(ctx, f, Variadic(largs));
            Ok(())
        });
        if let Err(e) = ok {
            return err(format!("{}: {e}", self.plugin));
        }
        run(&mut lua, &self.exec)?;
        let out = lua.try_enter(|ctx| {
            let v: LValue = ctx.fetch(&self.exec).take_result::<LValue>(ctx)??;
            from_lua(v).map_err(|m| anyhow_err(ctx, &m))
        });
        out.or_else(|e| err(format!("{}: {e}", self.plugin)))
    }
}

/// A YS value as Lua: vectors/lists/sets become sequences (from 1), maps
/// tables, keywords strings.
pub fn to_lua<'gc>(ctx: Context<'gc>, v: &Value) -> Result<LValue<'gc>, String> {
    Ok(match v {
        Value::Nil => LValue::Nil,
        Value::Bool(b) => LValue::Boolean(*b),
        Value::Int(i) => LValue::Integer(*i),
        Value::Float(f) => LValue::Number(*f),
        Value::Str(s) | Value::Kw(s) | Value::Sym(s) => ctx.intern(s.as_bytes()).into(),
        Value::Vec(xs) => seq(ctx, xs.iter())?,
        Value::List(l) => seq(ctx, l.as_slice().iter())?,
        Value::Set(s) => seq(ctx, s.iter())?,
        Value::Map(m) => {
            let t = Table::new(&ctx);
            for (k, x) in m.iter() {
                t.set(ctx, to_lua(ctx, k)?, to_lua(ctx, x)?).map_err(|e| e.to_string())?;
            }
            t.into()
        }
        other => return Err(format!("a Lua plugin can't take a {}", other.type_name())),
    })
}

fn seq<'a, 'gc>(ctx: Context<'gc>, xs: impl Iterator<Item = &'a Value>) -> Result<LValue<'gc>, String> {
    let t = Table::new(&ctx);
    for (i, x) in xs.enumerate() {
        t.set(ctx, i as i64 + 1, to_lua(ctx, x)?).map_err(|e| e.to_string())?;
    }
    Ok(t.into())
}

/// A Lua value as YS. A table whose keys are exactly 1..n (or none) is a
/// vector; any other is a map, keys sorted so the order doesn't depend on
/// Lua's hash table.
pub fn from_lua(v: LValue<'_>) -> Result<Value, String> {
    Ok(match v {
        LValue::Nil => Value::Nil,
        LValue::Boolean(b) => Value::Bool(b),
        LValue::Integer(i) => Value::Int(i),
        LValue::Number(f) => Value::Float(f),
        LValue::String(s) => Value::str(&s.to_str_lossy()),
        LValue::Table(t) => {
            let mut pairs: Vec<(LValue, LValue)> = t.iter().collect();
            let n = pairs.len() as i64;
            let is_seq = pairs.iter().all(|(k, _)| matches!(k, LValue::Integer(i) if *i >= 1 && *i <= n));
            if is_seq {
                pairs.sort_by_key(|(k, _)| if let LValue::Integer(i) = k { *i } else { 0 });
                Value::vec(pairs.into_iter().map(|(_, x)| from_lua(x)).collect::<Result<_, _>>()?)
            } else {
                let mut kv = pairs
                    .into_iter()
                    .map(|(k, x)| Ok((from_lua(k)?, from_lua(x)?)))
                    .collect::<Result<Vec<_>, String>>()?;
                kv.sort_by(|a, b| key_order(&a.0, &b.0));
                let mut m = ysc::map::Map::default();
                for (k, x) in kv {
                    m.insert(k, x);
                }
                Value::map(m)
            }
        }
        other => return Err(format!("a Lua plugin can't give back a {}", other.type_name())),
    })
}

fn key_order(a: &Value, b: &Value) -> std::cmp::Ordering {
    use std::cmp::Ordering::*;
    let rank = |v: &Value| match v { Value::Int(_) | Value::Float(_) => 0, Value::Str(_) => 1, _ => 2 };
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => x.cmp(y),
        (Value::Str(x), Value::Str(y)) => x.cmp(y),
        _ => match rank(a).cmp(&rank(b)) { Equal => ysc::value::pr_str(a).cmp(&ysc::value::pr_str(b)), o => o },
    }
}

/// Load `source` as plugin `plugin` and define `<plugin>-<export>` in `rt`.
pub fn install(rt: &mut ysc::Runtime, plugin: &str, source: &str, exports: &[&str], replace: Option<usize>) -> Result<usize, String> {
    let g = load(plugin, source, exports)?;
    let ex: Vec<Export> = exports
        .iter()
        .map(|e| Export { name: format!("{plugin}-{e}"), args: String::new(), min_args: 0, doc: String::new() })
        .collect();
    Ok(gay_guest::install(rt, &ex, Rc::new(g), replace))
}
