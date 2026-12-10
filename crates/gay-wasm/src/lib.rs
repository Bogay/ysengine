//! WebAssembly plugin functions on wasmi.
//!
//! wasmi is an interpreter in pure Rust, so it builds into the browser's
//! module (web/engine, wasm32-unknown-unknown) as it does into the desktop
//! engine, and gives the same answers on both (its `deterministic` feature
//! makes NaNs canonical). It runs plain core modules, not components: no
//! component runtime builds into the browser's module yet (#489).
//!
//! What a module gives:
//! - a function whose parameters and result are all numbers is called
//!   straight, by its own name (`fbm(f64, f64, i32) -> f64`), no copying;
//! - any other function goes through `gay_call(index, ptr, len) -> (ptr << 32 | len)`:
//!   the arguments as gay-guest-abi bytes (a vector), written where
//!   `gay_alloc(len) -> ptr` said (the module owns that memory from then
//!   on), and back an answer (`gay_guest_abi::encode_answer`). `index` is
//!   the function's place in the list of names `gay_exports() -> (ptr << 32 | len)`
//!   gives, in the same bytes;
//! - `memory`, its linear memory.
//!
//! A module may import nothing, so it can't reach files, the network, the
//! clock or randomness: same inputs, same answer. It runs in slices of
//! about [`FUEL_PER_SLICE`] instructions, and between slices ysc's time and
//! memory limits are looked at, so an endless loop in a plugin stops like
//! one in YS (and the module, stopped halfway, may be left in a bad state:
//! the game is stopped anyway). Its memory is capped at [`MAX_MEMORY`], its tables at
//! [`MAX_TABLE_ELEMENTS`] elements.

use gay_guest::{Export, Guest};
use gay_guest_abi::{Val, decode_all, decode_answer, encode};
use std::cell::RefCell;
use std::rc::Rc;
use wasmi::{
    Config, Func, Linker, Memory, Module, ResumableCall, Store, StoreLimits, StoreLimitsBuilder, TypedFunc,
    TypedResumableCall, Val as WVal, ValType,
};
use gay_ys::eval::{R, err};

/// The wasmi engine modules are compiled for ([`engine`]).
pub use wasmi::Engine;
use gay_ys::value::Value;

/// wasm instructions (about) between looks at ysc's time and memory limits.
pub const FUEL_PER_SLICE: u64 = 1 << 20;
/// Instructions a module's start (its `start` function) may run.
const START_FUEL: u64 = FUEL_PER_SLICE * 64;
/// The most linear memory a plugin may have.
pub const MAX_MEMORY: usize = 64 << 20;
/// The most elements a plugin's tables may have, each (a table of 100M
/// functions would take about a gigabyte), and the most tables.
pub const MAX_TABLE_ELEMENTS: usize = 1 << 20;
const MAX_TABLES: usize = 16;

/// How YS reaches one function.
enum Way {
    /// Numbers in, a number out: called straight.
    Direct(Func, Vec<ValType>, ValType),
    /// Through gay_call, with this index.
    Bytes(i32),
}

struct State {
    store: Store<StoreLimits>,
    mem: Memory,
    alloc: Option<TypedFunc<i32, i32>>,
    call: Option<TypedFunc<(i32, i32, i32), i64>>,
}

/// A loaded module.
pub struct WasmGuest {
    st: RefCell<State>,
    ways: Vec<Way>,
    plugin: String,
}

/// A wasmi engine set up for plugins (one serves every module).
pub fn engine() -> Engine {
    let mut c = Config::default();
    c.consume_fuel(true);
    Engine::new(&c)
}

