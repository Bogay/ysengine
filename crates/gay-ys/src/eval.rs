//! The compiler: Clojure forms -> macroexpanded, scope-resolved expression
//! trees with numbered slots, run by a small evaluator. The same code runs
//! natively and as wasm in the browser.

use crate::value::{List, Map, Set, Value, Var};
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
}
#[derive(Clone, Copy)]
pub enum BoundKind {
    Partial,
    Comp,
    Complement,
    Constantly,
    Fnil,
    /// memoize: bound[0] is an atom holding {args-vector result}.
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
    /// True while the natives are installed: defs go to `core`.
    pub installing: Cell<bool>,
    gensym: Cell<u64>,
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
    PROFILE_CLOCK
        .with(|c| c.get())
        .or_else(|| CLOCK.with(|c| c.get()))
        .map_or(0.0, |clock| clock())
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
            if let Some(v) = e.globals.borrow().get(n) {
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

/// Find bound globals in `main` (outside `names`) that reference any var in `names`.
/// Returns sorted unique `(caller_name, target_name)` pairs.
pub fn find_var_references(names: &[&str]) -> Vec<(String, String)> {
    use std::collections::HashSet;
    let e = env();
    let globals = e.globals.borrow();
    let targets: Vec<Rc<Var>> = names
        .iter()
        .filter_map(|name| {
            let (_, n) = split_name(name);
            globals.get(n).cloned()
        })
        .collect();
    if targets.is_empty() {
        return Vec::new();
    }

    struct Walker<'a> {
        targets: &'a [Rc<Var>],
        seen_protos: HashSet<*const FnProto>,
        seen_atoms: HashSet<*const RefCell<Value>>,
        hits: HashSet<Rc<str>>,
    }

    impl<'a> Walker<'a> {
        fn check_var(&mut self, v: &Rc<Var>) {
            if let Some(t) = self.targets.iter().find(|t| Rc::ptr_eq(t, v)) {
                self.hits.insert(t.name.clone());
            }
        }

        fn walk_proto(&mut self, proto: &Rc<FnProto>) {
            let ptr = Rc::as_ptr(proto);
            if !self.seen_protos.insert(ptr) {
                return;
            }
            for a in &proto.arities {
                self.walk_expr(&a.body);
            }
        }

        fn walk_expr(&mut self, expr: &Expr) {
            match expr {
                Expr::Const(v) => self.walk_value(v),
                Expr::Local(_) | Expr::MoveLocal(_) | Expr::Up(_) => {}
                Expr::Global(v, _) => self.check_var(v),
                Expr::CallGlobal(v, args, _) | Expr::Prim(_, v, args, _) | Expr::MapOf(v, args, _) => {
                    self.check_var(v);
                    for a in args {
                        self.walk_expr(a);
                    }
                }
                Expr::If(c, t, e) => {
                    self.walk_expr(c);
                    self.walk_expr(t);
                    self.walk_expr(e);
                }
                Expr::Do(xs) | Expr::VecLit(xs) | Expr::SetLit(xs) => {
                    for x in xs {
                        self.walk_expr(x);
                    }
                }
                Expr::Let(bs, body) | Expr::Loop(bs, body) => {
                    for (_, x) in bs {
                        self.walk_expr(x);
                    }
                    self.walk_expr(body);
                }
                Expr::Recur(_, args) => {
                    for a in args {
                        self.walk_expr(a);
                    }
                }
                Expr::MakeFn(proto, _) => self.walk_proto(proto),
                Expr::Call(f, args, _) => {
                    self.walk_expr(f);
                    for a in args {
                        self.walk_expr(a);
                    }
                }
                Expr::Def(_, x) | Expr::DefOnce(_, x) | Expr::Throw(x) => self.walk_expr(x),
                Expr::Try(body, catch, finally) => {
                    self.walk_expr(body);
                    if let Some((_, c)) = catch {
                        self.walk_expr(c);
                    }
                    if let Some(f) = finally {
                        self.walk_expr(f);
                    }
                }
                Expr::MapLit(kvs) => {
                    for (k, v) in kvs {
                        self.walk_expr(k);
                        self.walk_expr(v);
                    }
                }
            }
        }

        fn walk_lazy(&mut self, l: &crate::value::Lazy) {
            use crate::value::Lazy;
            match l {
                Lazy::Range(_, _) => {}
                Lazy::Iterate(f, x) => {
                    self.walk_value(f);
                    self.walk_value(x);
                }
                Lazy::Repeat(x) => self.walk_value(x),
                Lazy::Cycle(xs) => {
                    for x in xs {
                        self.walk_value(x);
                    }
                }
                Lazy::Map(f, rest)
                | Lazy::MapIndexed(f, rest)
                | Lazy::Filter(f, rest, _)
                | Lazy::Keep(f, rest) => {
                    self.walk_value(f);
                    self.walk_lazy(rest);
                }
                Lazy::Prefix(xs, rest) => {
                    for x in xs {
                        self.walk_value(x);
                    }
                    self.walk_lazy(rest);
                }
                Lazy::Drop(_, rest) => self.walk_lazy(rest),
            }
        }

        fn walk_value(&mut self, val: &Value) {
            match val {
                Value::Fn(f) => match &**f {
                    Function::Native(..) | Function::NativeMut(..) => {}
                    Function::Closure(c) => {
                        self.walk_proto(&c.proto);
                        for cap in &c.captured {
                            self.walk_value(cap);
                        }
                    }
                    Function::Bound(inner, args, _) => {
                        self.walk_value(inner);
                        for a in args {
                            self.walk_value(a);
                        }
                    }
                },
                Value::Var(v) => self.check_var(v),
                Value::List(l) => {
                    for x in l.as_slice() {
                        self.walk_value(x);
                    }
                }
                Value::Vec(v) => {
                    for x in v.iter() {
                        self.walk_value(x);
                    }
                }
                Value::Map(m) => {
                    for (k, v) in m.iter() {
                        self.walk_value(k);
                        self.walk_value(v);
                    }
                }
                Value::Set(s) => {
                    for x in s.iter() {
                        self.walk_value(x);
                    }
                }
                Value::Atom(a) => {
                    let ptr = Rc::as_ptr(a);
                    if self.seen_atoms.insert(ptr) {
                        self.walk_value(&a.borrow());
                    }
                }
                Value::Lazy(l) => self.walk_lazy(l),
                Value::Nil
                | Value::Bool(_)
                | Value::Int(_)
                | Value::Float(_)
                | Value::Str(_)
                | Value::Kw(_)
                | Value::Sym(_)
                | Value::Regex(_)
                | Value::Recur => {}
            }
        }
    }

    let mut out = Vec::new();
    for (caller_name, var) in globals.iter() {
        if !var.bound.get() || targets.iter().any(|t| Rc::ptr_eq(t, var)) {
            continue;
        }
        let mut w = Walker {
            targets: &targets,
            seen_protos: HashSet::new(),
            seen_atoms: HashSet::new(),
            hits: HashSet::new(),
        };
        w.walk_value(&var.value.borrow());
        for target_name in w.hits {
            out.push((caller_name.to_string(), target_name.to_string()));
        }
    }
    out.sort();
    out
}

/// Unbind the named vars in `main` so removed definitions no longer linger.
pub fn unbind_vars(names: &[&str]) {
    let e = env();
    let globals = e.globals.borrow();
    for name in names {
        let (_, n) = split_name(name);
        if let Some(v) = globals.get(n) {
            *v.value.borrow_mut() = Value::Nil;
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
    *var.value.borrow_mut() = v;
    var.bound.set(true);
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

// ---------------------------------------------------------------- time and memory limits

/// Steps (calls, loop rounds, lazy items) between looks at the clock.
const FUEL: u32 = 1 << 16;

/// Why the running call was stopped (see [`stop_reason`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// It ran past its time limit (an endless loop?).
    Time,
    /// The program's memory went past `mem`'s limit while it ran.
    Memory,
}

thread_local! {
    static FUEL_LEFT: Cell<u32> = const { Cell::new(FUEL) };
    static CLOCK: Cell<Option<fn() -> f64>> = const { Cell::new(None) };
    /// When the running call must end (clock ms), and its limit in ms.
    static DEADLINE: Cell<(f64, f64)> = const { Cell::new((f64::INFINITY, 0.0)) };
    static STOPPED: Cell<Option<Stop>> = const { Cell::new(None) };
    /// Code is running under `with_time_limit`, so the memory limit holds.
    static LIMITED: Cell<bool> = const { Cell::new(false) };
}

/// The clock the time limit reads, in ms. Natively the runtime uses its
/// own; the browser build sets `performance.now`.
pub fn set_clock(clock: fn() -> f64) {
    CLOCK.with(|c| c.set(Some(clock)));
}

/// The time limit's clock (`set_clock`) now, in ms; None without one.
pub fn clock_ms() -> Option<f64> {
    CLOCK.with(|c| c.get()).map(|clock| clock())
}

/// Run `f` with a time limit: code still running after `ms` stops with an
/// error that `try` can't catch, so an endless loop can't freeze the engine
/// or the browser tab. Without a clock there is no time limit. Code run
/// here also stops, the same way, when the program's memory goes past the
/// limit `mem::set_limit` set (see [`crate::mem`]).
pub fn with_time_limit<T>(ms: f64, f: impl FnOnce() -> T) -> T {
    let outer = DEADLINE.with(|d| d.get());
    if let Some(clock) = CLOCK.with(|c| c.get()) {
        let mine = (clock() + ms).min(outer.0);
        DEADLINE.with(|d| d.set((mine, if mine < outer.0 { ms } else { outer.1 })));
    }
    let was = STOPPED.with(|s| s.replace(None));
    let was_limited = LIMITED.with(|l| l.replace(true));
    struct Restore((f64, f64), Option<Stop>, bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            DEADLINE.with(|d| d.set(self.0));
            STOPPED.with(|s| s.set(self.1));
            LIMITED.with(|l| l.set(self.2));
        }
    }
    let _restore = Restore(outer, was, was_limited);
    f()
}

/// Count one step; every `FUEL` steps, look at the clock (and the memory).
#[inline]
pub fn spend() -> R<()> {
    let left = FUEL_LEFT.with(|f| f.get());
    if left > 0 {
        FUEL_LEFT.with(|f| f.set(left - 1));
        return Ok(());
    }
    FUEL_LEFT.with(|f| f.set(FUEL));
    out_of_time()
}

/// Make the next step look at the clock and the memory (the allocator calls
/// it when the memory goes over the limit). Doesn't allocate.
#[inline]
pub fn look_now() {
    let _ = FUEL_LEFT.try_with(|f| f.set(0));
}

#[cold]
fn out_of_time() -> R<()> {
    if let Some(why) = STOPPED.with(|s| s.get()) {
        return stop(why);
    }
    if LIMITED.with(|l| l.get()) && crate::mem::over() {
        return stop(Stop::Memory);
    }
    let deadline = DEADLINE.with(|d| d.get()).0;
    if CLOCK
        .with(|c| c.get())
        .is_some_and(|clock| clock() > deadline)
    {
        return stop(Stop::Time);
    }
    Ok(())
}

/// Stop the running call: this error, and every step after it, until the
/// `with_time_limit` it runs in returns.
#[cold]
fn stop(why: Stop) -> R<()> {
    STOPPED.with(|s| s.set(Some(why)));
    // Every step from here on comes back here, so the error is quick.
    look_now();
    match why {
        Stop::Time => {
            // A hosted game's time limit may be under a second (src/host.rs).
            let ms = DEADLINE.with(|d| d.get()).1;
            let after = if ms < 1000.0 { format!("{ms:.0} ms") } else { format!("{:.0} s", ms / 1000.0) };
            err(format!("stopped after {after}: this kept running (an endless loop?)"))
        }
        Stop::Memory => match crate::mem::thread_budget().filter(|_| crate::mem::thread_over()) {
            Some(own) => err(format!(
                "stopped: this call allocated more than its {} MB (a runaway allocation?)",
                crate::mem::mb(own)
            )),
            None => err(format!(
                "stopped: the game's memory went over its limit of {} MB (a runaway allocation?)",
                crate::mem::limit().map_or(0, crate::mem::mb)
            )),
        },
    }
}

/// Before building a collection of `n` items of `each` bytes in one go: an
/// error (as for a runaway allocation) when that would go over the memory
/// limit, so a native like `range` doesn't allocate it all before the next
/// step looks.
pub fn reserve(n: usize, each: usize) -> R<()> {
    if LIMITED.with(|l| l.get()) && crate::mem::would_exceed(n.saturating_mul(each)) {
        return stop(Stop::Memory);
    }
    Ok(())
}

/// Whether the running call was stopped (`try` lets that through).
pub fn stopped() -> bool {
    STOPPED.with(|s| s.get()).is_some()
}

/// Why the running call was stopped, if it was.
pub fn stop_reason() -> Option<Stop> {
    STOPPED.with(|s| s.get())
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
    if crate::vm::enabled() {
        return hook.ret(invoke_cloned(c, me, ar, args));
    }
    let mut frame: smallvec::SmallVec<[Value; 8]> = smallvec::smallvec![Value::Nil; ar.nslots];
    frame[..ar.nfixed].clone_from_slice(&args[..ar.nfixed]);
    if ar.rest {
        frame[ar.nfixed] = if n > ar.nfixed {
            Value::list(args[ar.nfixed..].to_vec())
        } else {
            Value::Nil
        };
    }
    if let Some(s) = ar.self_slot {
        frame[s as usize] = Value::Fn(me.clone());
    }
    loop {
        match eval(&ar.body, &mut frame, &c.captured) {
            Err(Flow::Recur) => spend()?,
            other => return hook.ret(other),
        }
    }
}

/// `vm::invoke` on a copy of borrowed arguments (out of line, so the copy
/// isn't in every tree-walker call frame).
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
    if crate::vm::enabled() {
        return hook.ret(crate::vm::invoke(c, me, ar, args));
    }
    let mut frame: smallvec::SmallVec<[Value; 8]> = smallvec::smallvec![Value::Nil; ar.nslots];
    for i in 0..ar.nfixed {
        frame[i] = std::mem::replace(&mut args[i], Value::Nil);
    }
    if ar.rest {
        frame[ar.nfixed] = if n > ar.nfixed {
            Value::list(
                args[ar.nfixed..]
                    .iter_mut()
                    .map(|x| std::mem::replace(x, Value::Nil))
                    .collect(),
            )
        } else {
            Value::Nil
        };
    }
    if let Some(s) = ar.self_slot {
        frame[s as usize] = Value::Fn(me.clone());
    }
    loop {
        match eval(&ar.body, &mut frame, &c.captured) {
            Err(Flow::Recur) => spend()?,
            other => return hook.ret(other),
        }
    }
}

// ---------------------------------------------------------------- eval

/// Is the debugger on (each call expression tells it where the code is)?
#[inline]
pub(crate) fn debugging() -> bool {
    DEBUG.with(|d| d.get())
}

/// The error for a call of an unbound var.
pub(crate) fn env_unbound(v: &Rc<Var>, pos: u32) -> Flow {
    Flow::throw(ex_info(&format!("unknown symbol: {}", v.name), Value::Nil)).at(pos, &v.name)
}


pub fn eval(e: &Expr, frame: &mut [Value], up: &[Value]) -> R<Value> {
    match e {
        Expr::Const(v) => Ok(v.clone()),
        Expr::Local(i) => Ok(frame[*i as usize].clone()),
        Expr::MoveLocal(i) => Ok(std::mem::replace(&mut frame[*i as usize], Value::Nil)),
        Expr::Up(i) => Ok(up[*i as usize].clone()),
        Expr::Global(v, pos) => {
            if !v.bound.get() {
                return Err(Flow::throw(ex_info(
                    &format!("unknown symbol: {}", v.name),
                    Value::Nil,
                ))
                .at(*pos, &v.name));
            }
            Ok(v.value.borrow().clone())
        }
        Expr::If(c, t, f) => {
            if eval(c, frame, up)?.truthy() {
                eval(t, frame, up)
            } else {
                eval(f, frame, up)
            }
        }
        Expr::Do(es) => {
            let mut last = Value::Nil;
            for x in es {
                last = eval(x, frame, up)?;
            }
            Ok(last)
        }
        Expr::Let(bs, body) => {
            for (slot, x) in bs {
                frame[*slot as usize] = eval(x, frame, up)?;
            }
            eval(body, frame, up)
        }
        Expr::Loop(bs, body) => {
            for (slot, x) in bs {
                frame[*slot as usize] = eval(x, frame, up)?;
            }
            loop {
                match eval(body, frame, up) {
                    Err(Flow::Recur) => spend()?,
                    other => return other,
                }
            }
        }
        Expr::Recur(slots, args) => {
            let mut vals: smallvec::SmallVec<[Value; 4]> = smallvec::SmallVec::new();
            for a in args {
                vals.push(eval(a, frame, up)?);
            }
            for (s, v) in slots.iter().zip(vals) {
                frame[*s as usize] = v;
            }
            Err(Flow::Recur)
        }
        Expr::MakeFn(proto, caps) => {
            let captured = caps
                .iter()
                .map(|c| match c {
                    Capture::Local(i) => frame[*i as usize].clone(),
                    Capture::Up(i) => up[*i as usize].clone(),
                })
                .collect();
            Ok(Value::Fn(Rc::new(Function::Closure(Closure {
                proto: proto.clone(),
                captured,
            }))))
        }
        Expr::CallGlobal(v, args, pos) => call_global(v, args, *pos, frame, up),
        // Out of line, so their locals don't grow every `eval` frame: in the
        // browser a call nests a few of those on the engine's ~1 MB stack.
        Expr::Prim(op, v, args, pos) => eval_prim(*op, v, args, *pos, frame, up),
        Expr::MapOf(v, args, pos) => eval_map_of(v, args, *pos, frame, up),
        Expr::Call(f, args, pos) => {
            let debugging = debug_here(*pos, frame, up);
            let f = eval(f, frame, up)?;
            let mut a = smallvec_like::Args::new();
            for x in args {
                a.push(eval(x, frame, up)?);
            }
            debug_call_pos(debugging, *pos);
            call_mut(&f, a.as_mut_slice()).map_err(|e| match &f {
                Value::Fn(func) => {
                    let name: Rc<str> = Rc::from(func.name());
                    e.at(*pos, &name)
                }
                other => e.at(*pos, &Rc::from(other.type_name())),
            })
        }
        Expr::Def(v, x) => {
            let val = eval(x, frame, up)?;
            *v.value.borrow_mut() = val;
            v.bound.set(true);
            Ok(Value::Var(v.clone()))
        }
        Expr::DefOnce(v, x) => {
            if !v.bound.get() {
                let val = eval(x, frame, up)?;
                *v.value.borrow_mut() = val;
                v.bound.set(true);
            }
            Ok(Value::Var(v.clone()))
        }
        Expr::Throw(x) => Err(Flow::throw(eval(x, frame, up)?)),
        Expr::Try(body, catch, finally) => {
            let r = match eval(body, frame, up) {
                Err(Flow::Throw(ex)) if catch.is_some() && !stopped() => {
                    let (slot, h) = catch.as_ref().unwrap();
                    frame[*slot as usize] = ex.value;
                    eval(h, frame, up)
                }
                other => other,
            };
            if let Some(f) = finally {
                eval(f, frame, up)?;
            }
            r
        }
        Expr::VecLit(xs) => {
            let mut v = Vec::with_capacity(xs.len());
            for x in xs {
                v.push(eval(x, frame, up)?);
            }
            Ok(Value::vec(v))
        }
        Expr::MapLit(kvs) => {
            let mut m = Map::with_capacity(kvs.len());
            for (k, v) in kvs {
                let k = eval(k, frame, up)?;
                let v = eval(v, frame, up)?;
                m.insert(k, v);
            }
            Ok(Value::map(m))
        }
        Expr::SetLit(xs) => {
            let mut s = Set::default();
            for x in xs {
                s.insert(eval(x, frame, up)?);
            }
            Ok(Value::Set(Rc::new(s)))
        }
    }
}

/// `Expr::Prim`: a core operator on two arguments, numbers in place.
#[inline(never)]
fn eval_prim(op: Prim, v: &Rc<Var>, args: &[Expr], pos: u32, frame: &mut [Value], up: &[Value]) -> R<Value> {
    if DEBUG.with(|d| d.get()) || !v.bound.get() {
        // The debugger steps through it as any other call.
        return call_global(v, args, pos, frame, up);
    }
    // Locals and constants are read in place, without a clone.
    if let (Some(a), Some(b)) = (in_place(&args[0], frame, up), in_place(&args[1], frame, up))
        && let Some(r) = prim_fast(op, a, b)
    {
        return Ok(r);
    }
    let a = eval(&args[0], frame, up)?;
    let b = eval(&args[1], frame, up)?;
    if let Some(r) = prim_fast(op, &a, &b) {
        return Ok(r);
    }
    let f = v.value.borrow().clone();
    call_mut(&f, &mut [a, b]).map_err(|e| e.at(pos, &v.name))
}

/// `Expr::MapOf`: a map literal with constant keys.
#[inline(never)]
fn eval_map_of(v: &Rc<Var>, args: &[Expr], pos: u32, frame: &mut [Value], up: &[Value]) -> R<Value> {
    if DEBUG.with(|d| d.get()) || !v.bound.get() {
        return call_global(v, args, pos, frame, up);
    }
    let mut pairs = Vec::with_capacity(args.len() / 2);
    for kv in args.as_chunks::<2>().0 {
        let Expr::Const(k) = &kv[0] else {
            unreachable!("map_of checked the keys")
        };
        pairs.push((k.clone(), eval(&kv[1], frame, up)?));
    }
    Ok(Value::map(Map::from_distinct_small(pairs)))
}

/// A call of a global function: `CallGlobal`, and `Prim` when it takes the
/// slow road. Inlined: a frame of its own between `eval` and `call_mut`
/// costs the browser's ~1 MB stack about a tenth of the calls deep.
#[inline(always)]
fn call_global(v: &Rc<Var>, args: &[Expr], pos: u32, frame: &mut [Value], up: &[Value]) -> R<Value> {
    let debugging = debug_here(pos, frame, up);
    let mut a: smallvec_like::Args = smallvec_like::Args::new();
    for x in args {
        a.push(eval(x, frame, up)?);
    }
    if !v.bound.get() {
        return Err(Flow::throw(ex_info(
            &format!("unknown symbol: {}", v.name),
            Value::Nil,
        ))
        .at(pos, &v.name));
    }
    let f = v.value.borrow().clone();
    debug_call_pos(debugging, pos);
    call_mut(&f, a.as_mut_slice()).map_err(|e| e.at(pos, &v.name))
}

mod smallvec_like {
    use crate::value::Value;
    /// Call arguments; most calls have at most 4.
    pub struct Args {
        v: smallvec::SmallVec<[Value; 4]>,
    }
    impl Args {
        pub fn new() -> Self {
            Args {
                v: smallvec::SmallVec::new(),
            }
        }
        pub fn push(&mut self, x: Value) {
            self.v.push(x)
        }
        pub fn as_mut_slice(&mut self) -> &mut [Value] {
            &mut self.v
        }
    }
}

// ---------------------------------------------------------------- compiler

struct FnScope {
    /// Visible locals, innermost last: (name, slot).
    locals: Vec<(Rc<str>, u32)>,
    nslots: u32,
    captures: Vec<(Rc<str>, Capture)>,
}

pub struct Compiler {
    scopes: Vec<FnScope>,
    /// Slots that `recur` writes, for the innermost loop or fn.
    recur_target: Vec<Option<Vec<u32>>>,
    /// Where the forms being compiled were read: list identity -> position
    /// (see `reader::Positions`). Forms a macro made have none and take the
    /// position of the form they came from.
    src: crate::reader::Positions,
    /// The position of the innermost form being compiled (file, line, col).
    cur: (u32, u32, u32),
    /// The names of the functions being compiled, innermost last.
    fn_names: Vec<Rc<str>>,
    /// Where the first compile error happened.
    pub err_pos: Option<Pos>,
    /// The locals list `call_pos` noted last, shared by the next call
    /// position with the same locals in scope.
    last_locals: RefCell<Option<PosLocals>>,
}

pub type CR<T> = Result<T, String>;

fn sym_eq(v: &Value, s: &str) -> bool {
    matches!(v, Value::Sym(x) if &**x == s)
}

fn items(v: &Value) -> Option<Vec<Value>> {
    match v {
        Value::List(l) => Some(l.as_slice().to_vec()),
        Value::Vec(x) => Some(x.iter().cloned().collect()),
        _ => None,
    }
}

fn l(v: Vec<Value>) -> Value {
    Value::list(v)
}
fn s(name: &str) -> Value {
    Value::sym(name)
}

impl Default for Compiler {
    fn default() -> Self {
        Self::new()
    }
}

impl Compiler {
    pub fn new() -> Self {
        Compiler {
            scopes: vec![FnScope {
                locals: vec![],
                nslots: 0,
                captures: vec![],
            }],
            recur_target: vec![None],
            src: Default::default(),
            cur: (0, 0, 0),
            fn_names: Vec::new(),
            err_pos: None,
            last_locals: RefCell::new(None),
        }
    }

