//! Runs a function's body with symbols for its arguments: every call is written out in place,
//! what is known gets worked out, and what is left becomes steps (`Op`).

use super::ops::{Bin, CONST, INT_MAX, Is, Mode, NONE, Op, Reg};
use crate::eval::{Capture, Expr, FnProto, Prim, R, err};
use crate::value::{Value, Var};
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

/// Whether a number is whole.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Kind {
    Float,
    /// Always; the bits its size needs at most.
    Int(u8),
    /// When the register isn't 0.
    Either(Reg, u8),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Num {
    pub at: Reg,
    pub kind: Kind,
}

/// How a value from outside is reached from another one.
#[derive(Clone, Debug)]
pub(super) enum Key {
    /// `v.name`
    Field(Rc<str>),
    At(Mode, u32),
    Item(Mode, Reg),
    /// By a key from outside: true for `v.(k)`, false for `get(v k)`.
    Val(bool, Reg),
}

/// A value while compiling.
#[derive(Clone, Debug)]
pub(super) enum Sym {
    Num(Num),
    Bool(Reg),
    /// A value from outside.
    Val(Reg),
    /// One read from outside, when something needs it.
    At(Reg, Key),
    Const(Value),
    /// A vector (true) or list of known length.
    Seq(bool, Rc<Vec<Sym>>),
    Map(Rc<Vec<(Value, Sym)>>),
    /// A map or vector with some keys set.
    With(Rc<Sym>, Rc<Vec<(Sym, Sym)>>),
    Conj(Rc<Sym>, Rc<Sym>),
    If(Reg, Rc<Sym>, Rc<Sym>),
    Stream(Rc<super::seqs::Stream>),
    Fun(Rc<Fun>),
    /// What follows a `die`.
    Never,
}

#[derive(Debug)]
pub(super) enum Fun {
    Made(Rc<Proto>, Vec<Sym>),
    Partial(Sym, Vec<Sym>),
    Complement(Sym),
    Constantly(Sym),
}

/// A function's code, with a name to print.
pub(super) struct Proto(pub Rc<FnProto>);
impl std::fmt::Debug for Proto {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0.name)
    }
}

pub(super) const NIL: Sym = Sym::Const(Value::Nil);
/// How deep calls are written out in place.
const MAX_DEPTH: usize = 64;
/// How many steps compiling one kernel may make.
const MAX_OPS: usize = 60_000;

/// What a step works out, to use an earlier one's answer again.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Memo {
    Bin(Bin, Reg, Reg),
    Un(usize, Reg),
    Is(Is, Reg),
    Len(bool, Reg),
    Same(Reg, Reg),
    Num(Reg),
    Field(Reg, Rc<str>),
    At(Mode, Reg, u32),
    Item(Mode, Reg, Reg),
    Key(bool, Reg, Reg),
    Checked(Reg),
}

pub(super) struct Compiler {
    pub out: Vec<Op>,
    made: usize,
    pub nregs: u32,
    pub nrefs: u32,
    pub nbufs: u32,
    pub nums: Vec<f64>,
    pub vals: Vec<Value>,
    pub fields: Vec<Rc<str>>,
    pub rows: Vec<super::ops::Out>,
    memo: HashMap<(u32, Memo), Num>,
    memo_log: Vec<(u32, Memo)>,
    /// Goes up when a register that was read may have changed.
    pub epoch: u32,
    depth: usize,
    /// Where each value register came from (`a.pos`), for the reads that turned out whole.
    paths: HashMap<Reg, Rc<str>>,
    /// The reads known to give whole numbers at times.
    ints: BTreeSet<Rc<str>>,
    /// Take every read to be whole at times.
    all_ints: bool,
    /// The number registers that take a read to be a double, and where from.
    pub sites: HashMap<Reg, Rc<str>>,
    /// The vars whose values this code was made from.
    pub deps: Vec<(Rc<Var>, Value)>,
}

/// What both sides of an `if` give, and the steps of each.
type Sides<T> = ((R<T>, R<T>), Vec<Op>, Vec<Op>);

impl Compiler {
    pub fn new(nargs: usize, names: &[String], ints: BTreeSet<Rc<str>>, all_ints: bool) -> Self {
        let paths = names.iter().enumerate().map(|(i, n)| (i as u32, Rc::from(n.as_str()))).collect();
        Compiler {
            out: Vec::new(),
            made: 0,
            nregs: 0,
            nrefs: nargs as u32,
            nbufs: 0,
            nums: Vec::new(),
            vals: Vec::new(),
            fields: Vec::new(),
            rows: Vec::new(),
            memo: HashMap::new(),
            memo_log: Vec::new(),
            epoch: 0,
            depth: 0,
            paths,
            ints,
            all_ints,
            sites: HashMap::new(),
            deps: Vec::new(),
        }
    }

    // ------------------------------------------------------------ registers

    pub fn reg(&mut self) -> Reg {
        self.nregs += 1;
        self.nregs - 1
    }

    pub fn new_ref(&mut self) -> Reg {
        self.nrefs += 1;
        self.nrefs - 1
    }

    pub fn emit(&mut self, op: Op) -> R<()> {
        self.made += 1;
        if self.made > MAX_OPS {
            return err("it is too long: the calls written out in place make too many steps");
        }
        self.out.push(op);
        Ok(())
    }

    /// The register that holds a constant number.
    pub fn num_const(&mut self, x: f64) -> Reg {
        let at = self.nums.iter().position(|y| y.to_bits() == x.to_bits()).unwrap_or_else(|| {
            self.nums.push(x);
            self.nums.len() - 1
        });
        CONST | at as u32
    }

    fn val_const(&mut self, v: &Value) -> Reg {
        let at = self.vals.iter().position(|w| super::same_value(v, w)).unwrap_or_else(|| {
            self.vals.push(v.clone());
            self.vals.len() - 1
        });
        CONST | at as u32
    }

    /// The number in a register, when it is a constant.
    pub fn known(&self, r: Reg) -> Option<f64> {
        (r != NONE && r & CONST != 0).then(|| self.nums[(r & !CONST) as usize])
    }

    pub fn yes(&mut self) -> Reg {
        self.num_const(1.0)
    }

    pub fn no(&mut self) -> Reg {
        self.num_const(0.0)
    }

    pub fn is(&mut self, t: bool) -> Reg {
        self.num_const(if t { 1.0 } else { 0.0 })
    }

    fn recall(&self, k: &Memo) -> Option<Num> {
        self.memo.get(&(self.epoch, k.clone())).copied()
    }

