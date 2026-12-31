//! What a kernel runs: a flat list of steps over two banks of registers, one of numbers and
//! one of references to the caller's values. A step that meets something the numbers can't
//! stand for (text, a nil, a division by zero, a whole number past 2^53) stops the run, and
//! the call is answered by the plain function instead.

use crate::map::FieldCache;
use crate::value::Value;
use std::rc::Rc;

/// A register. While compiling, the top bit marks a constant's place in the table.
pub type Reg = u32;
pub const CONST: u32 = 1 << 31;
/// No register: a read that takes the number to be a double.
pub const NONE: u32 = u32::MAX;

/// Whole numbers read from outside go up to this, so that a product of two stays exact.
pub const INT_READ: i64 = 1 << 26;
/// Whole numbers are exact in a double up to here.
pub const INT_MAX: f64 = 9007199254740992.0;

/// A read outside this many registers goes on the heap.
type Nums = smallvec::SmallVec<[f64; 256]>;
type Refs<'a> = smallvec::SmallVec<[&'a Value; 32]>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Bin {
    Add,
    Sub,
    Mul,
    /// Stops at a zero divisor, as `Quot`, `Rem` and `Mod` do.
    Div,
    Lt,
    Gt,
    Le,
    Ge,
    Eq,
    Max,
    Min,
    Quot,
    Rem,
    Mod,
    Atan2,
    Pow,
    Hypot,
}

impl Bin {
    /// No comparison with a NaN holds, and `max` and `min` give the NaN.
    #[inline(always)]
    pub fn run(self, x: f64, y: f64) -> f64 {
        let is = |t: bool| if t { 1.0 } else { 0.0 };
        match self {
            Bin::Add => x + y,
            Bin::Sub => x - y,
            Bin::Mul => x * y,
            Bin::Div => x / y,
            Bin::Lt => is(x < y),
            Bin::Gt => is(x > y),
            Bin::Le => is(x <= y),
            Bin::Ge => is(x >= y),
            Bin::Eq => is(x == y),
            Bin::Max => if x > y || x.is_nan() { x } else { y },
            Bin::Min => if x < y || x.is_nan() { x } else { y },
            Bin::Quot => (x / y).trunc(),
            Bin::Rem => x % y,
            Bin::Mod => {
                let m = x % y;
                if m != 0.0 && ((m < 0.0) != (y < 0.0)) { m + y } else { m }
            }
            Bin::Atan2 => libm::atan2(x, y),
            Bin::Pow => libm::pow(x, y),
            Bin::Hypot => libm::hypot(x, y),
        }
    }

    pub fn divides(self) -> bool {
        matches!(self, Bin::Div | Bin::Quot | Bin::Rem | Bin::Mod)
    }

    pub fn compares(self) -> bool {
        matches!(self, Bin::Lt | Bin::Gt | Bin::Le | Bin::Ge | Bin::Eq)
    }
}

/// A function of one number.
pub type Fun = fn(f64) -> f64;

/// What a test of a value asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Is {
    Nil,
    Truthy,
    Number,
    Int,
    Float,
    Bool,
    True,
    False,
    Str,
    Map,
    MapOrNil,
    Vec,
    List,
    /// A vector, a list or nil.
    Seq,
    /// A map without symbol keys (or nil): a string key is what `m.k` finds.
    NoSyms,
    /// A map without symbol or string keys (or nil): a keyword is what `m.k` finds.
    KwOnly,
}

impl Is {
    #[inline]
    pub fn holds(self, v: &Value) -> bool {
        match self {
            Is::Nil => v.is_nil(),
            Is::Truthy => v.truthy(),
            Is::Number => matches!(v, Value::Int(_) | Value::Float(_)),
            Is::Int => matches!(v, Value::Int(_)),
            Is::Float => matches!(v, Value::Float(_)),
            Is::Bool => matches!(v, Value::Bool(_)),
            Is::True => matches!(v, Value::Bool(true)),
            Is::False => matches!(v, Value::Bool(false)),
            Is::Str => matches!(v, Value::Str(_)),
            Is::Map => matches!(v, Value::Map(_)),
            Is::MapOrNil => matches!(v, Value::Map(_) | Value::Nil),
            Is::Vec => matches!(v, Value::Vec(_)),
            Is::List => matches!(v, Value::List(_)),
            Is::Seq => matches!(v, Value::Vec(_) | Value::List(_) | Value::Nil),
            Is::NoSyms => keys(v, |k| !matches!(k, Value::Sym(_))),
            Is::KwOnly => keys(v, |k| !matches!(k, Value::Sym(_) | Value::Str(_))),
        }
    }
}

