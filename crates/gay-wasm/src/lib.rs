//! SPIKE (2026-12-05): WebAssembly plugin functions on wasmi.
//!
//! wasmi is an interpreter in pure Rust, so it builds into the browser's
//! module (web/engine, wasm32-unknown-unknown) as it does into the desktop
//! engine, and gives the same answers on both (its `deterministic` feature
//! makes NaNs canonical). It runs plain core modules, not components; see
//! spike-results.md for why.
//!
//! The module's side (crates/guest-spike/noise is one):
//! - `memory`, and `gay_alloc(len) -> ptr` for the engine to write into;
//! - a function whose parameters and result are all numbers is called
//!   straight, by its own name (`fbm(f64, f64, i32) -> f64`): no copying;
//! - any other export goes through `gay_call(index, ptr, len) -> (ptr << 32 | len)`,
//!   arguments and answer as gay-guest-abi bytes (a vector of the
//!   arguments in, one value out), `index` its place in `gay_exports()`
//!   (which gives the names, same format).

use gay_guest::{Export, Guest};
use gay_guest_abi::{Val, decode_all, encode};
use std::cell::RefCell;
use std::rc::Rc;
use wasmi::{
    Config, Engine, Func, Instance, Linker, Memory, Module, Store, StoreLimits, StoreLimitsBuilder, TypedFunc,
    TypedResumableCall, Val as WVal, ValType,
};
use ysc::eval::{R, err};
use ysc::value::Value;

/// wasm instructions (about) between looks at ysc's time and memory limits.
const FUEL_PER_SLICE: u64 = 1 << 20;
/// The most linear memory a plugin may have.
const MAX_MEMORY: usize = 64 << 20;

enum Way {
    /// Numbers in, a number out: called straight.
    Direct(Func, Vec<ValType>, ValType),
    /// Through gay_call, with this index.
    Bytes(i32),
}

struct State {
    store: Store<StoreLimits>,
    mem: Memory,
    alloc: TypedFunc<i32, i32>,
    call: Option<TypedFunc<(i32, i32, i32), i64>>,
}

pub struct WasmGuest {
    st: RefCell<State>,
    ways: Vec<Way>,
    plugin: String,
}

pub fn engine() -> Engine {
    let mut c = Config::default();
    c.consume_fuel(true);
    Engine::new(&c)
}

/// Compile and start `wasm` (plugin `plugin`); its YS functions are
/// `exports`, by their names in the module.
pub fn load(engine: &Engine, plugin: &str, wasm: &[u8], exports: &[&str]) -> Result<WasmGuest, String> {
    let e = |x: wasmi::Error| format!("{plugin}.wasm: {x}");
    let module = Module::new(engine, wasm).map_err(e)?;
    let limits = StoreLimitsBuilder::new().memory_size(MAX_MEMORY).build();
    let mut store = Store::new(engine, limits);
    store.limiter(|l| l);
    store.set_fuel(FUEL_PER_SLICE * 64).map_err(e)?;
    // No imports: a plugin can't reach the outside world at all.
    let linker = Linker::<StoreLimits>::new(engine);
    let inst: Instance = linker.instantiate_and_start(&mut store, &module).map_err(e)?;
    let mem = inst.get_memory(&store, "memory").ok_or(format!("{plugin}.wasm exports no memory"))?;
    let alloc = inst.get_typed_func::<i32, i32>(&store, "gay_alloc").map_err(e)?;
    let call = inst.get_typed_func::<(i32, i32, i32), i64>(&store, "gay_call").ok();
    let mut st = State { store, mem, alloc, call };
    // The names gay_call answers, by index.
    let byte_names: Vec<String> = match inst.get_typed_func::<(), i64>(&st.store, "gay_exports") {
        Ok(f) => {
            let packed = f.call(&mut st.store, ()).map_err(e)?;
            match read_val(&st, packed) {
                Some(Val::Vec(xs)) => xs.into_iter().filter_map(|x| if let Val::Str(s) = x { Some(s) } else { None }).collect(),
                _ => return Err(format!("{plugin}.wasm: gay_exports gave no list of names")),
            }
        }
        Err(_) => Vec::new(),
    };
    let mut ways = Vec::new();
    for name in exports {
        let direct = inst.get_func(&st.store, name).and_then(|f| {
            let ty = f.ty(&st.store);
            let num = |t: &ValType| matches!(t, ValType::I32 | ValType::I64 | ValType::F32 | ValType::F64);
            (ty.params().iter().all(num) && ty.results().len() == 1 && num(&ty.results()[0]))
                .then(|| Way::Direct(f, ty.params().to_vec(), ty.results()[0]))
        });
        match (direct, byte_names.iter().position(|n| n == name)) {
            (Some(d), _) => ways.push(d),
            (None, Some(i)) if st.call.is_some() => ways.push(Way::Bytes(i as i32)),
            _ => return Err(format!("{plugin}.wasm exports no function {name}")),
        }
    }
    Ok(WasmGuest { st: RefCell::new(st), ways, plugin: plugin.to_string() })
}

