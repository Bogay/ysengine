//! What a kernel does for a call: the body of a function written out, or a native's work done
//! with steps.

use super::compile::{Compiler, Fun, Kind, NIL, Num, Sym, spread, what};
use super::ops::{Bin, Is, Mode, Op};
use super::seqs::{Source, Stage, Stream};
use crate::eval::{BoundKind, Closure, Function, R, err};
use crate::value::Value;

type OnDouble = fn(f64) -> f64;

/// The natives of one number that give a double.
const DOUBLES: [(&str, OnDouble); 27] = [
    ("clojure.math/floor", f64::floor),
    ("floor", f64::floor),
    ("clojure.math/ceil", f64::ceil),
    ("clojure.math/sqrt", f64::sqrt),
    ("sqrt", f64::sqrt),
    ("clojure.math/rint", f64::round_ties_even),
    ("clojure.math/sin", libm::sin),
    ("clojure.math/cos", libm::cos),
    ("clojure.math/tan", libm::tan),
    ("clojure.math/atan", libm::atan),
    ("clojure.math/log", libm::log),
    ("clojure.math/log10", libm::log10),
    ("clojure.math/exp", libm::exp),
    ("clojure.math/abs", f64::abs),
    ("clojure.math/asin", libm::asin),
    ("clojure.math/acos", libm::acos),
    ("clojure.math/sinh", libm::sinh),
    ("clojure.math/cosh", libm::cosh),
    ("clojure.math/tanh", libm::tanh),
    ("clojure.math/cbrt", libm::cbrt),
    ("clojure.math/expm1", libm::expm1),
    ("clojure.math/log1p", libm::log1p),
    ("clojure.math/signum", |x| if x == 0.0 || x.is_nan() { x } else { x.signum() }),
    ("clojure.math/to-degrees", f64::to_degrees),
    ("clojure.math/to-radians", f64::to_radians),
    ("double", |x| x),
    ("float", |x| x),
];

/// Vectors and matrices: natives whose work a kernel writes out, in the arithmetic and the
/// order they do it (core/v3.rs, core/m4.rs). `add+` starts from its first argument and `+`
/// from 0, as there.
const RECIPES: [(&str, &str); 13] = [
    ("gay.v3/add", "(fn v3-add [a b] [(add+ (get+ a 0) (get+ b 0)) (add+ (get+ a 1) (get+ b 1)) (add+ (get+ a 2) (get+ b 2))])"),
    ("gay.v3/sub", "(fn v3-sub [a b] [(- (get+ a 0) (get+ b 0)) (- (get+ a 1) (get+ b 1)) (- (get+ a 2) (get+ b 2))])"),
    ("gay.v3/mul", "(fn v3-mul [a b] [(* (get+ a 0) (get+ b 0)) (* (get+ a 1) (get+ b 1)) (* (get+ a 2) (get+ b 2))])"),
    ("gay.v3/scale", "(fn v3-scale [a k] [(* (get+ a 0) k) (* (get+ a 1) k) (* (get+ a 2) k)])"),
    ("gay.v3/neg", "(fn v3-neg [a] [(- 0 (get+ a 0)) (- 0 (get+ a 1)) (- 0 (get+ a 2))])"),
    ("gay.v3/dot", "(fn v3-dot [a b] (add+ (* (get+ a 0) (get+ b 0)) (* (get+ a 1) (get+ b 1)) (* (get+ a 2) (get+ b 2))))"),
    ("gay.v3/len", "(fn v3-len [a] (sqrt (+ (* (get+ a 0) (get+ a 0)) (* (get+ a 1) (get+ a 1)) (* (get+ a 2) (get+ a 2)))))"),
    ("gay.v3/dist", "(fn v3-dist [a b]
       (let [x (- (get+ b 0) (get+ a 0)) y (- (get+ b 1) (get+ a 1)) z (- (get+ b 2) (get+ a 2))]
         (sqrt (+ (* x x) (* y y) (* z z)))))"),
    ("gay.v3/lerp", "(fn v3-lerp [a b t]
       (let [at (fn [i] (add+ (get+ a i) (* (- (get+ b i) (get+ a i)) t)))] [(at 0) (at 1) (at 2)]))"),
    ("gay.v3/cross", "(fn v3-cross [a b]
       [(- (* (get+ a 1) (get+ b 2)) (* (get+ a 2) (get+ b 1)))
        (- (* (get+ a 2) (get+ b 0)) (* (get+ a 0) (get+ b 2)))
        (- (* (get+ a 0) (get+ b 1)) (* (get+ a 1) (get+ b 0)))])"),
    ("gay.v3/norm", "(fn v3-norm [a]
       (let [x (get+ a 0) y (get+ a 1) z (get+ a 2) l (sqrt (+ (* x x) (* y y) (* z z)))]
         (if (zero? l) [0 0 0] (let [k (/ 1 l)] [(* x k) (* y k) (* z k)]))))"),
    ("gay.m4/apply", "(fn m4-apply [m p]
       (let [x (get+ p 0) y (get+ p 1) z (get+ p 2)
             row (fn [r] (add+ (* (get m r) x) (* (get m (+ 4 r)) y) (* (get m (+ 8 r)) z) (* (get m (+ 12 r)) 1)))
             w (row 3) w (if (zero? w) 1 w)]
         [(/ (row 0) w) (/ (row 1) w) (/ (row 2) w)]))"),
    ("gay.m4/apply-dir", "(fn m4-apply-dir [m p]
       (let [x (get+ p 0) y (get+ p 1) z (get+ p 2)
             row (fn [r] (add+ (* (get m r) x) (* (get m (+ 4 r)) y) (* (get m (+ 8 r)) z) (* (get m (+ 12 r)) 0)))]
         [(row 0) (row 1) (row 2)]))"),
];

