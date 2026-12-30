//! `defkernel`: a function that runs as a flat list of steps on plain numbers.
//!
//! A kernel is an ordinary function. The first call runs its body with symbols for the
//! arguments (`compile`): the calls in it are written out in place, what is known is worked
//! out, and what is left is a list of additions, products, reads and comparisons (`ops`)
//! that a small loop runs, with no maps or vectors made on the way.
//!
//! It gives exactly what the function gives. A step that meets something its numbers can't
//! stand for (a nil, text, a division by zero, a whole number past 2^53) stops, and the plain
//! function answers that call, with its own answer or error. A function has no effects a kernel
//! accepts, so running part of it first changes nothing.

mod calls;
mod compile;
mod lower;
mod ops;
mod seqs;

use crate::eval::{Closure, Flow, FnProto, Function, R, call, debugging, env, err, ex_info, hook_enter};
use crate::value::{Value, Var, pr_str};
use compile::{Compiler, Sym};
use ops::{Code, Miss};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;

/// How often a kernel is compiled again for reads that turned out whole, before every read is
/// taken to be whole at times.
const MAX_LEARNT: u32 = 6;

/// A function defined with `defkernel`.
pub struct Kernel {
    /// The function itself.
    plain: Value,
    proto: Rc<FnProto>,
    /// Its code for each number of arguments it was called with.
    shapes: RefCell<Vec<(usize, Rc<Shape>)>>,
    calls: Cell<u64>,
    fell_back: Cell<u64>,
}

/// The code for one number of arguments.
struct Shape {
    code: Code,
    /// The reads that gave whole numbers, as paths (`a.pos[0]`).
    ints: BTreeSet<Rc<str>>,
    learnt: u32,
    /// The values of other names it was made from, and the count of definitions
    /// (`Env::defs`) when they were last seen to be the same.
    deps: Vec<(Rc<Var>, Value)>,
    seen: Cell<u64>,
}

thread_local! {
    static CHECK: Cell<bool> = const { Cell::new(false) };
}

/// Run each kernel call the plain way too, and stop with an error when the answers differ
/// (`gay test` does). Gives what it was.
pub fn check_calls(on: bool) -> bool {
    CHECK.with(|c| c.replace(on))
}

/// How a kernel did so far.
pub struct Report {
    pub name: String,
    pub calls: u64,
    /// The calls the plain function answered.
    pub fell_back: u64,
    /// The steps of its longest code.
    pub steps: usize,
}

/// The program's kernels, by name.
fn kernels() -> Vec<(Rc<str>, Value)> {
    let e = env();
    let mut all: Vec<(Rc<str>, Value)> = Vec::new();
    for v in e.globals.borrow().values().chain(e.privates.borrow().vars()) {
        let f = v.value.borrow();
        if v.bound.get() && matches!(&*f, Value::Fn(f) if matches!(&**f, Function::Kernel(_))) {
            all.push((v.name.clone(), f.clone()));
        }
    }
    all.sort_by(|a, b| a.0.cmp(&b.0));
    all
}

fn each_kernel(mut f: impl FnMut(&Rc<str>, &Kernel)) {
    for (name, v) in kernels() {
        if let Value::Fn(func) = &v
            && let Function::Kernel(k) = &**func
        {
            f(&name, k);
        }
    }
}

/// Compile every kernel of the program, for each number of arguments it takes: the first
/// mistake is the error, so that a game with a kernel that can't be one doesn't start.
pub fn check_all() -> R<()> {
    let mut wrong = None;
    each_kernel(|_, k| {
        for a in &k.proto.arities {
            // One that takes any number is compiled with and without more.
            for n in a.nfixed..=a.nfixed + usize::from(a.rest) {
                if wrong.is_none()
                    && let Err(e) = k.shape(n)
                {
                    wrong = Some(e);
                }
            }
        }
    });
    wrong.map_or(Ok(()), Err)
}

/// What each kernel of the program did so far.
pub fn reports() -> Vec<Report> {
    let mut all = Vec::new();
    each_kernel(|name, k| {
        all.push(Report {
            name: name.to_string(),
            calls: k.calls.get(),
            fell_back: k.fell_back.get(),
            steps: k.shapes.borrow().iter().map(|(_, s)| s.code.ops.len()).max().unwrap_or(0),
        });
    });
    all
}

