//! The compiler (eval/compiler.rs): Clojure forms -> macroexpanded, scope-resolved expression
//! trees with numbered slots, run by a small evaluator. The same code runs
//! natively and as wasm in the browser.

mod compiler;

pub(crate) use compiler::items;
pub use compiler::{CR, Compiler, flow_msg, gensym_pub, list_of};
pub use crate::limits::*;
use crate::value::{List, Map, Value, Var};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

pub enum Flow {
    Recur,
    Throw(Box<Thrown>),
}
pub type R<T> = Result<T, Flow>;

/// A thrown value and where it went: the call sites it passed through,
/// innermost first (indexes into the runtime's position table, see `Pos`).
pub struct Thrown {
    pub value: Value,
    pub trace: Vec<Frame>,
    /// Frames left out of `trace` (deep recursion).
    pub dropped: usize,
}

pub struct Frame {
    pub pos: u32,
    pub callee: Rc<str>,
}

/// The most frames an error keeps.
const MAX_FRAMES: usize = 24;

impl Flow {
    pub fn throw(value: Value) -> Flow {
        Flow::Throw(Box::new(Thrown {
            value,
            trace: Vec::new(),
            dropped: 0,
        }))
    }
    /// Add the call site an error passed on its way out.
    pub(crate) fn at(mut self, pos: u32, callee: &Rc<str>) -> Flow {
        if let Flow::Throw(t) = &mut self {
            if t.trace.len() < MAX_FRAMES {
                t.trace.push(Frame {
                    pos,
                    callee: callee.clone(),
                });
            } else {
                t.dropped += 1;
            }
        }
        self
    }
}

pub fn err<T>(msg: impl Into<String>) -> R<T> {
    Err(Flow::throw(ex_info(&msg.into(), Value::Nil)))
}

/// A source position: file (an index into the runtime's file names), line
/// and column (1-based; 0 when unknown), and the function it is in.
#[derive(Clone)]
pub struct Pos {
    pub file: u32,
    pub line: u32,
    pub col: u32,
    pub func: Rc<str>,
}

/// Exceptions are maps with these two keys (ex-info's message and data).
pub fn ex_info(msg: &str, data: Value) -> Value {
    let mut m = Map::default();
    m.insert(Value::kw("__ex-message"), Value::str(msg));
    m.insert(Value::kw("__ex-data"), data);
    Value::map(m)
}

pub type NativeFn = fn(&[Value]) -> R<Value>;
pub type NativeFnMut = fn(&mut [Value]) -> R<Value>;

