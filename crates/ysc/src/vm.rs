//! SPIKE (phase 0 of the interpreter core design): a register bytecode VM
//! for function bodies. Each arity's `Expr` tree compiles, on its first
//! call, to a flat list of ops over numbered registers: the frame's slots
//! first, then temporaries. What the VM doesn't know runs as a `Fallback`
//! through the tree evaluator, on the same registers.
//!
//! Turned on by `GAY_YSC_VM=1`; off when the debugger or profiler is on.

use crate::eval::{
    call_mut, env_unbound, eval, prim_fast, spend, Arity, Expr, Flow, Prim, R,
};
use crate::map::Map;
use crate::value::{Value, Var};
use std::rc::Rc;

#[derive(Clone, Copy, Debug)]
pub enum Src {
    R(u32),
    K(u32),
    U(u32),
}

#[derive(Debug)]
pub enum Op {
    Load { dst: u32, src: Src },
    Take { dst: u32, r: u32 },
    Global { dst: u32, var: u32, pos: u32 },
    Jump(u32),
    JumpIfNot { c: Src, to: u32 },
    /// `if (a < b)`: jump to `to` when the compare is false.
    CmpJump { op: Prim, a: Src, b: Src, to: u32, var: u32, pos: u32 },
    Prim { op: Prim, dst: u32, a: Src, b: Src, var: u32, pos: u32 },
    CallG { dst: u32, var: u32, start: u32, n: u32, pos: u32 },
    Call { dst: u32, f: u32, start: u32, n: u32, pos: u32 },
    MapOf { dst: u32, keys: u32, start: u32, n: u32 },
    Recur { start: u32, slots: u32, head: u32 },
    Fallback { dst: u32, e: *const Expr, head: u32 },
    Ret(Src),
}

pub struct Code {
    ops: Vec<Op>,
    consts: Vec<Value>,
    vars: Vec<Rc<Var>>,
    slot_lists: Vec<Vec<u32>>,
    key_lists: Vec<Vec<Value>>,
    pub nregs: usize,
    /// Some op reads the fn's own slot (or a fallback might).
    pub self_used: bool,
}

pub fn enabled() -> bool {
    use std::sync::OnceLock;
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("GAY_YSC_VM").is_ok_and(|v| v == "1"))
}

struct C {
    code: Code,
    nslots: u32,
    top: u32,
    heads: Vec<u32>,
}

pub fn compile(ar: &Arity) -> Code {
    let mut c = C {
        code: Code {
            ops: Vec::new(),
            consts: Vec::new(),
            vars: Vec::new(),
            slot_lists: Vec::new(),
            key_lists: Vec::new(),
            nregs: 0,
            self_used: false,
        },
        nslots: ar.nslots as u32,
        top: ar.nslots as u32,
        heads: vec![0],
    };
    let r = c.alloc();
    c.expr(&ar.body, r);
    c.code.ops.push(Op::Ret(Src::R(r)));
    c.code.nregs = c.code.nregs.max(ar.nslots + 1);
    c.code.self_used = ar.self_slot.is_some_and(|s| {
        c.code.ops.iter().any(|op| match op {
            Op::Fallback { .. } => true,
            Op::Take { r, .. } => *r == s,
            Op::Load { src: Src::R(r), .. } => *r == s,
            Op::JumpIfNot { c: Src::R(r), .. } => *r == s,
            Op::Prim { a, b, .. } | Op::CmpJump { a, b, .. } => {
                matches!(a, Src::R(r) if *r == s) || matches!(b, Src::R(r) if *r == s)
            }
            Op::Ret(Src::R(r)) => *r == s,
            Op::Call { f, .. } => *f == s,
            _ => false,
        })
    });
    if std::env::var("GAY_YSC_VM_DUMP").is_ok() {
        eprintln!("-- nslots {} nregs {}", ar.nslots, c.code.nregs);
        for (i, op) in c.code.ops.iter().enumerate() {
            eprintln!("{i:3} {op:?}");
        }
    }
    c.code
}