fn keys(v: &Value, ok: impl Fn(&Value) -> bool) -> bool {
    match v {
        Value::Nil => true,
        Value::Map(m) => m.keys().all(ok),
        _ => false,
    }
}

/// How an item is read, where the ways to read one differ: past the end and from a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mode {
    /// `get(v i)`: nil past the end, and nil from a list.
    Get,
    /// `v.i`: nil past the end.
    Dot,
    /// `first`, `nth(v i nil)`: nil past the end, and an error for what isn't a list.
    First,
    /// `nth(v i)`: an error past the end.
    Nth,
}

#[derive(Clone, Debug)]
pub enum Op {
    Bin(Bin, Reg, Reg, Reg),
    /// d = a + b * c, rounded after each.
    MulAdd(Reg, Reg, Reg, Reg),
    Un(Fun, Reg, Reg),
    Sqrt(Reg, Reg),
    Not(Reg, Reg),
    /// d = a truncated to a whole number; stops when it doesn't fit one.
    ToInt(Reg, Reg),
    /// d = a, with -0.0 as 0.0 when b isn't 0 (whole numbers have one zero).
    Zero(Reg, Reg, Reg),
    Mov(Reg, Reg),
    MovV(Reg, Reg),
    /// d = the number v, and in the second register whether it is whole.
    Num(Reg, Reg, Reg),
    /// `Field` and `Num` in one.
    NumField(Reg, Reg, Reg, u32),
    /// `At` and `Num` in one.
    NumAt(Mode, Reg, Reg, Reg, u32),
    /// d = v.k, where k is a place in `Code::fields`.
    Field(Reg, Reg, u32),
    /// d = the item of v at a place known while compiling.
    At(Mode, Reg, Reg, u32),
    /// d = the item of v at the (whole) number i.
    Item(Mode, Reg, Reg, Reg),
    /// d = v at the key k; true for `v.(k)`, false for `get(v k)`.
    Key(bool, Reg, Reg, Reg),
    Is(Is, Reg, Reg),
    /// d = how many items v has; true when it will be walked, so only a vector, list or nil.
    Len(bool, Reg, Reg),
    /// d = has v the key (or place) k?
    Has(Reg, Reg, Reg),
    /// d = are the values a and b equal?
    Same(Reg, Reg, Reg),
    /// d = is the value v the number x (whole when the last register isn't 0)?
    SameNum(Reg, Reg, Reg, Reg),
    /// Stops unless a is true.
    Need(Reg),
    /// Stops when a is 2^53 or past it (2^53 + 1 rounds to 2^53) and b (is it whole?) isn't 0.
    Fits(Reg, Reg),
    Stop,
    /// Empty the buffer.
    Start(u32),
    /// Build the value at this place in `Code::rows` and add it to the buffer.
    Push(u32, u32),
    // Only while compiling: `lower` makes jumps of them.
    If(Reg, Vec<Op>, Vec<Op>),
    /// i from 0 while i < n (and, unless it is NONE, the last register is 0).
    Loop(Reg, Reg, Reg, Vec<Op>),
    // Only in the flat list.
    Jump(u32),
    JumpNot(Reg, u32),
    JumpIf(Reg, u32),
    JumpUnless(Bin, Reg, Reg, u32),
    /// i += 1; back to the top while it is below n.
    Next(Reg, Reg, u32),
}

/// How the answer (or a row of it) is made from the registers.
#[derive(Clone, Debug)]
pub enum Out {
    Float(Reg),
    Int(Reg),
    /// Whole when the second register isn't 0.
    Num(Reg, Reg),
    Bool(Reg),
    Val(Reg),
    Vec(Vec<Out>),
    List(Vec<Out>),
    Map(Vec<(Value, Out)>),
    /// A map or vector with some keys set, in order.
    With(Box<Out>, Vec<(Out, Out)>),
    Conj(Box<Out>, Box<Out>),
    If(Reg, Box<Out>, Box<Out>),
    /// The rows of a buffer; true for a vector, false for a list.
    Buf(u32, bool),
}

