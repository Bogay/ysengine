//! The compiler: forms, macroexpanded and with their names resolved, to `Expr` trees.

use super::*;

struct FnScope {
    /// Visible locals, innermost last: (name, slot).
    locals: Vec<(Rc<str>, u32)>,
    nslots: u32,
    captures: Vec<(Rc<str>, Capture)>,
}

pub struct Compiler {
    scopes: Vec<FnScope>,
    /// Slots that `recur` writes, for the innermost loop or fn.
    recur_target: Vec<Option<Vec<u32>>>,
    /// Where the forms being compiled were read: list identity -> position
    /// (see `reader::Positions`). Forms a macro made have none and take the
    /// position of the form they came from.
    src: crate::reader::Positions,
    /// The position of the innermost form being compiled (file, line, col).
    cur: (u32, u32, u32),
    /// The names of the functions being compiled, innermost last.
    fn_names: Vec<Rc<str>>,
    /// The plugin whose code is being compiled: its private names come first.
    pub owner: Option<Rc<str>>,
    /// Where the first compile error happened.
    pub err_pos: Option<Pos>,
    /// The locals list `call_pos` noted last, shared by the next call
    /// position with the same locals in scope.
    last_locals: RefCell<Option<PosLocals>>,
}

pub type CR<T> = Result<T, String>;

fn sym_eq(v: &Value, s: &str) -> bool {
    matches!(v, Value::Sym(x) if &**x == s)
}

pub(crate) fn items(v: &Value) -> Option<Vec<Value>> {
    match v {
        Value::List(l) => Some(l.as_slice().to_vec()),
        Value::Vec(x) => Some(x.iter().cloned().collect()),
        _ => None,
    }
}

fn l(v: Vec<Value>) -> Value {
    Value::list(v)
}
fn s(name: &str) -> Value {
    Value::sym(name)
}

impl Default for Compiler {
    fn default() -> Self {
        Self::new()
    }
}

impl Compiler {
    pub fn new() -> Self {
        Compiler {
            scopes: vec![FnScope {
                locals: vec![],
                nslots: 0,
                captures: vec![],
            }],
            recur_target: vec![None],
            src: Default::default(),
            cur: (0, 0, 0),
            fn_names: Vec::new(),
            owner: None,
            err_pos: None,
            last_locals: RefCell::new(None),
        }
    }

    /// Use these positions for the forms compiled next.
    pub fn set_positions(&mut self, src: crate::reader::Positions) {
        self.src = src;
        self.cur = (0, 0, 0);
    }

    fn here(&self) -> Pos {
        let (file, line, col) = self.cur;
        let func = self
            .fn_names
            .last()
            .cloned()
            .unwrap_or_else(|| Rc::from(""));
        Pos {
            file,
            line,
            col,
            func,
        }
    }

    /// The var of the current plugin's own private `name` (see `crate::private`).
    fn private(&self, name: &str) -> Option<Rc<Var>> {
        let owner = self.owner.as_deref()?;
        env().privates.borrow().get(owner, name)
    }

    /// The current position as an index into the runtime's positions.
    fn pos_index(&self) -> u32 {
        if self.cur.1 == 0 {
            return 0;
        }
        let p = self.here();
        let e = env();
        let mut ps = e.positions.borrow_mut();
        if ps.is_empty() {
            ps.push(Pos {
                file: 0,
                line: 0,
                col: 0,
                func: Rc::from(""),
            });
        }
        let key = (p.file, p.line, p.col, p.func.clone());
        let mut ids = e.position_ids.borrow_mut();
        if let Some(&i) = ids.get(&key) {
            return i;
        }
        ps.push(p);
        let i = ps.len() as u32 - 1;
        ids.insert(key, i);
        i
    }

    /// Compile and run one top-level form.
    pub fn eval_top(&mut self, form: &Value) -> CR<R<Value>> {
        // (do a b) at top level: each in turn, so macros defined by `a`
        // apply in `b`.
        if let Value::List(lst) = form
            && lst.as_slice().first().is_some_and(|h| sym_eq(h, "do"))
        {
            let mut last = Ok(Value::Nil);
            for f in &lst.as_slice()[1..] {
                last = self.eval_top(f)?;
                if last.is_err() {
                    return Ok(last);
                }
            }
            return Ok(last);
        }
        self.scopes = vec![FnScope {
            locals: vec![],
            nslots: 0,
            captures: vec![],
        }];
        self.recur_target = vec![None];
        self.fn_names.clear();
        self.err_pos = None;
        let e = self.compile(form)?;
        let n = self.scopes[0].nslots as usize;
        Ok(crate::vm::eval_top(&e, n))
    }