const M4_MUL: &str = "(fn m4-mul [a b]
    (vec (for [c (range 4) r (range 4)]
      (let [k (* c 4)]
        (+ (* (get a r) (get b k)) (* (get a (+ 4 r)) (get b (+ 1 k)))
           (* (get a (+ 8 r)) (get b (+ 2 k))) (* (get a (+ 12 r)) (get b (+ 3 k))))))))";

/// As core/m4.rs builds them. `mul` is the kernel's own m4-mul.
const M4_COMPOSE: &str = "(fn m4-compose [mul pos rot scale]
    (let [turn (fn [a f] (f (clojure.math/cos a) (clojure.math/sin a)))
          rx (fn [a] (turn a (fn [c s] [1 0 0 0  0 c s 0  0 (- 0 s) c 0  0 0 0 1])))
          ry (fn [a] (turn a (fn [c s] [c 0 (- 0 s) 0  0 1 0 0  s 0 c 0  0 0 0 1])))
          rz (fn [a] (turn a (fn [c s] [c s 0 0  (- 0 s) c 0 0  0 0 1 0  0 0 0 1])))
          quat (fn [q]
            (let [a (nth q 0) b (nth q 1) c (nth q 2) d (nth q 3)
                  l (sqrt (+ (* a a) (* b b) (* c c) (* d d)))
                  n (if (zero? l) [0 0 0 1] [(/ a l) (/ b l) (/ c l) (/ d l)])
                  x (nth n 0) y (nth n 1) z (nth n 2) w (nth n 3)
                  diag (fn [a b c d] (- 1 (* 2 (+ (* a b) (* c d)))))
                  plus (fn [a b c d] (* 2 (+ (* a b) (* c d))))
                  minus (fn [a b c d] (* 2 (- (* a b) (* c d))))]
              [(diag y y z z) (plus x y z w) (minus x z y w) 0
               (minus x y z w) (diag x x z z) (plus y z x w) 0
               (plus x z y w) (minus y z x w) (diag x x y y) 0
               0 0 0 1]))
          r (cond (nil? rot) [1 0 0 0 0 1 0 0 0 0 1 0 0 0 0 1]
                  (number? rot) (ry rot)
                  (= (count rot) 4) (quat rot)
                  :else (mul (ry (nth rot 1)) (mul (rx (nth rot 0)) (rz (nth rot 2)))))
          s (if (number? scale) [scale scale scale] [(nth scale 0) (nth scale 1) (nth scale 2)])]
      (mul [1 0 0 0  0 1 0 0  0 0 1 0  (nth pos 0) (nth pos 1) (nth pos 2) 1]
           (mul r [(nth s 0) 0 0 0  0 (nth s 1) 0 0  0 0 (nth s 2) 0  0 0 0 1]))))";

/// Is this `die`, whose arguments a kernel needn't understand?
pub(super) fn dies(g: &Value) -> bool {
    matches!(g, Value::Fn(f) if matches!(&**f, Function::Native("die", ..)))
}

/// `v.k`, `get(v k)` or `nth(v k)` of constants.
pub(super) fn index_const(v: &Value, k: &Value, mode: Mode) -> R<Value> {
    match mode {
        Mode::Get => Ok(crate::core::get3(v, k, Value::Nil)),
        Mode::Dot => crate::core::get_dot(v, k),
        Mode::Nth => crate::core::nth(v, k, None),
        Mode::First => crate::core::nth(v, k, Some(Value::Nil)),
    }
}

fn int_kind(n: Num) -> bool {
    matches!(n.kind, Kind::Int(_))
}

impl Compiler {
    fn recipe(&mut self, name: &str, code: &str, args: Vec<Sym>) -> R<Sym> {
        let f = super::recipe(name, code)?;
        self.call(&Sym::Const(f), args)
    }

    pub fn call(&mut self, g: &Sym, args: Vec<Sym>) -> R<Sym> {
        if args.iter().any(|a| matches!(a, Sym::Never)) {
            return Ok(Sym::Never);
        }
        let f = match g {
            Sym::Const(Value::Fn(f)) => f.clone(),
            Sym::Const(Value::Var(v)) => {
                let f = self.global(v, 0)?;
                return self.call(&Sym::Const(f), args);
            }
            // A map, keyword or vector called with a key.
            Sym::Const(Value::Kw(_)) if args.len() == 1 => return self.index(&args[0], g, Mode::Get),
            Sym::If(c, a, b) => {
                let more = args.clone();
                return self.cond(*c, |s| s.call(a, args), |s| s.call(b, more));
            }
            Sym::Fun(f) => {
                return match &**f {
                    Fun::Made(p, up) => self.body(&p.0, up, args),
                    Fun::Partial(g, first) => {
                        let mut all = first.clone();
                        all.extend(args);
                        self.call(g, all)
                    }
                    Fun::Complement(g) => {
                        let x = self.call(g, args)?;
                        let t = self.truthy(&x)?;
                        let t = self.not(t)?;
                        Ok(self.bool_sym(t))
                    }
                    Fun::Constantly(x) => Ok(x.clone()),
                };
            }
            Sym::Never => return Ok(Sym::Never),
            Sym::Val(_) | Sym::At(..) => {
                return err("it can't call a function it gets as an argument, or one it finds in a value");
            }
            _ => return err(format!("it can't call {}", what(g))),
        };
        match &*f {
            Function::Kernel(k) => self.call(&Sym::Const(k.plain()), args),
            Function::Closure(Closure { proto, captured }) => {
                let up: Vec<Sym> = captured.iter().map(|v| Sym::Const(v.clone())).collect();
                self.body(proto, &up, args)
            }
            Function::Bound(g, bound, kind) => {
                let g = Sym::Const(g.clone());
                let bound: Vec<Sym> = bound.iter().map(|v| Sym::Const(v.clone())).collect();
                let f = match kind {
                    BoundKind::Partial => Fun::Partial(g, bound),
                    BoundKind::Complement => Fun::Complement(g),
                    BoundKind::Constantly => Fun::Constantly(g),
                    _ => return err("it can't call what comp, fnil or memoize made"),
                };
                self.call(&Sym::Fun(f.into()), args)
            }
            Function::Native(name, _, min) | Function::NativeMut(name, _, min) => {
                if args.len() < *min as usize {
                    return err(format!("wrong number of args ({}) passed to {name}", args.len()));
                }
                self.native(name, args)
            }
        }
    }

