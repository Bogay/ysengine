//! The register VM: how ysc runs code (design: "A faster YS interpreter
//! core"). It replaced the tree evaluator in 0.5.0; `tests/vm.rs` checks it
//! against the tree evaluator's recorded answers (`tests/vm.golden`).
//!
//! Each arity's `Expr` tree compiles, on its first call, to a flat list of
//! [`Op`]s over numbered registers: the frame's slots first, then
//! temporaries. Operands that are locals, constants or captured values are
//! read in place. Calls pass their arguments as a slice of registers, so a
//! native gets them without a copy and a closure's frame is filled by
//! moving them. Frames live in one stack of register windows per thread
//! ([`invoke`]), not in a vector per call.
//!
//! A `try`'s body, handler and `finally` are codes of their own
//! ([`Op::Try`]) on the same registers, so a throw out of the body is caught
//! where it returns. Top-level forms compile and run the same way as
//! function bodies ([`eval_top`]).
//!
//! The profiler sees each closure call (`hook_enter` in `vcall` and
//! `call_closure`). With the debugger on, a
//! function runs its debug code (`Arity::debug_code`): the same body with a
//! [`Op::DebugHere`] before each call's arguments and a [`Op::DebugCallPos`]
//! before the call, operators compiled as plain calls and arguments read in
//! order, so it stops where the tree evaluator stops and sees the same
//! locals.
//!
//! Results, errors, error positions, the time limit (fuel per call and per
//! `recur`) and the stack budget are the tree evaluator's.

use crate::eval::{
    call_mut, depth_enter, env_unbound, prim_fast, spend, stopped, Arity, Capture, Closure, Expr,
    Flow, FnProto, Function, Prim, R,
};
use crate::map::{FieldCache, Map};
use crate::value::{Set, Value, Var};
use std::rc::Rc;

// ---------------------------------------------------------------- code

/// Where an operand is read from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Src {
    /// A register.
    R(u32),
    /// A constant of the function.
    K(u32),
    /// A captured value.
    U(u32),
}

#[derive(Debug)]
pub enum Op {
    /// dst = a clone of src.
    Load { dst: u32, src: Src },
    /// dst = r, leaving nil in r (the local's last use).
    Take { dst: u32, r: u32 },
    Global { dst: u32, var: u32, pos: u32 },
    Jump(u32),
    JumpIfNot { c: Src, to: u32 },
    /// `if (a < b)` and the other compares: jump to `to` when false.
    CmpJump { op: Prim, a: Src, b: Src, to: u32, var: u32, pos: u32 },
    Prim { op: Prim, dst: u32, a: Src, b: Src, var: u32, pos: u32 },
    /// `a.k` (`get+` with the symbol `consts[key]`), through `caches[cache]`.
    GetSym { dst: u32, a: Src, key: u32, cache: u32, var: u32, pos: u32 },
    /// `a.b` with a key that isn't a symbol: `v.0`, `v.$i`. `free` as in `Nth`.
    Index { free: u8, dst: u32, a: Src, b: Src, var: u32, pos: u32 },
    /// `nth(a b)`. Bits of `free`: 1 when `a`'s register isn't read again, 2
    /// for `b`'s; here also 4 for `nth(a b nil)`, which `[x y] =: a` makes.
    Nth { free: u8, dst: u32, a: Src, b: Src, var: u32, pos: u32 },
    /// `get(a b)`.
    Get { free: u8, dst: u32, a: Src, b: Src, var: u32, pos: u32 },
    /// `a == b`.
    Eq { free: u8, dst: u32, a: Src, b: Src, var: u32, pos: u32 },
    /// `if (a == b)`: jump to `to` when false.
    EqJump { free: u8, a: Src, b: Src, to: u32, var: u32, pos: u32 },
    /// A call of a global with the `n` arguments in registers `start..`.
    CallG { dst: u32, var: u32, start: u32, n: u32, pos: u32 },
    /// A call of the function in register `f`.
    Call { dst: u32, f: u32, start: u32, n: u32, pos: u32 },
    /// A small map from the keys in `key_lists[keys]` and `n` values.
    MapOf { dst: u32, keys: u32, start: u32, n: u32 },
    /// Move registers `start..` into the slots `slot_lists[slots]`, then go to `head`.
    Recur { start: u32, slots: u32, head: u32 },
    MakeFn { dst: u32, proto: u32 },
    VecLit { dst: u32, start: u32, n: u32 },
    /// Keys and values alternate in registers `start..start + 2n`.
    MapLit { dst: u32, start: u32, n: u32 },
    SetLit { dst: u32, start: u32, n: u32 },
    Def { dst: u32, var: u32, src: u32 },
    Throw(u32),
    /// `try`: run `subs[body]`; a throw out of it, when there is a handler,
    /// goes into register `slot` and `subs[handler]` runs; `subs[finally]`
    /// runs after either (`NONE`: no handler or finally). A `recur` in the
    /// handler or the finally (the compiler lets those reach the enclosing
    /// loop; only the body can't) goes to `head`, or out of this code when
    /// it is a `try`'s too (`head` is `NONE`).
    Try { dst: u32, body: u32, slot: u32, handler: u32, finally: u32, head: u32 },
    /// `defonce`: when `vars[var]` is bound, dst = the var and go to `skip`.
    DefOnce { dst: u32, var: u32, skip: u32 },
    Ret(Src),
    /// The debugger: a call expression at `pos` is about to run its arguments.
    DebugHere(u32),
    /// The debugger: the call at `pos` is being made.
    DebugCallPos(u32),
}

/// A function body compiled for the VM (`Arity::code`).
pub struct Code {
    ops: Vec<Op>,
    consts: Vec<Value>,
    vars: Vec<Rc<Var>>,
    slot_lists: Vec<Vec<u32>>,
    key_lists: Vec<Vec<Value>>,
    /// One per `Op::GetSym`.
    caches: Vec<FieldCache>,
    protos: Vec<(Rc<FnProto>, Vec<Capture>)>,
    /// The codes of `try`s (`Op::Try`), on this code's registers.
    subs: Vec<Code>,
    /// Registers a call needs: the frame's slots and the temporaries.
    pub nregs: usize,
    /// Whether the fn's own slot (a named fn's name) is read.
    self_used: bool,
}

