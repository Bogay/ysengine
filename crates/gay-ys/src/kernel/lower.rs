//! From the compiler's steps to the flat list that runs: unused work is dropped, pairs of steps
//! are joined, registers are numbered anew and the branches become jumps.

use super::compile::Compiler;
use super::ops::{Bin, CONST, Code, Mode, NONE, Op, Out, Reg};
use crate::map::FieldCache;
use std::collections::HashMap;

/// Every register of a step: `f(register, is it a value's, is it written)`.
fn regs(op: &mut Op, f: &mut dyn FnMut(&mut Reg, bool, bool)) {
    const N: bool = false;
    const V: bool = true;
    match op {
        Op::Bin(_, d, a, b) | Op::Zero(d, a, b) => {
            f(a, N, false);
            f(b, N, false);
            f(d, N, true);
        }
        Op::MulAdd(d, a, b, c) => {
            f(a, N, false);
            f(b, N, false);
            f(c, N, false);
            f(d, N, true);
        }
        Op::Un(_, d, a) | Op::Sqrt(d, a) | Op::Not(d, a) | Op::ToInt(d, a) | Op::Mov(d, a) => {
            f(a, N, false);
            f(d, N, true);
        }
        Op::MovV(d, a) | Op::Field(d, a, _) | Op::At(_, d, a, _) => {
            f(a, V, false);
            f(d, V, true);
        }
        Op::Num(d, w, a) | Op::NumField(d, w, a, _) | Op::NumAt(_, d, w, a, _) => {
            f(a, V, false);
            f(d, N, true);
            if *w != NONE {
                f(w, N, true);
            }
        }
        Op::Item(_, d, a, i) => {
            f(a, V, false);
            f(i, N, false);
            f(d, V, true);
        }
        Op::Key(_, d, a, k) => {
            f(a, V, false);
            f(k, V, false);
            f(d, V, true);
        }
        Op::Is(_, d, a) | Op::Len(_, d, a) => {
            f(a, V, false);
            f(d, N, true);
        }
        Op::Has(d, a, b) | Op::Same(d, a, b) => {
            f(a, V, false);
            f(b, V, false);
            f(d, N, true);
        }
        Op::SameNum(d, a, x, w) => {
            f(a, V, false);
            f(x, N, false);
            f(w, N, false);
            f(d, N, true);
        }
        Op::Need(a) | Op::JumpNot(a, _) | Op::JumpIf(a, _) | Op::If(a, ..) => f(a, N, false),
        Op::Fits(a, b) | Op::JumpUnless(_, a, b, _) => {
            f(a, N, false);
            f(b, N, false);
        }
        Op::Loop(i, n, stop, _) => {
            f(n, N, false);
            if *stop != NONE {
                f(stop, N, false);
            }
            f(i, N, true);
        }
        Op::Next(i, n, _) => {
            f(n, N, false);
            f(i, N, true);
        }
        Op::Stop | Op::Start(_) | Op::Push(..) | Op::Jump(_) => {}
    }
}

/// Every register the answer reads, as `regs`.
fn out_regs(out: &mut Out, f: &mut dyn FnMut(&mut Reg, bool, bool)) {
    match out {
        Out::Float(r) | Out::Int(r) | Out::Bool(r) => f(r, false, false),
        Out::Num(r, w) => {
            f(r, false, false);
            f(w, false, false);
        }
        Out::Val(r) => f(r, true, false),
        Out::Vec(xs) | Out::List(xs) => xs.iter_mut().for_each(|x| out_regs(x, f)),
        Out::Map(kvs) => kvs.iter_mut().for_each(|(_, x)| out_regs(x, f)),
        Out::With(base, kvs) => {
            out_regs(base, f);
            for (k, x) in kvs {
                out_regs(k, f);
                out_regs(x, f);
            }
        }
        Out::Conj(a, b) => {
            out_regs(a, f);
            out_regs(b, f);
        }
        Out::If(c, a, b) => {
            f(c, false, false);
            out_regs(a, f);
            out_regs(b, f);
        }
        Out::Buf(..) => {}
    }
}

/// Steps that can end the run, or whose work isn't in a register: kept even when unused.
fn stops(op: &Op) -> bool {
    matches!(
        op,
        Op::Bin(Bin::Div | Bin::Quot | Bin::Rem | Bin::Mod, ..)
            | Op::ToInt(..)
            | Op::Num(..)
            | Op::NumField(..)
            | Op::NumAt(..)
            | Op::Item(Mode::Nth | Mode::First, ..)
            | Op::At(Mode::Nth | Mode::First, ..)
            | Op::Need(_)
            | Op::Fits(..)
            | Op::Stop
            | Op::Start(_)
            | Op::Push(..)
            | Op::Len(..)
    )
}

