//! The app's own `kind: wasm` plugins on wasmtime, which compiles a module
//! to machine code: about ten times as fast as wasmi, which games use and
//! which a plugin under app.yaml `same-as-game:` uses here too.
//!
//! The protocol is gay-wasm's (its first lines say what a module gives), and
//! so are the limits: nothing to import, [`gay_wasm::MAX_MEMORY`] of memory,
//! and ysc's time limit, which holds while a module runs. A thread moves the
//! engine's epoch on every [`TICK`] while a call runs; compiled code sees that at its
//! next loop or call and asks ysc whether to go on.
//!
//! Integers and floats come out as on wasmi, bit for bit. What a NaN is made
//! of may differ, so a NaN handed back is made the usual one.

use gay_guest_abi::{decode_all, decode_answer, encode, Val};
use gay_server_core::isolate::App;
use gay_server_core::plugins::{Plugin, Runtime};
use gay_wasm::{MAX_MEMORY, MAX_TABLE_ELEMENTS};
use gay_ys::eval::{err, R};
use gay_ys::value::Value;
use gay_ys_host::Guest;
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};
use wasmtime::{
    Config, Engine, Func, Instance, Memory, Module, Store, StoreLimits, StoreLimitsBuilder, TypedFunc, UpdateDeadline, Val as WVal, ValType,
};

/// How often a running module looks at ysc's limits.
const TICK: Duration = Duration::from_millis(5);
/// How long a module's start (its `start` function, `gay_exports`) may take.
const START: Duration = Duration::from_secs(2);

/// Read the app in `dir`, its plugins compiled.
pub fn read_app(dir: &Path) -> Result<App, String> {
    let mut app = App::read(dir)?;
    for p in &mut app.plugins {
        if !app.config.same_as_game.contains(&p.name) {
            p.runtime = Some(compiled(p)?);
        }
    }
    Ok(app)
}

/// The engine every module is compiled for, and the thread that moves its
/// epoch on.
struct Host {
    engine: Engine,
    clock: std::thread::Thread,
    /// Calls into modules now, on all threads.
    calls: Arc<AtomicUsize>,
}

fn host() -> Result<&'static Host, String> {
    static HOST: OnceLock<Result<Host, String>> = OnceLock::new();
    let make = || {
        let mut c = Config::new();
        c.epoch_interruption(true);
        // Its answers may differ from one CPU to the next.
        c.wasm_relaxed_simd(false);
        let engine = Engine::new(&c).map_err(|e| format!("wasmtime: {e:#}"))?;
        let calls = Arc::new(AtomicUsize::new(0));
        let (e, n) = (engine.clone(), calls.clone());
        let clock = std::thread::Builder::new()
            .name("wasm-clock".into())
            .spawn(move || loop {
                if n.load(Ordering::SeqCst) == 0 {
                    std::thread::park();
                } else {
                    std::thread::sleep(TICK);
                    e.increment_epoch();
                }
            })
            .map_err(|e| format!("the wasm clock's thread: {e}"))?;
        Ok(Host { engine, clock: clock.thread().clone(), calls })
    };
    HOST.get_or_init(make).as_ref().map_err(Clone::clone)
}

