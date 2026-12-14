// Ported from YAMLScript 0.3.7, Copyright (c) 2022-2026 Ingy döt Net and
// contributors, MIT License. See NOTICE in this crate.

//! `yamlscript.compiler/compile`: every stage, one document at a time.

use crate::events::{EventKind, Style};
use crate::form::print_node_mapped;
use crate::{Ctx, Error, Span, Stage, build, compose, construct, documents, parse, refs, resolve, transform};

/// The Clojure code of one YAML document, and the 0-based source line its
/// first event starts on (upstream's observer `:source-line`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub code: String,
    pub line: u32,
}

/// A compiled block along with `(clj_byte_offset, Span)` entries for emitted forms.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MappedBlock {
    pub code: String,
    pub line: u32,
    pub spans: Vec<(u32, Span)>,
}

fn later(stage: Stage, message: String) -> Error {
    Error { stage, message, mark: None }
}

/// Compile YS source to Clojure text with byte-offset source spans, one block per YAML document.
/// A source the engine compiled when it was built ([`crate::precompiled`])
/// comes back without compiling.
pub fn compile_blocks_mapped(src: &str) -> Result<Vec<MappedBlock>, Error> {
    if let Some(blocks) = crate::precompiled::lookup(src) {
        return Ok(blocks);
    }
    compile_uncached(src)
}

/// [`compile_blocks_mapped`] without looking in [`crate::precompiled`].
pub(crate) fn compile_uncached(src: &str) -> Result<Vec<MappedBlock>, Error> {
    let groups = documents(parse(src)?);
    let n = groups.len();
    let mut ctx = Ctx::default();
    let mut st = refs::State::default();
    let mut codes: Vec<String> = Vec::with_capacity(n);
    let mut blocks = Vec::with_capacity(n);
    for (i, events) in groups.iter().enumerate() {
        ctx.first = i == 0;
        ctx.last = i + 1 >= n;
        let (composed, next) = compose(events, ctx)?;
        ctx = next;
        st.document = refs::document_position(&codes);
        st.size_known = refs::known_stream_size(&codes).is_some();
        st.used = used_anchor_names(groups[i..].iter().flatten().map(|e| &e.kind));
        st.result = false;
        let ast = resolve(composed)?;
        let built = build::build(&ast).map_err(|e| Error { stage: Stage::Build, message: e.message, mark: e.mark })?;
        let transformed = transform::transform(built, &mut st).map_err(|e| later(Stage::Transform, e))?;
        let forms = construct::construct(&transformed).map_err(|e| later(Stage::Construct, e))?;
        let mut code = String::new();
        let mut spans = Vec::new();
        for f in &forms {
            let (s, fspans) =
                print_node_mapped(f).map_err(|e| Error { stage: Stage::Print, message: e.message, mark: e.mark })?;
            let base = code.len() as u32;
            for (off, sp) in fspans {
                spans.push((base + off, sp));
            }
            code.push_str(&s);
        }
        let line = events.first().map_or(0, |e| e.span.start.line);
        codes.push(code.clone());
        blocks.push(MappedBlock { code, line, spans });
    }
    Ok(blocks)
}

/// Compile YS source to Clojure text, one block per YAML document. Joined,
/// the blocks are exactly what upstream's `compile` returns.
pub fn compile_blocks(src: &str) -> Result<Vec<Block>, Error> {
    Ok(compile_blocks_mapped(src)?.into_iter().map(|b| Block { code: b.code, line: b.line }).collect())
}

/// Compile YS source to Clojure text, as upstream's `compile` does.
pub fn compile(src: &str) -> Result<String, Error> {
    Ok(compile_blocks(src)?.into_iter().map(|b| b.code).collect())
}

fn used_anchor_names<'a>(events: impl Iterator<Item = &'a EventKind>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |s: &str| {
        if !out.iter().any(|x| x == s) {
            out.push(s.to_string());
        }
    };
    for e in events {
        let text = match e {
            EventKind::Alias { name } => {
                add(name);
                format!("*{name}")
            }
            EventKind::Scalar { style: Style::Plain, value, .. } => value.clone(),
            _ => continue,
        };
        for c in refs::ANCHOR.captures_iter(&text) {
            add(&c[1]);
        }
    }
    out
}