    /// Use these positions for the forms compiled next.
    pub fn set_positions(&mut self, src: crate::reader::Positions) {
        self.src = src;
        self.cur = (0, 0, 0);
    }

    fn here(&self) -> Pos {
        let (file, line, col) = self.cur;
        let func = self
            .fn_names
            .last()
            .cloned()
            .unwrap_or_else(|| Rc::from(""));
        Pos {
            file,
            line,
            col,
            func,
        }
    }

    /// The current position as an index into the runtime's positions.
    fn pos_index(&self) -> u32 {
        if self.cur.1 == 0 {
            return 0;
        }
        let p = self.here();
        let e = env();
        let mut ps = e.positions.borrow_mut();
        if ps.is_empty() {
            ps.push(Pos {
                file: 0,
                line: 0,
                col: 0,
                func: Rc::from(""),
            });
        }
        let key = (p.file, p.line, p.col, p.func.clone());
        let mut ids = e.position_ids.borrow_mut();
        if let Some(&i) = ids.get(&key) {
            return i;
        }
        ps.push(p);
        let i = ps.len() as u32 - 1;
        ids.insert(key, i);
        i
    }

    /// Compile and run one top-level form.
    pub fn eval_top(&mut self, form: &Value) -> CR<R<Value>> {
        // (do a b) at top level: each in turn, so macros defined by `a`
        // apply in `b`.
        if let Value::List(lst) = form
            && lst.as_slice().first().is_some_and(|h| sym_eq(h, "do"))
        {
            let mut last = Ok(Value::Nil);
            for f in &lst.as_slice()[1..] {
                last = self.eval_top(f)?;
                if last.is_err() {
                    return Ok(last);
                }
            }
            return Ok(last);
        }
        self.scopes = vec![FnScope {
            locals: vec![],
            nslots: 0,
            captures: vec![],
        }];
        self.recur_target = vec![None];
        self.fn_names.clear();
        self.err_pos = None;
        let e = self.compile(form)?;
        let n = self.scopes[0].nslots as usize;
        let mut frame = vec![Value::Nil; n];
        Ok(eval(&e, &mut frame, &[]))
    }