    fn scope(&mut self) -> &mut FnScope {
        self.scopes.last_mut().unwrap()
    }

    fn new_slot(&mut self, name: &str) -> u32 {
        let sc = self.scope();
        let slot = sc.nslots;
        sc.nslots += 1;
        sc.locals.push((Rc::from(name), slot));
        slot
    }

    /// Look a local up in scope `depth`, capturing it from outer fns.
    fn lookup(&mut self, depth: usize, name: &str) -> Option<Expr> {
        let sc = &self.scopes[depth];
        if let Some((_, slot)) = sc.locals.iter().rev().find(|(n, _)| &**n == name) {
            return Some(Expr::Local(*slot));
        }
        if let Some(i) = sc.captures.iter().position(|(n, _)| &**n == name) {
            return Some(Expr::Up(i as u32));
        }
        if depth == 0 {
            return None;
        }
        let outer = self.lookup(depth - 1, name)?;
        let cap = match outer {
            Expr::Local(i) => Capture::Local(i),
            Expr::Up(i) => Capture::Up(i),
            _ => unreachable!(),
        };
        let sc = &mut self.scopes[depth];
        sc.captures.push((Rc::from(name), cap));
        Some(Expr::Up(sc.captures.len() as u32 - 1))
    }

    fn is_local(&self, name: &str) -> bool {
        self.scopes.iter().any(|sc| {
            sc.locals.iter().any(|(n, _)| &**n == name)
                || sc.captures.iter().any(|(n, _)| &**n == name)
        })
    }

    pub fn compile(&mut self, form: &Value) -> CR<Expr> {
        match form {
            Value::Sym(name) => {
                let d = self.scopes.len() - 1;
                if let Some(e) = self.lookup(d, name) {
                    return Ok(e);
                }
                if let Some(v) = self.private(name) {
                    return Ok(Expr::Global(v, self.pos_index()));
                }
                if let Some(msg) = interop_error(name) {
                    return Err(msg);
                }
                if name.contains('/') && !name.starts_with('/') && name.len() > 1 {
                    let canon = canonical_name(name);
                    if canon.contains('/')
                        && !canon.starts_with("clojure.")
                        && find_var(canon).is_none()
                    {
                        return Ok(Expr::Global(resolve_var(canon), self.pos_index()));
                    }
                }
                Ok(Expr::Global(resolve_var(name), self.pos_index()))
            }
            Value::List(lst) if !lst.as_slice().is_empty() => {
                let saved = self.cur;
                if lst.start == 0
                    && let Some(p) = self.src.get(&(Rc::as_ptr(&lst.items) as usize))
                {
                    self.cur = *p;
                }
                let r = self.compile_list(lst.as_slice());
                if r.is_err() && self.err_pos.is_none() {
                    self.err_pos = Some(self.here());
                }
                self.cur = saved;
                r
            }
            Value::Vec(v) => {
                if v.iter().all(is_const) {
                    return Ok(Expr::Const(form.clone()));
                }
                Ok(Expr::VecLit(
                    v.iter().map(|x| self.compile(x)).collect::<CR<_>>()?,
                ))
            }
            Value::Map(m) => {
                if m.iter().all(|(k, v)| is_const(k) && is_const(v)) {
                    return Ok(Expr::Const(form.clone()));
                }
                let mut kvs = Vec::new();
                for (k, v) in m.iter() {
                    kvs.push((self.compile(k)?, self.compile(v)?));
                }
                Ok(Expr::MapLit(kvs))
            }
            Value::Set(st) => Ok(Expr::SetLit(
                st.iter().map(|x| self.compile(x)).collect::<CR<_>>()?,
            )),
            other => Ok(Expr::Const(other.clone())),
        }
    }

    fn body(&mut self, forms: &[Value]) -> CR<Expr> {
        match forms.len() {
            0 => Ok(Expr::Const(Value::Nil)),
            1 => self.compile(&forms[0]),
            _ => Ok(Expr::Do(
                forms.iter().map(|f| self.compile(f)).collect::<CR<_>>()?,
            )),
        }
    }