impl Code {
    /// Does any op read register `s`?
    fn reads(&self, s: u32) -> bool {
        let r = |x: &Src| *x == Src::R(s);
        self.ops.iter().any(|op| match op {
            Op::MakeFn { .. } | Op::DebugHere(_) => true,
            Op::Take { r: x, .. } => *x == s,
            Op::Load { src, .. } | Op::JumpIfNot { c: src, .. } | Op::Ret(src) | Op::GetSym { a: src, .. } => r(src),
            Op::Prim { a, b, .. } | Op::CmpJump { a, b, .. } | Op::Index { a, b, .. } | Op::Nth { a, b, .. }
            | Op::Get { a, b, .. } | Op::Eq { a, b, .. } | Op::EqJump { a, b, .. } => r(a) || r(b),
            Op::Call { f, .. } => *f == s,
            _ => false,
        }) || self.subs.iter().any(|c| c.reads(s))
    }

    /// The ops, one per line (`GAY_YSC_VM_DUMP=1` prints them as functions compile).
    pub fn listing(&self) -> String {
        let mut s = String::new();
        for (i, op) in self.ops.iter().enumerate() {
            s.push_str(&format!("{i:4} {op:?}\n"));
        }
        s
    }
}

// ---------------------------------------------------------------- compiler

struct C {
    code: Code,
    /// The first free register.
    top: u32,
    /// Where `recur` goes: the innermost loop's head, or the body's start.
    heads: Vec<u32>,
    /// Debug code: stops at each call (see the module's notes).
    debug: bool,
}

/// No handler or finally in an `Op::Try`; no loop head in a `try`'s code:
/// a `recur` there to a loop outside it leaves the code as `Flow::Recur`,
/// and the `Op::Try` that ran it goes to the loop's head.
const NONE: u32 = u32::MAX;

fn new_code(nregs: usize) -> Code {
    Code {
        ops: Vec::new(),
        consts: Vec::new(),
        vars: Vec::new(),
        slot_lists: Vec::new(),
        key_lists: Vec::new(),
        caches: Vec::new(),
        protos: Vec::new(),
        subs: Vec::new(),
        nregs,
        self_used: false,
    }
}

/// Compile an arity's body (`debug`: its debug code).
pub fn compile(ar: &Arity, name: &str, debug: bool) -> Code {
    let mut code = compile_expr(&ar.body, ar.nslots, debug);
    code.self_used = ar.self_slot.is_some_and(|s| code.reads(s));
    if std::env::var("GAY_YSC_VM_DUMP").is_ok() {
        let what = if debug { ", debug" } else { "" };
        eprintln!("-- {name}/{} ({} registers{what})\n{}", ar.nfixed, code.nregs, code.listing());
    }
    code
}

/// Compile `e` over `nslots` frame slots: a body that returns its value.
fn compile_expr(e: &Expr, nslots: usize, debug: bool) -> Code {
    let mut c = C { code: new_code(nslots), top: nslots as u32, heads: vec![0], debug };
    let r = c.alloc();
    c.expr(e, r);
    c.emit(Op::Ret(Src::R(r)));
    c.code
}

/// Run a top-level form, compiled with `nslots` frame slots.
pub fn eval_top(e: &Expr, nslots: usize) -> R<Value> {
    let code = compile_expr(e, nslots, crate::eval::debugging());
    let (p, was) = STACK.with(|s| s.borrow_mut().push(code.nregs));
    let window = Window { p, n: code.nregs, was };
    // SAFETY: as in `invoke`: the window is this run's alone until it drops.
    let regs = unsafe { std::slice::from_raw_parts_mut(window.p, window.n) };
    run(&code, regs, &[])
}

impl C {
    fn alloc(&mut self) -> u32 {
        let r = self.top;
        self.top += 1;
        self.code.nregs = self.code.nregs.max(self.top as usize);
        r
    }
    /// `n` registers in a row.
    fn alloc_n(&mut self, n: usize) -> u32 {
        let start = self.top;
        for _ in 0..n {
            self.alloc();
        }
        start
    }
    fn konst(&mut self, v: &Value) -> u32 {
        self.code.consts.push(v.clone());
        (self.code.consts.len() - 1) as u32
    }
    fn var(&mut self, v: &Rc<Var>) -> u32 {
        if let Some(i) = self.code.vars.iter().position(|x| Rc::ptr_eq(x, v)) {
            return i as u32;
        }
        self.code.vars.push(v.clone());
        (self.code.vars.len() - 1) as u32
    }
    fn pc(&self) -> u32 {
        self.code.ops.len() as u32
    }
    fn emit(&mut self, op: Op) {
        self.code.ops.push(op);
    }

    /// An operand: read in place when it is a local, a constant or a
    /// captured value, else computed into a temporary (which the caller
    /// frees).
    fn src(&mut self, e: &Expr) -> Src {
        match e {
            Expr::Local(i) | Expr::MoveLocal(i) => Src::R(*i),
            Expr::Const(v) => Src::K(self.konst(v)),
            Expr::Up(i) => Src::U(*i),
            _ => {
                let t = self.alloc();
                self.expr(e, t);
                Src::R(t)
            }
        }
    }

    /// The two operands of a prim, in order. A local read in place as the
    /// first is copied out first when the second moves it away
    /// (`acc - int(acc)`), as the tree evaluator would have read it.
    fn src2(&mut self, a: &Expr, b: &Expr) -> (Src, Src) {
        if let Expr::Local(i) | Expr::MoveLocal(i) = a
            && !matches!(b, Expr::Local(_) | Expr::MoveLocal(_))
            && uses(b, *i) == Use::Takes
        {
            let t = self.alloc();
            self.emit(Op::Load { dst: t, src: Src::R(*i) });
            return (Src::R(t), self.src(b));
        }
        (self.src(a), self.src(b))
    }

