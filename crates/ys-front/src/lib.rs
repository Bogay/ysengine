//! GAY Engine's YS front end: YS source to Clojure text.
//!
//! A Rust port of YAMLScript 0.3.7's compiler, the version libys ships
//! (`core/src/yamlscript/*.clj` and the Glojure `parser.clj`):
//!
//! ```text
//! source ─parse (yaml: go-yaml, ported)─▶ events ─documents─▶ one group per document
//!        ─compose─▶ node tree + mode ─resolve─▶ YS AST (ast::Node)
//!        ─build─▶ forms (form::V) ─transform (+ references)─▶ ─construct─▶ ─print─▶ Clojure text
//! ```
//!
//! [`read`] runs the stages up to the YS AST; [`compile`] and
//! [`compile_blocks`] run them all and return what upstream's
//! `yamlscript.compiler/compile` returns. `canon` prints the early stages in
//! one text form that `crates/ys-front/parity/parity.py` also gets from upstream
//! through libys, so the two can be compared; `--compile` compares the
//! Clojure text.

pub mod ast;
mod build;
pub mod canon;
mod compile;
pub mod compose;
mod construct;
pub mod events;
pub mod form;
mod re;
mod reader;
mod refs;
pub mod resolve;
mod transform;
pub mod yaml;

pub use ast::{Kind, Node};
pub use compile::{Block, MappedBlock, compile, compile_blocks, compile_blocks_mapped};
pub use compose::{CKind, CNode, Composed, Cond, Ctx, Mode, compose};
pub use events::{Event, EventKind, Style, documents, parse};
pub use resolve::resolve;

/// A place in the source: 0-based line and column (in characters, as
/// upstream counts them), and the byte offset from the start.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Mark {
    pub line: u32,
    pub column: u32,
    pub index: u32,
}

/// Where a node or event starts and ends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Span {
    pub start: Mark,
    pub end: Mark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// The YAML is not well formed.
    Yaml,
    Compose,
    Resolve,
    Build,
    Transform,
    Construct,
    Print,
}

/// A front-end error. `message` is upstream's message for the same input
/// (for YAML syntax errors, go-yaml's `LoadError` text); `mark` points at the node or
/// token, where known.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub stage: Stage,
    pub message: String,
    pub mark: Option<Mark>,
}

impl Error {
    pub(crate) fn yaml(message: String, mark: Option<Mark>) -> Error {
        Error { stage: Stage::Yaml, message, mark }
    }

    pub(crate) fn compose(message: String, span: Option<Span>) -> Error {
        Error { stage: Stage::Compose, message, mark: span.map(|s| s.start) }
    }

    pub(crate) fn resolve(message: String, span: Option<Span>) -> Error {
        Error { stage: Stage::Resolve, message, mark: span.map(|s| s.start) }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.mark {
            Some(m) => write!(f, "{} (line {}, column {})", self.message, m.line + 1, m.column + 1),
            None => write!(f, "{}", self.message),
        }
    }
}

impl std::error::Error for Error {}

/// One document of a YS stream, through every stage of this crate.
#[derive(Clone, Debug, PartialEq)]
pub struct Document {
    pub events: Vec<Event>,
    pub composed: Composed,
    pub ast: Node,
}

/// Read YS source into one AST per YAML document, stopping at the first
/// error as upstream's compiler does.
pub fn read(src: &str) -> Result<Vec<Document>, Error> {
    let groups = documents(parse(src)?);
    let mut ctx = Ctx::default();
    let n = groups.len();
    let mut docs = Vec::with_capacity(n);
    for (i, events) in groups.into_iter().enumerate() {
        ctx.first = i == 0;
        ctx.last = i + 1 >= n;
        let (composed, next) = compose(&events, ctx)?;
        ctx = next;
        let ast = resolve(composed.clone())?;
        docs.push(Document { events, composed, ast });
    }
    Ok(docs)
}