    fn compile_list(&mut self, f: &[Value]) -> CR<Expr> {
        let head = &f[0];
        if let Value::Sym(h) = head
            && !self.is_local(h)
        {
            let h = canonical_name(h);
            // Malformed special forms are errors, never an index panic.
            let least = match h {
                "def" | "var" | "throw" | "let*" | "loop*" | "fn*" | "defmacro" => 2,
                "defonce" => 3,
                _ => 0,
            };
            if f.len() < least {
                return Err(format!("too few args to {h}, had: {}", f.len() - 1));
            }
            match h {
                "quote" => return Ok(Expr::Const(f.get(1).cloned().unwrap_or(Value::Nil))),
                "if" => {
                    // Glojure's message; also keeps `(if)` and `(if x)` from
                    // indexing past the form.
                    if !(3..=4).contains(&f.len()) {
                        return Err(format!("wrong number of args to if, had: {}", f.len() - 1));
                    }
                    let c = self.compile(&f[1])?;
                    let t = self.compile(&f[2])?;
                    let e = match f.get(3) {
                        Some(x) => self.compile(x)?,
                        None => Expr::Const(Value::Nil),
                    };
                    return Ok(Expr::If(Box::new(c), Box::new(t), Box::new(e)));
                }
                "do" => return self.body(&f[1..]),
                "let*" => return self.compile_let(f, false),
                "loop*" => return self.compile_let(f, true),
                "fn*" => return self.compile_fn(f),
                "recur" => {
                    let Some(Some(slots)) = self.recur_target.last().cloned() else {
                        return Err("recur outside loop or fn".into());
                    };
                    let args = f[1..]
                        .iter()
                        .map(|x| self.compile(x))
                        .collect::<CR<Vec<_>>>()?;
                    if args.len() != slots.len() {
                        return Err(format!(
                            "recur expects {} args, got {}",
                            slots.len(),
                            args.len()
                        ));
                    }
                    return Ok(Expr::Recur(slots, args));
                }
                "def" => {
                    let name = f[1].as_sym().ok_or("def needs a symbol")?;
                    let v = self.private(name).unwrap_or_else(|| var(name));
                    // Bind now so later forms in the same file see a var.
                    let x = match f.len() {
                        2 => Expr::Const(Value::Nil),
                        3 => self.compile(&f[2])?,
                        _ => self.compile(&f[3])?, // docstring
                    };
                    return Ok(Expr::Def(v, Box::new(x)));
                }
                "defonce" => {
                    let name = f[1].as_sym().ok_or("defonce needs a symbol")?;
                    let v = self.private(name).unwrap_or_else(|| var(name));
                    let x = self.compile(&f[2])?;
                    return Ok(Expr::DefOnce(v, Box::new(x)));
                }
                "throw" => return Ok(Expr::Throw(Box::new(self.compile(&f[1])?))),
                "try" => return self.compile_try(f),
                "var" => {
                    let name = f[1].as_sym().ok_or("var needs a symbol")?;
                    return Ok(Expr::Const(Value::Var(self.private(name).unwrap_or_else(|| resolve_var(name)))));
                }
                "defmacro" => {
                    let name = f[1].as_sym().ok_or("defmacro needs a symbol")?.to_string();
                    let mut fnf = vec![s("fn"), s(&name)];
                    fnf.extend_from_slice(&f[2..]);
                    let e = self.compile(&l(fnf))?;
                    let v = var(&name);
                    let val = crate::vm::eval_top(&e, self.scopes[0].nslots as usize)
                        .map_err(|_| "defmacro failed".to_string())?;
                    *v.value.borrow_mut() = val;
                    v.bound.set(true);
                    v.is_macro.set(true);
                    return Ok(Expr::Const(Value::Nil));
                }
                _ => {}
            }
            let raw_head = head.as_sym().unwrap_or(h);
            if let Some(var) = self.private(raw_head) {
                let args = f[1..].iter().map(|x| self.compile(x)).collect::<CR<Vec<_>>>()?;
                return Ok(Expr::CallGlobal(var, args, self.call_pos()));
            }
            // A built-in macro, unless the game defined its own `h`.
            let shadowed = in_main(raw_head);
            if let Some(expanded) = if shadowed {
                None
            } else {
                crate::macros::expand(h, f)?
            } {
                return self.compile(&expanded);
            }
            // A macro the game (or prelude) defined.
            if let Some(v) = find_var(raw_head)
                && v.is_macro.get()
            {
                let m = v.value.borrow().clone();
                let out =
                    call(&m, &f[1..]).map_err(|e| format!("macro {h} failed: {}", flow_msg(&e)))?;
                return self.compile(&out);
            }
            if let Some(msg) = interop_error(raw_head) {
                return Err(msg);
            }
            let args = f[1..]
                .iter()
                .map(|x| self.compile(x))
                .collect::<CR<Vec<_>>>()?;
            let var = resolve_var(raw_head);
            if args.len() == 2
                && let Some(op) = prim_of(&var)
            {
                return Ok(Expr::Prim(op, var, args, self.call_pos()));
            }
            if map_of(&var, &args) {
                return Ok(Expr::MapOf(var, args, self.call_pos()));
            }
            return Ok(Expr::CallGlobal(var, args, self.call_pos()));
        }
        let fe = self.compile(head)?;
        let args = f[1..]
            .iter()
            .map(|x| self.compile(x))
            .collect::<CR<Vec<_>>>()?;
        Ok(Expr::Call(Box::new(fe), args, self.call_pos()))
    }

