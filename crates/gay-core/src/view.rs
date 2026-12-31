//! A game's view as the engine keeps it: the draw commands as the YS runtime
//! made them: ysc's own value, read in place by the renderer through
//! [`Node`], with no JSON in between (ysc perf F1). Wherever a view comes as
//! JSON (a hosted game), it is JSON.

use crate::node::Node;
use serde_json::Value;
use std::any::Any;
use std::borrow::Cow;
use std::rc::Rc;
use gay_ys_host::gay_ys::Vector;
use gay_ys_host::gay_ys::value::{print, to_json as ysc_to_json, Value as YscValue};

/// The commands of a view.
#[derive(Clone, Debug)]
pub enum View {
    Json(Vec<Value>),
    /// A ysc value: a list of commands, or one command (as `view` may return).
    Ysc(YscValue),
}

impl Default for View {
    fn default() -> Self {
        View::Json(Vec::new())
    }
}

impl From<Vec<Value>> for View {
    fn from(v: Vec<Value>) -> View {
        View::Json(v)
    }
}

impl PartialEq for View {
    fn eq(&self, other: &View) -> bool {
        self.to_json() == other.to_json()
    }
}

impl View {
    /// The commands, as `ViewNode`s, in order.
    pub fn nodes(&self) -> ViewNodes<'_> {
        match self {
            View::Json(v) => ViewNodes::Json(v.iter()),
            View::Ysc(v) => match YscNode(v).items() {
                Some(it) => ViewNodes::Ysc(it),
                // As JSON: null is no commands, anything else is one.
                None if YscNode(v).is_null() => ViewNodes::Json([].iter()),
                None => ViewNodes::One(Some(YscNode(v))),
            },
        }
    }

    /// The commands as JSON (for the few places that keep or send them).
    pub fn to_json(&self) -> Vec<Value> {
        match self {
            View::Json(v) => v.clone(),
            View::Ysc(_) => self.nodes().map(Node::to_json).collect(),
        }
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.nodes().count()
    }
}

/// What [`View::nodes`] iterates.
#[derive(Clone)]
pub enum ViewNodes<'a> {
    Json(std::slice::Iter<'a, Value>),
    Ysc(YscItems<'a>),
    One(Option<YscNode<'a>>),
}

impl<'a> Iterator for ViewNodes<'a> {
    type Item = ViewNode<'a>;
    fn next(&mut self) -> Option<ViewNode<'a>> {
        match self {
            ViewNodes::Json(it) => it.next().map(ViewNode::Json),
            ViewNodes::Ysc(it) => it.next().map(ViewNode::Ysc),
            ViewNodes::One(n) => n.take().map(ViewNode::Ysc),
        }
    }
}

/// One value of a [`View`], JSON or ysc.
#[derive(Clone, Copy, Debug)]
pub enum ViewNode<'a> {
    Json(&'a Value),
    Ysc(YscNode<'a>),
}

/// The entries of a [`ViewNode`].
pub enum Either<A, B> {
    A(A),
    B(B),
}

impl<T, A: Iterator<Item = T>, B: Iterator<Item = T>> Iterator for Either<A, B> {
    type Item = T;
    fn next(&mut self) -> Option<T> {
        match self {
            Either::A(a) => a.next(),
            Either::B(b) => b.next(),
        }
    }
}

type JsonEntries<'a> =
    std::iter::Map<<&'a Value as Node<'a>>::Entries, fn((Cow<'a, str>, &'a Value)) -> (Cow<'a, str>, ViewNode<'a>)>;
type YscViewEntries<'a> =
    std::iter::Map<YscEntries<'a>, fn((Cow<'a, str>, YscNode<'a>)) -> (Cow<'a, str>, ViewNode<'a>)>;

impl<'a> Node<'a> for ViewNode<'a> {
    type Items = ViewNodes<'a>;
    type Entries = Either<JsonEntries<'a>, YscViewEntries<'a>>;

    fn get(self, k: &str) -> Option<Self> {
        match self {
            ViewNode::Json(v) => v.get(k).map(ViewNode::Json),
            ViewNode::Ysc(v) => v.get(k).map(ViewNode::Ysc),
        }
    }
    fn as_str(self) -> Option<&'a str> {
        match self {
            ViewNode::Json(v) => Node::as_str(v),
            ViewNode::Ysc(v) => v.as_str(),
        }
    }
    fn as_f64(self) -> Option<f64> {
        match self {
            ViewNode::Json(v) => Node::as_f64(v),
            ViewNode::Ysc(v) => v.as_f64(),
        }
    }
    fn as_u64(self) -> Option<u64> {
        match self {
            ViewNode::Json(v) => Node::as_u64(v),
            ViewNode::Ysc(v) => v.as_u64(),
        }
    }
    fn as_bool(self) -> Option<bool> {
        match self {
            ViewNode::Json(v) => Node::as_bool(v),
            ViewNode::Ysc(v) => v.as_bool(),
        }
    }
    fn is_null(self) -> bool {
        match self {
            ViewNode::Json(v) => Node::is_null(v),
            ViewNode::Ysc(v) => v.is_null(),
        }
    }
    fn items(self) -> Option<Self::Items> {
        match self {
            ViewNode::Json(v) => Node::items(v).map(ViewNodes::Json),
            ViewNode::Ysc(v) => v.items().map(ViewNodes::Ysc),
        }
    }
    fn len(self) -> Option<usize> {
        match self {
            ViewNode::Json(v) => Node::len(v),
            ViewNode::Ysc(v) => v.len(),
        }
    }
    fn entries(self) -> Option<Self::Entries> {
        match self {
            ViewNode::Json(v) => {
                Node::entries(v).map(|it| Either::A(it.map((|(k, v)| (k, ViewNode::Json(v))) as fn(_) -> _)))
            }
            ViewNode::Ysc(v) => v.entries().map(|it| Either::B(it.map((|(k, v)| (k, ViewNode::Ysc(v))) as fn(_) -> _))),
        }
    }
    fn to_json(self) -> Value {
        match self {
            ViewNode::Json(v) => v.clone(),
            ViewNode::Ysc(v) => v.to_json(),
        }
    }
    fn at(self, i: usize) -> Option<Self> {
        match self {
            ViewNode::Json(v) => Node::at(v, i).map(ViewNode::Json),
            ViewNode::Ysc(v) => v.at(i).map(ViewNode::Ysc),
        }
    }
    fn address(self) -> Option<usize> {
        match self {
            ViewNode::Json(_) => None,
            ViewNode::Ysc(v) => v.address(),
        }
    }
    fn hold(self) -> Option<Rc<dyn Any>> {
        match self {
            ViewNode::Json(_) => None,
            ViewNode::Ysc(v) => v.hold(),
        }
    }
}

