//! Lists in a kernel: walking them, `map` and its kin, and `reduce`, whose accumulator has to
//! keep its shape so that it fits in registers.

use super::compile::{Compiler, Kind, NIL, Num, Sym, spread, truth, what};
use super::ops::{Bin, CONST, NONE, Op, Out};
use crate::eval::{R, err};
use crate::value::Value;

/// Items worked out one by one, when something asks for them.
#[derive(Debug)]
pub(super) struct Stream {
    pub from: Source,
    pub stages: Vec<Stage>,
    /// A vector or a list.
    pub is_vec: bool,
}

#[derive(Clone, Debug)]
pub(super) enum Source {
    /// The items of these, one of each at a time, until one ends.
    Items(Vec<Sym>),
    /// Whole numbers from the first up to the second.
    Range(Num, Num),
}

#[derive(Clone, Debug)]
pub(super) enum Stage {
    /// Called with every source's item.
    Map(Sym),
    /// Called with the place and the item.
    Indexed(Sym),
    /// The items for which it is true (or false).
    Filter(Sym, bool),
    /// The items of its answers.
    Cat(Sym),
    /// Its answers that aren't nil.
    Keep(Sym),
}

/// What an accumulator can hold.
#[derive(Clone, Debug, PartialEq)]
enum Shape {
    Float,
    Int,
    Either,
    Bool,
    /// Any value from outside.
    Val,
    Const(Value),
    /// nil, or the other.
    Opt(Box<Shape>),
    Seq(bool, Vec<Shape>),
    Map(Vec<(Value, Shape)>),
}

type Each<'f> = &'f mut dyn FnMut(&mut Compiler, Sym) -> R<()>;

impl Compiler {
    /// The items, when how many there are is known.
    pub fn items(&mut self, s: &Sym) -> Option<Vec<Sym>> {
        match s {
            Sym::Const(Value::Nil) => Some(vec![]),
            Sym::Const(Value::Vec(_) | Value::List(_)) | Sym::Seq(..) => match spread(s.clone()) {
                Sym::Seq(_, xs) => Some(xs.to_vec()),
                _ => None,
            },
            _ => None,
        }
    }

    pub fn stream(&mut self, xs: &Sym, stage: Stage, is_vec: bool) -> R<Sym> {
        let (from, mut stages) = match xs {
            Sym::Stream(s) => (s.from.clone(), s.stages.clone()),
            xs => (Source::Items(vec![xs.clone()]), vec![]),
        };
        if matches!(stage, Stage::Indexed(_)) && !stages.iter().all(|s| matches!(s, Stage::Map(_) | Stage::Indexed(_))) {
            return err("it can't map-indexed over a list that was filtered");
        }
        stages.push(stage);
        Ok(Sym::Stream(Stream { from, stages, is_vec }.into()))
    }

    /// Give `each` every item of s.
    pub fn feed(&mut self, s: &Sym, each: Each) -> R<()> {
        if let Some(xs) = self.items(s) {
            for x in xs {
                each(self, x)?;
            }
            return Ok(());
        }
        match s {
            Sym::Never => Ok(()),
            Sym::If(c, a, b) => {
                let ((), ca) = self.apart(|s| s.feed(a, each))?;
                let ((), cb) = self.apart(|s| s.feed(b, each))?;
                self.emit(Op::If(*c, ca, cb))
            }
            Sym::Val(_) | Sym::At(..) => {
                let from = Source::Items(vec![s.clone()]);
                self.feed_from(&from, &[], each)
            }
            Sym::Stream(st) => self.feed_from(&st.from, &st.stages, each),
            _ => err(format!("it can't go over the items of {}", what(s))),
        }
    }