fn read_val(st: &State, packed: i64) -> Option<Val> {
    let (ptr, len) = ((packed as u64 >> 32) as usize, (packed as u64 & 0xffff_ffff) as usize);
    let data = st.mem.data(&st.store);
    decode_all(data.get(ptr..ptr.checked_add(len)?)?)
}

/// Look at ysc's limits; refill the fuel for one more slice.
fn next_slice(store: &mut Store<StoreLimits>) -> R<()> {
    ysc::eval::look_now();
    ysc::eval::spend()?;
    store.set_fuel(FUEL_PER_SLICE).map_err(|e| ysc::eval::Flow::throw(Value::str(&e.to_string()))).ok();
    Ok(())
}

impl WasmGuest {
    fn trap(&self, e: wasmi::Error) -> ysc::eval::Flow {
        match err::<()>(format!("{}: {e}", self.plugin)) {
            Err(f) => f,
            Ok(()) => unreachable!(),
        }
    }

    fn call_direct(&self, st: &mut State, f: &Func, params: &[ValType], result: ValType, args: &[Value]) -> R<Value> {
        if args.len() != params.len() {
            return err(format!("{}: wants {} arguments, got {}", self.plugin, params.len(), args.len()));
        }
        let mut wargs = Vec::with_capacity(args.len());
        for (a, t) in args.iter().zip(params) {
            let n = match a {
                Value::Int(i) => *i as f64,
                Value::Float(f) => *f,
                other => return err(format!("{}: wants a number, got a {}", self.plugin, other.type_name())),
            };
            wargs.push(match t {
                ValType::I32 => WVal::I32(n as i32),
                ValType::I64 => WVal::I64(n as i64),
                ValType::F32 => WVal::F32((n as f32).into()),
                _ => WVal::F64(n.into()),
            });
        }
        let mut out = [WVal::default_for_ty(result)];
        st.store.set_fuel(FUEL_PER_SLICE).ok();
        let mut call = f.call_resumable(&mut st.store, &wargs, &mut out).map_err(|e| self.trap(e))?;
        loop {
            match call {
                wasmi::ResumableCall::Finished => break,
                wasmi::ResumableCall::OutOfFuel(more) => {
                    next_slice(&mut st.store)?;
                    call = more.resume(&mut st.store, &mut out).map_err(|e| self.trap(e))?;
                }
                wasmi::ResumableCall::HostTrap(t) => return err(format!("{}: {}", self.plugin, t.host_error())),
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
        st.store.set_fuel(FUEL_PER_SLICE).ok();
        let ptr = st.alloc.call(&mut st.store, buf.len() as i32).map_err(|e| self.trap(e))?;
        st.mem.write(&mut st.store, ptr as usize, &buf).map_err(|e| err::<()>(format!("{}: {e}", self.plugin)).unwrap_err())?;
        let f = st.call.clone().expect("checked at load");
        let mut call = f.call_resumable(&mut st.store, (index, ptr, buf.len() as i32)).map_err(|e| self.trap(e))?;
        let packed = loop {
            match call {
                TypedResumableCall::Finished(p) => break p,
                TypedResumableCall::OutOfFuel(more) => {
                    next_slice(&mut st.store)?;
                    call = more.resume(&mut st.store).map_err(|e| self.trap(e))?;
                }
                TypedResumableCall::HostTrap(t) => return err(format!("{}: {}", self.plugin, t.host_error())),
            }
        };
        match read_val(st, packed) {
            Some(Val::Map(kv)) if kv.len() == 1 && matches!(&kv[0].0, Val::Str(s) if s == "error") => {
                err(format!("{}: {:?}", self.plugin, kv[0].1))
            }
            Some(v) => Ok(gay_guest::from_val(v)),
            None => err(format!("{}: gave back bytes that aren't a value", self.plugin)),
        }
    }
}

impl Guest for WasmGuest {
    fn call(&self, index: usize, args: &[Value]) -> R<Value> {
        let mut st = self.st.borrow_mut();
        match &self.ways[index] {
            Way::Direct(f, p, r) => self.call_direct(&mut st, f, p, *r, args),
            Way::Bytes(i) => self.call_bytes(&mut st, *i, args),
        }
    }
}

/// Load `wasm` as plugin `plugin` and define `<plugin>-<export>` in `rt`.
pub fn install(rt: &mut ysc::Runtime, engine: &Engine, plugin: &str, wasm: &[u8], exports: &[&str], replace: Option<usize>) -> Result<usize, String> {
    let g = load(engine, plugin, wasm, exports)?;
    let ex: Vec<Export> = exports
        .iter()
        .map(|e| Export { name: format!("{plugin}-{e}"), args: String::new(), min_args: 0, doc: String::new() })
        .collect();
    Ok(gay_guest::install(rt, &ex, Rc::new(g), replace))
}