    /// Compute `args` into registers in a row; returns the first.
    ///
    /// Plain locals are read last (reading a local has no effect), so a
    /// local whose last use is in this call is moved, not cloned:
    /// `assoc(f "x" (f.x + 1))` then updates `f` in place.
    fn args(&mut self, args: &[Expr]) -> u32 {
        let start = self.alloc_n(args.len());
        let mut late = Vec::new();
        for (i, a) in args.iter().enumerate() {
            if !self.debug
                && let Expr::Local(slot) | Expr::MoveLocal(slot) = a
            {
                let mut moved = matches!(a, Expr::MoveLocal(_));
                let mut ok = true;
                for (j, b) in args.iter().enumerate() {
                    if j == i {
                        continue;
                    }
                    match uses(b, *slot) {
                        Use::None => {}
                        Use::Ref => moved |= last_ref(b, *slot),
                        Use::Takes => ok = false,
                    }
                }
                if ok {
                    late.push((i, *slot, moved));
                    continue;
                }
            }
            let mark = self.top;
            self.expr(a, start + i as u32);
            self.top = mark;
        }
        for (i, slot, moved) in late {
            let dst = start + i as u32;
            self.emit(if moved { Op::Take { dst, r: slot } } else { Op::Load { dst, src: Src::R(slot) } });
        }
        start
    }

    /// Compute each of `xs` into registers in a row, in order; returns the first.
    fn in_row(&mut self, xs: &[&Expr]) -> u32 {
        let start = self.alloc_n(xs.len());
        for (i, x) in xs.iter().enumerate() {
            let mark = self.top;
            self.expr(x, start + i as u32);
            self.top = mark;
        }
        start
    }

    /// Compile `e` as a code of its own on this code's registers (a `try`'s
    /// body, handler or finally), above the registers in use here.
    fn sub(&mut self, e: &Expr) -> u32 {
        let mut c = C { code: new_code(self.code.nregs), top: self.top, heads: vec![NONE], debug: self.debug };
        let r = c.alloc();
        c.expr(e, r);
        c.emit(Op::Ret(Src::R(r)));
        self.code.nregs = self.code.nregs.max(c.code.nregs);
        self.code.subs.push(c.code);
        (self.code.subs.len() - 1) as u32
    }

    /// The two branches of an `if` whose jump is op `j`.
    fn if_branches(&mut self, j: u32, t: &Expr, f: &Expr, dst: u32) {
        self.expr(t, dst);
        let jend = self.pc();
        self.emit(Op::Jump(0));
        let else_pc = self.pc();
        self.expr(f, dst);
        let end = self.pc();
        if let Op::JumpIfNot { to, .. } | Op::CmpJump { to, .. } | Op::EqJump { to, .. } = &mut self.code.ops[j as usize] {
            *to = else_pc;
        }
        self.code.ops[jend as usize] = Op::Jump(end);
    }

    /// The operands of an op that answers a core native's call, read in
    /// place, and its `free`: a value nobody reads again is dropped with the
    /// call, as the native would, so that what it holds can change in place.
    /// `a`'s last read may be inside `b`: `nth(v v.n)`.
    fn src2_free(&mut self, a: &Expr, b: &Expr) -> (Src, Src, u8) {
        let (sa, sb) = self.src2(a, b);
        let again = |e: &Expr, s: Src| matches!(e, Expr::Local(i) if s == Src::R(*i) && !last_ref(b, *i));
        let bit = |e: &Expr, s: Src, bit: u8| if matches!(s, Src::R(_)) && !again(e, s) { bit } else { 0 };
        (sa, sb, bit(a, sa, 1) | bit(b, sb, 2))
    }

    fn call_global(&mut self, v: &Rc<Var>, args: &[Expr], pos: u32, dst: u32) {
        let direct = match (&*v.name, args) {
            ("nth", [a, b]) => Some((a, b, 0)),
            ("nth", [a, b, Expr::Const(Value::Nil)]) => Some((a, b, NIL)),
            ("get" | "=", [a, b]) => Some((a, b, 0)),
            _ => None,
        };
        if !self.debug
            && let Some((a, b, more)) = direct
            && crate::eval::is_core(v)
        {
            let (a, b, free) = self.src2_free(a, b);
            let var = self.var(v);
            let free = free | more;
            self.emit(match &*v.name {
                "nth" => Op::Nth { free, dst, a, b, var, pos },
                "get" => Op::Get { free, dst, a, b, var, pos },
                _ => Op::Eq { free, dst, a, b, var, pos },
            });
            return;
        }
        if self.debug {
            self.emit(Op::DebugHere(pos));
        }
        let start = self.args(args);
        let var = self.var(v);
        if self.debug {
            self.emit(Op::DebugCallPos(pos));
        }
        self.emit(Op::CallG { dst, var, start, n: args.len() as u32, pos });
    }

