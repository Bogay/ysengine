//! The YS AST: the composed tree with every node tagged by how YS reads it
//! (the output of `yamlscript.resolver/resolve`).
//!
//! Each `Kind` is one of upstream's node keys, so the builder, transformer
//! and constructor (the next front-end PR) can follow upstream case by case.

use crate::Span;
use crate::compose::Cond;

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub kind: Kind,
    /// `:&`
    pub anchor: Option<String>,
    /// `:!`: a function-call tag (`!reverse`, `!:foo`), or `+merge` on a
    /// mapping with a `<<` key.
    pub tag: Option<String>,
    /// `:|?` on the key of a `key:?` / `key:??` pair.
    pub cond: Option<Cond>,
    /// Data-mode mappings and sequences (`:yamlscript/data` metadata).
    pub data: bool,
    /// Source position. Scalars and aliases carry it wherever upstream keeps
    /// it; collections and definition keys carry it too where known.
    pub span: Option<Span>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    // Data and bare mode.
    /// `:map`: keys and values alternate.
    Map(Vec<Node>),
    /// `:seq`
    Seq(Vec<Node>),
    /// `:str`
    Str(String),
    /// `:int`, as written.
    Int(String),
    /// `:flt`, as written.
    Flt(String),
    /// `:bln`, as written.
    Bln(String),
    /// `:nil`, as written.
    Nil(String),
    /// `:key`: a `:keyword` scalar, or `:-<<` for a merge key.
    Key(String),
    /// `:Ali`: an alias or `*reference` in code or data mode.
    Alias(String),
    /// `:ali`: a YAML alias in bare mode.
    BareAlias(String),

    // Code mode.
    /// `:xmap`: each pair is a form.
    XMap(Vec<Node>),
    /// `:fmap`: every node is a form (`cond`, `case`, `condf`, `foo %:`).
    FMap(Vec<Node>),
    /// `:expr`: a YS expression scalar.
    Expr(String),
    /// `:xstr`: a string with interpolation.
    XStr(String),
    /// `:clj`: raw Clojure (`!clj`).
    Clj(String),
    /// `:def`: an assignment key, `foo =:`.
    Def(String),
    /// `:defn`: a `defn foo(...)` key.
    Defn(String),
    /// `{:defn [key val]}`: a whole mapping that is one defn.
    DefnPair(Box<Node>, Box<Node>),
    /// `:fn`: an `fn(...)` key.
    Fn(String),
    /// `:form`: a `foo(...) |` key, a whole form.
    Form(Box<Node>),
    /// `nil`: the missing value of a `"string":` pair in code mode.
    Nothing,
}

impl Node {
    pub fn new(kind: Kind, span: Option<Span>) -> Node {
        Node { kind, anchor: None, tag: None, cond: None, data: false, span }
    }

    pub fn expr(&self) -> Option<&str> {
        match &self.kind {
            Kind::Expr(s) => Some(s),
            _ => None,
        }
    }

    /// Upstream's key for this node kind.
    pub fn key_name(&self) -> &'static str {
        match &self.kind {
            Kind::Map(_) => "map",
            Kind::Seq(_) => "seq",
            Kind::Str(_) => "str",
            Kind::Int(_) => "int",
            Kind::Flt(_) => "flt",
            Kind::Bln(_) => "bln",
            Kind::Nil(_) => "nil",
            Kind::Key(_) => "key",
            Kind::Alias(_) => "Ali",
            Kind::BareAlias(_) => "ali",
            Kind::XMap(_) => "xmap",
            Kind::FMap(_) => "fmap",
            Kind::Expr(_) => "expr",
            Kind::XStr(_) => "xstr",
            Kind::Clj(_) => "clj",
            Kind::Def(_) => "def",
            Kind::Defn(_) | Kind::DefnPair(..) => "defn",
            Kind::Fn(_) => "fn",
            Kind::Form(_) => "form",
            Kind::Nothing => "nil",
        }
    }
}