pub enum Function {
    /// A native and the fewest arguments it takes (fewer is an error, not
    /// an index panic: see `core::min_args`).
    Native(&'static str, NativeFn, u8),
    NativeMut(&'static str, NativeFnMut, u8),
    Closure(Closure),
    /// partial, comp, complement and friends.
    Bound(Value, Vec<Value>, BoundKind),
    /// A `defkernel`.
    Kernel(Box<crate::kernel::Kernel>),
}
#[derive(Clone, Copy)]
pub enum BoundKind {
    Partial,
    Comp,
    Complement,
    Constantly,
    Fnil,
    /// memoize: `bound[0]` is an atom holding {args-vector result}.
    Memo,
}
pub struct Closure {
    pub proto: Rc<FnProto>,
    pub captured: Vec<Value>,
}
impl Function {
    pub fn name(&self) -> String {
        match self {
            Function::Native(n, ..) | Function::NativeMut(n, ..) => n.to_string(),
            Function::Closure(c) => c.proto.name.to_string(),
            Function::Bound(..) => "fn".into(),
            Function::Kernel(k) => k.name().to_string(),
        }
    }
}

pub struct FnProto {
    pub name: Rc<str>,
    pub arities: Vec<Arity>,
    /// Where the fn is written (an index into the runtime's positions; 0
    /// when unknown), for the profiler and the debugger.
    pub pos: u32,
    /// The names of what it captures, in `Closure::captured` order (the
    /// debugger shows them with the locals).
    pub capture_names: Vec<Rc<str>>,
}
pub struct Arity {
    pub nfixed: usize,
    pub rest: bool,
    pub nslots: usize,
    pub self_slot: Option<u32>,
    /// What a call of this arity costs of the stack budget (see
    /// `STACK_BUDGET`): the deepest nesting of `body`'s expressions.
    pub cost: u32,
    pub body: Expr,
    /// The body compiled for the VM (`crate::vm`), on its first call there.
    pub code: std::cell::OnceCell<crate::vm::Code>,
    /// The same with the debugger's stops at each call (`crate::vm`), on its
    /// first call with the debugger on.
    pub debug_code: std::cell::OnceCell<crate::vm::Code>,
}

pub enum Capture {
    Local(u32),
    Up(u32),
}

pub enum Expr {
    Const(Value),
    Local(u32),
    MoveLocal(u32),
    Up(u32),
    Global(Rc<Var>, u32),
    If(Box<Expr>, Box<Expr>, Box<Expr>),
    Do(Vec<Expr>),
    Let(Vec<(u32, Expr)>, Box<Expr>),
    Loop(Vec<(u32, Expr)>, Box<Expr>),
    Recur(Vec<u32>, Vec<Expr>),
    MakeFn(Rc<FnProto>, Vec<Capture>),
    /// A call, with its position (an index into the runtime's positions).
    Call(Box<Expr>, Vec<Expr>, u32),
    CallGlobal(Rc<Var>, Vec<Expr>, u32),
    /// A two-argument call of one of core's own operators (`add+`, `<`,
    /// `get+` ...): numbers (or a small map and a field name) are handled
    /// in place, anything else calls the native as `CallGlobal` would.
    Prim(Prim, Rc<Var>, Vec<Expr>, u32),
    /// A call of core's own `hash-map` or `%` whose keys are distinct
    /// constants (`hash-map("x" x "y" y)`): the map is built from the pairs
    /// as they stand, without looking each key up first.
    MapOf(Rc<Var>, Vec<Expr>, u32),
    Def(Rc<Var>, Box<Expr>),
    DefOnce(Rc<Var>, Box<Expr>),
    Throw(Box<Expr>),
    Try(Box<Expr>, Option<(u32, Box<Expr>)>, Option<Box<Expr>>),
    VecLit(Vec<Expr>),
    MapLit(Vec<(Expr, Expr)>),
    SetLit(Vec<Expr>),
}

// ---------------------------------------------------------------- globals

/// One runtime instance's namespaces, its gensym counter and its log. Each
/// `Runtime` owns one, so the editor and every game it hosts are isolated
/// from each other.
///
/// There are two var tables, as in Clojure: `core` (clojure.core, ys.std,
/// clojure.string ... all the natives) and `main`, where the game's defs go.
/// A symbol resolves when its form is compiled: to main's var if main has
/// one (defined or declared), else to core's. So a game's `(def first ...)`
/// shadows `first` for code compiled after it, while the prelude, compiled
/// before, keeps clojure.core's. Compiled code holds its vars directly; the
/// tables are only consulted while compiling and by the few natives that
/// look names up (`resolve`, `intern`, `call` ...).
#[derive(Default)]
pub struct Env {
    core: RefCell<HashMap<Rc<str>, Rc<Var>>>,
    pub(crate) globals: RefCell<HashMap<Rc<str>, Rc<Var>>>,
    /// The plugins' `defn-` names (see `crate::private`).
    pub(crate) privates: RefCell<crate::private::Privates>,
    /// True while the natives are installed: defs go to `core`.
    pub installing: Cell<bool>,
    gensym: Cell<u64>,
    /// Goes up with each definition, so a kernel knows when to look at the names it was made from.
    defs: Cell<u64>,
    /// The natives' work as kernels write it out (`crate::kernel`).
    pub(crate) recipes: RefCell<HashMap<Box<str>, Value>>,
    pub log: RefCell<Vec<String>>,
    pub namespaces: RefCell<Vec<String>>,
    /// Namespace aliases (`alias`): `System/exit` resolves as
    /// `gay.system/exit` once the prelude aliases System to gay.system.
    pub aliases: RefCell<HashMap<String, String>>,
    /// File names, for `Pos::file`.
    pub files: RefCell<Vec<Rc<str>>>,
    /// Call positions; index 0 means unknown.
    pub positions: RefCell<Vec<Pos>>,
    /// Where each position is in `positions`, so code compiled again and
    /// again (the engine's small per-call programs) reuses its entries
    /// instead of adding new ones on every load.
    pub position_ids: RefCell<HashMap<PosKey, u32>>,
    /// The profiler, while it is on (see `crate::profile`).
    pub profile: RefCell<Option<crate::profile::Profiler>>,
    /// The debugger, while it is on (see `crate::debug`).
    pub debug: RefCell<Option<crate::debug::Debugger>>,
    /// The locals in scope at each call position (name, frame slot),
    /// innermost last, for the debugger.
    pub pos_locals: RefCell<HashMap<u32, PosLocals>>,
    /// The lines with a call expression in each file (by `Pos::file`), as
    /// the latest load of that file compiled them: the lines the debugger
    /// can stop on.
    pub call_lines: RefCell<HashMap<u32, BTreeSet<u32>>>,
    /// `call_lines` of the load now compiling, while one is.
    pub call_lines_load: RefCell<Option<HashMap<u32, BTreeSet<u32>>>>,
}

/// The locals in scope at a call position: (name, frame slot), innermost last.
pub type PosLocals = Rc<[(Rc<str>, u32)]>;

/// A call position's key in `Env::position_ids`: file, line, column and function.
pub type PosKey = (u32, u32, u32, Rc<str>);

impl Env {
    /// Does code in this runtime call the hooks (profiler) on each call?
    pub fn hooked(&self) -> bool {
        self.profile.borrow().is_some() || self.debugging()
    }

    /// Is the debugger on?
    pub fn debugging(&self) -> bool {
        self.debug.borrow().is_some()
    }

    /// Unbind every var, which frees the functions (closures refer to vars
    /// and vars to closures, so a dropped runtime would otherwise leak).
    pub fn clear(&self) {
        let mut vars: Vec<Rc<Var>> = self.globals.borrow_mut().drain().map(|(_, v)| v).collect();
        vars.extend(self.core.borrow_mut().drain().map(|(_, v)| v));
        vars.extend(self.privates.take().vars().cloned());
        self.recipes.take();
        for v in vars {
            let old = std::mem::replace(&mut *v.value.borrow_mut(), Value::Nil);
            v.bound.set(false);
            drop(old);
        }
    }
}

thread_local! {
    /// The runtimes being run, innermost last (a host can call into a hosted
    /// game's runtime from inside its own call).
    static ENVS: RefCell<Vec<Rc<Env>>> = const { RefCell::new(Vec::new()) };
}

/// The runtime instance the current code runs in.
pub fn env() -> Rc<Env> {
    ENVS.with(|s| s.borrow().last().cloned())
        .expect("ysc: no runtime entered (use Runtime methods)")
}

/// Makes `e` the current runtime until the guard drops.
pub fn enter(e: &Rc<Env>) -> EnvGuard {
    ENVS.with(|s| s.borrow_mut().push(e.clone()));
    HOOKS.with(|h| h.set(e.hooked()));
    DEBUG.with(|h| h.set(e.debugging()));
    EnvGuard(())
}

pub struct EnvGuard(());
impl Drop for EnvGuard {
    fn drop(&mut self) {
        ENVS.with(|s| {
            let mut s = s.borrow_mut();
            s.pop();
            HOOKS.with(|h| h.set(s.last().is_some_and(|e| e.hooked())));
            DEBUG.with(|h| h.set(s.last().is_some_and(|e| e.debugging())));
        });
    }
}

/// Look again at whether the current runtime is hooked (after the
/// profiler was turned on or off inside it).
pub fn rehook() {
    ENVS.with(|s| {
        let s = s.borrow();
        HOOKS.with(|h| h.set(s.last().is_some_and(|e| e.hooked())));
        DEBUG.with(|h| h.set(s.last().is_some_and(|e| e.debugging())));
    });
}

thread_local! {
    /// The current runtime is hooked (`Env::hooked`): calls tell the
    /// profiler. One flag check per call is all the hooks cost when off.
    static HOOKS: Cell<bool> = const { Cell::new(false) };
    /// The current runtime's debugger is on: each call expression tells it
    /// where the code is (`crate::debug`).
    static DEBUG: Cell<bool> = const { Cell::new(false) };
    /// The position of the call being made, for the debugger's call stack.
    static CALL_POS: Cell<u32> = const { Cell::new(0) };
    static PROFILE_CLOCK: Cell<Option<fn() -> f64>> = const { Cell::new(None) };
}

/// The clock the profiler reads, in ms, finer than the time limit's
/// (`set_clock`) where that matters: the browser's `performance.now`.
/// Without one the profiler uses the time limit's clock.
pub fn set_profile_clock(clock: fn() -> f64) {
    PROFILE_CLOCK.with(|c| c.set(Some(clock)));
}

pub(crate) fn profile_now() -> f64 {
    match PROFILE_CLOCK.with(|c| c.get()) {
        Some(clock) => clock(),
        None => clock_ms().unwrap_or(0.0),
    }
}

/// Tells the hooks a closure call ended, however it ended.
pub(crate) struct HookGuard(bool);
impl Drop for HookGuard {
    fn drop(&mut self) {
        if self.0 {
            hook_exit();
        }
    }
}

impl HookGuard {
    /// The call returns `r`: the debugger records what it returned.
    #[inline]
    pub(crate) fn ret(&self, r: R<Value>) -> R<Value> {
        if self.0
            && let Ok(v) = &r
        {
            hook_return(v);
        }
        r
    }
}

#[inline]
pub(crate) fn hook_enter(proto: &Rc<FnProto>, args: &[Value]) -> HookGuard {
    if !HOOKS.with(|h| h.get()) {
        return HookGuard(false);
    }
    hook_enter_slow(proto, args);
    HookGuard(true)
}

#[cold]
#[inline(never)]
fn hook_enter_slow(proto: &Rc<FnProto>, args: &[Value]) {
    let e = env();
    if let Some(p) = e.profile.borrow_mut().as_mut() {
        p.enter(proto, profile_now());
    }
    if let Some(d) = e.debug.borrow_mut().as_mut() {
        d.enter(proto, args, CALL_POS.with(|c| c.get()));
    }
}

#[cold]
#[inline(never)]
fn hook_return(v: &Value) {
    let e = env();
    if let Some(d) = e.debug.borrow_mut().as_mut() {
        d.returned(v);
    }
}

#[cold]
#[inline(never)]
fn hook_exit() {
    let e = env();
    if let Some(p) = e.profile.borrow_mut().as_mut() {
        p.exit(profile_now());
    }
    if let Some(d) = e.debug.borrow_mut().as_mut() {
        d.exit();
    }
}

/// The call at `pos` is being made (its arguments ran, and may have made
/// calls of their own), for the debugger's call stack.
#[inline]
pub(crate) fn debug_call_pos(debugging: bool, pos: u32) {
    if debugging {
        CALL_POS.with(|c| c.set(pos));
    }
}

/// A call expression at `pos` is about to run, in a frame with these
/// locals and captures: the debugger may record a stop here.
/// Answers whether the debugger is on (for `debug_call_pos`), so a call
/// expression reads the flag once.
#[inline]
pub(crate) fn debug_here(pos: u32, frame: &[Value], up: &[Value]) -> bool {
    let on = DEBUG.with(|d| d.get());
    if on {
        debug_here_slow(pos, frame, up);
    }
    on
}

#[cold]
#[inline(never)]
fn debug_here_slow(pos: u32, frame: &[Value], up: &[Value]) {
    CALL_POS.with(|c| c.set(pos));
    let e = env();
    let locals = e.pos_locals.borrow().get(&pos).cloned();
    let positions = e.positions.borrow();
    let files = e.files.borrow();
    if let Some(d) = e.debug.borrow_mut().as_mut() {
        d.at(pos, &positions, &files, locals.as_deref(), frame, up);
    }
}

const CORE_PREFIXES: [&str; 6] = [
    "clojure.core/",
    "ys.v0.std/",
    "ys.std/",
    "ys.v0.dwim/",
    "ys.dwim/",
    "ys.v0/",
];

#[derive(Clone, Copy, PartialEq)]
enum Scope {
    Core,
    Main,
    Any,
}

fn split_name(name: &str) -> (Scope, &str) {
    for p in CORE_PREFIXES {
        if let Some(r) = name.strip_prefix(p) {
            return (Scope::Core, r);
        }
    }
    match name.strip_prefix("main/") {
        Some(r) => (Scope::Main, r),
        None => (Scope::Any, name),
    }
}

/// The name without a clojure.core/, ys.std/ ... or main/ prefix.
pub fn canonical_name(name: &str) -> &str {
    split_name(name).1
}

fn get_or_create(table: &RefCell<HashMap<Rc<str>, Rc<Var>>>, name: &str) -> Rc<Var> {
    let mut g = table.borrow_mut();
    if let Some(v) = g.get(name) {
        return v.clone();
    }
    let v = Rc::new(Var {
        name: Rc::from(name),
        value: RefCell::new(Value::Nil),
        bound: Cell::new(false),
        is_macro: Cell::new(false),
    });
    g.insert(v.name.clone(), v.clone());
    v
}

/// The var a `def` (or `declare`, `intern`) of `name` sets: main's, made if
/// needed (core's while the natives are installed).
pub fn var(name: &str) -> Rc<Var> {
    let (scope, n) = split_name(name);
    let e = env();
    if e.installing.get() || scope == Scope::Core {
        get_or_create(&e.core, n)
    } else {
        get_or_create(&e.globals, n)
    }
}

/// The var a symbol in code refers to (see `Env`). An unknown name gets an
/// unbound var in main, which a later def binds.
pub fn resolve_var(name: &str) -> Rc<Var> {
    let name = &*dealias(name);
    let (scope, n) = split_name(name);
    let e = env();
    match scope {
        Scope::Core => get_or_create(&e.core, n),
        Scope::Main => get_or_create(&e.globals, n),
        Scope::Any => {
            if !e.installing.get()
                && let Some(v) = e.globals.borrow().get(n)
            {
                return v.clone();
            }
            if let Some(v) = e.core.borrow().get(n) {
                return v.clone();
            }
            get_or_create(&e.globals, n)
        }
    }
}

/// `ns/name` with an aliased `ns` replaced by the namespace it stands for.
fn dealias(name: &str) -> std::borrow::Cow<'_, str> {
    if let Some((ns, rest)) = name.split_once('/')
        && !ns.is_empty()
        && !rest.is_empty()
        && let Some(target) = env().aliases.borrow().get(ns)
    {
        return format!("{target}/{rest}").into();
    }
    name.into()
}

/// True when main has its own var for `name` (a def or declare that
/// shadows clojure.core's).
pub fn in_main(name: &str) -> bool {
    let (scope, n) = split_name(name);
    scope != Scope::Core && env().globals.borrow().contains_key(n)
}

/// The names code referred to that nothing defined (yet): for finding
/// natives the runtime lacks.
pub fn unbound_names() -> Vec<String> {
    let mut v: Vec<String> = env()
        .globals
        .borrow()
        .values()
        .filter(|v| !v.bound.get())
        .map(|v| v.name.to_string())
        .collect();
    v.sort();
    v
}

/// Unbind the named vars in `main` so removed definitions no longer linger.
pub fn unbind_vars(names: &[&str]) {
    let e = env();
    let globals = e.globals.borrow();
    for name in names {
        let (_, n) = split_name(name);
        if let Some(v) = globals.get(n) {
            set(v, Value::Nil);
            v.bound.set(false);
            v.is_macro.set(false);
        }
    }
}

/// The bound names in clojure.core (with ys::std and the other core
/// namespaces), sorted.
pub fn core_names() -> Vec<String> {
    let mut v: Vec<String> =
        env().core.borrow().values().filter(|v| v.bound.get()).map(|v| v.name.to_string()).collect();
    v.sort();
    v
}

/// A bound var by name, as `resolve` finds it at run time.
pub fn find_var(name: &str) -> Option<Rc<Var>> {
    let name = &*dealias(name);
    let (scope, n) = split_name(name);
    let e = env();
    let main = || e.globals.borrow().get(n).cloned().filter(|v| v.bound.get());
    let core = || e.core.borrow().get(n).cloned().filter(|v| v.bound.get());
    match scope {
        Scope::Core => core(),
        Scope::Main => main(),
        Scope::Any => main().or_else(core),
    }
}

pub fn def(name: &str, v: Value) {
    let var = var(name);
    set(&var, v);
    var.bound.set(true);
}

/// Give a var a new value.
pub(crate) fn set(var: &Var, v: Value) {
    let e = env();
    e.defs.set(e.defs.get() + 1);
    let old = std::mem::replace(&mut *var.value.borrow_mut(), v);
    drop(old);
}

/// How many definitions were made so far.
pub(crate) fn defs() -> u64 {
    env().defs.get()
}

/// One of core's own functions, whatever the program calls by that name.
pub(crate) fn core_fn(name: &str) -> R<Value> {
    let v = env().core.borrow().get(name).cloned();
    v.map_or_else(|| err(format!("no {name}")), |v| Ok(v.value.borrow().clone()))
}

pub fn def_native(name: &'static str, f: NativeFn) {
    def(name, Value::Fn(Rc::new(Function::Native(name, f, crate::core::min_args(name)))));
}

pub fn def_native_mut(name: &'static str, f: NativeFnMut) {
    def(name, Value::Fn(Rc::new(Function::NativeMut(name, f, crate::core::min_args(name)))));
}

#[cold]
fn too_few_args<T>(name: &str, n: usize) -> R<T> {
    err(format!("wrong number of args ({n}) passed to {name}"))
}

fn gensym(base: &str) -> Value {
    let e = env();
    let n = e.gensym.get() + 1;
    e.gensym.set(n);
    Value::sym(&format!("{base}__{n}"))
}

// ---------------------------------------------------------------- calling

pub fn call(f: &Value, args: &[Value]) -> R<Value> {
    match f {
        Value::Fn(func) => match &**func {
            Function::Native(name, nf, min) => {
                if args.len() < *min as usize {
                    return too_few_args(name, args.len());
                }
                nf(args)
            }
            Function::NativeMut(name, nf, min) => {
                if args.len() < *min as usize {
                    return too_few_args(name, args.len());
                }
                let mut owned: smallvec::SmallVec<[Value; 8]> = args.iter().cloned().collect();
                nf(&mut owned)
            }
            Function::Closure(c) => call_closure(c, func, args),
            Function::Bound(..) => {
                let mut owned: smallvec::SmallVec<[Value; 8]> = args.iter().cloned().collect();
                call_mut(f, &mut owned)
            }
            Function::Kernel(k) => k.call(args),
        },
        Value::Kw(_) | Value::Sym(_) => {
            let m = args.first().cloned().unwrap_or(Value::Nil);
            let d = args.get(1).cloned().unwrap_or(Value::Nil);
            Ok(crate::core::get3(&m, f, d))
        }
        Value::Map(_) | Value::Set(_) => {
            let k = args.first().cloned().unwrap_or(Value::Nil);
            let d = args.get(1).cloned().unwrap_or(Value::Nil);
            Ok(crate::core::get3(f, &k, d))
        }
        Value::Vec(v) => match args.first() {
            Some(Value::Int(i)) if *i >= 0 && (*i as usize) < v.len() => Ok(v[*i as usize].clone()),
            _ => err("vector index out of range"),
        },
        Value::Var(v) => {
            let f = v.value.borrow().clone();
            call(&f, args)
        }
        Value::Nil => err("can't call nil (expected a function)"),
        other => err(format!(
            "can't call a {} ({}) — expected a function",
            other.type_name(),
            crate::value::pr_str(other)
        )),
    }
}

pub fn call_mut(f: &Value, args: &mut [Value]) -> R<Value> {
    match f {
        Value::Fn(func) => match &**func {
            Function::Native(name, nf, min) => {
                if args.len() < *min as usize {
                    return too_few_args(name, args.len());
                }
                nf(args)
            }
            Function::NativeMut(name, nf, min) => {
                if args.len() < *min as usize {
                    return too_few_args(name, args.len());
                }
                nf(args)
            }
            Function::Closure(c) => call_closure_mut(c, func, args),
            Function::Bound(inner, bound, kind) => call_bound_mut(inner, bound, *kind, args),
            Function::Kernel(k) => k.call(args),
        },
        Value::Var(v) => {
            let f = v.value.borrow().clone();
            call_mut(&f, args)
        }
        _ => call(f, args),
    }
}

#[inline(never)]
fn call_bound_mut(
    inner: &Value,
    bound: &[Value],
    kind: BoundKind,
    args: &mut [Value],
) -> R<Value> {
    match kind {
        BoundKind::Partial => {
            let mut all = Vec::with_capacity(bound.len() + args.len());
            all.extend(bound.iter().cloned());
            all.extend(args.iter_mut().map(|x| std::mem::replace(x, Value::Nil)));
            call_mut(inner, &mut all)
        }
        BoundKind::Comp => {
            // bound holds the functions right to left after `inner`.
            let mut v = if bound.is_empty() {
                call_mut(inner, args)?
            } else {
                call_mut(&bound[bound.len() - 1], args)?
            };
            if !bound.is_empty() {
                for g in bound[..bound.len() - 1].iter().rev() {
                    v = call_mut(g, std::slice::from_mut(&mut v))?;
                }
                v = call_mut(inner, std::slice::from_mut(&mut v))?;
            }
            Ok(v)
        }
        BoundKind::Complement => Ok(Value::Bool(!call_mut(inner, args)?.truthy())),
        BoundKind::Constantly => Ok(inner.clone()),
        BoundKind::Fnil => {
            let mut a: Vec<Value> = args
                .iter_mut()
                .map(|x| std::mem::replace(x, Value::Nil))
                .collect();
            for (i, d) in bound.iter().enumerate() {
                if a.get(i).is_some_and(Value::is_nil) {
                    a[i] = d.clone();
                }
            }
            call_mut(inner, &mut a)
        }
        BoundKind::Memo => {
            let key = Value::vec(args.to_vec());
            let Value::Atom(cache) = &bound[0] else {
                return call_mut(inner, args);
            };
            if let Value::Map(m) = &*cache.borrow()
                && let Some(v) = m.get(&key)
            {
                return Ok(v.clone());
            }
            let v = call_mut(inner, args)?;
            let mut slot = cache.borrow_mut();
            if let Value::Map(m) = &mut *slot {
                Rc::make_mut(m).insert(key, v.clone());
            }
            Ok(v)
        }
    }
}

/// How deep calls may nest, in nested expression evaluations (each call
/// costs `CALL_COST` plus its body's nesting). Past it a call throws a
/// catchable "stack overflow" error instead of overflowing the native stack,
/// which would abort the desktop process or crash the browser tab. The
/// budget is the same on every target, so a game that goes too deep fails
/// the same way, at the same call, on desktop and in the browser. The
/// browser's native stack (about 1 MB in Chromium) is what bounds it: a
/// simple non-tail recursion gets about 1,500 calls deep.
pub const STACK_BUDGET: u32 = 7500;
/// How the error past [`STACK_BUDGET`] starts (`Error::kind` tells it by this).
pub const STACK_OVERFLOW: &str = "stack overflow: ";
/// The budget each call takes beyond its body's nesting (the frames of
/// `call`, `call_closure` and a native like `map` or `reduce` in between).
const CALL_COST: u32 = 2;

thread_local! {
    static DEPTH: Cell<u32> = const { Cell::new(0) };
}

/// Resets the stack budget when a call returns, however it returns.
pub(crate) struct DepthGuard(u32);
impl Drop for DepthGuard {
    fn drop(&mut self) {
        DEPTH.with(|d| d.set(self.0));
    }
}

/// Take `cost` of the stack budget for a call of `name` (the VM's calls).
#[inline]
pub(crate) fn depth_enter(cost: u32, name: &Rc<str>) -> R<DepthGuard> {
    let depth = DEPTH.with(|d| d.get());
    if depth + cost > STACK_BUDGET {
        return err(format!("{STACK_OVERFLOW}calls nested too deeply (in {name})"));
    }
    DEPTH.with(|d| d.set(depth + cost));
    Ok(DepthGuard(depth))
}

/// The deepest nesting of evaluations in `e` (how much native stack running
/// it can take, in eval frames).
fn nesting(e: &Expr) -> u32 {
    let max = |xs: &mut dyn Iterator<Item = &Expr>| xs.map(nesting).max().unwrap_or(0);
    1 + match e {
        Expr::Const(_)
        | Expr::Local(_)
        | Expr::MoveLocal(_)
        | Expr::Up(_)
        | Expr::Global(_, _)
        | Expr::MakeFn(..) => 0,
        Expr::If(c, t, f) => nesting(c).max(nesting(t)).max(nesting(f)),
        Expr::Do(es) | Expr::VecLit(es) | Expr::SetLit(es) => max(&mut es.iter()),
        Expr::Let(bs, body) | Expr::Loop(bs, body) => {
            max(&mut bs.iter().map(|(_, x)| x)).max(nesting(body))
        }
        Expr::Recur(_, args)
        | Expr::CallGlobal(_, args, _)
        | Expr::Prim(_, _, args, _)
        | Expr::MapOf(_, args, _) => max(&mut args.iter()),
        Expr::Call(f, args, _) => nesting(f).max(max(&mut args.iter())),
        Expr::Def(_, x) | Expr::DefOnce(_, x) | Expr::Throw(x) => nesting(x),
        Expr::Try(body, catch, finally) => nesting(body)
            .max(catch.as_ref().map_or(0, |(_, h)| nesting(h)))
            .max(finally.as_ref().map_or(0, |f| nesting(f))),
        Expr::MapLit(kvs) => max(&mut kvs.iter().flat_map(|(k, v)| [k, v])),
    }
}

fn call_closure(c: &Closure, me: &Rc<Function>, args: &[Value]) -> R<Value> {
    let n = args.len();
    let ar = c
        .proto
        .arities
        .iter()
        .find(|a| !a.rest && a.nfixed == n)
        .or_else(|| c.proto.arities.iter().find(|a| a.rest && n >= a.nfixed));
    let Some(ar) = ar else {
        return err(format!(
            "wrong number of args ({n}) passed to {}",
            c.proto.name
        ));
    };
    spend()?;
    let depth = DEPTH.with(|d| d.get());
    if depth + ar.cost > STACK_BUDGET {
        return err(format!(
            "{STACK_OVERFLOW}calls nested too deeply (in {})",
            c.proto.name
        ));
    }
    DEPTH.with(|d| d.set(depth + ar.cost));
    let _restore = DepthGuard(depth);
    let hook = hook_enter(&c.proto, args);
    hook.ret(invoke_cloned(c, me, ar, args))
}

/// `vm::invoke` on a copy of borrowed arguments (out of line, so the copy
/// isn't in every `call_closure` frame).
#[inline(never)]
fn invoke_cloned(c: &Closure, me: &Rc<Function>, ar: &Arity, args: &[Value]) -> R<Value> {
    let mut owned: smallvec::SmallVec<[Value; 8]> = args.iter().cloned().collect();
    crate::vm::invoke(c, me, ar, &mut owned)
}

fn call_closure_mut(c: &Closure, me: &Rc<Function>, args: &mut [Value]) -> R<Value> {
    let n = args.len();
    let ar = c
        .proto
        .arities
        .iter()
        .find(|a| !a.rest && a.nfixed == n)
        .or_else(|| c.proto.arities.iter().find(|a| a.rest && n >= a.nfixed));
    let Some(ar) = ar else {
        return err(format!(
            "wrong number of args ({n}) passed to {}",
            c.proto.name
        ));
    };
    spend()?;
    let depth = DEPTH.with(|d| d.get());
    if depth + ar.cost > STACK_BUDGET {
        return err(format!(
            "{STACK_OVERFLOW}calls nested too deeply (in {})",
            c.proto.name
        ));
    }
    DEPTH.with(|d| d.set(depth + ar.cost));
    let _restore = DepthGuard(depth);
    let hook = hook_enter(&c.proto, args);
    hook.ret(crate::vm::invoke(c, me, ar, args))
}

// ---------------------------------------------------------------- run

/// Is the debugger on (each call expression tells it where the code is)?
#[inline]
pub(crate) fn debugging() -> bool {
    DEBUG.with(|d| d.get())
}

/// The error for a call of an unbound var.
pub(crate) fn env_unbound(v: &Rc<Var>, pos: u32) -> Flow {
    let hint = crate::private::hint(&env(), &v.name);
    Flow::throw(ex_info(&format!("unknown symbol: {}{hint}", v.name), Value::Nil)).at(pos, &v.name)
}


// ---------------------------------------------------------------- prims

/// The core operators `Expr::Prim` handles in place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Prim {
    /// `+` and `add`, which start from 0 (so -0.0 + -0.0 is 0.0).
    Plus,
    /// `add+`, which starts from its first argument.
    Add,
    Sub,
    Mul,
    Div,
    Lt,
    Gt,
    Le,
    Ge,
    /// `get+` with a symbol: `f.x`.
    GetSym,
}