/// Compile and start `wasm`, the module of plugin `plugin`, which gives YS
/// the functions `fns` (by their names in the module).
pub fn load(engine: &Engine, plugin: &str, wasm: &[u8], fns: &[&str]) -> Result<WasmGuest, String> {
    let e = |x: wasmi::Error| format!("{plugin}.wasm: {x}");
    let module = Module::new(engine, wasm).map_err(e)?;
    if let Some(i) = module.imports().next() {
        return Err(format!("{plugin}.wasm imports {}::{}, but a plugin may import nothing", i.module(), i.name()));
    }
    let limits = StoreLimitsBuilder::new()
        .memory_size(MAX_MEMORY)
        .memories(1)
        .table_elements(MAX_TABLE_ELEMENTS)
        .tables(MAX_TABLES)
        .instances(1)
        .build();
    let mut store = Store::new(engine, limits);
    store.limiter(|l| l);
    store.set_fuel(START_FUEL).map_err(e)?;
    let inst = Linker::<StoreLimits>::new(engine).instantiate_and_start(&mut store, &module).map_err(e)?;
    let mem = inst.get_memory(&store, "memory").ok_or(format!("{plugin}.wasm exports no memory"))?;
    let alloc = inst.get_typed_func::<i32, i32>(&store, "gay_alloc").ok();
    let call = inst.get_typed_func::<(i32, i32, i32), i64>(&store, "gay_call").ok();
    let mut st = State { store, mem, alloc, call };
    // The names gay_call answers, by index.
    let byte_names: Vec<String> = match inst.get_typed_func::<(), i64>(&st.store, "gay_exports") {
        Ok(f) => {
            let packed = f.call(&mut st.store, ()).map_err(e)?;
            match read(&st, packed).and_then(decode_all) {
                Some(Val::Vec(xs)) => xs.into_iter().filter_map(|x| if let Val::Str(s) = x { Some(s) } else { None }).collect(),
                _ => return Err(format!("{plugin}.wasm: gay_exports gave no list of names")),
            }
        }
        Err(_) => Vec::new(),
    };
    let mut ways = Vec::new();
    for name in fns {
        let direct = inst.get_func(&st.store, name).and_then(|f| {
            let ty = f.ty(&st.store);
            let num = |t: &ValType| matches!(t, ValType::I32 | ValType::I64 | ValType::F32 | ValType::F64);
            (ty.params().iter().all(num) && ty.results().len() == 1 && num(&ty.results()[0]))
                .then(|| Way::Direct(f, ty.params().to_vec(), ty.results()[0]))
        });
        match (direct, byte_names.iter().position(|n| n == name)) {
            (Some(d), _) => ways.push(d),
            (None, Some(_)) if st.call.is_none() || st.alloc.is_none() => {
                return Err(format!("{plugin}.wasm lists {name} in gay_exports but has no gay_call and gay_alloc"));
            }
            (None, Some(i)) => ways.push(Way::Bytes(i as i32)),
            (None, None) => {
                return Err(format!("{plugin}.wasm has no function {name} of numbers, and gay_exports doesn't list it"));
            }
        }
    }
    st.store.set_fuel(0).map_err(e)?;
    Ok(WasmGuest { st: RefCell::new(st), ways, plugin: plugin.to_string() })
}

/// The bytes at `ptr << 32 | len` in the module's memory.
fn read(st: &State, packed: i64) -> Option<&[u8]> {
    let (ptr, len) = ((packed as u64 >> 32) as usize, (packed as u64 & 0xffff_ffff) as usize);
    st.mem.data(&st.store).get(ptr..ptr.checked_add(len)?)
}

/// Look at ysc's limits; refill the fuel for one more slice.
fn next_slice(store: &mut Store<StoreLimits>) -> R<()> {
    gay_ys::eval::look_now();
    gay_ys::eval::spend()?;
    store.set_fuel(FUEL_PER_SLICE).expect("fuel is on");
    Ok(())
}

impl WasmGuest {
    fn fail<T>(&self, what: impl std::fmt::Display) -> R<T> {
        err(format!("plugin {}: {what}", self.plugin))
    }