    fn native(&mut self, name: &str, args: Vec<Sym>) -> R<Sym> {
        if let [x] = &args[..]
            && let Some((_, f)) = DOUBLES.iter().find(|(n, _)| *n == name)
        {
            let n = self.num(x)?;
            // `float` of a double is the double.
            let at = if matches!(name, "double" | "float") { n.at } else { self.un(*f, n.at)? };
            return Ok(Sym::Num(Num { at, kind: Kind::Float }));
        }
        if let Some((_, code)) = RECIPES.iter().find(|(n, _)| *n == name) {
            return self.recipe(name, code, args);
        }
        match name {
            "gay.m4/mul" => return self.recipe(name, M4_MUL, args),
            "gay.m4/compose" => {
                let mut all = vec![Sym::Const(super::recipe("gay.m4/mul", M4_MUL)?)];
                all.extend(args);
                return self.recipe(name, M4_COMPOSE, all);
            }
            _ => {}
        }
        if let Some(r) = self.arithmetic(name, &args)? {
            return Ok(r);
        }
        if let Some(r) = self.question(name, &args)? {
            return Ok(r);
        }
        if let Some(r) = self.collection(name, args)? {
            return Ok(r);
        }
        err(format!("it can't use {name}"))
    }

    fn arithmetic(&mut self, name: &str, args: &[Sym]) -> R<Option<Sym>> {
        let (op, from) = match name {
            "+" | "add" => (Bin::Add, Some(0)),
            "*" | "mul" => (Bin::Mul, Some(1)),
            "add+" => (Bin::Add, None),
            "mul+" => (Bin::Mul, None),
            "-" | "sub" | "sub+" => (Bin::Sub, None),
            "/" | "div" | "div+" => (Bin::Div, None),
            "max" => (Bin::Max, None),
            "min" => (Bin::Min, None),
            "quot" => (Bin::Quot, None),
            "rem" => (Bin::Rem, None),
            "mod" => (Bin::Mod, None),
            "<" | "lt" => (Bin::Lt, None),
            ">" | "gt" => (Bin::Gt, None),
            "<=" | "le" => (Bin::Le, None),
            ">=" | "ge" => (Bin::Ge, None),
            "==" => (Bin::Eq, None),
            "clojure.math/atan2" => (Bin::Atan2, None),
            "clojure.math/pow" => (Bin::Pow, None),
            "clojure.math/hypot" => (Bin::Hypot, None),
            "inc" | "inc+" | "dec" | "dec+" => {
                let (x, one) = (self.num(&args[0])?, self.int(1));
                let op = if name.starts_with("inc") { Bin::Add } else { Bin::Sub };
                return Ok(Some(Sym::Num(self.arith(op, x, one)?)));
            }
            "abs" => {
                let x = self.num(&args[0])?;
                return Ok(Some(Sym::Num(Num { at: self.un(f64::abs, x.at)?, kind: x.kind })));
            }
            "int" | "long" => {
                let x = self.num(&args[0])?;
                return Ok(Some(Sym::Num(self.truncated(x)?)));
            }
            "round" | "clojure.math/round" => {
                let (x, half) = (self.num(&args[0])?, self.num_const(0.5));
                let x = self.arith(Bin::Add, Num { kind: Kind::Float, ..x }, Num { at: half, kind: Kind::Float })?;
                let x = Num { at: self.un(f64::floor, x.at)?, kind: Kind::Float };
                return Ok(Some(Sym::Num(self.truncated(x)?)));
            }
            "num" | "identity" => return Ok(Some(args[0].clone())),
            "pow" => {
                let (x, y) = (self.num(&args[0])?, self.num(&args[1])?);
                let at = self.arith(Bin::Pow, x, y)?.at;
                if int_kind(x) && int_kind(y) {
                    let zero = self.int(0);
                    let ok = self.compare(Bin::Ge, y, zero)?;
                    self.need(ok)?;
                    return Ok(Some(Sym::Num(self.truncated(Num { at, kind: Kind::Float })?)));
                }
                let (a, b) = (self.whole(x), self.whole(y));
                let both = self.and(a, b)?;
                let ok = self.not(both)?;
                self.need(ok)?;
                return Ok(Some(Sym::Num(Num { at, kind: Kind::Float })));
            }
            _ => return Ok(None),
        };
        let mut ns = Vec::with_capacity(args.len());
        for x in args {
            ns.push(self.num(x)?);
        }
        if op.compares() {
            let mut all = self.yes();
            for w in ns.windows(2) {
                let c = self.compare(op, w[0], w[1])?;
                all = self.and(all, c)?;
            }
            return Ok(Some(self.bool_sym(all)));
        }
        // One argument: from 0 or 1, but `sub`, `div` and the `+` ones give it back.
        let from = match name {
            "-" if ns.len() == 1 => Some(0),
            "/" if ns.len() == 1 => Some(1),
            _ => from,
        };
        let mut rest = ns.into_iter();
        let mut acc = match from {
            Some(i) => self.int(i),
            None => match rest.next() {
                Some(n) => n,
                None => return Ok(None),
            },
        };
        for x in rest {
            acc = match op {
                Bin::Max | Bin::Min => self.pick(op, acc, x)?,
                // 0 + a whole number, and 1 * anything, are the number.
                Bin::Mul if acc == self.int(1) => x,
                Bin::Add if acc == self.int(0) && int_kind(x) => x,
                _ => self.arith(op, acc, x)?,
            };
        }
        Ok(Some(Sym::Num(acc)))
    }