    fn feed_from(&mut self, from: &Source, stages: &[Stage], each: Each) -> R<()> {
        let zero = self.int(0);
        // One source made in the kernel: its items, one after another.
        if let Source::Items(xs) = from
            && let [xs] = &xs[..]
        {
            let whole = match xs {
                Sym::Val(_) | Sym::At(..) | Sym::Const(_) => None,
                Sym::If(..) => {
                    if stages.iter().any(|s| matches!(s, Stage::Indexed(_))) {
                        return err("it can't map-indexed over one list or another");
                    }
                    return self.feed(xs, &mut |s, x| s.stage(stages, zero, vec![x], each));
                }
                xs => self.items(xs),
            };
            if let Some(items) = whole {
                for (i, x) in items.into_iter().enumerate() {
                    let i = self.int(i as i64);
                    self.stage(stages, i, vec![x], each)?;
                }
                return Ok(());
            }
        }
        let (n, first, refs) = match from {
            Source::Range(a, b) => (self.arith(Bin::Sub, *b, *a)?, Some(*a), vec![]),
            Source::Items(xs) => {
                let mut refs = Vec::with_capacity(xs.len());
                let mut n: Option<Num> = None;
                for x in xs {
                    if self.items(x).is_some() && !matches!(x, Sym::Const(_)) {
                        return err("it can't map over a list from the arguments and one made in the kernel together");
                    }
                    let v = self.val(x)?;
                    let len = self.len(true, v)?;
                    n = Some(match n {
                        None => len,
                        Some(n) => self.pick(Bin::Min, n, len)?,
                    });
                    refs.push(v);
                }
                (n.unwrap_or(zero), None, refs)
            }
        };
        let i = self.reg();
        let at = Num { at: i, kind: Kind::Int(33) };
        let ((), code) = self.apart(|s| {
            let args = match first {
                Some(first) => vec![Sym::Num(s.arith(Bin::Add, first, at)?)],
                None => refs.iter().map(|v| Sym::At(*v, super::compile::Key::Item(super::ops::Mode::Dot, i))).collect(),
            };
            s.stage(stages, at, args, each)
        })?;
        self.epoch += 1;
        self.emit(Op::Loop(i, n.at, NONE, code))
    }

    fn stage(&mut self, stages: &[Stage], i: Num, mut args: Vec<Sym>, each: Each) -> R<()> {
        let Some((stage, rest)) = stages.split_first() else {
            let x = args.pop().unwrap_or(NIL);
            return each(self, x);
        };
        match stage {
            Stage::Map(f) => {
                let x = self.call(f, args)?;
                self.stage(rest, i, vec![x], each)
            }
            Stage::Indexed(f) => {
                args.insert(0, Sym::Num(i));
                let x = self.call(f, args)?;
                self.stage(rest, i, vec![x], each)
            }
            Stage::Filter(f, want) => {
                let t = self.call(f, args.clone())?;
                let mut t = self.truthy(&t)?;
                if !want {
                    t = self.not(t)?;
                }
                self.when(t, |s| s.stage(rest, i, args, each))
            }
            Stage::Cat(f) => {
                let xs = self.call(f, args)?;
                self.feed(&xs, &mut |s, x| s.stage(rest, i, vec![x], each))
            }
            Stage::Keep(f) => {
                let x = self.call(f, args)?;
                let t = self.test(super::ops::Is::Nil, &x)?;
                let t = self.not(t)?;
                self.when(t, |s| s.stage(rest, i, vec![x], each))
            }
        }
    }

    // ------------------------------------------------------------ reduce

    /// `reduce(f init xs)`.
    pub fn fold(&mut self, f: &Sym, init: Sym, xs: &Sym) -> R<Sym> {
        if let Some(items) = self.items(xs) {
            let mut acc = init;
            for x in items {
                acc = self.call(f, vec![acc, x])?;
            }
            return Ok(acc);
        }
        self.gather(init, xs, |s, acc, x| s.call(f, vec![acc, x]))
    }

    /// Walk xs with an accumulator kept in registers.
    pub fn gather(&mut self, init: Sym, xs: &Sym, mut step: impl FnMut(&mut Self, Sym, Sym) -> R<Sym>) -> R<Sym> {
        let mut shape = self.shape(&init)?.unwrap_or(Shape::Const(Value::Nil));
        // Each round lets the accumulator hold more, until a step's answer fits.
        for _ in 0..16 {
            let acc = self.room(&shape);
            let mut next = shape.clone();
            let ((), code) = self.apart(|s| {
                s.store(&acc, &init)?;
                s.epoch += 1;
                s.feed(xs, &mut |s, x| {
                    let r = step(s, acc.clone(), x)?;
                    if let Some(found) = s.shape(&r)? {
                        next = join(next.clone(), found, s.sees_ints())?;
                    }
                    if next == shape {
                        let new = s.room(&shape);
                        s.store(&new, &r)?;
                        s.copy(&acc, &new)?;
                        s.epoch += 1;
                    }
                    Ok(())
                })
            })?;
            if next == shape {
                for op in code {
                    self.emit(op)?;
                }
                self.epoch += 1;
                return Ok(acc);
            }
            shape = next;
        }
        err("the accumulator of this reduce keeps changing its shape")
    }