    /// `pos_index` for a call, noting the locals in scope there for the
    /// debugger (`Env::pos_locals`).
    fn call_pos(&self) -> u32 {
        let i = self.pos_index();
        if i > 0 {
            let locals = &self.scopes.last().unwrap().locals;
            let mut last = self.last_locals.borrow_mut();
            let shared = match &*last {
                Some(old) if **old == **locals => old.clone(),
                _ => {
                    let new: PosLocals = locals.iter().cloned().collect();
                    *last = Some(new.clone());
                    new
                }
            };
            let e = env();
            e.pos_locals.borrow_mut().insert(i, shared);
            if let Some(load) = e.call_lines_load.borrow_mut().as_mut()
                && let Some(p) = e.positions.borrow().get(i as usize).filter(|p| p.line > 0)
            {
                load.entry(p.file).or_default().insert(p.line);
            }
        }
        i
    }

    /// (let* [a 1 b 2] body) with plain symbols (destructuring is expanded
    /// before, in macros.rs).
    fn compile_let(&mut self, f: &[Value], is_loop: bool) -> CR<Expr> {
        let bs = items(&f[1]).ok_or("let needs a binding vector")?;
        let mark = self.scope().locals.len();
        let mut out = Vec::new();
        if bs.len() % 2 != 0 {
            return Err("let needs an even number of forms in its binding vector".into());
        }
        for p in bs.chunks(2) {
            let name = p[0].as_sym().ok_or("let* binds symbols")?.to_string();
            let x = self.compile(&p[1])?;
            let slot = self.new_slot(&name);
            out.push((slot, x));
        }
        if is_loop {
            self.recur_target
                .push(Some(out.iter().map(|(s, _)| *s).collect()));
        }
        let body = self.body(&f[2..]);
        if is_loop {
            self.recur_target.pop();
        }
        self.scope().locals.truncate(mark);
        let body = body?;
        Ok(if is_loop {
            Expr::Loop(out, Box::new(body))
        } else {
            Expr::Let(out, Box::new(body))
        })
    }