struct Uses {
    nums: Vec<u32>,
    refs: Vec<u32>,
}

impl Uses {
    fn add(&mut self, r: Reg, value: bool) {
        if r & CONST == 0 {
            let at = if value { &mut self.refs } else { &mut self.nums };
            at[r as usize] += 1;
        }
    }

    fn used(&self, r: Reg, value: bool) -> bool {
        r & CONST == 0 && if value { self.refs[r as usize] > 0 } else { self.nums[r as usize] > 0 }
    }

    /// Count what the kept steps read.
    fn count(&mut self, ops: &mut [Op]) {
        for op in ops {
            regs(op, &mut |r, value, written| {
                if !written {
                    self.add(*r, value);
                }
            });
            match op {
                Op::If(_, a, b) => {
                    self.count(a);
                    self.count(b);
                }
                Op::Loop(.., body) => self.count(body),
                _ => {}
            }
        }
    }
}

/// Drop the steps nothing uses. True when there were any.
fn sweep(ops: &mut Vec<Op>, uses: &Uses) -> bool {
    let before = ops.len();
    let mut more = false;
    ops.retain_mut(|op| {
        match op {
            Op::If(_, a, b) => {
                more |= sweep(a, uses);
                more |= sweep(b, uses);
                return !a.is_empty() || !b.is_empty();
            }
            Op::Loop(.., body) => {
                more |= sweep(body, uses);
                return !body.is_empty();
            }
            Op::Mov(d, a) if d == a => return false,
            op if stops(op) => return true,
            _ => {}
        }
        let mut wanted = false;
        regs(op, &mut |r, value, written| wanted |= written && uses.used(*r, value));
        wanted
    });
    more || ops.len() < before
}

/// Join a read with the number read from it, and a product with the sum it goes in.
fn join(ops: &mut Vec<Op>, uses: &Uses) {
    let once = |r: Reg, value: bool| {
        r & CONST == 0 && if value { uses.refs[r as usize] == 1 } else { uses.nums[r as usize] == 1 }
    };
    // Where in the list made so far a register was written.
    let mut reads: HashMap<Reg, usize> = HashMap::new();
    let mut products: HashMap<Reg, usize> = HashMap::new();
    let mut out: Vec<Option<Op>> = Vec::with_capacity(ops.len());
    for mut op in ops.drain(..) {
        match &mut op {
            Op::If(_, a, b) => {
                join(a, uses);
                join(b, uses);
                // A step moved past here could read what a branch wrote.
                reads.clear();
                products.clear();
            }
            Op::Loop(.., body) => {
                join(body, uses);
                reads.clear();
                products.clear();
            }
            Op::Mov(..) | Op::MovV(..) => {
                reads.clear();
                products.clear();
            }
            Op::Num(d, w, v) if once(*v, true) => {
                if let Some(at) = reads.remove(v) {
                    match out[at] {
                        Some(Op::Field(_, a, k)) => {
                            op = Op::NumField(*d, *w, a, k);
                            out[at] = None;
                        }
                        Some(Op::At(m, _, a, i)) => {
                            op = Op::NumAt(m, *d, *w, a, i);
                            out[at] = None;
                        }
                        _ => {}
                    }
                }
            }
            Op::Bin(Bin::Add, d, a, b) if once(*b, false) => {
                if let Some(at) = products.remove(b)
                    && let Some(Op::Bin(Bin::Mul, _, x, y)) = out[at]
                {
                    op = Op::MulAdd(*d, *a, x, y);
                    out[at] = None;
                }
            }
            _ => {}
        }
        match &op {
            Op::Field(d, ..) | Op::At(_, d, ..) => {
                reads.insert(*d, out.len());
            }
            Op::Bin(Bin::Mul, d, ..) => {
                products.insert(*d, out.len());
            }
            _ => {}
        }
        out.push(Some(op));
    }
    ops.extend(out.into_iter().flatten());
}