    fn keep(&mut self, k: Memo, n: Num) {
        self.memo.insert((self.epoch, k.clone()), n);
        self.memo_log.push((self.epoch, k));
    }

    /// Run `f` with its steps apart: what it works out isn't there afterwards.
    pub fn apart<T>(&mut self, f: impl FnOnce(&mut Self) -> R<T>) -> R<(T, Vec<Op>)> {
        let outer = std::mem::take(&mut self.out);
        let mark = self.memo_log.len();
        let r = f(self);
        let code = std::mem::replace(&mut self.out, outer);
        for k in self.memo_log.drain(mark..) {
            self.memo.remove(&k);
        }
        Ok((r?, code))
    }

    /// Run `f` with its steps added to the end of `code`.
    pub fn append<T>(&mut self, code: &mut Vec<Op>, f: impl FnOnce(&mut Self) -> R<T>) -> R<T> {
        let (r, more) = self.apart(f)?;
        code.extend(more);
        Ok(r)
    }

    /// Run `f` where c is true, for its steps alone.
    pub fn when(&mut self, c: Reg, f: impl FnOnce(&mut Self) -> R<()>) -> R<()> {
        match self.known(c) {
            Some(0.0) => Ok(()),
            Some(_) => f(self),
            None => {
                let ((), code) = self.apart(f)?;
                if code.is_empty() { Ok(()) } else { self.emit(Op::If(c, code, vec![])) }
            }
        }
    }

    // ------------------------------------------------------------ numbers

    fn bin1(&mut self, op: Bin, a: Reg, b: Reg) -> R<Reg> {
        if let (Some(x), Some(y)) = (self.known(a), self.known(b))
            && !(op == Bin::Div && y == 0.0)
        {
            return Ok(self.num_const(op.run(x, y)));
        }
        let k = Memo::Bin(op, a, b);
        if let Some(n) = self.recall(&k) {
            return Ok(n.at);
        }
        let d = self.reg();
        self.emit(Op::Bin(op, d, a, b))?;
        self.keep(k, Num { at: d, kind: Kind::Float });
        Ok(d)
    }

    pub fn un(&mut self, f: super::ops::Fun, a: Reg) -> R<Reg> {
        if let Some(x) = self.known(a) {
            return Ok(self.num_const(f(x)));
        }
        let k = Memo::Un(f as usize, a);
        if let Some(n) = self.recall(&k) {
            return Ok(n.at);
        }
        let d = self.reg();
        self.emit(if std::ptr::fn_addr_eq(f, f64::sqrt as super::ops::Fun) { Op::Sqrt(d, a) } else { Op::Un(f, d, a) })?;
        self.keep(k, Num { at: d, kind: Kind::Float });
        Ok(d)
    }

    pub fn not(&mut self, a: Reg) -> R<Reg> {
        if let Some(x) = self.known(a) {
            return Ok(self.is(x == 0.0));
        }
        let d = self.reg();
        self.emit(Op::Not(d, a))?;
        Ok(d)
    }

    /// Both true (1 or 0 each).
    pub fn and(&mut self, a: Reg, b: Reg) -> R<Reg> {
        match (self.known(a), self.known(b)) {
            (Some(0.0), _) | (_, Some(0.0)) => Ok(self.no()),
            (Some(_), _) => Ok(b),
            (_, Some(_)) => Ok(a),
            _ if a == b => Ok(a),
            _ => self.bin1(Bin::Mul, a.min(b), a.max(b)),
        }
    }

    pub fn need(&mut self, a: Reg) -> R<()> {
        match self.known(a) {
            Some(0.0) => self.emit(Op::Stop),
            Some(_) => Ok(()),
            None => {
                let k = Memo::Checked(a);
                if self.recall(&k).is_none() {
                    self.emit(Op::Need(a))?;
                    self.keep(k, Num { at: a, kind: Kind::Float });
                }
                Ok(())
            }
        }
    }

    /// 1 when the number is whole.
    pub fn whole(&mut self, n: Num) -> Reg {
        match n.kind {
            Kind::Float => self.no(),
            Kind::Int(_) => self.yes(),
            Kind::Either(w, _) => w,
        }
    }

    /// The kind of what two numbers make: whole when both are.
    fn both(&mut self, a: Num, b: Num, bits: impl Fn(u8, u8) -> u8) -> R<Kind> {
        Ok(match (a.kind, b.kind) {
            (Kind::Float, _) | (_, Kind::Float) => Kind::Float,
            (Kind::Int(x), Kind::Int(y)) => Kind::Int(bits(x, y)),
            (Kind::Either(w, x), Kind::Int(y)) | (Kind::Int(y), Kind::Either(w, x)) => Kind::Either(w, bits(x, y)),
            (Kind::Either(v, x), Kind::Either(w, y)) => Kind::Either(self.and(v, w)?, bits(x, y)),
        })
    }

    /// Whole numbers have one zero.
    fn one_zero(&mut self, n: Num) -> R<Num> {
        let w = self.whole(n);
        if self.known(w) == Some(0.0) {
            return Ok(n);
        }
        if let (Some(x), Some(_)) = (self.known(n.at), self.known(w)) {
            return Ok(Num { at: self.num_const(x + 0.0), ..n });
        }
        let d = self.reg();
        self.emit(Op::Zero(d, n.at, w))?;
        Ok(Num { at: d, ..n })
    }

    /// Stop when a whole number may have passed what a double holds exactly.
    fn fits(&mut self, n: Num) -> R<Num> {
        let kind = match n.kind {
            Kind::Int(b) if b > 53 => Kind::Int(53),
            Kind::Either(w, b) if b > 53 => Kind::Either(w, 53),
            _ => return Ok(n),
        };
        let w = self.whole(n);
        if let Some(x) = self.known(n.at)
            && x.abs() < INT_MAX
        {
            return Ok(Num { at: n.at, kind: self.tight(x, kind) });
        }
        self.emit(Op::Fits(n.at, w))?;
        Ok(Num { at: n.at, kind })
    }

    /// The bits a known whole number needs.
    fn tight(&self, x: f64, kind: Kind) -> Kind {
        let bits = (x.abs() + 1.0).log2().ceil() as u8;
        match kind {
            Kind::Int(_) => Kind::Int(bits),
            Kind::Either(w, _) => Kind::Either(w, bits),
            k => k,
        }
    }