    fn question(&mut self, name: &str, args: &[Sym]) -> R<Option<Sym>> {
        let not = matches!(name, "not" | "some?" | "not=" | "ne" | "odd?");
        let is = match name {
            "nil?" | "some?" => Some(Is::Nil),
            "not" | "boolean" => Some(Is::Truthy),
            "true?" => Some(Is::True),
            "false?" => Some(Is::False),
            "map?" => Some(Is::Map),
            "vector?" => Some(Is::Vec),
            "list?" => Some(Is::List),
            "string?" => Some(Is::Str),
            "number?" => Some(Is::Number),
            "int?" | "integer?" => Some(Is::Int),
            "float?" | "double?" => Some(Is::Float),
            "boolean?" => Some(Is::Bool),
            _ => None,
        };
        let t = match (is, name) {
            (Some(is), _) => self.test(is, &args[0])?,
            (None, "zero?" | "pos?" | "neg?") => {
                let (x, zero) = (self.num(&args[0])?, self.int(0));
                match name {
                    "zero?" => self.compare(Bin::Eq, x, zero)?,
                    "pos?" => self.compare(Bin::Gt, x, zero)?,
                    // 0 > x and not x < 0: a NaN isn't below 0 here.
                    _ => self.compare(Bin::Gt, zero, x)?,
                }
            }
            (None, "even?" | "odd?") => {
                let x = self.num(&args[0])?;
                let (x, two, zero) = (self.truncated(x)?, self.int(2), self.int(0));
                let rest = self.arith(Bin::Rem, x, two)?;
                self.compare(Bin::Eq, rest, zero)?
            }
            (None, "=" | "eq" | "not=" | "ne") => {
                let mut all = self.yes();
                for w in args.windows(2) {
                    let same = self.equal(&w[0], &w[1])?;
                    all = self.and(all, same)?;
                }
                all
            }
            (None, "empty?") => {
                let n = self.count(&args[0])?;
                let zero = self.int(0);
                self.compare(Bin::Eq, n, zero)?
            }
            (None, "contains?") => self.has(&args[0], &args[1])?,
            _ => return Ok(None),
        };
        let t = if not { self.not(t)? } else { t };
        Ok(Some(self.bool_sym(t)))
    }

    /// 1 when both are the same value, as `=` has it: 1 and 1.0 aren't.
    fn equal(&mut self, a: &Sym, b: &Sym) -> R<u32> {
        let outside = |s: &Sym| matches!(s, Sym::Val(_) | Sym::At(..) | Sym::Const(_));
        match (a, b) {
            (Sym::Const(x), Sym::Const(y)) => return Ok(self.is(x == y)),
            (Sym::If(c, x, y), z) | (z, Sym::If(c, x, y)) => {
                let (p, ca) = self.apart(|s| s.equal(x, z))?;
                let (q, cb) = self.apart(|s| s.equal(y, z))?;
                return self.join_bool(*c, p, q, ca, cb);
            }
            _ => {}
        }
        if outside(a) && outside(b) {
            let (x, y) = (self.val(a)?, self.val(b)?);
            return self.same(x, y);
        }
        match (spread(a.clone()), spread(b.clone())) {
            (Sym::Num(x), Sym::Num(y)) => self.same_nums(x, y),
            (Sym::Num(n), Sym::Const(v)) | (Sym::Const(v), Sym::Num(n)) => match self.const_num(&v) {
                Some(m) => self.same_nums(n, m),
                None => Ok(self.no()),
            },
            (Sym::Num(n), v @ (Sym::Val(_) | Sym::At(..))) | (v @ (Sym::Val(_) | Sym::At(..)), Sym::Num(n)) => {
                let (v, w, d) = (self.val(&v)?, self.whole(n), self.reg());
                self.emit(Op::SameNum(d, v, n.at, w))?;
                Ok(d)
            }
            (Sym::Bool(x), y) | (y, Sym::Bool(x)) => {
                let yes = self.test(Is::True, &y)?;
                let no = self.test(Is::False, &y)?;
                let not = self.not(x)?;
                let (p, q) = (self.and(x, yes)?, self.and(not, no)?);
                self.either(p, q)
            }
            (Sym::Seq(_, xs), Sym::Seq(_, ys)) => {
                if xs.len() != ys.len() {
                    return Ok(self.no());
                }
                let mut all = self.yes();
                for (x, y) in xs.iter().zip(ys.iter()) {
                    let same = self.equal(x, y)?;
                    all = self.and(all, same)?;
                }
                Ok(all)
            }
            (Sym::Const(Value::Nil), _) | (_, Sym::Const(Value::Nil)) => Ok(self.no()),
            (a, b) => err(format!("it can't compare {} with {}", what(&a), what(&b))),
        }
    }

