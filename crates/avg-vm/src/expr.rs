//! The closed expression language (plan §3.4): JSON s-expressions, total,
//! side-effect free. One spec, shared by the validator and every VM; the
//! conformance suite in tests/expr-tests.json pins its behavior.

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use std::collections::BTreeMap;
use std::fmt;

/// Integers are limited to the IEEE-754 safe range so every host language
/// (including JavaScript engines) computes identical results.
pub const INT_MAX: i64 = (1 << 53) - 1;

pub fn int_ok(i: i64) -> bool {
    (-INT_MAX..=INT_MAX).contains(&i)
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Value {
    Bool(bool),
    Int(i64),
    Str(String),
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Value::Bool(b) => write!(f, "{b}"),
            Value::Int(i) => write!(f, "{i}"),
            // JSON string syntax, so every implementation prints values alike.
            Value::Str(s) => write!(f, "{}", Json::String(s.clone())),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Add,
    Sub,
    Mul,
}

impl BinOp {
    fn parse(s: &str) -> Option<BinOp> {
        Some(match s {
            "==" => BinOp::Eq,
            "!=" => BinOp::Ne,
            "<" => BinOp::Lt,
            "<=" => BinOp::Le,
            ">" => BinOp::Gt,
            ">=" => BinOp::Ge,
            "+" => BinOp::Add,
            "-" => BinOp::Sub,
            "*" => BinOp::Mul,
            _ => return None,
        })
    }
    pub fn sym(self) -> &'static str {
        match self {
            BinOp::Eq => "==",
            BinOp::Ne => "!=",
            BinOp::Lt => "<",
            BinOp::Le => "<=",
            BinOp::Gt => ">",
            BinOp::Ge => ">=",
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
        }
    }
    pub fn is_cmp(self) -> bool {
        !matches!(self, BinOp::Add | BinOp::Sub | BinOp::Mul)
    }
}

/// N-ary functions: `min`/`max` of one or more ints, and `count`, the
/// number of its bool operands that are true (0 for none).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FnOp {
    Min,
    Max,
    Count,
}

