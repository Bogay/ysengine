//! The private functions of plugins: `defn-` in a plugin's file defines a
//! name only that plugin's own files see. The host says which lines of a
//! program belong to which plugin ([`crate::Runtime::load_owned`]); code no
//! plugin owns (the game, the prelude) keeps `defn-` as `defn`.
//!
//! A private name has a var of its own, outside main's table, so another
//! plugin or the game can define the same name and neither replaces the
//! other's. The compiler looks there first, while it compiles that plugin's
//! code. Lookups by name while the code runs (`resolve`, `call("name")`)
//! don't find it.

use crate::eval::{Env, env};
use crate::reader::Positions;
use crate::value::{Value, Var};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// Which plugin owns the lines of a program: (first line, plugin), by line,
/// each up to the next one's. An empty name: no plugin's.
pub type Owners = [(u32, String)];

/// A private name. It keeps its var over reloads, so closures the game
/// holds call the new code; `live` says whether the code last loaded still
/// makes it private.
struct Private {
    var: Rc<Var>,
    live: bool,
}

/// The private names of each plugin.
#[derive(Default)]
pub struct Privates(HashMap<Rc<str>, HashMap<Rc<str>, Private>>);

impl Privates {
    /// The var of `plugin`'s private `name`.
    pub fn get(&self, plugin: &str, name: &str) -> Option<Rc<Var>> {
        self.0.get(plugin)?.get(name).filter(|p| p.live).map(|p| p.var.clone())
    }

    /// The plugins with a private `name`, sorted.
    pub fn owners_of(&self, name: &str) -> Vec<&str> {
        let mut v: Vec<&str> = self.0.iter().filter(|(_, t)| t.get(name).is_some_and(|p| p.live)).map(|(o, _)| &**o).collect();
        v.sort_unstable();
        v
    }

    /// Every private var.
    pub fn vars(&self) -> impl Iterator<Item = &Rc<Var>> {
        self.0.values().flat_map(|t| t.values().map(|p| &p.var))
    }

    /// Forget which names are private, before the whole program loads again.
    pub fn retire(&mut self) {
        self.0.values_mut().flat_map(HashMap::values_mut).for_each(|p| p.live = false);
    }

    pub(crate) fn add(&mut self, plugin: &str, name: &Rc<str>) {
        let p = self.0.entry(Rc::from(plugin)).or_default().entry(name.clone()).or_insert_with(|| Private {
            var: Rc::new(Var { name: name.clone(), value: RefCell::new(Value::Nil), bound: Cell::new(false), is_macro: Cell::new(false) }),
            live: true,
        });
        p.live = true;
    }
}

/// The plugin that owns `line`.
fn owner_at(owners: &Owners, line: u32) -> Option<&str> {
    let i = owners.partition_point(|(from, _)| *from <= line);
    owners.get(i.checked_sub(1)?).map(|(_, o)| o.as_str()).filter(|o| !o.is_empty())
}

/// The plugin that owns a top-level form, by the line it starts on.
pub fn owner_of<'a>(owners: &'a Owners, positions: &Positions, form: &Value) -> Option<&'a str> {
    let Value::List(l) = form else { return None };
    owner_at(owners, positions.get(&(Rc::as_ptr(&l.items) as usize))?.1)
}

/// What a top-level form defines, with the head it does it with.
fn each_def(form: &Value, f: &mut impl FnMut(&str, &Rc<str>)) {
    let Value::List(l) = form else { return };
    let [Value::Sym(head), rest @ ..] = l.as_slice() else { return };
    match (&**head, rest) {
        ("do" | "+++", _) => rest.iter().for_each(|x| each_def(x, f)),
        ("def" | "defonce" | "defn" | "defn-" | "defmacro", [Value::Sym(name), ..]) => f(head, name),
        _ => {}
    }
}

/// Before a program loads: note every `defn-` of a plugin, so code above it
/// (and in the plugin's earlier files) already means it. A name the plugin
/// defines publicly too stays public. Gives the names the program defines
/// only privately: a `declare` the front end put at the top for one of them
/// would make a public name.
pub fn note(owners: &Owners, positions: &Positions, forms: &[Value]) -> Vec<Rc<str>> {
    if owners.is_empty() {
        return Vec::new();
    }
    let mut private: Vec<(&str, Rc<str>)> = Vec::new();
    let mut public: HashMap<Rc<str>, Vec<Option<&str>>> = HashMap::new();
    for form in forms {
        let owner = owner_of(owners, positions, form);
        each_def(form, &mut |head, name| match owner {
            Some(o) if head == "defn-" => private.push((o, name.clone())),
            _ => public.entry(name.clone()).or_default().push(owner),
        });
    }
    private.retain(|(o, n)| public.get(n).is_none_or(|by| !by.contains(&Some(*o))));
    let e = env();
    let mut table = e.privates.borrow_mut();
    private.iter().for_each(|(o, n)| table.add(o, n));
    private.into_iter().map(|(_, n)| n).filter(|n| !public.contains_key(n)).collect()
}

/// `form` without `names`, when it is a `declare`: None when nothing is left.
pub fn undeclare(form: &Value, names: &[Rc<str>]) -> Option<Value> {
    if let Value::List(l) = form
        && let [Value::Sym(head), rest @ ..] = l.as_slice()
        && &**head == "declare"
        && !names.is_empty()
    {
        let left: Vec<Value> = rest.iter().filter(|x| !matches!(x, Value::Sym(n) if names.contains(n))).cloned().collect();
        if left.len() < rest.len() {
            return (!left.is_empty()).then(|| Value::list([vec![Value::sym("declare")], left].concat()));
        }
    }
    Some(form.clone())
}

/// What an unknown name's error adds when it is a plugin's private one.
pub fn hint(e: &Env, name: &str) -> String {
    match e.privates.borrow().owners_of(name).as_slice() {
        [] => String::new(),
        [o] => format!(" ({name} is private to plugin {o}, which defines it with defn-)"),
        os => format!(" ({name} is private to plugins {}, which define it with defn-)", os.join(" and ")),
    }
}