    fn same_nums(&mut self, a: Num, b: Num) -> R<u32> {
        let same = self.compare(Bin::Eq, a, b)?;
        let (x, y) = (self.whole(a), self.whole(b));
        let kinds = if x == y { self.yes() } else { self.compare(Bin::Eq, Num { at: x, ..a }, Num { at: y, ..b })? };
        self.and(same, kinds)
    }

    fn either(&mut self, a: u32, b: u32) -> R<u32> {
        let (x, y) = (self.not(a)?, self.not(b)?);
        let none = self.and(x, y)?;
        self.not(none)
    }

    fn count(&mut self, s: &Sym) -> R<Num> {
        match s {
            Sym::Seq(_, xs) => Ok(self.int(xs.len() as i64)),
            Sym::Map(kvs) => Ok(self.int(kvs.len() as i64)),
            Sym::Const(Value::Str(x)) => Ok(self.int(x.chars().count() as i64)),
            Sym::Val(_) | Sym::At(..) | Sym::Const(_) => {
                let v = self.val(s)?;
                self.len(false, v)
            }
            Sym::If(c, a, b) => {
                let n = self.cond(*c, |s| Ok(Sym::Num(s.count(a)?)), |s| Ok(Sym::Num(s.count(b)?)))?;
                self.num(&n)
            }
            Sym::Conj(base, _) => {
                let (n, one) = (self.count(base)?, self.int(1));
                // One more, unless it is a set or a map.
                match &**base {
                    Sym::Seq(..) | Sym::Conj(..) | Sym::Stream(_) => self.arith(Bin::Add, n, one),
                    base => {
                        let ok = self.test(Is::Vec, base)?;
                        self.need(ok)?;
                        self.arith(Bin::Add, n, one)
                    }
                }
            }
            Sym::Stream(_) => {
                let (zero, one) = (Sym::Num(self.int(0)), self.int(1));
                let n = self.gather(zero, s, |s, n, _| {
                    let n = s.num(&n)?;
                    Ok(Sym::Num(s.arith(Bin::Add, n, one)?))
                })?;
                self.num(&n)
            }
            _ => err(format!("it can't count {}", what(s))),
        }
    }

    fn list_items(&mut self, s: &Sym) -> R<Vec<Sym>> {
        self.items(s).ok_or_else(|| {
            crate::eval::Flow::throw(crate::eval::ex_info(
                &format!("how many items there are must be known here, and this is {}", what(s)),
                Value::Nil,
            ))
        })
    }

    fn make_list(&mut self, args: &[Sym], stage: Stage, is_vec: bool) -> R<Sym> {
        let [xs] = args else {
            // Several lists: item by item, as long as each has one.
            let Stage::Map(f) = stage else { return err("this takes one list") };
            let known: Option<Vec<Vec<Sym>>> = args.iter().map(|x| self.items(x)).collect();
            if let Some(all) = known {
                let n = all.iter().map(Vec::len).min().unwrap_or(0);
                let mut out = Vec::with_capacity(n);
                for i in 0..n {
                    out.push(self.call(&f, all.iter().map(|xs| xs[i].clone()).collect())?);
                }
                return Ok(Sym::Seq(is_vec, out.into()));
            }
            let from = Source::Items(args.to_vec());
            return Ok(Sym::Stream(Stream { from, stages: vec![Stage::Map(f)], is_vec }.into()));
        };
        // A list of known length is worked out here, when every answer's place is known.
        if let Some(items) = self.items(xs) {
            let mut out = Vec::with_capacity(items.len());
            for (i, x) in items.into_iter().enumerate() {
                match &stage {
                    Stage::Map(f) => out.push(self.call(f, vec![x])?),
                    Stage::Indexed(f) => {
                        let i = Sym::Num(self.int(i as i64));
                        out.push(self.call(f, vec![i, x])?);
                    }
                    Stage::Cat(f) => {
                        let ys = self.call(f, vec![x])?;
                        match self.items(&ys) {
                            Some(ys) => out.extend(ys),
                            None => return self.stream(xs, stage, is_vec),
                        }
                    }
                    Stage::Filter(f, want) => {
                        let t = self.call(f, vec![x.clone()])?;
                        let t = self.truthy(&t)?;
                        match self.known(t) {
                            Some(t) if (t != 0.0) == *want => out.push(x),
                            Some(_) => {}
                            None => return self.stream(xs, stage, is_vec),
                        }
                    }
                    Stage::Keep(f) => {
                        let y = self.call(f, vec![x])?;
                        let t = self.test(Is::Nil, &y)?;
                        match self.known(t) {
                            Some(0.0) => out.push(y),
                            Some(_) => {}
                            None => return self.stream(xs, stage, is_vec),
                        }
                    }
                }
            }
            return Ok(Sym::Seq(is_vec, out.into()));
        }
        self.stream(xs, stage, is_vec)
    }

    pub fn make_map(&mut self, args: Vec<Sym>) -> R<Sym> {
        if !args.len().is_multiple_of(2) {
            return err("a map needs a value for each key");
        }
        self.assoc(Sym::Map(vec![].into()), args)
    }