    fn scope(&mut self) -> &mut FnScope {
        self.scopes.last_mut().unwrap()
    }

    fn new_slot(&mut self, name: &str) -> u32 {
        let sc = self.scope();
        let slot = sc.nslots;
        sc.nslots += 1;
        sc.locals.push((Rc::from(name), slot));
        slot
    }

    /// Look a local up in scope `depth`, capturing it from outer fns.
    fn lookup(&mut self, depth: usize, name: &str) -> Option<Expr> {
        let sc = &self.scopes[depth];
        if let Some((_, slot)) = sc.locals.iter().rev().find(|(n, _)| &**n == name) {
            return Some(Expr::Local(*slot));
        }
        if let Some(i) = sc.captures.iter().position(|(n, _)| &**n == name) {
            return Some(Expr::Up(i as u32));
        }
        if depth == 0 {
            return None;
        }
        let outer = self.lookup(depth - 1, name)?;
        let cap = match outer {
            Expr::Local(i) => Capture::Local(i),
            Expr::Up(i) => Capture::Up(i),
            _ => unreachable!(),
        };
        let sc = &mut self.scopes[depth];
        sc.captures.push((Rc::from(name), cap));
        Some(Expr::Up(sc.captures.len() as u32 - 1))
    }

    fn is_local(&self, name: &str) -> bool {
        self.scopes.iter().any(|sc| {
            sc.locals.iter().any(|(n, _)| &**n == name)
                || sc.captures.iter().any(|(n, _)| &**n == name)
        })
    }

