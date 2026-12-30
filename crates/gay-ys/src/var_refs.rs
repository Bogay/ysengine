//! Who still uses a name: a hot reload asks before it unbinds one
//! ([`crate::Runtime::find_var_references`]).

use crate::eval::{Expr, FnProto, Function, canonical_name, env};
use crate::value::{Value, Var};
use std::cell::RefCell;
use std::rc::Rc;

/// Find bound globals in `main` (outside `names`) that reference any var in `names`.
/// Returns sorted unique `(caller_name, target_name)` pairs.
pub fn find_var_references(names: &[&str]) -> Vec<(String, String)> {
    use std::collections::HashSet;
    let e = env();
    let globals = e.globals.borrow();
    let targets: Vec<Rc<Var>> = names
        .iter()
        .filter_map(|name| {
            let n = canonical_name(name);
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
                    Function::Kernel(k) => self.walk_value(&k.plain()),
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
    let privates = e.privates.borrow();
    for (caller_name, var) in globals.iter().chain(privates.vars().map(|v| (&v.name, v))) {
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