/// `gay.kernel/of`: a function as a kernel.
pub(crate) fn of(f: &Value) -> R<Value> {
    let Value::Fn(func) = f else { return err("defkernel needs a function") };
    let Function::Closure(Closure { proto, .. }) = &**func else { return Ok(f.clone()) };
    Ok(Value::Fn(Rc::new(Function::Kernel(Box::new(Kernel {
        plain: f.clone(),
        proto: proto.clone(),
        shapes: RefCell::default(),
        calls: Cell::new(0),
        fell_back: Cell::new(0),
    })))))
}

/// The same value for a program: 1 and 1.0 aren't, nor are 0.0 and -0.0.
pub(crate) fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Float(x), Value::Float(y)) => x.to_bits() == y.to_bits() || (x.is_nan() && y.is_nan()),
        (Value::Vec(x), Value::Vec(y)) => x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same_value(x, y)),
        (Value::List(x), Value::List(y)) => {
            let (x, y) = (x.as_slice(), y.as_slice());
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same_value(x, y))
        }
        (Value::Map(x), Value::Map(y)) => {
            Rc::ptr_eq(x, y)
                || (x.len() == y.len()
                    && x.iter().zip(y.iter()).all(|((j, x), (k, y))| same_value(j, k) && same_value(x, y)))
        }
        (Value::Set(x), Value::Set(y)) => x.len() == y.len() && x.iter().zip(y.iter()).all(|(x, y)| same_value(x, y)),
        (Value::Vec(_), Value::List(_)) | (Value::List(_), Value::Vec(_)) => false,
        (a, b) => a == b,
    }
}

/// The same thing as before, quickly: a big value that was made again counts as another.
fn unchanged(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Vec(x), Value::Vec(y)) => x.ptr_eq(y),
        (Value::List(x), Value::List(y)) => Rc::ptr_eq(&x.items, &y.items) && x.start == y.start,
        (Value::Map(x), Value::Map(y)) => Rc::ptr_eq(x, y),
        (Value::Set(x), Value::Set(y)) => Rc::ptr_eq(x, y),
        (Value::Lazy(x), Value::Lazy(y)) => Rc::ptr_eq(x, y),
        (a, b) => same_value(a, b),
    }
}

/// A native's work in YS's Clojure, compiled once for each runtime (`Env::recipes`).
fn recipe(name: &str, code: &str) -> R<Value> {
    let e = env();
    if let Some(f) = e.recipes.borrow().get(name) {
        return Ok(f.clone());
    }
    let forms = match crate::reader::read_all(code) {
        Ok(forms) => forms,
        Err(e) => return err(format!("{name}: {e}")),
    };
    // The names in it are core's, whatever the program defines.
    let was = e.installing.replace(true);
    let made = forms.first().map(|form| crate::eval::Compiler::new().eval_top(form));
    e.installing.set(was);
    let f = match made {
        Some(Ok(f)) => f?,
        Some(Err(why)) => return err(format!("{name}: {why}")),
        None => return err(format!("{name}: no code")),
    };
    e.recipes.borrow_mut().insert(name.into(), f.clone());
    Ok(f)
}

impl Kernel {
    /// The function without the kernel.
    pub fn plain(&self) -> Value {
        self.plain.clone()
    }

    pub fn name(&self) -> &Rc<str> {
        &self.proto.name
    }

    pub(crate) fn call(&self, args: &[Value]) -> R<Value> {
        // The debugger steps through the function.
        if debugging() {
            return call(&self.plain, args);
        }
        crate::limits::spend()?;
        self.calls.set(self.calls.get() + 1);
        let shape = match self.shape(args.len()) {
            // The function's own error for a wrong number of arguments.
            Err(_) if !self.takes(args.len()) => return call(&self.plain, args),
            shape => shape?,
        };
        let hook = hook_enter(&self.proto, args);
        let r = match shape.code.run(args) {
            Ok(v) => v,
            Err(miss) => {
                drop(hook);
                return self.fall_back(&shape, miss, args);
            }
        };
        if CHECK.with(|c| c.get()) {
            self.compare(&r, args)?;
        }
        hook.ret(Ok(r))
    }