    /// None for what is never reached.
    fn shape(&mut self, s: &Sym) -> R<Option<Shape>> {
        Ok(Some(match s {
            Sym::Never => return Ok(None),
            Sym::Num(n) => match n.kind {
                Kind::Float => Shape::Float,
                Kind::Int(_) => Shape::Int,
                Kind::Either(..) => Shape::Either,
            },
            Sym::Bool(_) | Sym::Const(Value::Bool(_)) => Shape::Bool,
            Sym::Const(Value::Int(_)) => Shape::Int,
            Sym::Const(Value::Float(_)) => Shape::Float,
            Sym::Const(v) => Shape::Const(v.clone()),
            Sym::Val(_) | Sym::At(..) => Shape::Val,
            Sym::Seq(v, xs) => {
                let mut all = Vec::with_capacity(xs.len());
                for x in xs.iter() {
                    let Some(x) = self.shape(x)? else { return Ok(None) };
                    all.push(x);
                }
                Shape::Seq(*v, all)
            }
            Sym::Map(kvs) => {
                let mut all = Vec::with_capacity(kvs.len());
                for (k, x) in kvs.iter() {
                    let Some(x) = self.shape(x)? else { return Ok(None) };
                    all.push((k.clone(), x));
                }
                Shape::Map(all)
            }
            Sym::If(_, a, b) => match (self.shape(a)?, self.shape(b)?) {
                (Some(a), Some(b)) => join(a, b, self.sees_ints())?,
                (a, b) => return Ok(a.or(b)),
            },
            Sym::With(..) => {
                return err("the accumulator of this reduce is a map with changed keys: make the whole map in each step");
            }
            Sym::Conj(..) | Sym::Stream(_) => {
                return err("the accumulator of this reduce is a list that grows: use map, filter or mapcat");
            }
            Sym::Fun(_) => return err("the accumulator of this reduce is a function"),
        }))
    }

    /// Registers for a shape.
    fn room(&mut self, shape: &Shape) -> Sym {
        match shape {
            Shape::Float => Sym::Num(Num { at: self.reg(), kind: Kind::Float }),
            Shape::Int => Sym::Num(Num { at: self.reg(), kind: Kind::Int(53) }),
            Shape::Either => {
                let at = self.reg();
                Sym::Num(Num { at, kind: Kind::Either(self.reg(), 53) })
            }
            Shape::Bool => Sym::Bool(self.reg()),
            Shape::Val => Sym::Val(self.new_ref()),
            Shape::Const(v) => Sym::Const(v.clone()),
            Shape::Opt(x) => {
                let there = self.reg();
                Sym::If(there, self.room(x).into(), NIL.into())
            }
            Shape::Seq(v, xs) => Sym::Seq(*v, xs.iter().map(|x| self.room(x)).collect::<Vec<_>>().into()),
            Shape::Map(kvs) => Sym::Map(kvs.iter().map(|(k, x)| (k.clone(), self.room(x))).collect::<Vec<_>>().into()),
        }
    }

    /// Put a value in registers that have room for it.
    fn store(&mut self, to: &Sym, x: &Sym) -> R<()> {
        match (to, x) {
            (_, Sym::Never) | (Sym::Const(_), _) => Ok(()),
            (_, Sym::If(c, a, b)) => {
                let ((), ca) = self.apart(|s| s.store(to, a))?;
                let ((), cb) = self.apart(|s| s.store(to, b))?;
                self.emit(Op::If(*c, ca, cb))
            }
            (Sym::If(there, _, _), Sym::Const(Value::Nil)) => {
                let no = self.no();
                self.emit(Op::Mov(*there, no))
            }
            (Sym::If(there, inner, _), x) => {
                let yes = self.yes();
                self.emit(Op::Mov(*there, yes))?;
                self.store(inner, x)
            }
            (Sym::Num(d), x) => {
                let n = self.num(x)?;
                self.emit(Op::Mov(d.at, n.at))?;
                match d.kind {
                    Kind::Either(w, _) => {
                        let is = self.whole(n);
                        self.emit(Op::Mov(w, is))?;
                    }
                    // A read known since to be whole at times: the plain function answers.
                    Kind::Float if n.kind != Kind::Float => {
                        let w = self.whole(n);
                        let ok = self.not(w)?;
                        self.need(ok)?;
                    }
                    Kind::Int(_) if !matches!(n.kind, Kind::Int(_)) => {
                        let w = self.whole(n);
                        self.need(w)?;
                    }
                    _ => {}
                }
                Ok(())
            }
            (Sym::Bool(d), x) => {
                let t = self.truthy(x)?;
                self.emit(Op::Mov(*d, t))
            }
            (Sym::Val(d), x) => {
                let v = self.val(x)?;
                if v & CONST == 0 {
                    self.same_path(*d, v);
                }
                self.emit(Op::MovV(*d, v))
            }
            (Sym::Seq(_, ds), x) => {
                let Sym::Seq(_, xs) = spread(x.clone()) else { return err("the accumulator changed its shape") };
                for (d, x) in ds.iter().zip(xs.iter()) {
                    self.store(d, x)?;
                }
                Ok(())
            }
            (Sym::Map(ds), x) => {
                let Sym::Map(xs) = spread(x.clone()) else { return err("the accumulator changed its shape") };
                for ((_, d), (_, x)) in ds.iter().zip(xs.iter()) {
                    self.store(d, x)?;
                }
                Ok(())
            }
            _ => err("the accumulator changed its shape"),
        }
    }