/// Whether `var` is core's own, not one of the same name that a game defined.
pub(crate) fn is_core(var: &Rc<Var>) -> bool {
    env().core.borrow().get(&*var.name).is_some_and(|c| Rc::ptr_eq(c, var))
}

/// The prim for a call of `var`, when it is one of core's own operators
/// (a game's own `add+` or `<` is called as any other function).
fn prim_of(var: &Rc<Var>) -> Option<Prim> {
    if !is_core(var) {
        return None;
    }
    Some(match &*var.name {
        "+" | "add" => Prim::Plus,
        "add+" => Prim::Add,
        "-" | "sub" | "sub+" => Prim::Sub,
        "*" | "mul" | "mul+" => Prim::Mul,
        "div" | "div+" => Prim::Div,
        "<" | "lt" => Prim::Lt,
        ">" | "gt" => Prim::Gt,
        "<=" | "le" => Prim::Le,
        ">=" | "ge" => Prim::Ge,
        "get+" => Prim::GetSym,
        _ => return None,
    })
}

/// Whether a call of `var` with `args` can be an `Expr::MapOf`: core's own
/// `hash-map` or `%`, key/value pairs (at most a small map's worth) whose
/// keys are distinct constant strings, keywords or ints.
fn map_of(var: &Rc<Var>, args: &[Expr]) -> bool {
    let name: &str = &var.name;
    if !matches!(name, "hash-map" | "%")
        || !args.len().is_multiple_of(2)
        || args.len() / 2 > crate::map::SMALL
    {
        return false;
    }
    if !is_core(var) {
        return false;
    }
    let mut keys: Vec<&Value> = Vec::with_capacity(args.len() / 2);
    for kv in args.as_chunks::<2>().0 {
        let Expr::Const(k @ (Value::Str(_) | Value::Kw(_) | Value::Int(_))) = &kv[0] else {
            return false;
        };
        if keys.contains(&k) {
            return false;
        }
        keys.push(k);
    }
    true
}