    /// Compile `e` so that its value ends up in register `dst`.
    fn expr(&mut self, e: &Expr, dst: u32) {
        let mark = self.top;
        match e {
            Expr::Const(v) => {
                let k = self.konst(v);
                self.emit(Op::Load { dst, src: Src::K(k) });
            }
            Expr::Local(i) => {
                if *i != dst {
                    self.emit(Op::Load { dst, src: Src::R(*i) })
                }
            }
            Expr::MoveLocal(i) => {
                if *i != dst {
                    self.emit(Op::Take { dst, r: *i })
                }
            }
            Expr::Up(i) => self.emit(Op::Load { dst, src: Src::U(*i) }),
            Expr::Global(v, pos) => {
                let var = self.var(v);
                self.emit(Op::Global { dst, var, pos: *pos });
            }
            Expr::If(c, t, f) => {
                let j = if !self.debug
                    && let Expr::Prim(op @ (Prim::Lt | Prim::Gt | Prim::Le | Prim::Ge), v, args, pos) = &**c
                {
                    let (a, b) = self.src2(&args[0], &args[1]);
                    let var = self.var(v);
                    let j = self.pc();
                    self.emit(Op::CmpJump { op: *op, a, b, to: 0, var, pos: *pos });
                    j
                } else if !self.debug
                    && let Expr::CallGlobal(v, args, pos) = &**c
                    && let [a, b] = &args[..]
                    && &*v.name == "="
                    && crate::eval::is_core(v)
                {
                    let (a, b, free) = self.src2_free(a, b);
                    let var = self.var(v);
                    let j = self.pc();
                    self.emit(Op::EqJump { free, a, b, to: 0, var, pos: *pos });
                    j
                } else {
                    let cs = self.src(c);
                    let j = self.pc();
                    self.emit(Op::JumpIfNot { c: cs, to: 0 });
                    j
                };
                self.top = mark;
                self.if_branches(j, t, f, dst);
            }
            Expr::Do(es) => {
                let n = es.len();
                for (i, x) in es.iter().enumerate() {
                    if i + 1 == n {
                        self.expr(x, dst);
                    } else {
                        let t = self.alloc();
                        self.expr(x, t);
                        self.top = mark;
                    }
                }
                if n == 0 {
                    let k = self.konst(&Value::Nil);
                    self.emit(Op::Load { dst, src: Src::K(k) });
                }
            }
            Expr::Let(bs, body) => {
                for (slot, x) in bs {
                    self.expr(x, *slot);
                }
                self.expr(body, dst);
            }
            Expr::Loop(bs, body) => {
                for (slot, x) in bs {
                    self.expr(x, *slot);
                }
                let head = self.pc();
                self.heads.push(head);
                self.expr(body, dst);
                self.heads.pop();
            }
            Expr::Recur(slots, args) => {
                let xs: Vec<&Expr> = args.iter().collect();
                let start = self.in_row(&xs);
                self.code.slot_lists.push(slots.clone());
                let sl = (self.code.slot_lists.len() - 1) as u32;
                let head = *self.heads.last().unwrap();
                self.emit(Op::Recur { start, slots: sl, head });
            }
            Expr::MakeFn(proto, caps) => {
                let caps = caps
                    .iter()
                    .map(|c| match c {
                        Capture::Local(i) => Capture::Local(*i),
                        Capture::Up(i) => Capture::Up(*i),
                    })
                    .collect();
                self.code.protos.push((proto.clone(), caps));
                let p = (self.code.protos.len() - 1) as u32;
                self.emit(Op::MakeFn { dst, proto: p });
            }
            Expr::CallGlobal(v, args, pos) => self.call_global(v, args, *pos, dst),
            // The debugger steps through operators and map literals as the
            // calls they are.
            Expr::Prim(_, v, args, pos) | Expr::MapOf(v, args, pos) if self.debug => {
                self.call_global(v, args, *pos, dst)
            }
            Expr::Prim(Prim::GetSym, v, args, pos) if matches!(&args[1], Expr::Const(Value::Sym(_))) => {
                let a = self.src(&args[0]);
                let key = self.src(&args[1]);
                let Src::K(key) = key else { unreachable!("a constant") };
                let var = self.var(v);
                self.code.caches.push(FieldCache::default());
                let cache = (self.code.caches.len() - 1) as u32;
                self.emit(Op::GetSym { dst, a, key, cache, var, pos: *pos });
            }
            Expr::Prim(Prim::GetSym, v, args, pos) => {
                let (a, b) = self.src2(&args[0], &args[1]);
                // Only a temporary: a local read by a prim may be moved later (`last_ref`).
                let temp = |e: &Expr, bit| if matches!(e, Expr::Local(_) | Expr::MoveLocal(_)) { 0 } else { bit };
                let free = temp(&args[0], 1) | temp(&args[1], 2);
                let var = self.var(v);
                self.emit(Op::Index { free, dst, a, b, var, pos: *pos });
            }
            Expr::Prim(op, v, args, pos) => {
                let (a, b) = self.src2(&args[0], &args[1]);
                let var = self.var(v);
                self.emit(Op::Prim { op: *op, dst, a, b, var, pos: *pos });
            }
            Expr::MapOf(_, args, _) => {
                let keys: Vec<Value> = args
                    .as_chunks::<2>().0.iter()
                    .map(|kv| match &kv[0] {
                        Expr::Const(k) => k.clone(),
                        _ => unreachable!("map_of checked the keys"),
                    })
                    .collect();
                let vals: Vec<&Expr> = args.as_chunks::<2>().0.iter().map(|kv| &kv[1]).collect();
                let start = self.in_row(&vals);
                self.code.key_lists.push(keys);
                let kl = (self.code.key_lists.len() - 1) as u32;
                self.emit(Op::MapOf { dst, keys: kl, start, n: vals.len() as u32 });
            }
            Expr::Call(f, args, pos) => {
                if self.debug {
                    self.emit(Op::DebugHere(*pos));
                }
                let fr = self.alloc();
                self.expr(f, fr);
                let start = self.args(args);
                if self.debug {
                    self.emit(Op::DebugCallPos(*pos));
                }
                self.emit(Op::Call { dst, f: fr, start, n: args.len() as u32, pos: *pos });
            }
            Expr::Def(v, x) => {
                let var = self.var(v);
                let t = self.alloc();
                self.expr(x, t);
                self.emit(Op::Def { dst, var, src: t });
            }
            Expr::Throw(x) => {
                let t = self.alloc();
                self.expr(x, t);
                self.emit(Op::Throw(t));
            }
            Expr::VecLit(xs) => {
                let xs: Vec<&Expr> = xs.iter().collect();
                let start = self.in_row(&xs);
                self.emit(Op::VecLit { dst, start, n: xs.len() as u32 });
            }
            Expr::SetLit(xs) => {
                let xs: Vec<&Expr> = xs.iter().collect();
                let start = self.in_row(&xs);
                self.emit(Op::SetLit { dst, start, n: xs.len() as u32 });
            }
            Expr::MapLit(kvs) => {
                let xs: Vec<&Expr> = kvs.iter().flat_map(|(k, v)| [k, v]).collect();
                let start = self.in_row(&xs);
                self.emit(Op::MapLit { dst, start, n: kvs.len() as u32 });
            }
            Expr::DefOnce(v, x) => {
                let var = self.var(v);
                let j = self.pc();
                self.emit(Op::DefOnce { dst, var, skip: 0 });
                let t = self.alloc();
                self.expr(x, t);
                self.emit(Op::Def { dst, var, src: t });
                let end = self.pc();
                if let Op::DefOnce { skip, .. } = &mut self.code.ops[j as usize] {
                    *skip = end;
                }
            }
            Expr::Try(body, catch, finally) => {
                let b = self.sub(body);
                let (slot, handler) = match catch {
                    Some((slot, h)) => (*slot, self.sub(h)),
                    None => (NONE, NONE),
                };
                let finally = finally.as_ref().map_or(NONE, |f| self.sub(f));
                let head = *self.heads.last().unwrap();
                self.emit(Op::Try { dst, body: b, slot, handler, finally, head });
            }
        }
        self.top = mark;
    }
}