    fn call_direct(&self, st: &mut State, f: &Func, params: &[ValType], result: ValType, args: &[Value]) -> R<Value> {
        if args.len() != params.len() {
            return self.fail(format_args!("wants {} arguments, got {}", params.len(), args.len()));
        }
        let mut wargs = Vec::with_capacity(args.len());
        for (a, t) in args.iter().zip(params) {
            wargs.push(match (t, a) {
                (ValType::I32, Value::Int(i)) => match i32::try_from(*i) {
                    Ok(i) => WVal::I32(i),
                    Err(_) => return self.fail(format_args!("{i} doesn't fit a 32-bit int")),
                },
                (ValType::I64, Value::Int(i)) => WVal::I64(*i),
                (ValType::F32, Value::Int(i)) => WVal::F32((*i as f32).into()),
                (ValType::F32, Value::Float(x)) => WVal::F32((*x as f32).into()),
                (ValType::F64, Value::Int(i)) => WVal::F64((*i as f64).into()),
                (ValType::F64, Value::Float(x)) => WVal::F64((*x).into()),
                (ValType::I32 | ValType::I64, other) => return self.fail(format_args!("wants an int, got a {}", other.type_name())),
                (_, other) => return self.fail(format_args!("wants a number, got a {}", other.type_name())),
            });
        }
        let mut out = [WVal::default_for_ty(result)];
        st.store.set_fuel(FUEL_PER_SLICE).expect("fuel is on");
        let mut call = f.call_resumable(&mut st.store, &wargs, &mut out);
        loop {
            match call {
                Ok(ResumableCall::Finished) => break,
                Ok(ResumableCall::OutOfFuel(more)) => {
                    next_slice(&mut st.store)?;
                    call = more.resume(&mut st.store, &mut out);
                }
                Ok(ResumableCall::HostTrap(t)) => return self.fail(t.host_error()),
                Err(e) => return self.fail(e),
            }
        }
        Ok(match out[0] {
            WVal::I32(i) => Value::Int(i as i64),
            WVal::I64(i) => Value::Int(i),
            WVal::F32(f) => Value::Float(f32::from(f) as f64),
            WVal::F64(f) => Value::Float(f64::from(f)),
            _ => Value::Nil,
        })
    }

    fn call_bytes(&self, st: &mut State, index: i32, args: &[Value]) -> R<Value> {
        let vals = Val::Vec(args.iter().map(gay_guest::to_val).collect::<R<_>>()?);
        let mut buf = Vec::new();
        encode(&vals, &mut buf);
        let Ok(len) = i32::try_from(buf.len()) else { return self.fail("arguments too big") };
        let (alloc, f) = (st.alloc.expect("checked at load"), st.call.expect("checked at load"));
        st.store.set_fuel(FUEL_PER_SLICE).expect("fuel is on");
        let ptr = match alloc.call(&mut st.store, len) {
            Ok(p) => p,
            Err(e) => return self.fail(e),
        };
        if let Err(e) = st.mem.write(&mut st.store, ptr as u32 as usize, &buf) {
            return self.fail(format_args!("gay_alloc gave memory it doesn't have ({e})"));
        }
        let mut call = f.call_resumable(&mut st.store, (index, ptr, len));
        let packed = loop {
            match call {
                Ok(TypedResumableCall::Finished(p)) => break p,
                Ok(TypedResumableCall::OutOfFuel(more)) => {
                    next_slice(&mut st.store)?;
                    call = more.resume(&mut st.store);
                }
                Ok(TypedResumableCall::HostTrap(t)) => return self.fail(t.host_error()),
                Err(e) => return self.fail(e),
            }
        };
        match read(st, packed).and_then(decode_answer) {
            Some(Ok(v)) => Ok(gay_guest::from_val(v)),
            Some(Err(msg)) => self.fail(msg),
            None => self.fail("gave back bytes that aren't an answer"),
        }
    }
}

impl Guest for WasmGuest {
    fn call(&self, index: usize, args: &[Value]) -> R<Value> {
        let mut st = self.st.borrow_mut();
        let r = match &self.ways[index] {
            Way::Direct(f, p, r) => self.call_direct(&mut st, f, p, *r, args),
            Way::Bytes(i) => self.call_bytes(&mut st, *i, args),
        };
        // No fuel left over for the next call to start with.
        st.store.set_fuel(0).ok();
        r
    }
}

/// Load `wasm` as plugin `plugin` and define `<plugin>-<f>` in `rt` for
/// each of `fns`; `replace` is the slot of the module it reloads. Gives the
/// slot (see `gay_guest::install`).
pub fn install(rt: &mut gay_ys::Runtime, engine: &Engine, plugin: &str, wasm: &[u8], fns: &[&str], replace: Option<usize>) -> Result<usize, String> {
    let g = load(engine, plugin, wasm, fns)?;
    let ex: Vec<Export> = fns.iter().map(|f| Export { name: format!("{plugin}-{f}"), ..Export::default() }).collect();
    Ok(gay_guest::install(rt, &ex, Rc::new(g), replace))
}