/// A call into a module: the clock runs while there is one.
struct Running(&'static Host);

impl Running {
    fn start(h: &'static Host) -> Running {
        if h.calls.fetch_add(1, Ordering::SeqCst) == 0 {
            h.clock.unpark();
        }
        Running(h)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.0.calls.fetch_sub(1, Ordering::SeqCst);
    }
}

struct Compiled {
    plugin: String,
    module: Module,
    host: &'static Host,
}

/// `p`'s module, compiled. A module still in use somewhere (a reload that
/// changed other files) isn't compiled again.
fn compiled(p: &Plugin) -> Result<Arc<dyn Runtime>, String> {
    type Key = (String, [u8; 32]);
    static MADE: Mutex<Option<HashMap<Key, Weak<Compiled>>>> = Mutex::new(None);
    let host = host()?;
    let key = (p.name.clone(), Sha256::digest(&p.wasm).into());
    let mut made = MADE.lock().unwrap_or_else(|e| e.into_inner());
    let made = made.get_or_insert_default();
    if let Some(c) = made.get(&key).and_then(Weak::upgrade) {
        return Ok(c);
    }
    let module = Module::from_binary(&host.engine, &p.wasm).map_err(|e| format!("{}.wasm: {e:#}", p.name))?;
    if let Some(i) = module.imports().next() {
        return Err(format!("{}.wasm imports {}::{}, but a plugin may import nothing", p.name, i.module(), i.name()));
    }
    let c = Arc::new(Compiled { plugin: p.name.clone(), module, host });
    made.retain(|_, w| w.strong_count() > 0);
    made.insert(key, Arc::downgrade(&c));
    Ok(c)
}

/// How YS reaches one function (as in gay-wasm).
enum Way {
    Direct(Func, Vec<ValType>, ValType),
    Bytes(i32),
}

struct Limits {
    memory: StoreLimits,
    /// While the module starts: when it has to be done. Then ysc's limits hold.
    start_by: Option<Instant>,
}

struct State {
    store: Store<Limits>,
    mem: Memory,
    alloc: Option<TypedFunc<i32, i32>>,
    call: Option<TypedFunc<(i32, i32, i32), i64>>,
}

struct WasmGuest {
    st: RefCell<State>,
    ways: Vec<Way>,
    plugin: String,
    host: &'static Host,
}

fn is_number(t: &ValType) -> bool {
    matches!(t, ValType::I32 | ValType::I64 | ValType::F32 | ValType::F64)
}

impl Runtime for Compiled {
    fn instance(&self, functions: &[&str]) -> Result<Rc<dyn Guest>, String> {
        let file = format!("{}.wasm", self.plugin);
        let e = |x: wasmtime::Error| match x.downcast_ref::<wasmtime::Trap>() {
            Some(wasmtime::Trap::Interrupt) => format!("{file}: its start took more than {} s", START.as_secs()),
            _ => format!("{file}: {x:#}"),
        };
        let memory = StoreLimitsBuilder::new().memory_size(MAX_MEMORY).memories(1).table_elements(MAX_TABLE_ELEMENTS).tables(16).instances(1).build();
        let mut store = Store::new(&self.host.engine, Limits { memory, start_by: Some(Instant::now() + START) });
        store.limiter(|l| &mut l.memory);
        store.set_epoch_deadline(1);
        store.epoch_deadline_callback(|s| {
            let go_on = match s.data().start_by {
                Some(t) => Instant::now() < t,
                None => {
                    gay_ys::eval::look_now();
                    gay_ys::eval::spend().is_ok()
                }
            };
            Ok(if go_on { UpdateDeadline::Continue(1) } else { UpdateDeadline::Interrupt })
        });
        let running = Running::start(self.host);
        let inst = Instance::new(&mut store, &self.module, &[]).map_err(e)?;
        let mem = inst.get_memory(&mut store, "memory").ok_or(format!("{file} exports no memory"))?;
        let alloc = inst.get_typed_func::<i32, i32>(&mut store, "gay_alloc").ok();
        let call = inst.get_typed_func::<(i32, i32, i32), i64>(&mut store, "gay_call").ok();
        let mut st = State { store, mem, alloc, call };
        // The names gay_call answers, by index.
        let names: Vec<String> = match inst.get_typed_func::<(), i64>(&mut st.store, "gay_exports") {
            Err(_) => Vec::new(),
            Ok(f) => {
                let packed = f.call(&mut st.store, ()).map_err(e)?;
                match read(&st, packed).and_then(decode_all) {
                    Some(Val::Vec(xs)) => xs.into_iter().filter_map(|x| if let Val::Str(s) = x { Some(s) } else { None }).collect(),
                    _ => return Err(format!("{file}: gay_exports gave no list of names")),
                }
            }
        };
        drop(running);
        let mut ways = Vec::new();
        for name in functions {
            let direct = inst.get_func(&mut st.store, name).and_then(|f| {
                let ty = f.ty(&st.store);
                let params: Vec<ValType> = ty.params().collect();
                let results: Vec<ValType> = ty.results().collect();
                match results.as_slice() {
                    [r] if is_number(r) && params.iter().all(is_number) => Some(Way::Direct(f, params, r.clone())),
                    _ => None,
                }
            });
            ways.push(match (direct, names.iter().position(|n| n == name)) {
                (Some(d), _) => d,
                (None, Some(_)) if st.call.is_none() || st.alloc.is_none() => {
                    return Err(format!("{file} lists {name} in gay_exports but has no gay_call and gay_alloc"));
                }
                (None, Some(i)) => Way::Bytes(i as i32),
                (None, None) => return Err(format!("{file} has no function {name} of numbers, and gay_exports doesn't list it")),
            });
        }
        st.store.data_mut().start_by = None;
        Ok(Rc::new(WasmGuest { st: RefCell::new(st), ways, plugin: self.plugin.clone(), host: self.host }))
    }
}

/// The bytes at `ptr << 32 | len` in the module's memory.
fn read(st: &State, packed: i64) -> Option<&[u8]> {
    let (ptr, len) = ((packed as u64 >> 32) as usize, (packed as u64 & 0xffff_ffff) as usize);
    st.mem.data(&st.store).get(ptr..ptr.checked_add(len)?)
}

fn one_nan(x: f64) -> f64 {
    if x.is_nan() { f64::NAN } else { x }
}

impl WasmGuest {
    fn fail<T>(&self, what: impl std::fmt::Display) -> R<T> {
        err(format!("plugin {}: {what}", self.plugin))
    }

    /// A call's result; a call that ysc's limits stopped is ysc's error.
    fn done<T>(&self, r: wasmtime::Result<T>) -> R<T> {
        match r {
            Ok(x) => Ok(x),
            Err(e) => match e.downcast_ref::<wasmtime::Trap>() {
                Some(wasmtime::Trap::Interrupt) => {
                    gay_ys::eval::look_now();
                    gay_ys::eval::spend()?;
                    self.fail("stopped")
                }
                Some(t) => self.fail(t),
                None => self.fail(format_args!("{e:#}")),
            },
        }
    }

    fn call_direct(&self, st: &mut State, f: &Func, params: &[ValType], result: &ValType, args: &[Value]) -> R<Value> {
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
                (ValType::F32, Value::Int(i)) => WVal::F32((*i as f32).to_bits()),
                (ValType::F32, Value::Float(x)) => WVal::F32((*x as f32).to_bits()),
                (ValType::F64, Value::Int(i)) => WVal::F64((*i as f64).to_bits()),
                (ValType::F64, Value::Float(x)) => WVal::F64(x.to_bits()),
                (ValType::I32 | ValType::I64, other) => return self.fail(format_args!("wants an int, got a {}", other.type_name())),
                (_, other) => return self.fail(format_args!("wants a number, got a {}", other.type_name())),
            });
        }
        let mut out = [match result {
            ValType::I32 => WVal::I32(0),
            ValType::I64 => WVal::I64(0),
            ValType::F32 => WVal::F32(0),
            _ => WVal::F64(0),
        }];
        self.done(f.call(&mut st.store, &wargs, &mut out))?;
        Ok(match out[0] {
            WVal::I32(i) => Value::Int(i64::from(i)),
            WVal::I64(i) => Value::Int(i),
            WVal::F32(b) => Value::Float(one_nan(f64::from(f32::from_bits(b)))),
            WVal::F64(b) => Value::Float(one_nan(f64::from_bits(b))),
            _ => Value::Nil,
        })
    }

    fn call_bytes(&self, st: &mut State, index: i32, args: &[Value]) -> R<Value> {
        let vals = Val::Vec(args.iter().map(gay_guest::to_val).collect::<R<_>>()?);
        let mut buf = Vec::new();
        encode(&vals, &mut buf);
        let Ok(len) = i32::try_from(buf.len()) else { return self.fail("arguments too big") };
        let (Some(alloc), Some(f)) = (st.alloc.clone(), st.call.clone()) else { return self.fail("has no gay_call and gay_alloc") };
        let ptr = self.done(alloc.call(&mut st.store, len))?;
        if st.mem.write(&mut st.store, ptr as u32 as usize, &buf).is_err() {
            return self.fail("gay_alloc gave memory it doesn't have");
        }
        let packed = self.done(f.call(&mut st.store, (index, ptr, len)))?;
        match read(st, packed).and_then(decode_answer) {
            Some(Ok(v)) => Ok(gay_guest::from_val(v)),
            Some(Err(msg)) => self.fail(msg),
            None => self.fail("gave back bytes that aren't an answer"),
        }
    }
}

impl Guest for WasmGuest {
    fn call(&self, index: usize, args: &[Value]) -> R<Value> {
        let _running = Running::start(self.host);
        let mut st = self.st.borrow_mut();
        // The epoch may have moved on since the last call.
        st.store.set_epoch_deadline(1);
        match &self.ways[index] {
            Way::Direct(f, p, r) => self.call_direct(&mut st, f, p, r, args),
            Way::Bytes(i) => self.call_bytes(&mut st, *i, args),
        }
    }
}