/// What the operator's native would answer, for the arguments the fast path
/// knows (numbers; a small map and a symbol for `get+`); None otherwise, and
/// for every error (overflow, divide by zero, NaN in a compare), so the
/// native answers those as before.
#[inline(always)]
pub(crate) fn prim_fast(op: Prim, a: &Value, b: &Value) -> Option<Value> {
    use Value::{Bool, Float, Int};
    match op {
        Prim::GetSym => {
            let (Value::Map(m), Value::Sym(k)) = (a, b) else {
                return None;
            };
            return m.get_sym(k);
        }
        Prim::Div => {
            let (x, y) = match (a, b) {
                (Int(x), Int(y)) => {
                    if *y == 0 {
                        return None;
                    }
                    return Some(if x.checked_rem(*y)? == 0 {
                        Int(x / y)
                    } else {
                        Float(*x as f64 / *y as f64)
                    });
                }
                (Float(x), Float(y)) => (*x, *y),
                (Float(x), Int(y)) => (*x, *y as f64),
                (Int(x), Float(y)) => (*x as f64, *y),
                _ => return None,
            };
            return (y != 0.0).then(|| Float(x / y));
        }
        _ => {}
    }
    let (x, y) = match (a, b) {
        (Int(x), Int(y)) => {
            return Some(match op {
                Prim::Plus | Prim::Add => Int(x.checked_add(*y)?),
                Prim::Sub => Int(x.checked_sub(*y)?),
                Prim::Mul => Int(x.checked_mul(*y)?),
                Prim::Lt => Bool(x < y),
                Prim::Gt => Bool(x > y),
                Prim::Le => Bool(x <= y),
                Prim::Ge => Bool(x >= y),
                Prim::Div | Prim::GetSym => return None,
            });
        }
        (Float(x), Float(y)) => (*x, *y),
        (Float(x), Int(y)) => (*x, *y as f64),
        (Int(x), Float(y)) => (*x as f64, *y),
        _ => return None,
    };
    Some(match op {
        // `+` adds to 0 first: 0.0 + -0.0 is 0.0.
        Prim::Plus => Float(match a {
            Float(_) => 0.0 + x,
            _ => x,
        } + y),
        Prim::Add => Float(x + y),
        Prim::Sub => Float(x - y),
        Prim::Mul => Float(x * y),
        // A NaN compares as Less in cmp_num: leave it to the native.
        _ if x.is_nan() || y.is_nan() => return None,
        Prim::Lt => Bool(x < y),
        Prim::Gt => Bool(x > y),
        Prim::Le => Bool(x <= y),
        Prim::Ge => Bool(x >= y),
        Prim::Div | Prim::GetSym => return None,
    })
}

#[cfg(test)]
mod size_tests {
    /// Every frame slot, map entry and vector item is a `Value`, so its size
    /// is most of what copying them costs (it was 64 bytes while a big
    /// vector's tree sat inside it).
    #[test]
    fn values_stay_small() {
        assert!(std::mem::size_of::<crate::value::Value>() <= 24);
        assert!(std::mem::size_of::<super::Expr>() <= 48);
    }
}