    pub fn arith(&mut self, op: Bin, a: Num, b: Num) -> R<Num> {
        let at = self.bin1(op, a.at, b.at)?;
        let n = match op {
            Bin::Add | Bin::Sub => Num { at, kind: self.both(a, b, |x, y| x.max(y) + 1)? },
            Bin::Mul => {
                let n = Num { at, kind: self.both(a, b, |x, y| x + y)? };
                // Only a factor below 0 makes a -0.0 of whole numbers.
                let plain = |s: &Self, n: Num| s.known(n.at).is_some_and(|x| x > 0.0);
                if plain(self, a) || plain(self, b) { n } else { self.one_zero(n)? }
            }
            Bin::Div => {
                let kind = match self.both(a, b, |x, _| x)? {
                    Kind::Float => return Ok(Num { at, kind: Kind::Float }),
                    k => k,
                };
                let rest = self.bin1(Bin::Rem, a.at, b.at)?;
                let zero = self.no();
                let even = self.bin1(Bin::Eq, rest, zero)?;
                let both = self.whole(Num { at, kind });
                let w = self.and(both, even)?;
                let bits = match kind {
                    Kind::Int(b) | Kind::Either(_, b) => b,
                    Kind::Float => 0,
                };
                let kind = match self.known(w) {
                    Some(0.0) => Kind::Float,
                    Some(_) => Kind::Int(bits),
                    None => Kind::Either(w, bits),
                };
                self.one_zero(Num { at, kind })?
            }
            Bin::Quot | Bin::Rem | Bin::Mod => {
                let kind = self.both(a, b, |x, y| x.max(y))?;
                let w = self.whole(Num { at, kind });
                if self.known(w) != Some(0.0) {
                    match self.known(b.at) {
                        Some(0.0) => self.emit(Op::Stop)?,
                        Some(_) => {}
                        None => {
                            // Whole numbers have no quotient by 0; doubles do, but then the
                            // plain function can give it.
                            let zero = self.no();
                            let z = self.bin1(Bin::Eq, b.at, zero)?;
                            let ok = self.not(z)?;
                            self.need(ok)?;
                        }
                    }
                }
                self.one_zero(Num { at, kind })?
            }
            _ => Num { at, kind: Kind::Float },
        };
        self.fits(n)
    }

    /// 1 when the comparison holds.
    pub fn compare(&mut self, op: Bin, a: Num, b: Num) -> R<Reg> {
        self.bin1(op, a.at, b.at)
    }

    /// Whole, by leaving out what is behind the point.
    pub fn truncated(&mut self, n: Num) -> R<Num> {
        if let Kind::Int(_) = n.kind {
            return Ok(n);
        }
        if let Some(x) = self.known(n.at)
            && x.abs() <= INT_MAX
        {
            let x = x.trunc() + 0.0;
            return Ok(Num { at: self.num_const(x), kind: self.tight(x, Kind::Int(53)) });
        }
        let d = self.reg();
        self.emit(Op::ToInt(d, n.at))?;
        Ok(Num { at: d, kind: Kind::Int(53) })
    }

    /// The larger or smaller of two, the later one when they are equal.
    pub fn pick(&mut self, op: Bin, a: Num, b: Num) -> R<Num> {
        let at = self.bin1(op, a.at, b.at)?;
        let kind = match (a.kind, b.kind) {
            (Kind::Float, Kind::Float) => Kind::Float,
            (Kind::Int(x), Kind::Int(y)) => Kind::Int(x.max(y)),
            (Kind::Either(v, x), Kind::Either(w, y)) if v == w => Kind::Either(v, x.max(y)),
            _ => {
                let bits = |k| match k {
                    Kind::Int(b) | Kind::Either(_, b) => b,
                    Kind::Float => 0,
                };
                // Is it b?
                let second = if op == Bin::Max {
                    self.bin1(Bin::Ge, b.at, a.at)?
                } else {
                    self.bin1(Bin::Le, b.at, a.at)?
                };
                let (wa, wb) = (self.whole(a), self.whole(b));
                let d = self.reg();
                self.emit(Op::If(second, vec![Op::Mov(d, wb)], vec![Op::Mov(d, wa)]))?;
                Kind::Either(d, bits(a.kind).max(bits(b.kind)))
            }
        };
        Ok(Num { at, kind })
    }

    pub fn const_num(&mut self, v: &Value) -> Option<Num> {
        match v {
            Value::Int(i) if i.unsigned_abs() <= INT_MAX as u64 => {
                let x = *i as f64;
                Some(Num { at: self.num_const(x), kind: self.tight(x, Kind::Int(0)) })
            }
            Value::Float(f) => Some(Num { at: self.num_const(*f), kind: Kind::Float }),
            _ => None,
        }
    }

    pub fn int(&mut self, i: i64) -> Num {
        let x = i as f64;
        Num { at: self.num_const(x), kind: self.tight(x, Kind::Int(0)) }
    }

    // ------------------------------------------------------------ values from outside

    /// The register of a value from outside.
    pub fn val(&mut self, s: &Sym) -> R<Reg> {
        let (from, key) = match s {
            Sym::Val(r) => return Ok(*r),
            Sym::Const(v) => return Ok(self.val_const(v)),
            Sym::At(from, key) => (*from, key),
            _ => return err("this needs a value from the arguments, and this one is made in the kernel"),
        };
        let memo = match key {
            Key::Field(k) => Memo::Field(from, k.clone()),
            Key::At(m, i) => Memo::At(*m, from, *i),
            Key::Item(m, i) => Memo::Item(*m, from, *i),
            Key::Val(dot, k) => Memo::Key(*dot, from, *k),
        };
        if let Some(n) = self.recall(&memo) {
            return Ok(n.at);
        }
        let d = self.new_ref();
        let base = self.paths.get(&from).cloned().unwrap_or_else(|| Rc::from("?"));
        let (op, path) = match key {
            Key::Field(k) => {
                self.fields.push(k.clone());
                (Op::Field(d, from, self.fields.len() as u32 - 1), format!("{base}.{k}"))
            }
            Key::At(m, i) => (Op::At(*m, d, from, *i), format!("{base}[{i}]")),
            Key::Item(m, i) => (Op::Item(*m, d, from, *i), format!("{base}[]")),
            Key::Val(dot, k) => {
                let name = match self.vals.get((k & !CONST) as usize) {
                    Some(Value::Str(name) | Value::Kw(name)) if k & CONST != 0 => format!(".{name}"),
                    _ => "[]".into(),
                };
                (Op::Key(*dot, d, from, *k), format!("{base}{name}"))
            }
        };
        self.paths.insert(d, path.into());
        self.emit(op)?;
        self.keep(memo, Num { at: d, kind: Kind::Float });
        Ok(d)
    }