/// The branches and loops as jumps.
fn flatten(ops: Vec<Op>, out: &mut Vec<Op>, uses: &Uses) {
    for op in ops {
        match op {
            Op::If(c, a, b) => {
                let (test, first, second) = if a.is_empty() { (true, b, a) } else { (false, a, b) };
                // A comparison only this branch asks for goes in the jump.
                let fused = match out.last() {
                    Some(Op::Bin(cmp, d, x, y)) if !test && *d == c && cmp.compares() && uses.nums[c as usize] == 1 => {
                        Some((*cmp, *x, *y))
                    }
                    _ => None,
                };
                if fused.is_some() {
                    out.pop();
                }
                let at = out.len();
                out.push(Op::Stop);
                flatten(first, out, uses);
                if !second.is_empty() {
                    let end = out.len();
                    out.push(Op::Stop);
                    let to = out.len() as u32;
                    out[at] = jump(c, test, fused, to);
                    flatten(second, out, uses);
                    out[end] = Op::Jump(out.len() as u32);
                } else {
                    out[at] = jump(c, test, fused, out.len() as u32);
                }
            }
            Op::Loop(i, n, stop, body) => {
                // Not even once?
                out.push(Op::Mov(i, CONST));
                let at = out.len();
                out.push(Op::Stop);
                let top = out.len() as u32;
                flatten(body, out, uses);
                let leave = (stop != NONE).then(|| {
                    out.push(Op::Stop);
                    out.len() - 1
                });
                out.push(Op::Next(i, n, top));
                let end = out.len() as u32;
                out[at] = Op::JumpUnless(Bin::Lt, i, n, end);
                if let Some(at) = leave {
                    out[at] = Op::JumpIf(stop, end);
                }
            }
            op => out.push(op),
        }
    }
}

fn jump(c: Reg, test: bool, fused: Option<(Bin, Reg, Reg)>, to: u32) -> Op {
    match fused {
        Some((cmp, x, y)) => Op::JumpUnless(cmp, x, y, to),
        None if test => Op::JumpIf(c, to),
        None => Op::JumpNot(c, to),
    }
}

/// The code of a compiled call shape with `nargs` arguments.
pub(super) fn lower(mut c: Compiler, mut out: Out, nargs: usize) -> Code {
    // Loops count from the constant at place 0.
    let zero = c.num_const(0.0) & !CONST;
    c.nums.swap(0, zero as usize);
    let swap = |r: Reg| match r {
        CONST => CONST | zero,
        r if r == CONST | zero => CONST,
        r => r,
    };
    let mut ops = std::mem::take(&mut c.out);
    fn each(ops: &mut [Op], f: &mut dyn FnMut(&mut Reg, bool, bool)) {
        for op in ops {
            regs(op, f);
            match op {
                Op::If(_, a, b) => {
                    each(a, f);
                    each(b, f);
                }
                Op::Loop(.., body) => each(body, f),
                _ => {}
            }
        }
    }
    let mut rows = std::mem::take(&mut c.rows);
    let mut swapped = |r: &mut Reg, value: bool, _: bool| {
        if !value {
            *r = swap(*r);
        }
    };
    each(&mut ops, &mut swapped);
    rows.iter_mut().chain([&mut out]).for_each(|o| out_regs(o, &mut swapped));

    let mut uses;
    loop {
        uses = Uses { nums: vec![0; c.nregs as usize], refs: vec![0; c.nrefs as usize] };
        uses.count(&mut ops);
        rows.iter_mut().chain([&mut out]).for_each(|o| out_regs(o, &mut |r, value, _| uses.add(*r, value)));
        if !sweep(&mut ops, &uses) {
            break;
        }
    }
    join(&mut ops, &uses);
    let mut flat = Vec::new();
    flatten(ops, &mut flat, &uses);

    // Constants first, then the registers still in use.
    let (consts, vals) = (c.nums.len() as u32, c.vals.len() as u32);
    let mut nums: HashMap<Reg, Reg> = HashMap::new();
    let mut refs: HashMap<Reg, Reg> = HashMap::new();
    let mut place = |r: &mut Reg, value: bool, _: bool| {
        *r = match (value, *r) {
            (false, r) if r & CONST != 0 => r & !CONST,
            (true, r) if r & CONST != 0 => nargs as u32 + (r & !CONST),
            (true, r) if (r as usize) < nargs => r,
            (false, r) => {
                let next = consts + nums.len() as u32;
                *nums.entry(r).or_insert(next)
            }
            (true, r) => {
                let next = nargs as u32 + vals + refs.len() as u32;
                *refs.entry(r).or_insert(next)
            }
        };
    };
    let mut sites = Vec::new();
    for (pc, op) in flat.iter_mut().enumerate() {
        if let Op::Num(d, NONE, _) | Op::NumField(d, NONE, ..) | Op::NumAt(_, d, NONE, ..) = op
            && let Some(path) = c.sites.get(d)
        {
            sites.push((pc as u32, path.clone()));
        }
        regs(op, &mut place);
    }
    rows.iter_mut().chain([&mut out]).for_each(|o| out_regs(o, &mut place));
    Code {
        ops: flat,
        out,
        rows,
        nums: c.nums,
        vals: c.vals,
        fields: c.fields.into_iter().map(|k| (k, FieldCache::default())).collect(),
        nregs: consts as usize + nums.len(),
        nrefs: nargs + vals as usize + refs.len(),
        nbufs: c.nbufs as usize,
        sites,
    }
}