/// A compiled call shape: one function with one number of arguments.
pub struct Code {
    pub ops: Vec<Op>,
    pub out: Out,
    pub rows: Vec<Out>,
    /// The first number registers.
    pub nums: Vec<f64>,
    /// The first value registers after the arguments.
    pub vals: Vec<Value>,
    pub fields: Vec<(Rc<str>, FieldCache)>,
    pub nregs: usize,
    pub nrefs: usize,
    pub nbufs: usize,
    /// For each step that reads a number it takes to be a double, where the number is
    /// (`a.pos[0]`).
    pub sites: Vec<(u32, Rc<str>)>,
}

/// Why a run gave no answer.
pub enum Miss {
    /// Something the numbers can't stand for.
    Stopped,
    /// Whole numbers where doubles were expected: the steps that read them.
    Ints(Vec<u32>),
    /// The time or memory limit.
    Limit(crate::eval::Flow),
}

impl Code {
    /// Code that leaves every call to the plain function.
    pub fn stop() -> Code {
        Code {
            ops: vec![Op::Stop],
            out: Out::Vec(vec![]),
            rows: vec![],
            nums: vec![],
            vals: vec![],
            fields: vec![],
            nregs: 0,
            nrefs: 0,
            nbufs: 0,
            sites: vec![],
        }
    }

    pub fn run(&self, args: &[Value]) -> Result<Value, Miss> {
        let mut nums: Nums = smallvec::SmallVec::with_capacity(self.nregs);
        nums.extend_from_slice(&self.nums);
        nums.resize(self.nregs, 0.0);
        let nil = &Value::Nil;
        let mut refs: Refs = smallvec::SmallVec::with_capacity(self.nrefs);
        refs.extend(args);
        refs.extend(&self.vals);
        refs.resize(self.nrefs, nil);
        let mut bufs: Vec<Vec<Value>> = vec![Vec::new(); self.nbufs];
        let mut ints: Vec<u32> = Vec::new();
        let done = self.steps(&mut nums, &mut refs, &mut bufs, &mut ints);
        if !ints.is_empty() {
            return Err(Miss::Ints(ints));
        }
        done?;
        self.build(&self.out, &nums, &refs, &bufs).ok_or(Miss::Stopped)
    }