    /// The registers of one room into another of the same shape.
    fn copy(&mut self, to: &Sym, from: &Sym) -> R<()> {
        match (to, from) {
            (Sym::Num(d), Sym::Num(x)) => {
                self.emit(Op::Mov(d.at, x.at))?;
                if let (Kind::Either(d, _), Kind::Either(x, _)) = (d.kind, x.kind) {
                    self.emit(Op::Mov(d, x))?;
                }
                Ok(())
            }
            (Sym::Bool(d), Sym::Bool(x)) => self.emit(Op::Mov(*d, *x)),
            (Sym::Val(d), Sym::Val(x)) => self.emit(Op::MovV(*d, *x)),
            (Sym::If(d, a, _), Sym::If(x, b, _)) => {
                self.emit(Op::Mov(*d, *x))?;
                self.copy(a, b)
            }
            (Sym::Seq(_, ds), Sym::Seq(_, xs)) => ds.iter().zip(xs.iter()).try_for_each(|(d, x)| self.copy(d, x)),
            (Sym::Map(ds), Sym::Map(xs)) => ds.iter().zip(xs.iter()).try_for_each(|(d, x)| self.copy(&d.1, &x.1)),
            _ => Ok(()),
        }
    }

    /// `some(f xs)`: the first answer that is true, and whether there is one.
    pub fn some(&mut self, f: &Sym, xs: &Sym) -> R<Sym> {
        if let Some(items) = self.items(xs) {
            return self.some_of(f, &items);
        }
        let found = self.reg();
        let no = self.no();
        self.emit(Op::Mov(found, no))?;
        self.epoch += 1;
        let mark = self.out.len();
        let not_yet = NIL;
        let r = self.gather(not_yet, xs, |s, acc, x| {
            let c = s.not(found)?;
            s.cond(
                c,
                |s| {
                    let r = s.call(f, vec![x])?;
                    let t = s.truthy(&r)?;
                    s.emit(Op::Mov(found, t))?;
                    s.cond(t, |_| Ok(truth(&r)), |_| Ok(NIL))
                },
                |_| Ok(acc),
            )
        })?;
        // Nothing to look for once it is found.
        for op in &mut self.out[mark..] {
            if let Op::Loop(_, _, stop, _) = op {
                *stop = found;
            }
        }
        Ok(r)
    }

    fn some_of(&mut self, f: &Sym, items: &[Sym]) -> R<Sym> {
        let Some((x, rest)) = items.split_first() else { return Ok(NIL) };
        let r = self.call(f, vec![x.clone()])?;
        let t = self.truthy(&r)?;
        self.cond(t, |_| Ok(truth(&r)), |s| s.some_of(f, rest))
    }

    // ------------------------------------------------------------ the answer