    pub fn same_path(&mut self, d: Reg, from: Reg) {
        if let Some(p) = self.paths.get(&from).cloned() {
            self.paths.insert(d, p);
        }
    }

    /// Has any read given a whole number so far?
    pub fn sees_ints(&self) -> bool {
        self.all_ints || !self.ints.is_empty()
    }

    fn may_be_int(&self, v: Reg) -> bool {
        self.all_ints || self.paths.get(&v).is_some_and(|p| self.ints.contains(p))
    }

    /// The number in a value from outside.
    fn read(&mut self, v: Reg) -> R<Num> {
        if let Some(n) = self.recall(&Memo::Num(v)) {
            return Ok(n);
        }
        let d = self.reg();
        let n = if self.may_be_int(v) {
            let w = self.reg();
            self.emit(Op::Num(d, w, v))?;
            Num { at: d, kind: Kind::Either(w, 26) }
        } else {
            self.sites.insert(d, self.paths.get(&v).cloned().unwrap_or_else(|| Rc::from("?")));
            self.emit(Op::Num(d, NONE, v))?;
            Num { at: d, kind: Kind::Float }
        };
        self.keep(Memo::Num(v), n);
        Ok(n)
    }

    pub fn is_a(&mut self, is: Is, v: Reg) -> R<Reg> {
        if let Some(n) = self.recall(&Memo::Is(is, v)) {
            return Ok(n.at);
        }
        let d = self.reg();
        self.emit(Op::Is(is, d, v))?;
        self.keep(Memo::Is(is, v), Num { at: d, kind: Kind::Float });
        Ok(d)
    }

    /// How many items a value from outside has.
    pub fn len(&mut self, walked: bool, v: Reg) -> R<Num> {
        let kind = Kind::Int(32);
        if let Some(n) = self.recall(&Memo::Len(walked, v)) {
            return Ok(n);
        }
        let d = self.reg();
        self.emit(Op::Len(walked, d, v))?;
        self.keep(Memo::Len(walked, v), Num { at: d, kind });
        Ok(Num { at: d, kind })
    }

    pub fn same(&mut self, a: Reg, b: Reg) -> R<Reg> {
        if let Some(n) = self.recall(&Memo::Same(a, b)) {
            return Ok(n.at);
        }
        let d = self.reg();
        self.emit(Op::Same(d, a, b))?;
        self.keep(Memo::Same(a, b), Num { at: d, kind: Kind::Float });
        Ok(d)
    }

    // ------------------------------------------------------------ symbols

    pub fn bool_sym(&self, r: Reg) -> Sym {
        match self.known(r) {
            Some(x) => Sym::Const(Value::Bool(x != 0.0)),
            None => Sym::Bool(r),
        }
    }

    /// The number a symbol stands for.
    pub fn num(&mut self, s: &Sym) -> R<Num> {
        match s {
            Sym::Num(n) => Ok(*n),
            Sym::Const(v) => match self.const_num(v) {
                Some(n) => Ok(n),
                None if matches!(v, Value::Int(_)) => {
                    self.emit(Op::Stop)?;
                    Ok(self.int(0))
                }
                None => err(format!("a number is needed here, and this is {}", what(s))),
            },
            Sym::Val(_) | Sym::At(..) => {
                let v = self.val(s)?;
                self.read(v)
            }
            Sym::Never => Ok(self.int(0)),
            Sym::If(c, a, b) => {
                let ((x, y), ca, cb) = self.sides(|s| s.num(a), |s| s.num(b))?;
                match (x, y) {
                    (Err(e), Err(_)) => Err(e),
                    (Ok(x), Err(_)) => self.one_side(*c, true, x, ca),
                    (Err(_), Ok(y)) => self.one_side(*c, false, y, cb),
                    (Ok(x), Ok(y)) => self.join_num(*c, x, y, ca, cb),
                }
            }
            _ => err(format!("a number is needed here, and this is {}", what(s))),
        }
    }

    /// Both sides of an `if`, each with its steps; a side may be an error.
    fn sides<T>(
        &mut self,
        a: impl FnOnce(&mut Self) -> R<T>,
        b: impl FnOnce(&mut Self) -> R<T>,
    ) -> R<Sides<T>> {
        let (x, ca) = self.apart(|s| Ok(a(s)))?;
        let (y, cb) = self.apart(|s| Ok(b(s)))?;
        Ok(((x, y), ca, cb))
    }

    /// The other side is no number: there the plain function answers (with its error).
    fn one_side(&mut self, c: Reg, first: bool, n: Num, code: Vec<Op>) -> R<Num> {
        let ok = if first { c } else { self.not(c)? };
        self.need(ok)?;
        for op in code {
            self.emit(op)?;
        }
        Ok(n)
    }

    fn join_num(&mut self, c: Reg, x: Num, y: Num, mut ca: Vec<Op>, mut cb: Vec<Op>) -> R<Num> {
        let d = self.reg();
        ca.push(Op::Mov(d, x.at));
        cb.push(Op::Mov(d, y.at));
        let kind = match (x.kind, y.kind) {
            (Kind::Float, Kind::Float) => Kind::Float,
            (Kind::Int(a), Kind::Int(b)) => Kind::Int(a.max(b)),
            (a, b) => {
                let bits = |k| match k {
                    Kind::Int(b) | Kind::Either(_, b) => b,
                    Kind::Float => 0,
                };
                let w = self.reg();
                let (wx, wy) = (self.whole(x), self.whole(y));
                ca.push(Op::Mov(w, wx));
                cb.push(Op::Mov(w, wy));
                Kind::Either(w, bits(a).max(bits(b)))
            }
        };
        self.emit(Op::If(c, ca, cb))?;
        Ok(Num { at: d, kind })
    }

    /// 1 when the symbol is neither nil nor false.
    pub fn truthy(&mut self, s: &Sym) -> R<Reg> {
        match s {
            Sym::Bool(r) => Ok(*r),
            Sym::Const(v) => Ok(self.is(v.truthy())),
            Sym::Val(_) | Sym::At(..) => {
                let v = self.val(s)?;
                self.is_a(Is::Truthy, v)
            }
            Sym::If(c, a, b) => {
                let ((x, y), ca, cb) = self.sides(|s| s.truthy(a), |s| s.truthy(b))?;
                self.join_bool(*c, x?, y?, ca, cb)
            }
            Sym::Never => Ok(self.no()),
            _ => Ok(self.yes()),
        }
    }