    pub fn compile(&mut self, form: &Value) -> CR<Expr> {
        match form {
            Value::Sym(name) => {
                let d = self.scopes.len() - 1;
                if let Some(e) = self.lookup(d, name) {
                    return Ok(e);
                }
                if let Some(msg) = interop_error(name) {
                    return Err(msg);
                }
                if name.contains('/') && !name.starts_with('/') && name.len() > 1 {
                    let canon = canonical_name(name);
                    if canon.contains('/')
                        && !canon.starts_with("clojure.")
                        && find_var(canon).is_none()
                    {
                        return Ok(Expr::Global(resolve_var(canon), self.pos_index()));
                    }
                }
                Ok(Expr::Global(resolve_var(name), self.pos_index()))
            }
            Value::List(lst) if !lst.as_slice().is_empty() => {
                let saved = self.cur;
                if lst.start == 0
                    && let Some(p) = self.src.get(&(Rc::as_ptr(&lst.items) as usize))
                {
                    self.cur = *p;
                }
                let r = self.compile_list(lst.as_slice());
                if r.is_err() && self.err_pos.is_none() {
                    self.err_pos = Some(self.here());
                }
                self.cur = saved;
                r
            }
            Value::Vec(v) => {
                if v.iter().all(is_const) {
                    return Ok(Expr::Const(form.clone()));
                }
                Ok(Expr::VecLit(
                    v.iter().map(|x| self.compile(x)).collect::<CR<_>>()?,
                ))
            }
            Value::Map(m) => {
                if m.iter().all(|(k, v)| is_const(k) && is_const(v)) {
                    return Ok(Expr::Const(form.clone()));
                }
                let mut kvs = Vec::new();
                for (k, v) in m.iter() {
                    kvs.push((self.compile(k)?, self.compile(v)?));
                }
                Ok(Expr::MapLit(kvs))
            }
            Value::Set(st) => Ok(Expr::SetLit(
                st.iter().map(|x| self.compile(x)).collect::<CR<_>>()?,
            )),
            other => Ok(Expr::Const(other.clone())),
        }
    }