    /// How to build a value, once what it needs from outside is loaded.
    pub fn settle(&mut self, s: &Sym) -> R<Out> {
        crate::limits::spend()?;
        Ok(match s {
            Sym::Num(n) => match n.kind {
                Kind::Float => Out::Float(n.at),
                Kind::Int(_) => Out::Int(n.at),
                Kind::Either(w, _) => Out::Num(n.at, w),
            },
            Sym::Bool(r) => Out::Bool(*r),
            Sym::Val(_) | Sym::At(..) | Sym::Const(_) => Out::Val(self.val(s)?),
            Sym::Seq(is_vec, xs) => {
                if xs.iter().all(|x| matches!(x, Sym::Const(_))) {
                    let all = xs.iter().filter_map(|x| if let Sym::Const(v) = x { Some(v.clone()) } else { None });
                    let v = if *is_vec { Value::vec(all.collect()) } else { Value::list(all.collect()) };
                    return Ok(Out::Val(self.val(&Sym::Const(v))?));
                }
                let all = xs.iter().map(|x| self.settle(x)).collect::<R<Vec<_>>>()?;
                if *is_vec { Out::Vec(all) } else { Out::List(all) }
            }
            Sym::Map(kvs) => {
                Out::Map(kvs.iter().map(|(k, x)| Ok((k.clone(), self.settle(x)?))).collect::<R<Vec<_>>>()?)
            }
            Sym::With(base, kvs) => {
                let base = self.settle(base)?;
                let kvs = kvs.iter().map(|(k, x)| Ok((self.settle(k)?, self.settle(x)?))).collect::<R<Vec<_>>>()?;
                Out::With(base.into(), kvs)
            }
            Sym::Conj(base, x) => Out::Conj(self.settle(base)?.into(), self.settle(x)?.into()),
            Sym::If(c, a, b) => {
                let (a, ca) = self.apart(|s| s.settle(a))?;
                let (b, cb) = self.apart(|s| s.settle(b))?;
                if !ca.is_empty() || !cb.is_empty() {
                    self.emit(Op::If(*c, ca, cb))?;
                }
                Out::If(*c, a.into(), b.into())
            }
            Sym::Stream(st) => {
                let buf = self.nbufs;
                self.nbufs += 1;
                self.emit(Op::Start(buf))?;
                self.feed(s, &mut |s, x| {
                    let row = s.settle(&x)?;
                    s.rows.push(row);
                    let row = s.rows.len() as u32 - 1;
                    s.emit(Op::Push(buf, row))
                })?;
                Out::Buf(buf, st.is_vec)
            }
            Sym::Fun(_) => return err("it can't give back a function"),
            Sym::Never => {
                let nil = self.val(&NIL)?;
                Out::Val(nil)
            }
        })
    }
}

/// The shape that holds both. `ints`: may a number from outside be whole?
fn join(a: Shape, b: Shape, ints: bool) -> R<Shape> {
    use Shape::*;
    if a == b && !matches!((&a, &b), (Const(x), Const(y)) if !super::same_value(x, y)) {
        return Ok(a);
    }
    Ok(match (open(a), open(b)) {
        (Opt(a), Opt(b)) => Opt(join(*a, *b, ints)?.into()),
        (Const(Value::Nil), Val) | (Val, Const(_)) | (Const(_), Val) => Val,
        (Opt(a), Const(Value::Nil)) | (Const(Value::Nil), Opt(a)) => Opt(a),
        (Opt(a), b) | (b, Opt(a)) => match join(*a, b, ints)? {
            Val => Val,
            x => Opt(x.into()),
        },
        (Const(Value::Nil), x) | (x, Const(Value::Nil)) => Opt(x.into()),
        (Const(_), Const(_)) => Val,
        (Val, Float) | (Float, Val) if !ints => Float,
        (Val, Float | Int | Either) | (Float | Int | Either, Val) => Either,
        (Float | Int | Either, Float | Int | Either) => Either,
        (Seq(p, x), Seq(q, y)) if p == q && x.len() == y.len() => {
            Seq(p, x.into_iter().zip(y).map(|(x, y)| join(x, y, ints)).collect::<R<_>>()?)
        }
        (Map(x), Map(y)) if x.len() == y.len() && x.iter().zip(&y).all(|(p, q)| p.0 == q.0) => {
            Map(x.into_iter().zip(y).map(|(x, y)| Ok((x.0, join(x.1, y.1, ints)?))).collect::<R<_>>()?)
        }
        _ => {
            return err(
                "the accumulator of this reduce changes its shape: it can hold numbers, true or false, \
                 values from the arguments, and vectors and maps of those that keep their size and keys",
            );
        }
    })
}

/// A constant vector or map as the shape of its parts.
fn open(s: Shape) -> Shape {
    fn of(v: &Value) -> Shape {
        match v {
            Value::Int(_) => Shape::Int,
            Value::Float(_) => Shape::Float,
            Value::Bool(_) => Shape::Bool,
            v => open(Shape::Const(v.clone())),
        }
    }
    let Shape::Const(v) = &s else { return s };
    match v {
        Value::Vec(v) => Shape::Seq(true, v.iter().map(of).collect()),
        Value::List(v) => Shape::Seq(false, v.as_slice().iter().map(of).collect()),
        Value::Map(m) => Shape::Map(m.iter().map(|(k, x)| (k.clone(), of(x))).collect()),
        _ => s,
    }
}