    /// The value where it is known to be nil or false.
    fn falsy(&mut self, s: &Sym) -> R<Sym> {
        Ok(match s {
            Sym::If(c, a, b) => {
                let ((a, b), ca, cb) = self.sides(|s| s.falsy(a), |s| s.falsy(b))?;
                if !ca.is_empty() || !cb.is_empty() {
                    self.emit(Op::If(*c, ca, cb))?;
                }
                match (a?, b?) {
                    (Sym::Never, x) | (x, Sym::Never) => x,
                    (a, b) => Sym::If(*c, a.into(), b.into()),
                }
            }
            Sym::Val(_) | Sym::At(..) => {
                let v = self.val(s)?;
                Sym::If(self.is_a(Is::Nil, v)?, NIL.into(), Sym::Const(Value::Bool(false)).into())
            }
            Sym::Bool(_) => Sym::Const(Value::Bool(false)),
            Sym::Const(v) if !v.truthy() => s.clone(),
            _ => Sym::Never,
        })
    }

    pub fn join_bool(&mut self, c: Reg, x: Reg, y: Reg, mut ca: Vec<Op>, mut cb: Vec<Op>) -> R<Reg> {
        if ca.is_empty() && cb.is_empty() {
            match (self.known(x), self.known(y)) {
                (Some(1.0), Some(0.0)) => return Ok(c),
                (Some(0.0), Some(1.0)) => return self.not(c),
                (Some(p), Some(q)) if p == q => return Ok(x),
                // `and` and `or`.
                (_, Some(0.0)) => return self.and(c, x),
                (Some(1.0), _) if y == c => return Ok(c),
                _ => {}
            }
        }
        let d = self.reg();
        ca.push(Op::Mov(d, x));
        cb.push(Op::Mov(d, y));
        self.emit(Op::If(c, ca, cb))?;
        Ok(d)
    }

    /// Either side, as c says.
    pub fn cond(
        &mut self,
        c: Reg,
        a: impl FnOnce(&mut Self) -> R<Sym>,
        b: impl FnOnce(&mut Self) -> R<Sym>,
    ) -> R<Sym> {
        if let Some(x) = self.known(c) {
            return if x != 0.0 { a(self) } else { b(self) };
        }
        let ((x, y), mut ca, mut cb) = self.sides(a, b)?;
        let r = self.merge(c, x?, y?, &mut ca, &mut cb)?;
        if !ca.is_empty() || !cb.is_empty() {
            self.emit(Op::If(c, ca, cb))?;
        }
        Ok(r)
    }

    fn merge(&mut self, c: Reg, a: Sym, b: Sym, ca: &mut Vec<Op>, cb: &mut Vec<Op>) -> R<Sym> {
        let number = |s: &Sym| matches!(s, Sym::Num(_) | Sym::Const(Value::Int(_) | Value::Float(_)));
        let outside = |s: &Sym| matches!(s, Sym::Val(_) | Sym::At(..));
        let truth = |s: &Sym| matches!(s, Sym::Bool(_) | Sym::Const(Value::Bool(_)));
        Ok(match (a, b) {
            (Sym::Never, x) | (x, Sym::Never) => x,
            (Sym::Const(x), Sym::Const(y)) if super::same_value(&x, &y) => Sym::Const(x),
            // One from outside beside a number is taken to be one too.
            (a, b) if (number(&a) && (number(&b) || outside(&b))) || (outside(&a) && number(&b)) => {
                let x = self.append(ca, |s| s.num(&a))?;
                let y = self.append(cb, |s| s.num(&b))?;
                if x == y {
                    return Ok(Sym::Num(x));
                }
                let d = self.reg();
                ca.push(Op::Mov(d, x.at));
                cb.push(Op::Mov(d, y.at));
                let bits = |k| match k {
                    Kind::Int(b) | Kind::Either(_, b) => b,
                    Kind::Float => 0,
                };
                let kind = match (x.kind, y.kind) {
                    (Kind::Float, Kind::Float) => Kind::Float,
                    (Kind::Int(p), Kind::Int(q)) => Kind::Int(p.max(q)),
                    (Kind::Either(v, p), Kind::Either(w, q)) if v == w => Kind::Either(v, p.max(q)),
                    (p, q) => {
                        let w = self.reg();
                        let (wx, wy) = (self.whole(x), self.whole(y));
                        ca.push(Op::Mov(w, wx));
                        cb.push(Op::Mov(w, wy));
                        Kind::Either(w, bits(p).max(bits(q)))
                    }
                };
                Sym::Num(Num { at: d, kind })
            }
            (a, b) if truth(&a) && truth(&b) => {
                let (x, y) = (self.truthy(&a)?, self.truthy(&b)?);
                if x == y {
                    return Ok(self.bool_sym(x));
                }
                if let (Some(p), Some(q)) = (self.known(x), self.known(y)) {
                    let r = if p > q { c } else { self.not(c)? };
                    return Ok(Sym::Bool(r));
                }
                let d = self.reg();
                ca.push(Op::Mov(d, x));
                cb.push(Op::Mov(d, y));
                Sym::Bool(d)
            }
            (a, b)
                if (outside(&a) || matches!(a, Sym::Const(_)))
                    && (outside(&b) || matches!(b, Sym::Const(_)))
                    && (outside(&a) || outside(&b)) =>
            {
                let x = self.append(ca, |s| s.val(&a))?;
                let y = self.append(cb, |s| s.val(&b))?;
                if x == y {
                    return Ok(Sym::Val(x));
                }
                let d = self.new_ref();
                self.same_path(d, if x & CONST != 0 { y } else { x });
                ca.push(Op::MovV(d, x));
                cb.push(Op::MovV(d, y));
                Sym::Val(d)
            }
            (a, b) => match (spread(a), spread(b)) {
                (Sym::Seq(p, x), Sym::Seq(q, y)) if p == q && x.len() == y.len() => {
                    let mut all = Vec::with_capacity(x.len());
                    for (x, y) in x.iter().zip(y.iter()) {
                        all.push(self.merge(c, x.clone(), y.clone(), ca, cb)?);
                    }
                    Sym::Seq(p, all.into())
                }
                (Sym::Map(x), Sym::Map(y)) if x.len() == y.len() && x.iter().zip(y.iter()).all(|(p, q)| p.0 == q.0) => {
                    let mut all = Vec::with_capacity(x.len());
                    for ((k, x), (_, y)) in x.iter().zip(y.iter()) {
                        all.push((k.clone(), self.merge(c, x.clone(), y.clone(), ca, cb)?));
                    }
                    Sym::Map(all.into())
                }
                (a, b) => Sym::If(c, a.into(), b.into()),
            },
        })
    }