    fn body(&mut self, forms: &[Value]) -> CR<Expr> {
        match forms.len() {
            0 => Ok(Expr::Const(Value::Nil)),
            1 => self.compile(&forms[0]),
            _ => Ok(Expr::Do(
                forms.iter().map(|f| self.compile(f)).collect::<CR<_>>()?,
            )),
        }
    }

    fn compile_list(&mut self, f: &[Value]) -> CR<Expr> {
        let head = &f[0];
        if let Value::Sym(h) = head
            && !self.is_local(h)
        {
            let h = canonical_name(h);
            // Malformed special forms are errors, never an index panic.
            let least = match h {
                "def" | "var" | "throw" | "let*" | "loop*" | "fn*" | "defmacro" => 2,
                "defonce" => 3,
                _ => 0,
            };
            if f.len() < least {
                return Err(format!("too few args to {h}, had: {}", f.len() - 1));
            }
            match h {
                "quote" => return Ok(Expr::Const(f.get(1).cloned().unwrap_or(Value::Nil))),
                "if" => {
                    // Glojure's message; also keeps `(if)` and `(if x)` from
                    // indexing past the form.
                    if !(3..=4).contains(&f.len()) {
                        return Err(format!("wrong number of args to if, had: {}", f.len() - 1));
                    }
                    let c = self.compile(&f[1])?;
                    let t = self.compile(&f[2])?;
                    let e = match f.get(3) {
                        Some(x) => self.compile(x)?,
                        None => Expr::Const(Value::Nil),
                    };
                    return Ok(Expr::If(Box::new(c), Box::new(t), Box::new(e)));
                }
                "do" => return self.body(&f[1..]),
                "let*" => return self.compile_let(f, false),
                "loop*" => return self.compile_let(f, true),
                "fn*" => return self.compile_fn(f),
                "recur" => {
                    let Some(Some(slots)) = self.recur_target.last().cloned() else {
                        return Err("recur outside loop or fn".into());
                    };
                    let args = f[1..]
                        .iter()
                        .map(|x| self.compile(x))
                        .collect::<CR<Vec<_>>>()?;
                    if args.len() != slots.len() {
                        return Err(format!(
                            "recur expects {} args, got {}",
                            slots.len(),
                            args.len()
                        ));
                    }
                    return Ok(Expr::Recur(slots, args));
                }
                "def" => {
                    let name = f[1].as_sym().ok_or("def needs a symbol")?;
                    let v = var(name);
                    // Bind now so later forms in the same file see a var.
                    let x = match f.len() {
                        2 => Expr::Const(Value::Nil),
                        3 => self.compile(&f[2])?,
                        _ => self.compile(&f[3])?, // docstring
                    };
                    return Ok(Expr::Def(v, Box::new(x)));
                }
                "defonce" => {
                    let name = f[1].as_sym().ok_or("defonce needs a symbol")?;
                    let v = var(name);
                    let x = self.compile(&f[2])?;
                    return Ok(Expr::DefOnce(v, Box::new(x)));
                }
                "throw" => return Ok(Expr::Throw(Box::new(self.compile(&f[1])?))),
                "try" => return self.compile_try(f),
                "var" => {
                    let name = f[1].as_sym().ok_or("var needs a symbol")?;
                    return Ok(Expr::Const(Value::Var(resolve_var(name))));
                }
                "defmacro" => {
                    let name = f[1].as_sym().ok_or("defmacro needs a symbol")?.to_string();
                    let mut fnf = vec![s("fn"), s(&name)];
                    fnf.extend_from_slice(&f[2..]);
                    let e = self.compile(&l(fnf))?;
                    let v = var(&name);
                    let mut frame = vec![Value::Nil; self.scopes[0].nslots as usize];
                    let val =
                        eval(&e, &mut frame, &[]).map_err(|_| "defmacro failed".to_string())?;
                    *v.value.borrow_mut() = val;
                    v.bound.set(true);
                    v.is_macro.set(true);
                    return Ok(Expr::Const(Value::Nil));
                }
                _ => {}
            }
            // A built-in macro, unless the game defined its own `h`.
            let shadowed = in_main(head.as_sym().unwrap_or(h));
            if let Some(expanded) = if shadowed {
                None
            } else {
                crate::macros::expand(h, f)?
            } {
                return self.compile(&expanded);
            }
            // A macro the game (or prelude) defined.
            if let Some(v) = find_var(head.as_sym().unwrap_or(h))
                && v.is_macro.get()
            {
                let m = v.value.borrow().clone();
                let out =
                    call(&m, &f[1..]).map_err(|e| format!("macro {h} failed: {}", flow_msg(&e)))?;
                return self.compile(&out);
            }
            let raw_head = head.as_sym().unwrap_or(h);
            if let Some(msg) = interop_error(raw_head) {
                return Err(msg);
            }
            let args = f[1..]
                .iter()
                .map(|x| self.compile(x))
                .collect::<CR<Vec<_>>>()?;
            let var = resolve_var(raw_head);
            if args.len() == 2
                && let Some(op) = prim_of(&var)
            {
                return Ok(Expr::Prim(op, var, args, self.call_pos()));
            }
            if map_of(&var, &args) {
                return Ok(Expr::MapOf(var, args, self.call_pos()));
            }
            return Ok(Expr::CallGlobal(var, args, self.call_pos()));
        }
        let fe = self.compile(head)?;
        let args = f[1..]
            .iter()
            .map(|x| self.compile(x))
            .collect::<CR<Vec<_>>>()?;
        Ok(Expr::Call(Box::new(fe), args, self.call_pos()))
    }