    /// `(fn* name? ([params] body)+)` with plain symbol params and maybe `&`.
    fn compile_fn(&mut self, f: &[Value]) -> CR<Expr> {
        let (name, rest) = match &f[1] {
            Value::Sym(n) => (Some(n.to_string()), &f[2..]),
            _ => (None, &f[1..]),
        };
        // Where the fn is, in the function around it.
        let pos = self.pos_index();
        self.scopes.push(FnScope {
            locals: vec![],
            nslots: 0,
            captures: vec![],
        });
        self.fn_names
            .push(Rc::from(name.as_deref().unwrap_or("fn")));
        let mut arities = Vec::new();
        for a in rest {
            let parts = items(a).ok_or("fn* arity must be a list")?;
            let params = parts
                .first()
                .and_then(items)
                .ok_or("fn* params must be a vector")?;
            let mark = self.scope().locals.len();
            let base = self.scope().nslots;
            // Each arity gets its own frame layout starting at 0.
            self.scope().nslots = 0;
            let mut nfixed = 0;
            let mut is_rest = false;
            let mut slots = Vec::new();
            let mut i = 0;
            while i < params.len() {
                let p = params[i].as_sym().ok_or("fn* params are symbols")?;
                if p == "&" {
                    is_rest = true;
                    // `(fn [a &] ..)`: nothing after the `&`.
                    let r = params
                        .get(i + 1)
                        .and_then(|p| p.as_sym())
                        .ok_or("rest param is a symbol")?
                        .to_string();
                    slots.push(self.new_slot(&r));
                    break;
                }
                slots.push(self.new_slot(p));
                nfixed += 1;
                i += 1;
            }
            let self_slot = name.as_ref().map(|n| self.new_slot(n));
            self.recur_target.push(Some(slots));
            let body = self.body(&parts[1..]);
            self.recur_target.pop();
            let mut body = body?;
            let mut used = self_slot
                .filter(|&s| s < 128)
                .map_or(0u128, |s| 1u128 << s);
            mark_moves(&mut body, &mut used, 0);
            let nslots = self.scope().nslots as usize;
            self.scope().locals.truncate(mark);
            self.scope().nslots = base;
            arities.push(Arity {
                nfixed,
                rest: is_rest,
                nslots,
                self_slot,
                cost: CALL_COST + nesting(&body),
                body,
                code: std::cell::OnceCell::new(),
                debug_code: std::cell::OnceCell::new(),
            });
        }
        let sc = self.scopes.pop().unwrap();
        self.fn_names.pop();
        let proto = Rc::new(FnProto {
            name: Rc::from(name.as_deref().unwrap_or("fn")),
            arities,
            pos,
            capture_names: sc.captures.iter().map(|(n, _)| n.clone()).collect(),
        });
        Ok(Expr::MakeFn(
            proto,
            sc.captures.into_iter().map(|(_, c)| c).collect(),
        ))
    }

    fn compile_try(&mut self, f: &[Value]) -> CR<Expr> {
        let mut body = Vec::new();
        let mut catch = None;
        let mut finally = None;
        for x in &f[1..] {
            if let Value::List(lst) = x {
                let p = lst.as_slice();
                if p.first().is_some_and(|h| sym_eq(h, "catch")) {
                    if p.len() < 3 {
                        return Err("catch needs a class and a symbol".into());
                    }
                    let name = p[2].as_sym().ok_or("catch binds a symbol")?.to_string();
                    let mark = self.scope().locals.len();
                    let slot = self.new_slot(&name);
                    let h = self.body(&p[3..]);
                    self.scope().locals.truncate(mark);
                    catch = Some((slot, Box::new(h?)));
                    continue;
                }
                if p.first().is_some_and(|h| sym_eq(h, "finally")) {
                    finally = Some(Box::new(self.body(&p[1..])?));
                    continue;
                }
            }
            body.push(x.clone());
        }
        // recur can't cross try
        self.recur_target.push(None);
        let b = self.body(&body);
        self.recur_target.pop();
        Ok(Expr::Try(Box::new(b?), catch, finally))
    }
}

fn is_const(v: &Value) -> bool {
    match v {
        Value::Sym(_) => false,
        Value::List(l) => l.as_slice().is_empty(),
        Value::Vec(x) => x.iter().all(is_const),
        Value::Map(m) => m.iter().all(|(k, v)| is_const(k) && is_const(v)),
        Value::Set(_) => false,
        _ => true,
    }
}

pub fn flow_msg(e: &Flow) -> String {
    match e {
        Flow::Recur => "recur".into(),
        Flow::Throw(t) => crate::core::ex_message(&t.value),
    }
}

pub fn gensym_pub(base: &str) -> Value {
    gensym(base)
}

pub fn list_of(v: &Value) -> Option<&List> {
    match v {
        Value::List(l) => Some(l),
        _ => None,
    }
}