    /// `v.k`, `get(v k)`, `nth(v k)`: dot is true for the first.
    pub fn index(&mut self, s: &Sym, k: &Sym, mode: Mode) -> R<Sym> {
        match (s, k) {
            (Sym::Never, _) | (_, Sym::Never) => return Ok(Sym::Never),
            (Sym::If(c, a, b), _) => {
                return self.cond(*c, |s| s.index(a, k, mode), |s| s.index(b, k, mode));
            }
            (_, Sym::If(c, a, b)) => {
                return self.cond(*c, |t| t.index(s, a, mode), |t| t.index(s, b, mode));
            }
            // A number that was worked out while compiling.
            (_, Sym::Num(n)) => {
                let whole = self.whole(*n);
                if let (Some(x), Some(w)) = (self.known(n.at), self.known(whole)) {
                    let int = w != 0.0 || mode == Mode::Nth;
                    let k = if int { Value::Int(x as i64) } else { Value::Float(x) };
                    return self.index(s, &Sym::Const(k), mode);
                }
            }
            // `nth` leaves out what is behind the point.
            (_, Sym::Const(Value::Float(x))) if mode == Mode::Nth && x.abs() < INT_MAX => {
                return self.index(s, &Sym::Const(Value::Int(*x as i64)), mode);
            }
            _ => {}
        }
        match s {
            Sym::Const(v) => {
                if let Sym::Const(k) = k {
                    return super::calls::index_const(v, k, mode).map(Sym::Const);
                }
                if v.is_nil() {
                    return Ok(NIL);
                }
                let v = self.val_const(v);
                self.index(&Sym::Val(v), k, mode)
            }
            Sym::Val(_) | Sym::At(..) => {
                let v = self.val(s)?;
                let key = match k {
                    Sym::Const(Value::Sym(n)) if mode == Mode::Dot && &**n == "$" => {
                        return self.last(s);
                    }
                    Sym::Const(Value::Sym(n)) if mode == Mode::Dot => Key::Field(n.clone()),
                    Sym::Const(Value::Int(i)) if (0..=i64::from(u32::MAX)).contains(i) => Key::At(mode, *i as u32),
                    Sym::Num(n) => return self.index_at(s, *n, mode),
                    _ if mode == Mode::Nth => {
                        let n = self.num(k)?;
                        return self.index_at(s, n, mode);
                    }
                    Sym::Const(k) => Key::Val(mode == Mode::Dot, self.val_const(k)),
                    Sym::Val(_) | Sym::At(..) => {
                        let k = self.val(k)?;
                        Key::Val(mode == Mode::Dot, k)
                    }
                    _ => return err(format!("{} can't be a key here", what(k))),
                };
                let at = Sym::At(v, key);
                if matches!(mode, Mode::Nth | Mode::First) {
                    // An error, if there is one, comes also when nothing uses the item.
                    let v = self.val(&at)?;
                    return Ok(Sym::Val(v));
                }
                Ok(at)
            }
            Sym::Seq(is_vec, xs) => match k {
                Sym::Const(Value::Int(i)) if mode != Mode::Get || *is_vec => {
                    match usize::try_from(*i).ok().and_then(|i| xs.get(i)) {
                        Some(x) => Ok(x.clone()),
                        None if mode == Mode::Nth => self.stop(),
                        None => Ok(NIL),
                    }
                }
                Sym::Const(Value::Sym(n)) if mode == Mode::Dot && &**n == "$" => self.last(s),
                Sym::Const(_) => Ok(NIL),
                _ if mode != Mode::Get || *is_vec => {
                    let mut n = self.num(k)?;
                    if mode == Mode::Nth {
                        n = self.truncated(n)?;
                    }
                    let w = self.whole(n);
                    self.need(w)?;
                    self.pick_item(xs, n, mode)
                }
                _ => Ok(NIL),
            },
            Sym::Map(kvs) => {
                let Sym::Const(k) = k else {
                    return err("it can't read a key only known at run time from a map made in the kernel");
                };
                Ok(find_key(kvs.iter().map(|(k, x)| (k, x)), k, mode).map_or(NIL, |(_, x)| x.clone()))
            }
            Sym::With(base, kvs) => {
                let Sym::Const(k) = k else {
                    return err("it can't read a key only known at run time from a map the kernel has changed");
                };
                let mut known = Vec::with_capacity(kvs.len());
                for (k, x) in kvs.iter() {
                    let Sym::Const(k) = k else {
                        return err("it can't read back a map that was changed at a key only known at run time");
                    };
                    known.push((k, x));
                }
                let Some((found, x)) = find_key(known.into_iter(), k, mode) else {
                    return self.index(base, &Sym::Const(k.clone()), mode);
                };
                // `m.k` prefers a symbol key, then a string: the map below may have one.
                if mode == Mode::Dot && matches!(k, Value::Sym(_)) && !matches!(found, Value::Sym(_)) {
                    let is = if matches!(found, Value::Str(_)) { Is::NoSyms } else { Is::KwOnly };
                    let ok = self.test(is, base)?;
                    self.need(ok)?;
                }
                Ok(x.clone())
            }
            Sym::Num(_) | Sym::Bool(_) => match mode {
                Mode::Nth => err(format!("it can't take an item of {}", what(s))),
                Mode::First => err(format!("it can't take an item of {}", what(s))),
                _ => Ok(NIL),
            },
            _ => err(format!("it can't take an item of {}", what(s))),
        }
    }

    /// An item of a value from outside at a number.
    fn index_at(&mut self, s: &Sym, n: Num, mode: Mode) -> R<Sym> {
        let n = if mode == Mode::Nth { self.truncated(n)? } else { n };
        let w = self.whole(n);
        // `v.(1.0)` is nil and `m.(1.0)` a key: the plain function knows.
        self.need(w)?;
        if !matches!(s, Sym::Val(_) | Sym::At(..) | Sym::Const(_)) {
            let Sym::Seq(_, xs) = s else { return err(format!("it can't take an item of {}", what(s))) };
            return self.pick_item(xs, n, mode);
        }
        let v = self.val(s)?;
        let at = Sym::At(v, Key::Item(mode, n.at));
        if matches!(mode, Mode::Nth | Mode::First) {
            return Ok(Sym::Val(self.val(&at)?));
        }
        Ok(at)
    }

    /// One of the items made in the kernel, by a number only known at run time.
    fn pick_item(&mut self, xs: &Rc<Vec<Sym>>, n: Num, mode: Mode) -> R<Sym> {
        if xs.len() > 16 {
            return err("it can't pick, at run time, an item of a vector of over 16 items made in the kernel");
        }
        self.pick_from(xs, 0, n, mode)
    }