    /// `pos_index` for a call, noting the locals in scope there for the
    /// debugger (`Env::pos_locals`).
    fn call_pos(&self) -> u32 {
        let i = self.pos_index();
        if i > 0 {
            let locals = &self.scopes.last().unwrap().locals;
            let mut last = self.last_locals.borrow_mut();
            let shared = match &*last {
                Some(old) if **old == **locals => old.clone(),
                _ => {
                    let new: PosLocals = locals.iter().cloned().collect();
                    *last = Some(new.clone());
                    new
                }
            };
            let e = env();
            e.pos_locals.borrow_mut().insert(i, shared);
            if let Some(load) = e.call_lines_load.borrow_mut().as_mut()
                && let Some(p) = e.positions.borrow().get(i as usize).filter(|p| p.line > 0)
            {
                load.entry(p.file).or_default().insert(p.line);
            }
        }
        i
    }

    /// (let* [a 1 b 2] body) with plain symbols (destructuring is expanded
    /// before, in macros.rs).
    fn compile_let(&mut self, f: &[Value], is_loop: bool) -> CR<Expr> {
        let bs = items(&f[1]).ok_or("let needs a binding vector")?;
        let mark = self.scope().locals.len();
        let mut out = Vec::new();
        if bs.len() % 2 != 0 {
            return Err("let needs an even number of forms in its binding vector".into());
        }
        for p in bs.chunks(2) {
            let name = p[0].as_sym().ok_or("let* binds symbols")?.to_string();
            let x = self.compile(&p[1])?;
            let slot = self.new_slot(&name);
            out.push((slot, x));
        }
        if is_loop {
            self.recur_target
                .push(Some(out.iter().map(|(s, _)| *s).collect()));
        }
        let body = self.body(&f[2..]);
        if is_loop {
            self.recur_target.pop();
        }
        self.scope().locals.truncate(mark);
        let body = body?;
        Ok(if is_loop {
            Expr::Loop(out, Box::new(body))
        } else {
            Expr::Let(out, Box::new(body))
        })
    }