/// Replace the last read of a local variable (in evaluation order) with
/// `Expr::MoveLocal` so transient-capable operations (e.g. `assoc` inside
/// `reduce` or `loop`) see `Rc::strong_count == 1` and mutate in place.
fn mark_moves(e: &mut Expr, used_after: &mut u128, protected_up_to: u32) {
    match e {
        Expr::Const(_) | Expr::Up(_) | Expr::Global(_, _) | Expr::MoveLocal(_) => {}
        Expr::Local(i) => {
            let slot = *i;
            if slot < 128 {
                let bit = 1u128 << slot;
                if slot >= protected_up_to && (*used_after & bit) == 0 {
                    *e = Expr::MoveLocal(slot);
                }
                *used_after |= bit;
            }
        }
        Expr::If(c, t, f) => {
            let mut used_f = *used_after;
            mark_moves(f, &mut used_f, protected_up_to);
            mark_moves(t, used_after, protected_up_to);
            *used_after |= used_f;
            mark_moves(c, used_after, protected_up_to);
        }
        Expr::Do(es) | Expr::VecLit(es) | Expr::SetLit(es) => {
            for x in es.iter_mut().rev() {
                mark_moves(x, used_after, protected_up_to);
            }
        }
        Expr::MapLit(kvs) => {
            for (k, v) in kvs.iter_mut().rev() {
                mark_moves(v, used_after, protected_up_to);
                mark_moves(k, used_after, protected_up_to);
            }
        }
        Expr::Let(bs, body) => {
            mark_moves(body, used_after, protected_up_to);
            for (_, init) in bs.iter_mut().rev() {
                mark_moves(init, used_after, protected_up_to);
            }
        }
        Expr::Loop(bs, body) => {
            let loop_min = bs.iter().map(|(s, _)| *s).min().unwrap_or(u32::MAX);
            let inner_protected = protected_up_to.max(loop_min);
            mark_moves(body, used_after, inner_protected);
            for (_, init) in bs.iter_mut().rev() {
                mark_moves(init, used_after, protected_up_to);
            }
        }
        Expr::Recur(_, args)
        | Expr::CallGlobal(_, args, _)
        | Expr::Prim(_, _, args, _)
        | Expr::MapOf(_, args, _) => {
            for x in args.iter_mut().rev() {
                mark_moves(x, used_after, protected_up_to);
            }
        }
        Expr::Call(f, args, _) => {
            for x in args.iter_mut().rev() {
                mark_moves(x, used_after, protected_up_to);
            }
            mark_moves(f, used_after, protected_up_to);
        }
        Expr::MakeFn(_, caps) => {
            for c in caps {
                if let Capture::Local(i) = c
                    && *i < 128
                {
                    *used_after |= 1u128 << *i;
                }
            }
        }
        Expr::Def(_, x) | Expr::DefOnce(_, x) | Expr::Throw(x) => {
            mark_moves(x, used_after, protected_up_to);
        }
        Expr::Try(body, catch, finally) => {
            if let Some(fin) = finally {
                mark_moves(fin, used_after, protected_up_to);
            }
            if let Some((_, h)) = catch {
                let mut used_catch = *used_after;
                mark_moves(h, &mut used_catch, protected_up_to);
                *used_after |= used_catch;
            }
            mark_moves(body, used_after, protected_up_to);
        }
    }
}

/// If `sym` is a host interop form (`Class/member`, `.method`, `.-field`,
/// `Class.`, `new`, `import`) that is not a known var, return a compile error.
fn interop_error(sym: &str) -> Option<String> {
    if sym.starts_with('.') {
        return Some(format!("host interop ({sym}) is not supported"));
    }
    let canon = canonical_name(sym);
    if (canon == "new" || canon == "import") && find_var(canon).is_none() {
        return Some(format!("host interop ({sym}) is not supported"));
    }
    if sym.ends_with('.')
        && sym.len() > 1
        && sym
            .rsplit('.')
            .nth(1)
            .is_some_and(|c| c.chars().next().is_some_and(|ch| ch.is_ascii_uppercase()))
        && find_var(sym).is_none()
    {
        return Some(format!("host interop ({sym}) is not supported"));
    }
    if sym.contains('/')
        && !sym.starts_with('/')
        && sym.len() > 1
        && let Some((ns, _)) = canon.split_once('/')
        && (!canon.starts_with("clojure.") || ns.starts_with("clojure.lang."))
        && find_var(canon).is_none()
        && (ns
            .rsplit('.')
            .next()
            .is_some_and(|c| c.chars().next().is_some_and(|ch| ch.is_ascii_uppercase()))
            || ns.starts_with("java.")
            || ns.starts_with("javax.")
            || ns.starts_with("clojure.lang."))
    {
        return Some(format!("host interop ({sym}) is not supported"));
    }
    None
}