/// How an expression reads a local.
#[derive(PartialEq)]
enum Use {
    None,
    /// Only as an operand of a prim, read in place.
    Ref,
    /// Some other way (cloned or moved), or not known.
    Takes,
}

/// How `e` reads local `slot`.
fn uses(e: &Expr, slot: u32) -> Use {
    fn join(a: Use, b: Use) -> Use {
        match (a, b) {
            (Use::Takes, _) | (_, Use::Takes) => Use::Takes,
            (Use::Ref, _) | (_, Use::Ref) => Use::Ref,
            _ => Use::None,
        }
    }
    match e {
        Expr::Const(_) | Expr::Up(_) | Expr::Global(..) => Use::None,
        Expr::Local(i) | Expr::MoveLocal(i) => {
            if *i == slot { Use::Takes } else { Use::None }
        }
        Expr::Prim(_, _, args, _) => {
            let mut u = Use::None;
            for a in args {
                u = join(u, match a {
                    Expr::Local(i) | Expr::MoveLocal(i) if *i == slot => Use::Ref,
                    other => uses(other, slot),
                });
            }
            u
        }
        Expr::CallGlobal(_, args, _) | Expr::MapOf(_, args, _) => {
            args.iter().fold(Use::None, |u, a| join(u, uses(a, slot)))
        }
        Expr::If(c, t, f) => join(join(uses(c, slot), uses(t, slot)), uses(f, slot)),
        _ => Use::Takes,
    }
}

/// Whether `e` holds the last use of `slot` (its `MoveLocal`) as an operand
/// read in place.
fn last_ref(e: &Expr, slot: u32) -> bool {
    match e {
        Expr::Prim(_, _, args, _) => args.iter().any(|a| match a {
            Expr::MoveLocal(i) => *i == slot,
            other => last_ref(other, slot),
        }),
        Expr::CallGlobal(_, args, _) | Expr::MapOf(_, args, _) => args.iter().any(|a| last_ref(a, slot)),
        Expr::If(c, t, f) => last_ref(c, slot) || last_ref(t, slot) || last_ref(f, slot),
        _ => false,
    }
}

// ---------------------------------------------------------------- running

#[inline(always)]
fn get<'a>(s: Src, regs: &'a [Value], consts: &'a [Value], up: &'a [Value]) -> &'a Value {
    match s {
        Src::R(i) => &regs[i as usize],
        Src::K(i) => &consts[i as usize],
        Src::U(i) => &up[i as usize],
    }
}

#[inline(always)]
fn take(v: &mut Value) -> Value {
    std::mem::replace(v, Value::Nil)
}

/// Write a value over a register, skipping the drop when the register
/// holds nothing on the heap.
#[inline(always)]
fn put(slot: &mut Value, v: Value) {
    if matches!(slot, Value::Nil | Value::Bool(_) | Value::Int(_) | Value::Float(_)) {
        // SAFETY: the old value owns nothing, so not dropping it leaks nothing.
        unsafe { std::ptr::write(slot, v) }
    } else {
        *slot = v;
    }
}

// What `Op::Index`, `Op::Nth`, `Op::Get` and `Op::Eq` answer, apart from `run`:
// with their code in it, its loop is slower in a browser for every op.

/// `x.k`, as the native `get+` answers it.
#[inline(never)]
fn index_of(v: &Rc<Var>, x: &Value, k: &Value, pos: u32) -> R<Value> {
    if !v.bound.get() {
        return Err(env_unbound(v, pos));
    }
    if let (Value::Vec(x), Value::Int(i)) = (x, k)
        && *i >= 0
        && let Some(r) = x.get(*i as usize)
    {
        return Ok(r.clone());
    }
    crate::core::collections::get_plus(x, k).map_err(|e| e.at(pos, &v.name))
}

/// `nth(x i)`, or `nth(x i nil)` when `free` has `NIL`.
#[inline(never)]
fn nth_of(v: &Rc<Var>, x: &Value, i: &Value, free: u8, pos: u32) -> R<Value> {
    if !v.bound.get() {
        return Err(env_unbound(v, pos));
    }
    let hit = match (x, i) {
        (Value::Vec(x), Value::Int(i)) if *i >= 0 => x.get(*i as usize),
        (Value::List(x), Value::Int(i)) if *i >= 0 => x.as_slice().get(*i as usize),
        _ => None,
    };
    match hit {
        Some(r) => Ok(r.clone()),
        None => crate::core::nth(x, i, (free & NIL != 0).then_some(Value::Nil)).map_err(|e| e.at(pos, &v.name)),
    }
}

/// `get(m k)`.
#[inline(never)]
fn get_of(v: &Rc<Var>, m: &Value, k: &Value, pos: u32) -> R<Value> {
    if !v.bound.get() {
        return Err(env_unbound(v, pos));
    }
    Ok(crate::core::get3(m, k, Value::Nil))
}

/// `a == b`.
#[inline(never)]
fn same(v: &Rc<Var>, a: &Value, b: &Value, pos: u32) -> R<bool> {
    if !v.bound.get() {
        return Err(env_unbound(v, pos));
    }
    Ok(match (a, b) {
        (Value::Int(a), Value::Int(b)) => a == b,
        (Value::Nil, Value::Nil) => true,
        (Value::Str(a), Value::Str(b)) if Rc::ptr_eq(a, b) => true,
        _ => a == b,
    })
}

/// A native's Rust function, copied out of its var's value.
enum Native {
    Reads(crate::eval::NativeFn),
    Takes(crate::eval::NativeFnMut),
}

/// The Rust function to call for `f` with `n` arguments, when `f` is a native
/// that takes that many.
#[inline(always)]
fn native_of(f: &Value, n: usize) -> Option<Native> {
    let Value::Fn(f) = f else { return None };
    match &**f {
        Function::Native(_, f, min) if n >= *min as usize => Some(Native::Reads(*f)),
        Function::NativeMut(_, f, min) if n >= *min as usize => Some(Native::Takes(*f)),
        _ => None,
    }
}