    /// (fn* name? ([params] body)+) with plain symbol params and maybe `&`.
    fn compile_fn(&mut self, f: &[Value]) -> CR<Expr> {
        let (name, rest) = match &f[1] {
            Value::Sym(n) => (Some(n.to_string()), &f[2..]),
            _ => (None, &f[1..]),
        };
        // Where the fn is, in the function around it.
        let pos = self.pos_index();
        self.scopes.push(FnScope {
            locals: vec![],
            nslots: 0,
            captures: vec![],
        });
        self.fn_names
            .push(Rc::from(name.as_deref().unwrap_or("fn")));
        let mut arities = Vec::new();
        for a in rest {
            let parts = items(a).ok_or("fn* arity must be a list")?;
            let params = parts
                .first()
                .and_then(items)
                .ok_or("fn* params must be a vector")?;
            let mark = self.scope().locals.len();
            let base = self.scope().nslots;
            // Each arity gets its own frame layout starting at 0.
            self.scope().nslots = 0;
            let mut nfixed = 0;
            let mut is_rest = false;
            let mut slots = Vec::new();
            let mut i = 0;
            while i < params.len() {
                let p = params[i].as_sym().ok_or("fn* params are symbols")?;
                if p == "&" {
                    is_rest = true;
                    // `(fn [a &] ..)`: nothing after the `&`.
                    let r = params
                        .get(i + 1)
                        .and_then(|p| p.as_sym())
                        .ok_or("rest param is a symbol")?
                        .to_string();
                    slots.push(self.new_slot(&r));
                    break;
                }
                slots.push(self.new_slot(p));
                nfixed += 1;
                i += 1;
            }
            let self_slot = name.as_ref().map(|n| self.new_slot(n));
            self.recur_target.push(Some(slots));
            let body = self.body(&parts[1..]);
            self.recur_target.pop();
            let mut body = body?;
            let mut used = self_slot
                .filter(|&s| s < 128)
                .map_or(0u128, |s| 1u128 << s);
            mark_moves(&mut body, &mut used, 0);
            let nslots = self.scope().nslots as usize;
            self.scope().locals.truncate(mark);
            self.scope().nslots = base;
            arities.push(Arity {
                nfixed,
                rest: is_rest,
                nslots,
                self_slot,
                cost: CALL_COST + nesting(&body),
                body,
                code: std::cell::OnceCell::new(),
                debug_code: std::cell::OnceCell::new(),
            });
        }
        let sc = self.scopes.pop().unwrap();
        self.fn_names.pop();
        let proto = Rc::new(FnProto {
            name: Rc::from(name.as_deref().unwrap_or("fn")),
            arities,
            pos,
            capture_names: sc.captures.iter().map(|(n, _)| n.clone()).collect(),
        });
        Ok(Expr::MakeFn(
            proto,
            sc.captures.into_iter().map(|(_, c)| c).collect(),
        ))
    }