    fn assoc(&mut self, m: Sym, args: Vec<Sym>) -> R<Sym> {
        if let Sym::If(c, a, b) = &m {
            let more = args.clone();
            return self.cond(*c, |s| s.assoc((**a).clone(), args), |s| s.assoc((**b).clone(), more));
        }
        // `assoc` of a constant or nil makes a map (or vector) made here.
        let mut m = match m {
            Sym::Const(Value::Nil) => Sym::Map(vec![].into()),
            m => spread(m),
        };
        let mut args = args.into_iter();
        while let Some(k) = args.next() {
            let x = args.next().unwrap_or(NIL);
            m = match (m, k) {
                (Sym::Map(kvs), Sym::Const(k)) => {
                    let mut kvs = kvs.to_vec();
                    match kvs.iter_mut().find(|(j, _)| *j == k) {
                        Some(e) => e.1 = x,
                        None => kvs.push((k, x)),
                    }
                    Sym::Map(kvs.into())
                }
                (Sym::Seq(true, xs), Sym::Const(Value::Int(i))) => {
                    let mut xs = xs.to_vec();
                    match usize::try_from(i) {
                        Ok(i) if i < xs.len() => xs[i] = x,
                        Ok(i) if i == xs.len() => xs.push(x),
                        _ => return self.stop(),
                    }
                    Sym::Seq(true, xs.into())
                }
                (Sym::With(base, kvs), k) => {
                    self.can_set(&base, &k)?;
                    let mut kvs = kvs.to_vec();
                    let same = |j: &Sym| matches!((j, &k), (Sym::Const(j), Sym::Const(k)) if j == k);
                    let fixed = kvs.iter().all(|(j, _)| matches!(j, Sym::Const(_)));
                    match kvs.iter_mut().find(|(j, _)| fixed && same(j)) {
                        Some(e) => e.1 = x,
                        None => kvs.push((k, x)),
                    }
                    Sym::With(base, kvs.into())
                }
                (m @ (Sym::Val(_) | Sym::At(..) | Sym::Map(_) | Sym::Seq(true, _)), k) => {
                    if matches!(k, Sym::Seq(..) | Sym::Map(_) | Sym::Fun(_) | Sym::Stream(_)) {
                        return err(format!("it can't use {} as a key", what(&k)));
                    }
                    self.can_set(&m, &k)?;
                    Sym::With(m.into(), vec![(k, x)].into())
                }
                (m, _) => return err(format!("it can't assoc on {}", what(&m))),
            };
        }
        Ok(m)
    }

    /// Stop unless `assoc` works on m with the key k: the error comes also when nothing uses
    /// the answer.
    fn can_set(&mut self, m: &Sym, k: &Sym) -> R<()> {
        let place = matches!(k, Sym::Const(Value::Int(_) | Value::Float(_)) | Sym::Num(_));
        if place && matches!(m, Sym::Val(_) | Sym::At(..) | Sym::Seq(..)) {
            // A place in a vector, or one past its end. A map with number keys is left to the
            // plain function.
            let ok = self.test(Is::Vec, m)?;
            self.need(ok)?;
            let k = self.num(k)?;
            let (w, one) = (self.whole(k), self.int(1));
            self.need(w)?;
            let last = self.arith(Bin::Sub, k, one)?;
            let zero = self.int(0);
            let first = self.compare(Bin::Eq, k, zero)?;
            let after = self.within(m, last)?;
            let ok = self.either(first, after)?;
            return self.need(ok);
        }
        let ok = self.test(Is::MapOrNil, m)?;
        self.need(ok)
    }