    fn pick_from(&mut self, xs: &Rc<Vec<Sym>>, i: usize, n: Num, mode: Mode) -> R<Sym> {
        let Some(x) = xs.get(i) else {
            return if mode == Mode::Nth { self.stop() } else { Ok(NIL) };
        };
        let here = self.int(i as i64);
        let c = self.compare(Bin::Eq, n, here)?;
        self.cond(c, |_| Ok(x.clone()), |s| s.pick_from(xs, i + 1, n, mode))
    }

    /// The plain function answers from here on.
    pub fn stop(&mut self) -> R<Sym> {
        self.emit(Op::Stop)?;
        Ok(Sym::Never)
    }

    /// 1 when the symbol is of that kind.
    pub fn test(&mut self, is: Is, s: &Sym) -> R<Reg> {
        let t = match s {
            Sym::Const(v) => is.holds(v),
            Sym::Val(_) | Sym::At(..) => {
                let v = self.val(s)?;
                return self.is_a(is, v);
            }
            Sym::If(c, a, b) => {
                let ((x, y), ca, cb) = self.sides(|s| s.test(is, a), |s| s.test(is, b))?;
                return self.join_bool(*c, x?, y?, ca, cb);
            }
            Sym::Bool(r) => match is {
                Is::Truthy | Is::True => return Ok(*r),
                Is::False => return self.not(*r),
                Is::Bool => true,
                _ => false,
            },
            Sym::Num(n) => match is {
                Is::Int => return Ok(self.whole(*n)),
                Is::Float => {
                    let w = self.whole(*n);
                    return self.not(w);
                }
                Is::Truthy | Is::Number => true,
                _ => false,
            },
            Sym::Seq(v, _) => match is {
                Is::Vec => *v,
                Is::List => !v,
                Is::Truthy | Is::Seq => true,
                _ => false,
            },
            Sym::Map(kvs) => match is {
                Is::NoSyms => kvs.iter().all(|(k, _)| !matches!(k, Value::Sym(_))),
                Is::KwOnly => kvs.iter().all(|(k, _)| !matches!(k, Value::Sym(_) | Value::Str(_))),
                is => matches!(is, Is::Map | Is::MapOrNil | Is::Truthy),
            },
            Sym::With(base, kvs) => match is {
                Is::Truthy => true,
                Is::Nil | Is::Number | Is::Int | Is::Float | Is::Bool | Is::True | Is::False | Is::Str | Is::List => false,
                Is::Map | Is::MapOrNil => return self.test(Is::MapOrNil, base),
                Is::Seq => return self.test(Is::Vec, base),
                Is::NoSyms if kvs.iter().any(|(k, _)| !matches!(k, Sym::Const(Value::Str(_) | Value::Kw(_)))) => false,
                Is::KwOnly if kvs.iter().any(|(k, _)| !matches!(k, Sym::Const(Value::Kw(_)))) => false,
                Is::Vec | Is::NoSyms | Is::KwOnly => return self.test(is, base),
            },
            Sym::Stream(st) => match is {
                Is::Vec => st.is_vec,
                Is::List => !st.is_vec,
                Is::Truthy | Is::Seq => true,
                _ => false,
            },
            Sym::Fun(_) => is == Is::Truthy,
            Sym::Conj(..) => match is {
                Is::Truthy => true,
                _ => return err("it can't tell what kind of value a list that grows is"),
            },
            Sym::Never => false,
        };
        Ok(self.is(t))
    }

    // ------------------------------------------------------------ code

    pub fn global(&mut self, v: &Rc<Var>, pos: u32) -> R<Value> {
        if !v.bound.get() {
            return Err(crate::eval::env_unbound(v, pos));
        }
        let x = v.value.borrow().clone();
        if !self.deps.iter().any(|(w, _)| Rc::ptr_eq(v, w)) {
            self.deps.push((v.clone(), x.clone()));
        }
        Ok(x)
    }

    fn all(&mut self, xs: &[Expr], f: &mut Vec<Sym>, up: &[Sym]) -> R<Vec<Sym>> {
        xs.iter().map(|x| self.expr(x, f, up)).collect()
    }

    pub fn expr(&mut self, e: &Expr, f: &mut Vec<Sym>, up: &[Sym]) -> R<Sym> {
        Ok(match e {
            Expr::Const(v) => Sym::Const(v.clone()),
            Expr::Local(i) | Expr::MoveLocal(i) => f[*i as usize].clone(),
            Expr::Up(i) => up[*i as usize].clone(),
            Expr::Global(v, pos) => Sym::Const(self.global(v, *pos)?),
            Expr::If(c, a, b) => {
                let slot = if let Expr::Local(i) = &**c { Some(*i as usize) } else { None };
                let c = self.expr(c, f, up)?;
                if matches!(c, Sym::Never) {
                    return Ok(Sym::Never);
                }
                let (mut fa, mut fb) = (f.clone(), f.clone());
                // `and` and `or` give what they tested: here it is known to be true, and there not.
                if let Some(i) = slot {
                    fa[i] = truth(&c);
                    fb[i] = self.falsy(&c)?;
                }
                let c = self.truthy(&c)?;
                self.cond(c, |s| s.expr(a, &mut fa, up), |s| s.expr(b, &mut fb, up))?
            }
            Expr::Do(es) => {
                let mut last = NIL;
                for x in es {
                    last = self.expr(x, f, up)?;
                    if matches!(last, Sym::Never) {
                        break;
                    }
                }
                last
            }
            Expr::Let(bs, body) => {
                for (slot, x) in bs {
                    let x = self.expr(x, f, up)?;
                    f[*slot as usize] = x;
                }
                self.expr(body, f, up)?
            }
            Expr::VecLit(xs) => Sym::Seq(true, self.all(xs, f, up)?.into()),
            Expr::MapLit(kvs) => {
                let mut flat = Vec::with_capacity(kvs.len() * 2);
                for (k, v) in kvs {
                    flat.push(self.expr(k, f, up)?);
                    flat.push(self.expr(v, f, up)?);
                }
                self.make_map(flat)?
            }
            Expr::MapOf(_, args, _) => {
                let args = self.all(args, f, up)?;
                self.make_map(args)?
            }
            Expr::MakeFn(p, caps) => {
                let caps = caps.iter().map(|c| match c {
                    Capture::Local(i) => f[*i as usize].clone(),
                    Capture::Up(i) => up[*i as usize].clone(),
                });
                Sym::Fun(Fun::Made(Proto(p.clone()).into(), caps.collect()).into())
            }
            Expr::Prim(p, v, args, pos) => {
                let (a, b) = (self.expr(&args[0], f, up)?, self.expr(&args[1], f, up)?);
                self.prim(*p, &a, &b).map_err(|e| e.at(*pos, &v.name))?
            }
            Expr::Call(g, args, pos) => {
                let g = self.expr(g, f, up)?;
                let args = self.all(args, f, up)?;
                self.call(&g, args).map_err(|e| e.at(*pos, &Rc::from("fn")))?
            }
            Expr::CallGlobal(v, args, pos) => {
                let g = self.global(v, *pos)?;
                if super::calls::dies(&g) {
                    return self.stop();
                }
                let args = self.all(args, f, up)?;
                self.call(&Sym::Const(g), args).map_err(|e| e.at(*pos, &v.name))?
            }
            Expr::Throw(_) => self.stop()?,
            Expr::Loop(..) | Expr::Recur(..) => {
                return err("it can't have loop/recur: use reduce, or map over a range");
            }
            Expr::Try(..) => return err("it can't have try/catch"),
            Expr::SetLit(_) => return err("it can't make a set"),
            Expr::Def(..) | Expr::DefOnce(..) => return err("it can't define names"),
        })
    }