/// A ysc value read as the JSON `gay_ys::value::to_json` would make of it:
/// strings, keywords and symbols are strings; vectors, lists and sets are
/// lists; non-finite floats, functions, atoms and unrealized seqs are null.
#[derive(Clone, Copy, Debug)]
pub struct YscNode<'a>(pub &'a YscValue);

/// A map key as a JSON object key.
fn key_str(k: &YscValue) -> Cow<'_, str> {
    match k {
        YscValue::Str(s) | YscValue::Kw(s) | YscValue::Sym(s) => Cow::Borrowed(s),
        other => {
            let mut s = String::new();
            print(other, false, &mut s);
            Cow::Owned(s)
        }
    }
}

#[derive(Clone)]
pub enum YscItems<'a> {
    /// A big vector (a small one is a slice) and the index of its next item.
    Vec(&'a Vector, usize),
    Slice(std::slice::Iter<'a, YscValue>),
    Set(gay_ys_host::gay_ys::value::SetIter<'a>),
}

impl<'a> Iterator for YscItems<'a> {
    type Item = YscNode<'a>;
    fn next(&mut self) -> Option<YscNode<'a>> {
        match self {
            YscItems::Vec(v, i) => {
                *i += 1;
                v.get(*i - 1)
            }
            YscItems::Slice(it) => it.next(),
            YscItems::Set(it) => it.next(),
        }
        .map(YscNode)
    }
}

pub type YscEntries<'a> = std::iter::Map<
    gay_ys_host::gay_ys::map::Iter<'a>,
    fn((&'a YscValue, &'a YscValue)) -> (Cow<'a, str>, YscNode<'a>),
>;

impl<'a> Node<'a> for YscNode<'a> {
    type Items = YscItems<'a>;
    type Entries = YscEntries<'a>;

    fn get(self, k: &str) -> Option<Self> {
        let YscValue::Map(m) = self.0 else { return None };
        // Commands are small maps: a scan by name beats building a key. The
        // renderer asks for many keys a command doesn't have, so one scan
        // also says whether a second is worth it: other keys (numbers, say)
        // are printed as JSON keys.
        let mut others = false;
        let hit = m.iter().find(|(key, _)| match key {
            YscValue::Str(s) | YscValue::Kw(s) | YscValue::Sym(s) => &**s == k,
            _ => {
                others = true;
                false
            }
        });
        let hit = match hit {
            None if others => m
                .iter()
                .find(|(key, _)| !matches!(key, YscValue::Str(_) | YscValue::Kw(_) | YscValue::Sym(_)) && key_str(key) == k),
            hit => hit,
        };
        hit
        .map(|(_, v)| YscNode(v))
    }
    fn as_str(self) -> Option<&'a str> {
        match self.0 {
            YscValue::Str(s) | YscValue::Kw(s) | YscValue::Sym(s) => Some(s),
            _ => None,
        }
    }
    fn as_f64(self) -> Option<f64> {
        match *self.0 {
            YscValue::Int(i) => Some(i as f64),
            YscValue::Float(f) if f.is_finite() => Some(f),
            _ => None,
        }
    }
    fn as_u64(self) -> Option<u64> {
        match *self.0 {
            YscValue::Int(i) => u64::try_from(i).ok(),
            _ => None,
        }
    }
    fn as_bool(self) -> Option<bool> {
        match *self.0 {
            YscValue::Bool(b) => Some(b),
            _ => None,
        }
    }
    fn is_null(self) -> bool {
        match self.0 {
            YscValue::Nil => true,
            YscValue::Float(f) => !f.is_finite(),
            YscValue::Bool(_)
            | YscValue::Int(_)
            | YscValue::Str(_)
            | YscValue::Kw(_)
            | YscValue::Sym(_)
            | YscValue::Vec(_)
            | YscValue::List(_)
            | YscValue::Set(_)
            | YscValue::Map(_) => false,
            _ => true,
        }
    }
    fn items(self) -> Option<YscItems<'a>> {
        match self.0 {
            YscValue::Vec(Vector::Small(v)) => Some(YscItems::Slice(v.iter())),
            YscValue::Vec(v) => Some(YscItems::Vec(v, 0)),
            YscValue::List(l) => Some(YscItems::Slice(l.as_slice().iter())),
            YscValue::Set(s) => Some(YscItems::Set(s.iter())),
            _ => None,
        }
    }
    fn len(self) -> Option<usize> {
        match self.0 {
            YscValue::Vec(v) => Some(v.len()),
            YscValue::List(l) => Some(l.as_slice().len()),
            YscValue::Set(s) => Some(s.len()),
            _ => None,
        }
    }
    fn entries(self) -> Option<YscEntries<'a>> {
        match self.0 {
            YscValue::Map(m) => Some(m.iter().map((|(k, v)| (key_str(k), YscNode(v))) as fn(_) -> _)),
            _ => None,
        }
    }
    fn to_json(self) -> Value {
        ysc_to_json(self.0)
    }
    fn at(self, i: usize) -> Option<Self> {
        match self.0 {
            YscValue::Vec(v) => v.get(i),
            YscValue::List(l) => l.as_slice().get(i),
            YscValue::Set(s) => s.get_index(i),
            _ => None,
        }
        .map(YscNode)
    }
    fn address(self) -> Option<usize> {
        match self.0 {
            YscValue::Vec(Vector::Small(v)) => Some(Rc::as_ptr(v) as usize),
            YscValue::Vec(Vector::Big(v)) => Some(Rc::as_ptr(v) as usize),
            _ => None,
        }
    }
    fn hold(self) -> Option<Rc<dyn Any>> {
        match self.0 {
            YscValue::Vec(Vector::Small(v)) => Some(v.clone()),
            YscValue::Vec(Vector::Big(v)) => Some(v.clone()),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Every Node method on `y` answers as on its JSON.
    pub fn same<'a, N: Node<'a> + std::fmt::Debug>(y: N, j: &'a Value) {
        assert_eq!(y.to_json(), *j);
        assert_eq!(y.as_str(), Node::as_str(j), "{j}");
        assert_eq!(y.as_f64(), Node::as_f64(j), "{j}");
        assert_eq!(y.as_u64(), Node::as_u64(j), "{j}");
        assert_eq!(y.as_bool(), Node::as_bool(j), "{j}");
        assert_eq!(y.is_null(), Node::is_null(j), "{j}");
        assert_eq!(y.len(), Node::len(j), "{j}");
        assert_eq!(y.is_map(), j.is_object(), "{j}");
        if let Some(n) = y.numbers() {
            let want: Vec<f32> = Node::items(j).unwrap().map(|x| Node::as_f64(x).unwrap() as f32).collect();
            assert_eq!(n, want, "{j}");
        }
        if let (Some(a), Some(b)) = (y.items(), Node::items(j)) {
            let (a, b): (Vec<_>, Vec<_>) = (a.collect(), b.collect());
            assert_eq!(a.len(), b.len());
            for (i, (x, z)) in a.into_iter().zip(b).enumerate() {
                same(x, z);
                same(y.at(i).unwrap(), Node::at(j, i).unwrap());
            }
        }
        if let Some(m) = j.as_object() {
            for (k, v) in m {
                same(y.get(k).unwrap(), v);
            }
            assert!(y.get("no such key").is_none());
            let mut keys: Vec<String> = y.entries().unwrap().map(|(k, _)| k.into_owned()).collect();
            let mut want: Vec<String> = m.keys().cloned().collect();
            keys.sort();
            want.sort();
            assert_eq!(keys, want);
        }
    }

    #[test]
    fn ysc_nodes_read_as_their_json() {
        let ys = crate::ysc_backend::Ysc::new();
        let src = "!ys-0\n=>: !clj |\n  [{\"rect\" [1 2.5 3 4] \"color\" :red \"fill\" false} \
                   {:text \"héllo ✓\" :size 2 'x -1} (list 1 2 nil) #{7} -5 \
                   {\"a\" 1 \"b\" 2 \"c\" 3 \"d\" 4 \"e\" 5 \"f\" 6 \"g\" 7 \"h\" 8 \"i\" 9 \"j\" 10} \
                   {1 \"one\"} (atom 1) [] {}]\n";
        let v = ys.eval_value(src).unwrap();
        let j = ysc_to_json(&v);
        same(YscNode(&v), &j);
        // The browser's packed view (crates/gay-render/src/packed.rs) reads the same.
        let mut bytes = Vec::new();
        gay_ys_host::pack::pack(&v, &mut bytes);
        same(crate::packed::Packed::new(&bytes), &j);
        let cmds: Vec<Value> = crate::packed::commands(&bytes).map(Node::to_json).collect();
        assert_eq!(cmds, *j.as_array().unwrap());
        let view = View::Ysc(v.clone());
        assert_eq!(view.to_json(), j.as_array().unwrap().clone());
        assert_eq!(view.len(), 10);
        for v in [YscValue::Float(f64::NAN), YscValue::Float(f64::INFINITY), YscValue::Float(1.5), YscValue::Nil, YscValue::str("x")] {
            same(YscNode(&v), &ysc_to_json(&v));
            let mut bytes = Vec::new();
            gay_ys_host::pack::pack(&v, &mut bytes);
            same(crate::packed::Packed::new(&bytes), &ysc_to_json(&v));
            let cmds: Vec<Value> = crate::packed::commands(&bytes).map(Node::to_json).collect();
            assert_eq!(cmds, View::Ysc(v.clone()).to_json());
        }
        // web/packed.test.mjs unpacks the same bytes in JS
        // (GAY_ENGINE_WRITE_TESTDATA=1 rewrites them).
        let dir = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../gay/src/testdata/packed"));
        if std::env::var_os("GAY_ENGINE_WRITE_TESTDATA").is_some() {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join("view.bin"), &bytes).unwrap();
            std::fs::write(dir.join("view.json"), serde_json::to_string_pretty(&j).unwrap() + "\n").unwrap();
        }
        assert_eq!(std::fs::read(dir.join("view.bin")).unwrap(), bytes);
        let want: Value = serde_json::from_slice(&std::fs::read(dir.join("view.json")).unwrap()).unwrap();
        assert_eq!(want, j);
        // Cut short, it reads as null rather than panicking.
        let mut bytes = Vec::new();
        gay_ys_host::pack::pack(&v, &mut bytes);
        for n in 0..bytes.len() {
            let _ = crate::packed::Packed::new(&bytes[..n]).to_json();
        }
        assert_eq!(View::Ysc(YscValue::Nil).len(), 0);
        assert_eq!(View::Ysc(YscValue::Int(1)).to_json(), vec![json!(1)]);
    }

    #[test]
    fn a_packed_list_of_numbers_is_read_in_one_go() {
        let ys = crate::ysc_backend::Ysc::new();
        let packed = |src: &str| {
            let v = ys.eval_value(&format!("!ys-0\n=>: !clj |\n  {src}\n")).unwrap();
            let mut bytes = Vec::new();
            gay_ys_host::pack::pack(&v, &mut bytes);
            same(crate::packed::Packed::new(&bytes), &ysc_to_json(&v));
            crate::packed::Packed::new(&bytes).numbers()
        };
        assert_eq!(packed("[1 -2.5 3]"), Some(vec![1.0, -2.5, 3.0]));
        assert_eq!(packed("[]"), Some(vec![]));
        // The last two are as long as three numbers.
        for other in ["[1 nil 3]", "{:a 1}", "7", "[1 [2]]", "[1 \"four\" 2]", "[1 2 \"four\"]"] {
            assert_eq!(packed(other), None, "{other}");
        }
    }

    #[test]
    fn packed_group_keeps_its_alpha() {
        let ys = crate::ysc_backend::Ysc::new();
        let v = ys.eval_value("!ys-0\n=>: !clj |\n  [{\"group\" [{\"rect\" [0 0 4 4]}] \"alpha\" 0.5}]\n").unwrap();
        let mut bytes = Vec::new();
        gay_ys_host::pack::pack(&v, &mut bytes);
        let cmd = crate::packed::commands(&bytes).next().unwrap();
        assert_eq!(cmd.get("alpha").and_then(Node::as_f64), Some(0.5));
        assert_eq!(crate::draw::group_alpha(cmd), Ok(0.5));
    }
}