/// The bit of `Op::Nth`'s `free` for a third argument that is nil.
const NIL: u8 = 4;

/// Drop the operands that an op's `free` names.
#[inline(always)]
fn release(free: u8, a: Src, b: Src, regs: &mut [Value]) {
    if free & 1 != 0 && let Src::R(i) = a {
        put(&mut regs[i as usize], Value::Nil);
    }
    if free & 2 != 0 && let Src::R(i) = b {
        put(&mut regs[i as usize], Value::Nil);
    }
}

/// Call a prim's native (the slow road: not numbers, an overflow, a NaN ...).
#[cold]
fn prim_native(v: &Rc<Var>, a: &Value, b: &Value, pos: u32) -> R<Value> {
    let f = v.value.borrow().clone();
    let mut args = [a.clone(), b.clone()];
    call_mut(&f, &mut args).map_err(|e| e.at(pos, &v.name))
}

/// Run compiled code on `regs` (its window: the frame's slots, then the
/// temporaries), with the closure's captured values `up`.
pub fn run(code: &Code, regs: &mut [Value], up: &[Value]) -> R<Value> {
    let ops = &code.ops[..];
    let consts = &code.consts[..];
    let mut pc = 0usize;
    loop {
        match &ops[pc] {
            Op::Load { dst, src } => {
                let v = get(*src, regs, consts, up).clone();
                regs[*dst as usize] = v;
            }
            Op::Take { dst, r } => {
                let v = take(&mut regs[*r as usize]);
                regs[*dst as usize] = v;
            }
            Op::Global { dst, var, pos } => {
                let v = &code.vars[*var as usize];
                if !v.bound.get() {
                    return Err(env_unbound(v, *pos));
                }
                regs[*dst as usize] = v.value.borrow().clone();
            }
            Op::Jump(to) => {
                pc = *to as usize;
                continue;
            }
            Op::JumpIfNot { c, to } => {
                if !get(*c, regs, consts, up).truthy() {
                    pc = *to as usize;
                    continue;
                }
            }
            Op::CmpJump { op, a, b, to, var, pos } => {
                let v = &code.vars[*var as usize];
                if !v.bound.get() {
                    return Err(env_unbound(v, *pos));
                }
                let x = get(*a, regs, consts, up);
                let y = get(*b, regs, consts, up);
                let t = match num(*op, x, y) {
                    Some(N::B(t)) => t,
                    _ => prim_native(v, x, y, *pos)?.truthy(),
                };
                if !t {
                    pc = *to as usize;
                    continue;
                }
            }
            Op::Prim { op, dst, a, b, var, pos } => {
                let v = &code.vars[*var as usize];
                if !v.bound.get() {
                    return Err(env_unbound(v, *pos));
                }
                let x = get(*a, regs, consts, up);
                let y = get(*b, regs, consts, up);
                let r = match num(*op, x, y) {
                    Some(N::I(i)) => Value::Int(i),
                    Some(N::F(f)) => Value::Float(f),
                    Some(N::B(b)) => Value::Bool(b),
                    None => match prim_fast(*op, x, y) {
                        Some(r) => r,
                        None => prim_native(v, x, y, *pos)?,
                    },
                };
                put(&mut regs[*dst as usize], r);
            }
            Op::GetSym { dst, a, key, cache, var, pos } => {
                let v = &code.vars[*var as usize];
                if !v.bound.get() {
                    return Err(env_unbound(v, *pos));
                }
                let x = get(*a, regs, consts, up);
                let k = &consts[*key as usize];
                let hit = match (x, k) {
                    (Value::Map(m), Value::Sym(s)) => m.get_sym_cached(s, &code.caches[*cache as usize]),
                    _ => None,
                };
                let r = match hit {
                    Some(r) => r,
                    None => index_of(v, x, k, *pos)?,
                };
                put(&mut regs[*dst as usize], r);
            }
            Op::Index { free, dst, a, b, var, pos } => {
                let r = index_of(&code.vars[*var as usize], get(*a, regs, consts, up), get(*b, regs, consts, up), *pos)?;
                release(*free, *a, *b, regs);
                put(&mut regs[*dst as usize], r);
            }
            Op::Nth { free, dst, a, b, var, pos } => {
                let r = nth_of(&code.vars[*var as usize], get(*a, regs, consts, up), get(*b, regs, consts, up), *free, *pos)?;
                release(*free, *a, *b, regs);
                put(&mut regs[*dst as usize], r);
            }
            Op::Get { free, dst, a, b, var, pos } => {
                let r = get_of(&code.vars[*var as usize], get(*a, regs, consts, up), get(*b, regs, consts, up), *pos)?;
                release(*free, *a, *b, regs);
                put(&mut regs[*dst as usize], r);
            }
            Op::Eq { free, dst, a, b, var, pos } => {
                let t = same(&code.vars[*var as usize], get(*a, regs, consts, up), get(*b, regs, consts, up), *pos)?;
                release(*free, *a, *b, regs);
                put(&mut regs[*dst as usize], Value::Bool(t));
            }
            Op::EqJump { free, a, b, to, var, pos } => {
                let t = same(&code.vars[*var as usize], get(*a, regs, consts, up), get(*b, regs, consts, up), *pos)?;
                release(*free, *a, *b, regs);
                if !t {
                    pc = *to as usize;
                    continue;
                }
            }
            Op::CallG { dst, var, start, n, pos } => {
                let v = &code.vars[*var as usize];
                if !v.bound.get() {
                    return Err(env_unbound(v, *pos));
                }
                let (s, e) = (*start as usize, (*start + *n) as usize);
                let args = &mut regs[s..e];
                // Not under the borrow: the call may redefine the var.
                let native = native_of(&v.value.borrow(), args.len());
                let r = match native {
                    Some(Native::Reads(f)) => f(args),
                    Some(Native::Takes(f)) => f(args),
                    None => {
                        let f = v.value.borrow().clone();
                        vcall(&f, args)
                    }
                }
                .map_err(|e| e.at(*pos, &v.name));
                for x in &mut regs[s..e] {
                    put(x, Value::Nil);
                }
                regs[*dst as usize] = r?;
            }
            Op::Call { dst, f, start, n, pos } => {
                let fv = take(&mut regs[*f as usize]);
                let (s, e) = (*start as usize, (*start + *n) as usize);
                let r = vcall(&fv, &mut regs[s..e]).map_err(|e| match &fv {
                    Value::Fn(func) => e.at(*pos, &Rc::from(func.name())),
                    other => e.at(*pos, &Rc::from(other.type_name())),
                });
                for x in &mut regs[s..e] {
                    put(x, Value::Nil);
                }
                regs[*dst as usize] = r?;
            }
            Op::MapOf { dst, keys, start, n } => {
                let keys = &code.key_lists[*keys as usize];
                let s = *start as usize;
                let pairs: Vec<(Value, Value)> = keys
                    .iter()
                    .zip(regs[s..s + *n as usize].iter_mut())
                    .map(|(k, v)| (k.clone(), take(v)))
                    .collect();
                regs[*dst as usize] = Value::map(Map::from_distinct_small(pairs));
            }
            Op::Recur { start, slots, head } => {
                let slots = &code.slot_lists[*slots as usize];
                let s = *start as usize;
                for (i, slot) in slots.iter().enumerate() {
                    let v = take(&mut regs[s + i]);
                    regs[*slot as usize] = v;
                }
                if *head == NONE {
                    // Out of a `try`'s handler or finally, to a loop around
                    // the `try` (its `Op::Try` spends the fuel and jumps).
                    return Err(Flow::Recur);
                }
                spend()?;
                pc = *head as usize;
                continue;
            }
            Op::MakeFn { dst, proto } => {
                let (proto, caps) = &code.protos[*proto as usize];
                let captured = caps
                    .iter()
                    .map(|c| match c {
                        Capture::Local(i) => regs[*i as usize].clone(),
                        Capture::Up(i) => up[*i as usize].clone(),
                    })
                    .collect();
                regs[*dst as usize] = Value::Fn(Rc::new(Function::Closure(Closure {
                    proto: proto.clone(),
                    captured,
                })));
            }
            Op::VecLit { dst, start, n } => {
                let s = *start as usize;
                let v: Vec<Value> = regs[s..s + *n as usize].iter_mut().map(take).collect();
                regs[*dst as usize] = Value::vec(v);
            }
            Op::SetLit { dst, start, n } => {
                let s = *start as usize;
                let mut set = Set::default();
                for x in regs[s..s + *n as usize].iter_mut() {
                    set.insert(take(x));
                }
                regs[*dst as usize] = Value::Set(Rc::new(set));
            }
            Op::MapLit { dst, start, n } => {
                let s = *start as usize;
                let mut m = Map::with_capacity(*n as usize);
                for kv in regs[s..s + 2 * *n as usize].as_chunks_mut::<2>().0 {
                    let k = take(&mut kv[0]);
                    let v = take(&mut kv[1]);
                    m.insert(k, v);
                }
                regs[*dst as usize] = Value::map(m);
            }
            Op::Def { dst, var, src } => {
                let v = &code.vars[*var as usize];
                let val = take(&mut regs[*src as usize]);
                crate::eval::set(v, val);
                v.bound.set(true);
                regs[*dst as usize] = Value::Var(v.clone());
            }
            Op::Throw(r) => return Err(Flow::throw(take(&mut regs[*r as usize]))),
            Op::Try { dst, body, slot, handler, finally, head } => {
                let r = match run(&code.subs[*body as usize], regs, up) {
                    Err(Flow::Throw(ex)) if *handler != NONE && !stopped() => {
                        regs[*slot as usize] = ex.value;
                        run(&code.subs[*handler as usize], regs, up)
                    }
                    other => other,
                };
                let r = if *finally != NONE {
                    run(&code.subs[*finally as usize], regs, up).and(r)
                } else {
                    r
                };
                match r {
                    Ok(v) => regs[*dst as usize] = v,
                    Err(Flow::Recur) if *head != NONE => {
                        spend()?;
                        pc = *head as usize;
                        continue;
                    }
                    Err(e) => return Err(e),
                }
            }
            Op::DefOnce { dst, var, skip } => {
                let v = &code.vars[*var as usize];
                if v.bound.get() {
                    regs[*dst as usize] = Value::Var(v.clone());
                    pc = *skip as usize;
                    continue;
                }
            }
            Op::DebugHere(pos) => {
                crate::eval::debug_here(*pos, regs, up);
            }
            Op::DebugCallPos(pos) => crate::eval::debug_call_pos(true, *pos),
            Op::Ret(s) => {
                return Ok(match s {
                    Src::R(i) => take(&mut regs[*i as usize]),
                    other => get(*other, regs, consts, up).clone(),
                });
            }
        }
        pc += 1;
    }
}