impl FnOp {
    fn parse(s: &str) -> Option<FnOp> {
        Some(match s {
            "min" => FnOp::Min,
            "max" => FnOp::Max,
            "count" => FnOp::Count,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            FnOp::Min => "min",
            FnOp::Max => "max",
            FnOp::Count => "count",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Json", into = "Json")]
pub enum Expr {
    Lit(Value),
    Var(String),
    Not(Box<Expr>),
    And(Vec<Expr>),
    Or(Vec<Expr>),
    Bin(BinOp, Box<Expr>, Box<Expr>),
    Call(FnOp, Vec<Expr>),
}

impl TryFrom<Json> for Expr {
    type Error = String;
    fn try_from(j: Json) -> Result<Expr, String> {
        Ok(match j {
            Json::Bool(b) => Expr::Lit(Value::Bool(b)),
            Json::Number(n) => {
                // Any JSON number whose value is an integer counts (1.0 == 1):
                // JSON parsers in other hosts cannot tell the two apart.
                let i = match n.as_i64() {
                    Some(i) => i,
                    None => match n.as_f64() {
                        Some(f) if f.fract() == 0.0 && f.abs() <= INT_MAX as f64 => f as i64,
                        _ => return Err(format!("only integers are allowed, got {n}")),
                    },
                };
                if !int_ok(i) {
                    return Err(format!("integer literal {i} is outside ±(2^53-1)"));
                }
                Expr::Lit(Value::Int(i))
            }
            Json::String(s) => Expr::Lit(Value::Str(s)),
            Json::Array(mut a) => {
                let head = match a.first() {
                    Some(Json::String(s)) => s.clone(),
                    _ => return Err(format!("expression array must start with an operator: {}", Json::Array(a))),
                };
                let args: Vec<Json> = a.drain(1..).collect();
                let arity = |n: usize| -> Result<(), String> {
                    if args.len() == n { Ok(()) } else { Err(format!("`{head}` takes {n} argument(s), got {}", args.len())) }
                };
                match head.as_str() {
                    "var" => {
                        arity(1)?;
                        match &args[0] {
                            Json::String(s) => Expr::Var(s.clone()),
                            other => return Err(format!("`var` needs a name, got {other}")),
                        }
                    }
                    "not" => {
                        arity(1)?;
                        Expr::Not(Box::new(Expr::try_from(args[0].clone())?))
                    }
                    "and" | "or" => {
                        let xs = args.into_iter().map(Expr::try_from).collect::<Result<Vec<_>, _>>()?;
                        if head == "and" { Expr::And(xs) } else { Expr::Or(xs) }
                    }
                    f if FnOp::parse(f).is_some() => {
                        let f = FnOp::parse(f).unwrap();
                        if f != FnOp::Count && args.is_empty() {
                            return Err(format!("`{head}` takes at least one argument"));
                        }
                        Expr::Call(f, args.into_iter().map(Expr::try_from).collect::<Result<Vec<_>, _>>()?)
                    }
                    op => {
                        let op = BinOp::parse(op).ok_or_else(|| format!("unknown operator `{op}`"))?;
                        arity(2)?;
                        let mut it = args.into_iter();
                        let a = Expr::try_from(it.next().unwrap())?;
                        let b = Expr::try_from(it.next().unwrap())?;
                        Expr::Bin(op, Box::new(a), Box::new(b))
                    }
                }
            }
            other => return Err(format!("not an expression: {other}")),
        })
    }
}

impl From<Expr> for Json {
    fn from(e: Expr) -> Json {
        match e {
            Expr::Lit(Value::Bool(b)) => Json::Bool(b),
            Expr::Lit(Value::Int(i)) => Json::from(i),
            Expr::Lit(Value::Str(s)) => Json::String(s),
            Expr::Var(v) => serde_json::json!(["var", v]),
            Expr::Not(x) => serde_json::json!(["not", Json::from(*x)]),
            Expr::And(xs) => {
                let mut a = vec![Json::from("and")];
                a.extend(xs.into_iter().map(Json::from));
                Json::Array(a)
            }
            Expr::Or(xs) => {
                let mut a = vec![Json::from("or")];
                a.extend(xs.into_iter().map(Json::from));
                Json::Array(a)
            }
            Expr::Bin(op, a, b) => serde_json::json!([op.sym(), Json::from(*a), Json::from(*b)]),
            Expr::Call(f, xs) => {
                let mut a = vec![Json::from(f.name())];
                a.extend(xs.into_iter().map(Json::from));
                Json::Array(a)
            }
        }
    }
}

impl fmt::Display for Expr {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Expr::Lit(v) => write!(f, "{v}"),
            Expr::Var(v) => write!(f, "{v}"),
            Expr::Not(x) => write!(f, "not {x}"),
            Expr::And(xs) | Expr::Or(xs) => {
                let sep = if matches!(self, Expr::And(_)) { " and " } else { " or " };
                let parts: Vec<String> = xs.iter().map(|x| format!("{x}")).collect();
                write!(f, "({})", parts.join(sep))
            }
            Expr::Bin(op, a, b) => write!(f, "{a} {} {b}", op.sym()),
            Expr::Call(g, xs) => {
                let parts: Vec<String> = xs.iter().map(|x| format!("{x}")).collect();
                write!(f, "{}({})", g.name(), parts.join(", "))
            }
        }
    }
}

impl Expr {
    /// Every variable the expression reads.
    pub fn vars(&self, out: &mut Vec<String>) {
        match self {
            Expr::Lit(_) => {}
            Expr::Var(v) => out.push(v.clone()),
            Expr::Not(x) => x.vars(out),
            Expr::And(xs) | Expr::Or(xs) | Expr::Call(_, xs) => xs.iter().for_each(|x| x.vars(out)),
            Expr::Bin(_, a, b) => {
                a.vars(out);
                b.vars(out)
            }
        }
    }

    /// Concrete evaluation. Errors are type errors or integer overflow; a
    /// linked script never produces them, but the conformance suite pins them.
    pub fn eval(&self, env: &dyn Fn(&str) -> Option<Value>) -> Result<Value, String> {
        let as_bool = |v: Value| match v {
            Value::Bool(b) => Ok(b),
            other => Err(format!("expected bool, got {other}")),
        };
        Ok(match self {
            Expr::Lit(v) => v.clone(),
            Expr::Var(name) => env(name).ok_or_else(|| format!("undefined variable `{name}`"))?,
            Expr::Not(x) => Value::Bool(!as_bool(x.eval(env)?)?),
            Expr::And(xs) => {
                for x in xs {
                    if !as_bool(x.eval(env)?)? {
                        return Ok(Value::Bool(false));
                    }
                }
                Value::Bool(true)
            }
            Expr::Or(xs) => {
                for x in xs {
                    if as_bool(x.eval(env)?)? {
                        return Ok(Value::Bool(true));
                    }
                }
                Value::Bool(false)
            }
            Expr::Call(FnOp::Count, xs) => {
                let mut n = 0;
                for x in xs {
                    n += as_bool(x.eval(env)?)? as i64;
                }
                Value::Int(n)
            }
            Expr::Call(f, xs) => {
                let mut best: Option<i64> = None;
                for x in xs {
                    match x.eval(env)? {
                        Value::Int(i) => best = Some(match (best, f) {
                            (None, _) => i,
                            (Some(b), FnOp::Min) => b.min(i),
                            (Some(b), _) => b.max(i),
                        }),
                        other => return Err(format!("`{}` needs integers, got {other}", f.name())),
                    }
                }
                Value::Int(best.expect("min/max have an argument"))
            }
            Expr::Bin(op, a, b) => {
                let (a, b) = (a.eval(env)?, b.eval(env)?);
                match (op, &a, &b) {
                    (BinOp::Eq | BinOp::Ne, _, _) => {
                        let same_kind = std::mem::discriminant(&a) == std::mem::discriminant(&b);
                        if !same_kind {
                            return Err(format!("cannot compare {a} with {b}"));
                        }
                        Value::Bool((a == b) == (*op == BinOp::Eq))
                    }
                    (_, Value::Int(x), Value::Int(y)) => {
                        let (x, y) = (*x, *y);
                        let r = match op {
                            BinOp::Lt => return Ok(Value::Bool(x < y)),
                            BinOp::Le => return Ok(Value::Bool(x <= y)),
                            BinOp::Gt => return Ok(Value::Bool(x > y)),
                            BinOp::Ge => return Ok(Value::Bool(x >= y)),
                            BinOp::Add => x.checked_add(y),
                            BinOp::Sub => x.checked_sub(y),
                            BinOp::Mul => x.checked_mul(y),
                            BinOp::Eq | BinOp::Ne => unreachable!(),
                        };
                        match r {
                            Some(r) if int_ok(r) => Value::Int(r),
                            _ => return Err(format!("integer overflow in {x} {} {y}", op.sym())),
                        }
                    }
                    _ => return Err(format!("`{}` needs integers, got {a} and {b}", op.sym())),
                }
            }
        })
    }
}

// ---------------------------------------------------------------------------
// Static types
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum VarType {
    Bool,
    Int { min: i64, max: i64 },
    Enum { values: Vec<String> },
}

impl VarType {
    pub fn admits(&self, v: &Value) -> bool {
        match (self, v) {
            (VarType::Bool, Value::Bool(_)) => true,
            (VarType::Int { min, max }, Value::Int(i)) => min <= i && i <= max,
            (VarType::Enum { values }, Value::Str(s)) => values.contains(s),
            _ => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Ty {
    Bool,
    Int,
    /// An enum variable's value set.
    Enum(Vec<String>),
    /// A string literal; compatible with an enum that contains it.
    Str(String),
}

impl fmt::Display for Ty {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Ty::Bool => write!(f, "bool"),
            Ty::Int => write!(f, "int"),
            Ty::Enum(vs) => write!(f, "enum({})", vs.join(", ")),
            Ty::Str(s) => write!(f, "string {s:?}"),
        }
    }
}

pub fn var_ty(t: &VarType) -> Ty {
    match t {
        VarType::Bool => Ty::Bool,
        VarType::Int { .. } => Ty::Int,
        VarType::Enum { values } => Ty::Enum(values.clone()),
    }
}

/// Can a value of type `b` be compared with / assigned to type `a`?
pub fn compatible(a: &Ty, b: &Ty) -> bool {
    match (a, b) {
        (Ty::Bool, Ty::Bool) | (Ty::Int, Ty::Int) => true,
        (Ty::Enum(x), Ty::Enum(y)) => {
            x.iter().collect::<std::collections::BTreeSet<_>>() == y.iter().collect::<std::collections::BTreeSet<_>>()
        }
        (Ty::Enum(x), Ty::Str(s)) | (Ty::Str(s), Ty::Enum(x)) => x.contains(s),
        (Ty::Str(x), Ty::Str(y)) => x == y,
        _ => false,
    }
}

pub fn typecheck(e: &Expr, vars: &BTreeMap<String, VarType>) -> Result<Ty, String> {
    Ok(match e {
        Expr::Lit(Value::Bool(_)) => Ty::Bool,
        Expr::Lit(Value::Int(_)) => Ty::Int,
        Expr::Lit(Value::Str(s)) => Ty::Str(s.clone()),
        Expr::Var(v) => var_ty(vars.get(v).ok_or_else(|| format!("undeclared variable `{v}`"))?),
        Expr::Not(x) => {
            expect(x, vars, &Ty::Bool)?;
            Ty::Bool
        }
        Expr::And(xs) | Expr::Or(xs) => {
            for x in xs {
                expect(x, vars, &Ty::Bool)?;
            }
            Ty::Bool
        }
        Expr::Call(f, xs) => {
            let want = if *f == FnOp::Count { Ty::Bool } else { Ty::Int };
            for x in xs {
                expect(x, vars, &want)?;
            }
            Ty::Int
        }
        Expr::Bin(op, a, b) => {
            let (ta, tb) = (typecheck(a, vars)?, typecheck(b, vars)?);
            match op {
                BinOp::Eq | BinOp::Ne => {
                    if !compatible(&ta, &tb) {
                        return Err(format!("cannot compare {ta} with {tb} in `{e}`"));
                    }
                    Ty::Bool
                }
                _ => {
                    if ta != Ty::Int || tb != Ty::Int {
                        return Err(format!("`{}` needs int operands, got {ta} and {tb} in `{e}`", op.sym()));
                    }
                    if op.is_cmp() { Ty::Bool } else { Ty::Int }
                }
            }
        }
    })
}

pub fn expect(e: &Expr, vars: &BTreeMap<String, VarType>, want: &Ty) -> Result<(), String> {
    let got = typecheck(e, vars)?;
    if compatible(want, &got) { Ok(()) } else { Err(format!("expected {want}, got {got} in `{e}`")) }
}