    fn prim(&mut self, p: Prim, a: &Sym, b: &Sym) -> R<Sym> {
        if p == Prim::GetSym {
            return self.index(a, b, Mode::Dot);
        }
        if matches!(a, Sym::Never) || matches!(b, Sym::Never) {
            return Ok(Sym::Never);
        }
        let (mut x, y) = (self.num(a)?, self.num(b)?);
        let op = match p {
            Prim::Plus => {
                // From 0, which makes a -0.0 a 0.0.
                let zero = self.int(0);
                x = self.arith(Bin::Add, zero, x)?;
                Bin::Add
            }
            Prim::Add => Bin::Add,
            Prim::Sub => Bin::Sub,
            Prim::Mul => Bin::Mul,
            Prim::Div => Bin::Div,
            Prim::Lt => Bin::Lt,
            Prim::Gt => Bin::Gt,
            Prim::Le => Bin::Le,
            Prim::Ge => Bin::Ge,
            Prim::GetSym => return self.index(a, b, Mode::Dot),
        };
        if op.compares() {
            let r = self.compare(op, x, y)?;
            return Ok(self.bool_sym(r));
        }
        Ok(Sym::Num(self.arith(op, x, y)?))
    }

    /// Write out a function's body for these arguments.
    pub fn body(&mut self, p: &Rc<FnProto>, up: &[Sym], mut args: Vec<Sym>) -> R<Sym> {
        // Calls with known arguments make no steps, but take time all the same.
        crate::limits::spend()?;
        let n = args.len();
        let ar = p
            .arities
            .iter()
            .find(|a| !a.rest && a.nfixed == n)
            .or_else(|| p.arities.iter().find(|a| a.rest && n >= a.nfixed));
        let Some(ar) = ar else {
            return err(format!("wrong number of args ({n}) passed to {}", p.name));
        };
        if self.depth >= MAX_DEPTH {
            return err(format!("calls go too deep in {}: it can't call itself", p.name));
        }
        if ar.rest {
            let rest = args.split_off(ar.nfixed);
            args.push(if rest.is_empty() { NIL } else { Sym::Seq(false, rest.into()) });
        }
        args.resize(ar.nslots, NIL);
        if let Some(s) = ar.self_slot {
            args[s as usize] = Sym::Fun(Fun::Made(Proto(p.clone()).into(), up.to_vec()).into());
        }
        self.depth += 1;
        let r = self.expr(&ar.body, &mut args, up);
        self.depth -= 1;
        r
    }
}

/// The entry `m.k` (Dot) or `get(m k)` finds.
fn find_key<'s, 'k>(
    kvs: impl Iterator<Item = (&'k Value, &'s Sym)> + Clone,
    k: &Value,
    mode: Mode,
) -> Option<(&'k Value, &'s Sym)> {
    let find = |k: &Value| kvs.clone().find(|(x, _)| *x == k);
    match k {
        Value::Sym(n) if mode == Mode::Dot => {
            find(k).or_else(|| find(&Value::Str(n.clone()))).or_else(|| find(&Value::Kw(n.clone())))
        }
        _ => find(k),
    }
}

/// A constant vector, list or map as its parts.
pub(super) fn spread(s: Sym) -> Sym {
    let Sym::Const(v) = &s else { return s };
    match v {
        Value::Vec(v) => Sym::Seq(true, v.iter().map(|x| Sym::Const(x.clone())).collect::<Vec<_>>().into()),
        Value::List(v) => {
            Sym::Seq(false, v.as_slice().iter().map(|x| Sym::Const(x.clone())).collect::<Vec<_>>().into())
        }
        Value::Map(m) => {
            Sym::Map(m.iter().map(|(k, x)| (k.clone(), Sym::Const(x.clone()))).collect::<Vec<_>>().into())
        }
        _ => s,
    }
}

/// The value where it is known to be true: the parts that can't be there are gone.
pub(super) fn truth(s: &Sym) -> Sym {
    match s {
        Sym::Bool(_) => Sym::Const(Value::Bool(true)),
        Sym::If(c, a, b) => match (truth(a), truth(b)) {
            (Sym::Never, x) | (x, Sym::Never) => x,
            (a, b) => Sym::If(*c, a.into(), b.into()),
        },
        Sym::Const(v) if !v.truthy() => Sym::Never,
        s => s.clone(),
    }
}

/// What a symbol is, for an error.
pub(super) fn what(s: &Sym) -> String {
    match s {
        Sym::Const(v) => match v {
            Value::Nil => "nil".into(),
            Value::Str(s) => format!("the text \"{s}\""),
            v => format!("a {}", v.type_name()),
        },
        Sym::Num(_) => "a number".into(),
        Sym::Bool(_) => "true or false".into(),
        Sym::Seq(true, _) => "a vector".into(),
        Sym::Seq(false, _) | Sym::Stream(_) | Sym::Conj(..) => "a list".into(),
        Sym::Map(_) | Sym::With(..) => "a map".into(),
        Sym::Fun(_) => "a function".into(),
        Sym::If(..) => "one thing or another".into(),
        Sym::Val(_) | Sym::At(..) => "a value from the arguments".into(),
        Sym::Never => "nothing".into(),
    }
}