    fn steps<'a>(
        &'a self,
        n: &mut [f64],
        v: &mut [&'a Value],
        bufs: &mut [Vec<Value>],
        ints: &mut Vec<u32>,
    ) -> Result<(), Miss> {
        let ops = &self.ops[..];
        let mut pc = 0;
        macro_rules! n {
            ($r:expr) => {
                n[*$r as usize]
            };
        }
        macro_rules! v {
            ($r:expr) => {
                v[*$r as usize]
            };
        }
        macro_rules! is {
            ($t:expr) => {
                if $t { 1.0 } else { 0.0 }
            };
        }
        // A number read from outside, and whether it is whole.
        macro_rules! num {
            ($d:expr, $whole:expr, $v:expr) => {
                match $v {
                    Value::Float(f) => {
                        n!($d) = *f;
                        if *$whole != NONE {
                            n!($whole) = 0.0;
                        }
                    }
                    Value::Int(i) if i.unsigned_abs() <= INT_READ as u64 => {
                        n!($d) = *i as f64;
                        if *$whole != NONE {
                            n!($whole) = 1.0;
                        } else {
                            ints.push(pc as u32);
                        }
                    }
                    _ => return Err(Miss::Stopped),
                }
            };
        }
        while let Some(op) = ops.get(pc) {
            match op {
                Op::Bin(op, d, a, b) => {
                    let (x, y) = (n!(a), n!(b));
                    n!(d) = match op {
                        Bin::Add => x + y,
                        Bin::Sub => x - y,
                        Bin::Mul => x * y,
                        op => {
                            if y == 0.0 && op.divides() {
                                return Err(Miss::Stopped);
                            }
                            op.run(x, y)
                        }
                    };
                }
                Op::MulAdd(d, a, b, c) => n!(d) = n!(a) + n!(b) * n!(c),
                Op::Un(f, d, a) => n!(d) = f(n!(a)),
                Op::Sqrt(d, a) => n!(d) = n!(a).sqrt(),
                Op::Not(d, a) => n!(d) = is!(n!(a) == 0.0),
                Op::ToInt(d, a) => {
                    let x = n!(a);
                    // A NaN stops here too.
                    if x.is_nan() || x.abs() > INT_MAX {
                        return Err(Miss::Stopped);
                    }
                    n!(d) = x.trunc() + 0.0;
                }
                Op::Zero(d, a, b) => n!(d) = if n!(b) != 0.0 { n!(a) + 0.0 } else { n!(a) },
                Op::Mov(d, a) => n!(d) = n!(a),
                Op::MovV(d, a) => v!(d) = v!(a),
                Op::Num(d, whole, a) => num!(d, whole, v!(a)),
                Op::NumField(d, whole, a, k) => {
                    let x = self.field(v!(a), *k)?;
                    num!(d, whole, x)
                }
                Op::NumAt(mode, d, whole, a, i) => {
                    let x = item(*mode, v!(a), *i as f64)?;
                    num!(d, whole, x)
                }
                Op::Field(d, a, k) => v!(d) = self.field(v!(a), *k)?,
                Op::At(mode, d, a, i) => v!(d) = item(*mode, v!(a), *i as f64)?,
                Op::Item(mode, d, a, i) => v!(d) = item(*mode, v!(a), n!(i))?,
                Op::Key(dot, d, a, k) => v!(d) = key(*dot, v!(a), v!(k))?,
                Op::Is(is, d, a) => n!(d) = is!(is.holds(v!(a))),
                Op::Len(walked, d, a) => {
                    n!(d) = match v!(a) {
                        Value::Vec(x) => x.len() as f64,
                        Value::List(x) => x.as_slice().len() as f64,
                        Value::Nil => 0.0,
                        Value::Map(x) if !walked => x.len() as f64,
                        Value::Set(x) if !walked => x.len() as f64,
                        _ => return Err(Miss::Stopped),
                    }
                }
                Op::Has(d, a, k) => n!(d) = is!(crate::core::contains(v!(a), v!(k))),
                Op::Same(d, a, b) => n!(d) = is!(v!(a) == v!(b)),
                Op::SameNum(d, a, x, whole) => {
                    n!(d) = is!(match v!(a) {
                        Value::Int(i) => n!(whole) != 0.0 && *i as f64 == n!(x) && i.unsigned_abs() <= INT_MAX as u64,
                        Value::Float(f) => n!(whole) == 0.0 && *f == n!(x),
                        _ => false,
                    })
                }
                Op::Need(a) => {
                    if n!(a) == 0.0 {
                        return Err(Miss::Stopped);
                    }
                }
                Op::Fits(a, whole) => {
                    if n!(whole) != 0.0 && (n!(a).is_nan() || n!(a).abs() >= INT_MAX) {
                        return Err(Miss::Stopped);
                    }
                }
                Op::Stop => return Err(Miss::Stopped),
                Op::Start(b) => bufs[*b as usize].clear(),
                Op::Push(b, row) => {
                    // A whole number taken for a double would be built as one: the call is done
                    // again anyway, so don't spend time on it.
                    if ints.is_empty() {
                        let x = self.build(&self.rows[*row as usize], n, v, bufs).ok_or(Miss::Stopped)?;
                        bufs[*b as usize].push(x);
                    }
                }
                Op::Jump(to) => {
                    pc = *to as usize;
                    continue;
                }
                Op::JumpNot(a, to) => {
                    if n!(a) == 0.0 {
                        pc = *to as usize;
                        continue;
                    }
                }
                Op::JumpIf(a, to) => {
                    if n!(a) != 0.0 {
                        pc = *to as usize;
                        continue;
                    }
                }
                Op::JumpUnless(op, a, b, to) => {
                    if op.run(n!(a), n!(b)) == 0.0 {
                        pc = *to as usize;
                        continue;
                    }
                }
                Op::Next(i, end, top) => {
                    crate::limits::spend().map_err(Miss::Limit)?;
                    n!(i) += 1.0;
                    if n!(i) < n!(end) {
                        pc = *top as usize;
                        continue;
                    }
                }
                Op::If(..) | Op::Loop(..) => return Err(Miss::Stopped),
            }
            pc += 1;
        }
        Ok(())
    }