    fn compile_try(&mut self, f: &[Value]) -> CR<Expr> {
        let mut body = Vec::new();
        let mut catch = None;
        let mut finally = None;
        for x in &f[1..] {
            if let Value::List(lst) = x {
                let p = lst.as_slice();
                if p.first().is_some_and(|h| sym_eq(h, "catch")) {
                    if p.len() < 3 {
                        return Err("catch needs a class and a symbol".into());
                    }
                    let name = p[2].as_sym().ok_or("catch binds a symbol")?.to_string();
                    let mark = self.scope().locals.len();
                    let slot = self.new_slot(&name);
                    let h = self.body(&p[3..]);
                    self.scope().locals.truncate(mark);
                    catch = Some((slot, Box::new(h?)));
                    continue;
                }
                if p.first().is_some_and(|h| sym_eq(h, "finally")) {
                    finally = Some(Box::new(self.body(&p[1..])?));
                    continue;
                }
            }
            body.push(x.clone());
        }
        // recur can't cross try
        self.recur_target.push(None);
        let b = self.body(&body);
        self.recur_target.pop();
        Ok(Expr::Try(Box::new(b?), catch, finally))
    }
}

fn is_const(v: &Value) -> bool {
    match v {
        Value::Sym(_) => false,
        Value::List(l) => l.as_slice().is_empty(),
        Value::Vec(x) => x.iter().all(is_const),
        Value::Map(m) => m.iter().all(|(k, v)| is_const(k) && is_const(v)),
        Value::Set(_) => false,
        _ => true,
    }
}

pub fn flow_msg(e: &Flow) -> String {
    match e {
        Flow::Recur => "recur".into(),
        Flow::Throw(t) => crate::core::ex_message(&t.value),
    }
}

pub fn gensym_pub(base: &str) -> Value {
    gensym(base)
}

pub fn list_of(v: &Value) -> Option<&List> {
    match v {
        Value::List(l) => Some(l),
        _ => None,
    }
}

/// Replace the last read of a local variable (in evaluation order) with
/// `Expr::MoveLocal` so transient-capable operations (e.g. `assoc` inside
/// `reduce` or `loop`) see `Rc::strong_count == 1` and mutate in place.
fn mark_moves(e: &mut Expr, used_after: &mut u128, protected_up_to: u32) {
    match e {
        Expr::Const(_) | Expr::Up(_) | Expr::Global(_, _) | Expr::MoveLocal(_) => {}
        Expr::Local(i) => {
            let slot = *i;
            if slot < 128 {
                let bit = 1u128 << slot;
                if slot >= protected_up_to && (*used_after & bit) == 0 {
                    *e = Expr::MoveLocal(slot);
                }
                *used_after |= bit;
            }
        }
        Expr::If(c, t, f) => {
            let mut used_f = *used_after;
            mark_moves(f, &mut used_f, protected_up_to);
            mark_moves(t, used_after, protected_up_to);
            *used_after |= used_f;
            mark_moves(c, used_after, protected_up_to);
        }
        Expr::Do(es) | Expr::VecLit(es) | Expr::SetLit(es) => {
            for x in es.iter_mut().rev() {
                mark_moves(x, used_after, protected_up_to);
            }
        }
        Expr::MapLit(kvs) => {
            for (k, v) in kvs.iter_mut().rev() {
                mark_moves(v, used_after, protected_up_to);
                mark_moves(k, used_after, protected_up_to);
            }
        }
        Expr::Let(bs, body) => {
            mark_moves(body, used_after, protected_up_to);
            for (_, init) in bs.iter_mut().rev() {
                mark_moves(init, used_after, protected_up_to);
            }
        }
        Expr::Loop(bs, body) => {
            let loop_min = bs.iter().map(|(s, _)| *s).min().unwrap_or(u32::MAX);
            let inner_protected = protected_up_to.max(loop_min);
            mark_moves(body, used_after, inner_protected);
            for (_, init) in bs.iter_mut().rev() {
                mark_moves(init, used_after, protected_up_to);
            }
        }
        Expr::Recur(_, args)
        | Expr::CallGlobal(_, args, _)
        | Expr::Prim(_, _, args, _)
        | Expr::MapOf(_, args, _) => {
            for x in args.iter_mut().rev() {
                mark_moves(x, used_after, protected_up_to);
            }
        }
        Expr::Call(f, args, _) => {
            for x in args.iter_mut().rev() {
                mark_moves(x, used_after, protected_up_to);
            }
            mark_moves(f, used_after, protected_up_to);
        }
        Expr::MakeFn(_, caps) => {
            for c in caps {
                if let Capture::Local(i) = c
                    && *i < 128
                {
                    *used_after |= 1u128 << *i;
                }
            }
        }
        Expr::Def(_, x) | Expr::DefOnce(_, x) | Expr::Throw(x) => {
            mark_moves(x, used_after, protected_up_to);
        }
        Expr::Try(body, catch, finally) => {
            if let Some(fin) = finally {
                mark_moves(fin, used_after, protected_up_to);
            }
            if let Some((_, h)) = catch {
                let mut used_catch = *used_after;
                mark_moves(h, &mut used_catch, protected_up_to);
                *used_after |= used_catch;
            }
            mark_moves(body, used_after, protected_up_to);
        }
    }
}

/// If `sym` is a host interop form (`Class/member`, `.method`, `.-field`,
/// `Class.`, `new`, `import`) that is not a known var, return a compile error.
fn interop_error(sym: &str) -> Option<String> {
    if sym.starts_with('.') {
        return Some(format!("host interop ({sym}) is not supported"));
    }
    let canon = canonical_name(sym);
    if (canon == "new" || canon == "import") && find_var(canon).is_none() {
        return Some(format!("host interop ({sym}) is not supported"));
    }
    if sym.ends_with('.')
        && sym.len() > 1
        && sym
            .rsplit('.')
            .nth(1)
            .is_some_and(|c| c.chars().next().is_some_and(|ch| ch.is_ascii_uppercase()))
        && find_var(sym).is_none()
    {
        return Some(format!("host interop ({sym}) is not supported"));
    }
    if sym.contains('/')
        && !sym.starts_with('/')
        && sym.len() > 1
        && let Some((ns, _)) = canon.split_once('/')
        && (!canon.starts_with("clojure.") || ns.starts_with("clojure.lang."))
        && find_var(canon).is_none()
        && (ns
            .rsplit('.')
            .next()
            .is_some_and(|c| c.chars().next().is_some_and(|ch| ch.is_ascii_uppercase()))
            || ns.starts_with("java.")
            || ns.starts_with("javax.")
            || ns.starts_with("clojure.lang."))
    {
        return Some(format!("host interop ({sym}) is not supported"));
    }
    None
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

/// The prim for a call of `var`, when it is one of core's own operators
/// (a game's own `add+` or `<` is called as any other function).
fn prim_of(var: &Rc<Var>) -> Option<Prim> {
    let name: &str = &var.name;
    let e = env();
    if !e.core.borrow().get(name).is_some_and(|c| Rc::ptr_eq(c, var)) {
        return None;
    }
    Some(match name {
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
    let e = env();
    if !e.core.borrow().get(name).is_some_and(|c| Rc::ptr_eq(c, var)) {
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

/// An argument that can be read without evaluating (or cloning) it.
#[inline(always)]
fn in_place<'a>(e: &'a Expr, frame: &'a [Value], up: &'a [Value]) -> Option<&'a Value> {
    match e {
        Expr::Local(i) => Some(&frame[*i as usize]),
        Expr::Const(v) => Some(v),
        Expr::Up(i) => Some(&up[*i as usize]),
        _ => None,
    }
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