    fn collection(&mut self, name: &str, args: Vec<Sym>) -> R<Option<Sym>> {
        let map_like = |name: &str, f: Sym| {
            Some(match name {
                "map" | "mapv" => Stage::Map(f),
                "map-indexed" => Stage::Indexed(f),
                "mapcat" => Stage::Cat(f),
                "filter" | "filterv" => Stage::Filter(f, true),
                "remove" => Stage::Filter(f, false),
                "keep" => Stage::Keep(f),
                _ => return None,
            })
        };
        if args.len() > 1
            && let Some(stage) = map_like(name, args[0].clone())
        {
            return self.make_list(&args[1..], stage, matches!(name, "mapv" | "filterv")).map(Some);
        }
        Ok(Some(match (name, &args[..]) {
            ("get", [m, k]) => self.index(m, k, Mode::Get)?,
            ("get+", [m, k]) => self.index(m, k, Mode::Dot)?,
            ("get", [m, k, d]) => {
                let there = self.has(m, k)?;
                self.cond(there, |s| s.index(m, k, Mode::Get), |_| Ok(d.clone()))?
            }
            ("nth", [m, k, d]) => {
                let k = self.num(k)?;
                let k = self.truncated(k)?;
                if matches!(d, Sym::Const(Value::Nil)) {
                    return self.index(m, &Sym::Num(k), Mode::First).map(Some);
                }
                let there = self.within(m, k)?;
                self.cond(there, |s| s.index(m, &Sym::Num(k), Mode::Dot), |_| Ok(d.clone()))?
            }
            ("nth", [m, k]) => match m {
                Sym::Const(Value::Nil) => NIL,
                m => self.index(m, k, Mode::Nth)?,
            },
            ("get-in", [m, path]) => {
                let mut x = m.clone();
                for k in self.list_items(path)? {
                    x = self.index(&x, &k, Mode::Get)?;
                }
                x
            }
            ("first", [x]) => self.index(x, &Sym::Const(Value::Int(0)), Mode::First)?,
            ("second", [x]) => self.index(x, &Sym::Const(Value::Int(1)), Mode::First)?,
            ("last", [x]) => self.last(x)?,
            ("peek", [x @ Sym::Seq(true, _)]) => self.last(x)?,
            ("count" | "len", [x]) => Sym::Num(self.count(x)?),
            ("vector", _) => Sym::Seq(true, args.into()),
            ("list", _) => Sym::Seq(false, args.into()),
            ("vec", [x]) => match x {
                Sym::Stream(st) => {
                    Sym::Stream(Stream { from: st.from.clone(), stages: st.stages.clone(), is_vec: true }.into())
                }
                Sym::Val(_) | Sym::At(..) => {
                    let ok = self.test(Is::Vec, x)?;
                    self.need(ok)?;
                    x.clone()
                }
                x => match self.items(x) {
                    Some(xs) => Sym::Seq(true, xs.into()),
                    None => return err(format!("it can't make a vector of {}", what(x))),
                },
            },
            ("hash-map" | "%" | "array-map" | "omap", _) => self.make_map(args)?,
            ("assoc" | "put", _) => {
                let mut args = args;
                let kvs = args.split_off(1);
                self.assoc(args.swap_remove(0), kvs)?
            }
            ("update", [m, k, f, more @ ..]) => {
                let mut all = vec![self.index(m, k, Mode::Get)?];
                all.extend(more.iter().cloned());
                let x = self.call(f, all)?;
                self.assoc(m.clone(), vec![k.clone(), x])?
            }
            ("assoc-in", [m, path, x]) => {
                let path = self.list_items(path)?;
                self.assoc_in(m, &path, x.clone())?
            }
            ("merge", [m, more @ ..]) => {
                let mut out = m.clone();
                for (i, x) in more.iter().enumerate() {
                    if matches!(x, Sym::Const(Value::Nil)) {
                        continue;
                    }
                    let Sym::Map(kvs) = spread(x.clone()) else {
                        return err(format!("it can't merge {}: only the first map may come from outside", what(x)));
                    };
                    if kvs.is_empty() && !matches!(out, Sym::Map(_)) {
                        let ok = self.test(Is::Map, &out)?;
                        self.need(ok)?;
                    }
                    if i == 0 && !matches!(out, Sym::Map(_)) {
                        let ok = self.test(Is::MapOrNil, &out)?;
                        self.need(ok)?;
                    }
                    let flat = kvs.iter().flat_map(|(k, x)| [Sym::Const(k.clone()), x.clone()]).collect();
                    out = self.assoc(out, flat)?;
                }
                out
            }
            ("conj", [c, xs @ ..]) => {
                let mut c = if let Sym::Const(Value::Nil) = c { Sym::Seq(false, vec![].into()) } else { c.clone() };
                for x in xs {
                    c = match spread(c) {
                        Sym::Seq(true, xs) => {
                            let mut xs = xs.to_vec();
                            xs.push(x.clone());
                            Sym::Seq(true, xs.into())
                        }
                        Sym::Seq(false, xs) => {
                            let mut xs = xs.to_vec();
                            xs.insert(0, x.clone());
                            Sym::Seq(false, xs.into())
                        }
                        c => {
                            if !matches!(c, Sym::Conj(..)) {
                                let ok = self.test(Is::Seq, &c)?;
                                self.need(ok)?;
                            }
                            Sym::Conj(c.into(), x.clone().into())
                        }
                    };
                }
                c
            }
            ("concat", _) => {
                let known: Option<Vec<Vec<Sym>>> = args.iter().map(|x| self.items(x)).collect();
                match known {
                    Some(all) => Sym::Seq(false, all.concat().into()),
                    None => {
                        let id = crate::eval::core_fn("identity")?;
                        self.stream(&Sym::Seq(true, args.into()), Stage::Cat(Sym::Const(id)), false)?
                    }
                }
            }
            ("range", [n]) => self.range(None, n)?,
            ("range", [a, b]) => self.range(Some(a), b)?,
            ("partial", [f, first @ ..]) => Sym::Fun(Fun::Partial(f.clone(), first.to_vec()).into()),
            ("complement", [f]) => Sym::Fun(Fun::Complement(f.clone()).into()),
            ("constantly", [x]) => Sym::Fun(Fun::Constantly(x.clone()).into()),
            ("reduce", [f, init, xs]) => self.fold(f, init.clone(), xs)?,
            ("reduce", [f, xs]) => {
                let mut items = self.list_items(xs)?.into_iter();
                match items.next() {
                    None => self.call(f, vec![])?,
                    Some(first) => {
                        let rest = Sym::Seq(true, items.collect::<Vec<_>>().into());
                        self.fold(f, first, &rest)?
                    }
                }
            }
            ("apply", [f, first @ .., xs]) => self.apply(f, first, xs)?,
            ("some", [f, xs]) => self.some(f, xs)?,
            ("every?" | "not-any?", [f, xs]) => {
                let every = name == "every?";
                let f = if every { Sym::Fun(Fun::Complement(f.clone()).into()) } else { f.clone() };
                let found = self.some(&f, xs)?;
                let t = self.truthy(&found)?;
                let t = self.not(t)?;
                self.bool_sym(t)
            }
            _ => return Ok(None),
        }))
    }

    /// 1 when a list has an item at the whole number i.
    fn within(&mut self, m: &Sym, i: Num) -> R<u32> {
        let n = match m {
            Sym::Val(_) | Sym::At(..) => {
                let v = self.val(m)?;
                self.len(true, v)?
            }
            m => match self.items(m) {
                Some(xs) => self.int(xs.len() as i64),
                None => return err(format!("it can't take an item of {}", what(m))),
            },
        };
        let zero = self.int(0);
        let (low, high) = (self.compare(Bin::Ge, i, zero)?, self.compare(Bin::Lt, i, n)?);
        self.and(low, high)
    }