/// A call made by VM code: natives directly, closures onto the VM, telling
/// the hooks (profiler, debugger) as `call_closure` does.
#[inline]
fn vcall(f: &Value, args: &mut [Value]) -> R<Value> {
    if let Value::Fn(func) = f {
        match &**func {
            Function::Native(_, nf, min) if args.len() >= *min as usize => return nf(args),
            Function::NativeMut(_, nf, min) if args.len() >= *min as usize => return nf(args),
            Function::Closure(c) => {
                let n = args.len();
                let ar = c
                    .proto
                    .arities
                    .iter()
                    .find(|a| !a.rest && a.nfixed == n)
                    .or_else(|| c.proto.arities.iter().find(|a| a.rest && n >= a.nfixed));
                if let Some(ar) = ar {
                    spend()?;
                    let _depth = depth_enter(ar.cost, &c.proto.name)?;
                    let hook = crate::eval::hook_enter(&c.proto, args);
                    return hook.ret(invoke(c, func, ar, args));
                }
            }
            Function::Kernel(k) => return k.call(args),
            _ => {}
        }
    }
    call_mut(f, args)
}

// ---------------------------------------------------------------- frames

/// The register windows of the VM calls on this thread, in segments that
/// never move: a window that doesn't fit in the current segment goes in
/// the next one, made as needed. Registers outside the windows in use are
/// all nil.
struct Stack {
    segs: Vec<(*mut Value, usize)>,
    /// The segment in use and its first free register.
    seg: usize,
    top: usize,
}