    #[cold]
    #[inline(never)]
    fn fall_back(&self, shape: &Rc<Shape>, miss: Miss, args: &[Value]) -> R<Value> {
        match miss {
            Miss::Limit(e) => return Err(e),
            Miss::Stopped => {}
            Miss::Ints(steps) => {
                let mut ints = shape.ints.clone();
                for (at, path) in &shape.code.sites {
                    if steps.contains(at) {
                        ints.insert(path.clone());
                    }
                }
                let next = match self.compile(args.len(), ints.clone(), shape.learnt + 1) {
                    Ok(next) => next,
                    // Room for whole numbers can make the code too long. The game runs by now,
                    // so the plain function answers from here on.
                    Err(e) if crate::limits::stop_reason().is_some() => return Err(e),
                    Err(_) => Rc::new(Shape {
                        code: Code::stop(),
                        ints,
                        learnt: shape.learnt + 1,
                        deps: shape.deps.clone(),
                        seen: shape.seen.clone(),
                    }),
                };
                self.keep(args.len(), next);
            }
        }
        self.fell_back.set(self.fell_back.get() + 1);
        call(&self.plain, args)
    }

    #[cold]
    #[inline(never)]
    fn compare(&self, r: &Value, args: &[Value]) -> R<()> {
        let (why, was) = match call(&self.plain, args) {
            Ok(p) if same_value(&p, r) => return Ok(()),
            Ok(p) => ("another answer than its function, which is a bug in the engine", pr_str(&p)),
            Err(e) if crate::limits::stop_reason().is_some() => return Err(e),
            Err(e) => (
                "an answer where its function stops with an error, in a value the kernel has no use for",
                format!("an error ({})", crate::eval::flow_msg(&e)),
            ),
        };
        let args: Vec<String> = args.iter().map(pr_str).collect();
        err(format!(
            "the kernel {} gave {why}\n  kernel:   {}\n  function: {was}\n  called with ({})",
            self.name(),
            pr_str(r),
            args.join(" ")
        ))
    }

    /// Can the function be called with n arguments?
    fn takes(&self, n: usize) -> bool {
        self.proto.arities.iter().any(|a| if a.rest { n >= a.nfixed } else { n == a.nfixed })
    }

    fn keep(&self, n: usize, shape: Rc<Shape>) {
        let mut all = self.shapes.borrow_mut();
        match all.iter_mut().find(|(m, _)| *m == n) {
            Some(e) => e.1 = shape,
            None => all.push((n, shape)),
        }
    }

    /// The code for n arguments, made again when something it was made from has changed.
    fn shape(&self, n: usize) -> R<Rc<Shape>> {
        let defs = crate::eval::defs();
        let old = self.shapes.borrow().iter().find(|(m, _)| *m == n).map(|(_, s)| s.clone());
        let ints = match old {
            Some(s) if s.seen.get() == defs => return Ok(s),
            Some(s) if s.deps.iter().all(|(v, x)| v.bound.get() && unchanged(&v.value.borrow(), x)) => {
                s.seen.set(defs);
                return Ok(s);
            }
            Some(s) => s.ints.clone(),
            None => BTreeSet::new(),
        };
        let shape = self.compile(n, ints, 0)?;
        self.keep(n, shape.clone());
        Ok(shape)
    }

    #[cold]
    #[inline(never)]
    fn compile(&self, n: usize, ints: BTreeSet<Rc<str>>, learnt: u32) -> R<Rc<Shape>> {
        self.try_compile(n, ints, learnt).map_err(|e| {
            let Flow::Throw(mut t) = e else { return e };
            let msg = crate::core::ex_message(&t.value);
            t.value = ex_info(&format!("{} can't be a kernel: {msg}", self.name()), Value::Nil);
            Flow::Throw(t).at(self.proto.pos, self.name())
        })
    }

    fn try_compile(&self, n: usize, ints: BTreeSet<Rc<str>>, learnt: u32) -> R<Rc<Shape>> {
        let Value::Fn(f) = &self.plain else { return err("not a function") };
        let Function::Closure(c) = &**f else { return err("not a function") };
        let seen = crate::eval::defs();
        let names: Vec<String> = (0..n).map(|i| i.to_string()).collect();
        let mut k = Compiler::new(n, &names, ints.clone(), learnt >= MAX_LEARNT);
        let up: Vec<Sym> = c.captured.iter().map(|v| Sym::Const(v.clone())).collect();
        let args = (0..n).map(|i| Sym::Val(i as u32)).collect();
        let answer = k.body(&c.proto, &up, args)?;
        let out = k.settle(&answer)?;
        let deps = std::mem::take(&mut k.deps);
        let code = lower::lower(k, out, n);
        Ok(Rc::new(Shape { code, ints, learnt, deps, seen: Cell::new(seen) }))
    }
}