    /// `contains?(m k)`: 1 when m has the key (or place) k.
    fn has(&mut self, m: &Sym, k: &Sym) -> R<u32> {
        match (m, k) {
            (Sym::If(c, a, b), _) => {
                let (x, ca) = self.apart(|s| s.has(a, k))?;
                let (y, cb) = self.apart(|s| s.has(b, k))?;
                self.join_bool(*c, x, y, ca, cb)
            }
            (Sym::Const(m), Sym::Const(k)) => Ok(self.is(crate::core::contains(m, k))),
            (Sym::Const(_) | Sym::Val(_) | Sym::At(..), Sym::Const(_) | Sym::Val(_) | Sym::At(..)) => {
                let (m, k, d) = (self.val(m)?, self.val(k)?, self.reg());
                self.emit(Op::Has(d, m, k))?;
                Ok(d)
            }
            (Sym::Const(_) | Sym::Val(_) | Sym::At(..) | Sym::Seq(true, _), Sym::Num(n)) => {
                // A place in a vector; the number could be a map's key, which the plain
                // function looks up.
                let ok = self.test(Is::Vec, m)?;
                self.need(ok)?;
                let w = self.whole(*n);
                self.need(w)?;
                self.within(m, *n)
            }
            (Sym::Seq(true, xs), Sym::Const(Value::Int(i))) => {
                Ok(self.is(usize::try_from(*i).is_ok_and(|i| i < xs.len())))
            }
            (Sym::Seq(..), Sym::Const(_)) => Ok(self.no()),
            (Sym::Map(kvs), Sym::Const(k)) => Ok(self.is(kvs.iter().any(|(j, _)| j == k))),
            (Sym::With(base, kvs), Sym::Const(k)) if kvs.iter().all(|(j, _)| matches!(j, Sym::Const(_))) => {
                if kvs.iter().any(|(j, _)| matches!(j, Sym::Const(j) if j == k)) {
                    return Ok(self.yes());
                }
                self.has(base, &Sym::Const(k.clone()))
            }
            _ => err(format!("it can't tell whether {} has {}", what(m), what(k))),
        }
    }

    pub fn last(&mut self, s: &Sym) -> R<Sym> {
        if let Some(xs) = self.items(s) {
            return Ok(xs.last().cloned().unwrap_or(NIL));
        }
        match s {
            Sym::If(c, a, b) => self.cond(*c, |s| s.last(a), |s| s.last(b)),
            Sym::Val(_) | Sym::At(..) => {
                let v = self.val(s)?;
                let (n, one) = (self.len(true, v)?, self.int(1));
                let i = self.arith(Bin::Sub, n, one)?;
                self.index(s, &Sym::Num(i), Mode::Dot)
            }
            s => err(format!("it can't take the last item of {}", what(s))),
        }
    }

    fn assoc_in(&mut self, m: &Sym, path: &[Sym], x: Sym) -> R<Sym> {
        match path {
            [] => err("assoc-in needs a path"),
            [k] => self.assoc(m.clone(), vec![k.clone(), x]),
            [k, rest @ ..] => {
                let inner = self.index(m, k, Mode::Get)?;
                let inner = self.assoc_in(&inner, rest, x)?;
                self.assoc(m.clone(), vec![k.clone(), inner])
            }
        }
    }

    fn range(&mut self, from: Option<&Sym>, to: &Sym) -> R<Sym> {
        let a = match from {
            Some(a) => self.num(a)?,
            None => self.int(0),
        };
        let b = self.num(to)?;
        for n in [a, b] {
            // Doubles make a list of doubles: the plain function does that.
            let w = self.whole(n);
            self.need(w)?;
        }
        if let (Some(x), Some(y)) = (self.known(a.at), self.known(b.at))
            && y - x <= 64.0
        {
            let all = (x as i64..y as i64).map(|i| Sym::Const(Value::Int(i)));
            return Ok(Sym::Seq(false, all.collect::<Vec<_>>().into()));
        }
        let int = |n: Num| match n.kind {
            Kind::Either(_, b) => Num { at: n.at, kind: Kind::Int(b) },
            _ => n,
        };
        Ok(Sym::Stream(Stream { from: Source::Range(int(a), int(b)), stages: vec![], is_vec: false }.into()))
    }

    fn apply(&mut self, f: &Sym, first: &[Sym], xs: &Sym) -> R<Sym> {
        if let Some(items) = self.items(xs) {
            let mut all = first.to_vec();
            all.extend(items);
            return self.call(f, all);
        }
        let name = match f {
            Sym::Const(Value::Fn(f)) => match &**f {
                Function::Native(name, ..) => *name,
                _ => "",
            },
            _ => "",
        };
        let pick = matches!(name, "max" | "min");
        if !(pick || matches!(name, "+" | "add" | "*" | "mul")) || !(pick || first.is_empty()) {
            return err("apply with a list of a length only known at run time works with +, *, max and min");
        }
        if !pick {
            // Added up from 0, multiplied from 1, as the native does.
            let init = Value::Int(i64::from(matches!(name, "*" | "mul")));
            let two = crate::eval::core_fn(if matches!(name, "+" | "add") { "add+" } else { "mul+" })?;
            return self.fold(&Sym::Const(two), Sym::Const(init), xs);
        }
        if !first.is_empty() {
            let init = self.call(f, first.to_vec())?;
            return self.fold(f, init, xs);
        }
        // From the first item; none is an error the plain function gives.
        let best = self.gather(NIL, xs, |s, best, x| {
            let none = s.test(Is::Nil, &best)?;
            let x = Sym::Num(s.num(&x)?);
            let y = x.clone();
            s.cond(none, |_| Ok(x), |s| s.call(f, vec![best, y]))
        })?;
        let none = self.test(Is::Nil, &best)?;
        let some = self.not(none)?;
        self.need(some)?;
        Ok(match best {
            Sym::If(_, x, _) => (*x).clone(),
            x => x,
        })
    }
}