    /// `m.k`: the symbol, then the string, then the keyword.
    #[inline]
    fn field<'a>(&self, m: &'a Value, k: u32) -> Result<&'a Value, Miss> {
        const NIL: &Value = &Value::Nil;
        match m {
            Value::Map(m) => {
                let (name, cache) = &self.fields[k as usize];
                Ok(m.sym_ref(name, cache).unwrap_or(NIL))
            }
            Value::Nil => Ok(NIL),
            _ => Err(Miss::Stopped),
        }
    }

    fn build(&self, out: &Out, n: &[f64], v: &[&Value], bufs: &[Vec<Value>]) -> Option<Value> {
        let all = |xs: &[Out]| xs.iter().map(|x| self.build(x, n, v, bufs)).collect::<Option<Vec<Value>>>();
        Some(match out {
            Out::Float(r) => Value::Float(n[*r as usize]),
            Out::Int(r) => Value::Int(n[*r as usize] as i64),
            Out::Num(r, whole) => {
                let x = n[*r as usize];
                if n[*whole as usize] != 0.0 { Value::Int(x as i64) } else { Value::Float(x) }
            }
            Out::Bool(r) => Value::Bool(n[*r as usize] != 0.0),
            Out::Val(r) => v[*r as usize].clone(),
            Out::Vec(xs) => Value::vec(all(xs)?),
            Out::List(xs) => Value::list(all(xs)?),
            Out::Map(kvs) => {
                let mut pairs = Vec::with_capacity(kvs.len());
                for (k, x) in kvs {
                    pairs.push((k.clone(), self.build(x, n, v, bufs)?));
                }
                Value::map(crate::map::Map::from_distinct(pairs))
            }
            Out::With(base, kvs) => {
                let mut m = self.build(base, n, v, bufs)?;
                for (k, x) in kvs {
                    let (k, x) = (self.build(k, n, v, bufs)?, self.build(x, n, v, bufs)?);
                    crate::core::assoc_mut(&mut m, k, x).ok()?;
                }
                m
            }
            Out::Conj(base, x) => {
                let mut c = self.build(base, n, v, bufs)?;
                let x = self.build(x, n, v, bufs)?;
                crate::core::conj_mut(&mut c, x).ok()?;
                c
            }
            Out::If(c, a, b) => {
                let side = if n[*c as usize] != 0.0 { a } else { b };
                self.build(side, n, v, bufs)?
            }
            Out::Buf(b, true) => Value::vec(bufs[*b as usize].clone()),
            Out::Buf(b, false) => Value::list(bufs[*b as usize].clone()),
        })
    }
}

/// The item of a vector or list at a whole number i.
#[inline(always)]
fn item(mode: Mode, v: &Value, i: f64) -> Result<&Value, Miss> {
    const NIL: &Value = &Value::Nil;
    // A negative place becomes one past any end.
    let at = if i >= 0.0 { i as usize } else { usize::MAX };
    let found = match v {
        Value::Vec(x) => x.get(at),
        Value::List(x) => match mode {
            Mode::Get => None,
            _ => x.as_slice().get(at),
        },
        Value::Nil if at != usize::MAX || mode != Mode::Nth => return Ok(NIL),
        Value::Map(m) if mode == Mode::Get => m.get(&Value::Int(i as i64)),
        _ => return Err(Miss::Stopped),
    };
    match found {
        Some(x) => Ok(x),
        None if mode == Mode::Nth => Err(Miss::Stopped),
        None => Ok(NIL),
    }
}

/// `v.(k)` (dot) or `get(v k)`, for a key from outside.
fn key<'a>(dot: bool, v: &'a Value, k: &Value) -> Result<&'a Value, Miss> {
    const NIL: &Value = &Value::Nil;
    match (v, k) {
        (Value::Nil, _) => Ok(NIL),
        (Value::Map(m), Value::Sym(name)) if dot => {
            thread_local! { static CACHE: FieldCache = FieldCache::default(); }
            Ok(CACHE.with(|c| m.sym_ref(name, c)).unwrap_or(NIL))
        }
        (Value::Map(m), _) => match m.get(k) {
            Some(x) => Ok(x),
            // `m.(5)` also looks for "5".
            None if dot && !matches!(k, Value::Str(_)) => Err(Miss::Stopped),
            None => Ok(NIL),
        },
        (Value::Vec(_) | Value::List(_), Value::Int(i)) => {
            item(if dot { Mode::Dot } else { Mode::Get }, v, *i as f64)
        }
        _ => Err(Miss::Stopped),
    }
}