impl C {
    fn alloc(&mut self) -> u32 {
        let r = self.top;
        self.top += 1;
        self.code.nregs = self.code.nregs.max(self.top as usize);
        r
    }
    fn free_to(&mut self, t: u32) {
        self.top = t;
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
    /// An operand read in place when it can be; else computed into a temp
    /// (the caller frees temps after use).
    /// The two operands of a prim. The first is copied out first when the
    /// second would move it away (`acc - int(acc)`).
    fn src2(&mut self, a: &Expr, b: &Expr) -> (Src, Src) {
        if let Expr::Local(i) | Expr::MoveLocal(i) = a
            && uses(b, *i) == Use::Takes
            && !matches!(b, Expr::Local(_) | Expr::MoveLocal(_))
        {
            let t = self.alloc();
            self.code.ops.push(Op::Load { dst: t, src: Src::R(*i) });
            return (Src::R(t), self.src(b));
        }
        (self.src(a), self.src(b))
    }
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
    fn args(&mut self, args: &[Expr]) -> u32 {
        let start = self.top;
        for _ in args {
            self.alloc();
        }
        // Plain locals are read last (reading a local has no effect), so a
        // local whose last use is in this call can be moved, not cloned:
        // `assoc(f "x" (f.x + 1))` then updates `f` in place.
        let mut late = Vec::new();
        for (i, a) in args.iter().enumerate() {
            if let Expr::Local(slot) | Expr::MoveLocal(slot) = a {
                let mut moved = matches!(a, Expr::MoveLocal(_));
                let mut ok = true;
                for (j, b) in args.iter().enumerate() {
                    if j == i {
                        continue;
                    }
                    match uses(b, *slot) {
                        Use::None => {}
                        Use::Ref => moved |= j > i && last_ref(b, *slot),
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
            self.free_to(mark);
        }
        for (i, slot, moved) in late {
            let dst = start + i as u32;
            self.code.ops.push(if moved { Op::Take { dst, r: slot } } else { Op::Load { dst, src: Src::R(slot) } });
        }
        start
    }
    fn if_rest(&mut self, j: u32, t: &Expr, f: &Expr, dst: u32, mark: u32) {
        self.expr(t, dst);
        let jend = self.pc();
        self.code.ops.push(Op::Jump(0));
        let else_pc = self.pc();
        self.expr(f, dst);
        let end = self.pc();
        if let Op::JumpIfNot { to, .. } | Op::CmpJump { to, .. } = &mut self.code.ops[j as usize] {
            *to = else_pc;
        }
        self.code.ops[jend as usize] = Op::Jump(end);
        self.free_to(mark);
    }
    fn expr(&mut self, e: &Expr, dst: u32) {
        let mark = self.top;
        match e {
            Expr::Const(v) => {
                let k = self.konst(v);
                self.code.ops.push(Op::Load { dst, src: Src::K(k) });
            }
            Expr::Local(i) => {
                if *i != dst {
                    self.code.ops.push(Op::Load { dst, src: Src::R(*i) })
                }
            }
            Expr::MoveLocal(i) => {
                if *i != dst {
                    self.code.ops.push(Op::Take { dst, r: *i })
                }
            }
            Expr::Up(i) => self.code.ops.push(Op::Load { dst, src: Src::U(*i) }),
            Expr::Global(v, pos) => {
                let var = self.var(v);
                self.code.ops.push(Op::Global { dst, var, pos: *pos });
            }
            Expr::If(c, t, f) => {
                let j = self.pc();
                match &**c {
                    Expr::Prim(op @ (Prim::Lt | Prim::Gt | Prim::Le | Prim::Ge), v, args, pos) => {
                        let (a, b) = self.src2(&args[0], &args[1]);
                        let var = self.var(v);
                        let j2 = self.pc();
                        self.code.ops.push(Op::CmpJump { op: *op, a, b, to: 0, var, pos: *pos });
                        let _ = j;
                        self.free_to(mark);
                        return self.if_rest(j2, t, f, dst, mark);
                    }
                    _ => {}
                }
                let cs = self.src(c);
                let j = self.pc();
                self.code.ops.push(Op::JumpIfNot { c: cs, to: 0 });
                self.free_to(mark);
                self.expr(t, dst);
                let jend = self.pc();
                self.code.ops.push(Op::Jump(0));
                let else_pc = self.pc();
                self.expr(f, dst);
                let end = self.pc();
                if let Op::JumpIfNot { to, .. } | Op::CmpJump { to, .. } = &mut self.code.ops[j as usize] {
                    *to = else_pc;
                }
                self.code.ops[jend as usize] = Op::Jump(end);
            }
            Expr::Do(es) => {
                let n = es.len();
                for (i, x) in es.iter().enumerate() {
                    if i + 1 == n {
                        self.expr(x, dst);
                    } else {
                        let t = self.alloc();
                        self.expr(x, t);
                        self.free_to(mark);
                    }
                }
                if n == 0 {
                    let k = self.konst(&Value::Nil);
                    self.code.ops.push(Op::Load { dst, src: Src::K(k) });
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
                let start = self.args(args);
                self.code.slot_lists.push(slots.clone());
                let sl = (self.code.slot_lists.len() - 1) as u32;
                let head = *self.heads.last().unwrap();
                self.code.ops.push(Op::Recur { start, slots: sl, head });
            }
            Expr::CallGlobal(v, args, pos) => {
                let start = self.args(args);
                let var = self.var(v);
                self.code.ops.push(Op::CallG { dst, var, start, n: args.len() as u32, pos: *pos });
            }
            Expr::Prim(op, v, args, pos) => {
                let (a, b) = self.src2(&args[0], &args[1]);
                let var = self.var(v);
                self.code.ops.push(Op::Prim { op: *op, dst, a, b, var, pos: *pos });
            }
            Expr::MapOf(_, args, _) => {
                let keys: Vec<Value> = args
                    .chunks_exact(2)
                    .map(|kv| match &kv[0] {
                        Expr::Const(k) => k.clone(),
                        _ => unreachable!(),
                    })
                    .collect();
                let vals: Vec<&Expr> = args.chunks_exact(2).map(|kv| &kv[1]).collect();
                let start = self.top;
                for _ in &vals {
                    self.alloc();
                }
                for (i, x) in vals.iter().enumerate() {
                    let m = self.top;
                    self.expr(x, start + i as u32);
                    self.free_to(m);
                }
                self.code.key_lists.push(keys);
                let kl = (self.code.key_lists.len() - 1) as u32;
                self.code.ops.push(Op::MapOf { dst, keys: kl, start, n: vals.len() as u32 });
            }
            Expr::Call(f, args, pos) => {
                let fr = self.alloc();
                self.expr(f, fr);
                let start = self.args(args);
                self.code.ops.push(Op::Call { dst, f: fr, start, n: args.len() as u32, pos: *pos });
            }
            other => {
                let head = *self.heads.last().unwrap();
                self.code.ops.push(Op::Fallback { dst, e: other as *const Expr, head });
            }
        }
        self.free_to(mark);
    }
}

#[inline(always)]
fn get<'a>(s: Src, regs: &'a [Value], consts: &'a [Value], up: &'a [Value]) -> &'a Value {
    match s {
        Src::R(i) => &regs[i as usize],
        Src::K(i) => &consts[i as usize],
        Src::U(i) => &up[i as usize],
    }
}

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
                let x = get(*a, regs, consts, up);
                let y = get(*b, regs, consts, up);
                let t = match num(*op, x, y) {
                    Some(N::B(t)) => t,
                    _ => {
                        let v = &code.vars[*var as usize];
                        if !v.bound.get() {
                            return Err(env_unbound(v, *pos));
                        }
                        let f = v.value.borrow().clone();
                        let mut args = [x.clone(), y.clone()];
                        call_mut(&f, &mut args).map_err(|e| e.at(*pos, &v.name))?.truthy()
                    }
                };
                if !t {
                    pc = *to as usize;
                    continue;
                }
            }
            Op::Prim { op, dst, a, b, var, pos } => {
                if *op != Prim::GetSym
                    && let Some(n) = num(*op, get(*a, regs, consts, up), get(*b, regs, consts, up))
                {
                    put(&mut regs[*dst as usize], match n {
                        N::I(i) => Value::Int(i),
                        N::F(f) => Value::Float(f),
                        N::B(b) => Value::Bool(b),
                    });
                    pc += 1;
                    continue;
                }
                let r = {
                    let x = get(*a, regs, consts, up);
                    let y = get(*b, regs, consts, up);
                    match prim_fast(*op, x, y) {
                        Some(r) => r,
                        None => {
                            let v = &code.vars[*var as usize];
                            if !v.bound.get() {
                                return Err(env_unbound(v, *pos));
                            }
                            let f = v.value.borrow().clone();
                            let mut args = [x.clone(), y.clone()];
                            call_mut(&f, &mut args).map_err(|e| e.at(*pos, &v.name))?
                        }
                    }
                };
                put(&mut regs[*dst as usize], r);
            }
            Op::CallG { dst, var, start, n, pos } => {
                let v = &code.vars[*var as usize];
                if !v.bound.get() {
                    return Err(env_unbound(v, *pos));
                }
                // SPIKE: no clone; a redefinition of the var inside the call
                // would free it (the real VM must keep it alive).
                let f: &Value = unsafe { &*v.value.as_ptr() };
                let (s, e) = (*start as usize, (*start + *n) as usize);
                let r = vcall(f, &mut regs[s..e]).map_err(|e| e.at(*pos, &v.name));
                for x in &mut regs[s..e] {
                    *x = Value::Nil;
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
                    *x = Value::Nil;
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
                spend()?;
                pc = *head as usize;
                continue;
            }
            Op::Fallback { dst, e, head } => {
                // SAFETY: `e` points into the arity's body, which owns this code.
                let e = unsafe { &**e };
                match eval(e, regs, up) {
                    Ok(v) => regs[*dst as usize] = v,
                    Err(Flow::Recur) => {
                        spend()?;
                        pc = *head as usize;
                        continue;
                    }
                    Err(x) => return Err(x),
                }
            }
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

#[inline(always)]
fn take(v: &mut Value) -> Value {
    std::mem::replace(v, Value::Nil)
}

// ---------------------------------------------------------------- frames

/// Values the register windows of all VM calls live in, never reallocated
/// (a call that would pass its capacity takes the tree evaluator's path).
const STACK_CAP: usize = 1 << 18;

thread_local! {
    /// All Nil above `TOP`: each call clears its window before it returns.
    static STACK: std::cell::UnsafeCell<Vec<Value>> =
        std::cell::UnsafeCell::new(Vec::new());
    static TOP: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Call closure `c` (`me` is its function) on the VM, with its register
/// window on the shared stack. None when the window doesn't fit.
pub fn invoke(
    c: &crate::eval::Closure,
    me: &Rc<crate::eval::Function>,
    ar: &Arity,
    args: &mut [Value],
) -> Option<R<Value>> {
    let code = ar.code.get_or_init(|| compile(ar));
    let n = args.len();
    let base = TOP.with(|t| t.get());
    if base + code.nregs > STACK_CAP {
        return None;
    }
    let regs = STACK.with(|st| {
        // SAFETY: the vec is filled once and never reallocated; each call
        // only touches its own window above the caller's.
        let v = unsafe { &mut *st.get() };
        if v.is_empty() {
            v.resize(STACK_CAP, Value::Nil);
        }
        unsafe { std::slice::from_raw_parts_mut(v.as_mut_ptr().add(base), code.nregs) }
    });
    TOP.with(|t| t.set(base + code.nregs));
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
    let r = run(code, regs, &c.captured);
    for x in regs.iter_mut() {
        put(x, Value::Nil);
    }
    TOP.with(|t| t.set(base));
    Some(r)
}

#[derive(Clone, Copy)]
enum N {
    I(i64),
    F(f64),
    B(bool),
}

/// Write a value over a slot, skipping the drop when the slot holds no
/// heap value.
#[inline(always)]
fn put(slot: &mut Value, v: Value) {
    if matches!(slot, Value::Nil | Value::Bool(_) | Value::Int(_) | Value::Float(_)) {
        // SAFETY: the old value owns nothing.
        unsafe { std::ptr::write(slot, v) }
    } else {
        *slot = v;
    }
}

/// `prim_fast` for numbers, as a small copyable answer.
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
        Prim::Plus => N::F(match a {
            Float(_) => 0.0 + x,
            _ => x,
        } + y),
        Prim::Add => N::F(x + y),
        Prim::Sub => N::F(x - y),
        Prim::Mul => N::F(x * y),
        _ if x.is_nan() || y.is_nan() => return None,
        Prim::Lt => N::B(x < y),
        Prim::Gt => N::B(x > y),
        Prim::Le => N::B(x <= y),
        Prim::Ge => N::B(x >= y),
        Prim::Div | Prim::GetSym => return None,
    })
}

/// A call from VM code: natives directly, closures straight onto the VM.
#[inline]
fn vcall(f: &Value, args: &mut [Value]) -> R<Value> {
    use crate::eval::Function;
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
                    let _g = crate::eval::depth_enter(ar.cost, &c.proto.name)?;
                    if let Some(r) = invoke(c, func, ar, args) {
                        return r;
                    }
                }
            }
            _ => {}
        }
    }
    call_mut(f, args)
}

#[derive(PartialEq)]
enum Use {
    None,
    /// Read in place only (an operand of a prim or a compare).
    Ref,
    /// Read some other way (cloned or moved), or not known.
    Takes,
}

/// How expression `e` reads local `slot`.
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

/// Whether `e` holds the last use of `slot` (a `MoveLocal`) as an operand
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