/// The first segment's registers (24 bytes each); each next one is twice as big.
const FIRST_SEGMENT: usize = 4096;

impl Stack {
    /// A window of `n` registers; returns it and where the stack was.
    fn push(&mut self, n: usize) -> (*mut Value, (usize, usize)) {
        let was = (self.seg, self.top);
        if self.segs.is_empty() {
            self.segs.push(new_segment(FIRST_SEGMENT.max(n)));
        }
        if self.top + n > self.segs[self.seg].1 {
            self.seg += 1;
            self.top = 0;
            if self.seg == self.segs.len() {
                let size = (self.segs[self.seg - 1].1 * 2).max(n);
                self.segs.push(new_segment(size));
            } else if self.segs[self.seg].1 < n {
                // Too small for this window: replace it (it is all nil and unused).
                let (p, len) = self.segs[self.seg];
                free_segment(p, len);
                self.segs[self.seg] = new_segment(n.max(len * 2));
            }
        }
        // SAFETY: top + n is within the segment.
        let p = unsafe { self.segs[self.seg].0.add(self.top) };
        self.top += n;
        (p, was)
    }
}

fn new_segment(n: usize) -> (*mut Value, usize) {
    let b: Box<[Value]> = (0..n).map(|_| Value::Nil).collect();
    (Box::into_raw(b) as *mut Value, n)
}

fn free_segment(p: *mut Value, n: usize) {
    // SAFETY: made by `new_segment` with this length, and no window is in it.
    drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(p, n)) });
}

impl Drop for Stack {
    fn drop(&mut self) {
        for &(p, n) in &self.segs {
            free_segment(p, n);
        }
    }
}

thread_local! {
    static STACK: std::cell::RefCell<Stack> = const {
        std::cell::RefCell::new(Stack { segs: Vec::new(), seg: 0, top: 0 })
    };
}

/// A call's window: cleared and popped however the call ends.
struct Window {
    p: *mut Value,
    n: usize,
    was: (usize, usize),
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: the window is ours until it is popped here.
        let regs = unsafe { std::slice::from_raw_parts_mut(self.p, self.n) };
        for x in regs.iter_mut() {
            put(x, Value::Nil);
        }
        STACK.with(|s| {
            let mut s = s.borrow_mut();
            (s.seg, s.top) = self.was;
        });
    }
}

/// Call closure `c` (`me` is its function), arity `ar`, on the VM. The
/// caller has spent the call's fuel and taken its stack budget. Never
/// inlined, so `call_closure`'s frame stays small: in the browser the
/// native stack, about 1 MB, holds each call's frames (web/limits.e2e.ys).
#[inline(never)]
pub fn invoke(c: &Closure, me: &Rc<Function>, ar: &Arity, args: &mut [Value]) -> R<Value> {
    let code = if crate::eval::debugging() {
        ar.debug_code.get_or_init(|| compile(ar, &c.proto.name, true))
    } else {
        ar.code.get_or_init(|| compile(ar, &c.proto.name, false))
    };
    let n = args.len();
    let (p, was) = STACK.with(|s| s.borrow_mut().push(code.nregs));
    let window = Window { p, n: code.nregs, was };
    // SAFETY: the window is this call's alone until `window` drops: the
    // segments never move, and calls made from here take windows above it.
    let regs = unsafe { std::slice::from_raw_parts_mut(window.p, window.n) };
    for i in 0..ar.nfixed {
        put(&mut regs[i], take(&mut args[i]));
    }
    if ar.rest {
        regs[ar.nfixed] = if n > ar.nfixed {
            Value::list(args[ar.nfixed..].iter_mut().map(take).collect())
        } else {
            Value::Nil
        };
    }
    if let Some(s) = ar.self_slot
        && code.self_used
    {
        regs[s as usize] = Value::Fn(me.clone());
    }
    run(code, regs, &c.captured)
}

// ---------------------------------------------------------------- numbers

/// A number prim's answer, small and copyable.
#[derive(Clone, Copy)]
enum N {
    I(i64),
    F(f64),
    B(bool),
}

/// `prim_fast` for numbers (the same answers, and None in the same
/// cases), without building a `Value` on the way.
#[inline(always)]
fn num(op: Prim, a: &Value, b: &Value) -> Option<N> {
    use Value::{Float, Int};
    if op == Prim::Div {
        let (x, y) = match (a, b) {
            (Int(x), Int(y)) => {
                if *y == 0 {
                    return None;
                }
                return Some(if x.checked_rem(*y)? == 0 { N::I(x / y) } else { N::F(*x as f64 / *y as f64) });
            }
            (Float(x), Float(y)) => (*x, *y),
            (Float(x), Int(y)) => (*x, *y as f64),
            (Int(x), Float(y)) => (*x as f64, *y),
            _ => return None,
        };
        return (y != 0.0).then_some(N::F(x / y));
    }
    let (x, y) = match (a, b) {
        (Int(x), Int(y)) => {
            return Some(match op {
                Prim::Plus | Prim::Add => N::I(x.checked_add(*y)?),
                Prim::Sub => N::I(x.checked_sub(*y)?),
                Prim::Mul => N::I(x.checked_mul(*y)?),
                Prim::Lt => N::B(x < y),
                Prim::Gt => N::B(x > y),
                Prim::Le => N::B(x <= y),
                Prim::Ge => N::B(x >= y),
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
        Prim::Plus => N::F(match a {
            Float(_) => 0.0 + x,
            _ => x,
        } + y),
        Prim::Add => N::F(x + y),
        Prim::Sub => N::F(x - y),
        Prim::Mul => N::F(x * y),
        // A NaN compares as Less in cmp_num: leave it to the native.
        _ if x.is_nan() || y.is_nan() => return None,
        Prim::Lt => N::B(x < y),
        Prim::Gt => N::B(x > y),
        Prim::Le => N::B(x <= y),
        Prim::Ge => N::B(x >= y),
        Prim::Div | Prim::GetSym => return None,
    })
}
