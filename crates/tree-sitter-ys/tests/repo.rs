//! The grammar on every `.ys` file of the repo, checked against the engine's own YS front end
//! (gay-ys-front): the same entries start at the same places and are read in the same mode.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use gay_ys_front::{CKind, CNode, Kind, Mark, Node};

type Place = (usize, usize);

const HEADER: &str = "!ys-0\n";
const SKIP: &[&str] = &["target", "node_modules", "out"];

fn ys_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().into_string().unwrap();
        let path = entry.path();
        if entry.file_type().unwrap().is_dir() {
            if !name.starts_with('.') && !SKIP.contains(&name.as_str()) {
                ys_files(&path, out);
            }
        } else if name.ends_with(".ys") {
            out.push(path);
        }
    }
}

/// The front end counts columns in characters, tree-sitter in bytes.
fn place(lines: &[&str], m: Mark) -> Place {
    let line = lines.get(m.line as usize).copied().unwrap_or("");
    let column = line.char_indices().nth(m.column as usize).map_or(line.len(), |(i, _)| i);
    (m.line as usize, column)
}

/// Where each entry of a block mapping starts.
fn front_entries(node: &CNode, lines: &[&str], out: &mut BTreeSet<Place>) {
    match &node.kind {
        CKind::Map { flow, items } => {
            for (i, item) in items.iter().enumerate() {
                if i % 2 == 0 && !flow {
                    out.insert(place(lines, item.span.unwrap().start));
                }
                front_entries(item, lines, out);
            }
        }
        CKind::Seq { items, .. } => items.iter().for_each(|i| front_entries(i, lines, out)),
        _ => {}
    }
}

/// Where each scalar starts, and whether it is code. Quoted text looks the same in both modes.
fn front_scalars(node: &Node, lines: &[&str], out: &mut BTreeMap<Place, bool>) {
    let mut add = |text: &str, code: bool| {
        if let (false, Some(span)) = (text.is_empty(), node.span) {
            out.insert(place(lines, span.start), code);
        }
    };
    match &node.kind {
        Kind::Map(items) | Kind::Seq(items) | Kind::XMap(items) | Kind::FMap(items) => {
            items.iter().for_each(|i| front_scalars(i, lines, out));
        }
        Kind::DefnPair(k, v) => {
            front_scalars(k, lines, out);
            front_scalars(v, lines, out);
        }
        Kind::Form(k) => front_scalars(k, lines, out),
        Kind::Expr(s) | Kind::Def(s) | Kind::Defn(s) | Kind::Fn(s) => add(s, true),
        Kind::Str(s) => add(s, false),
        _ => {}
    }
}

fn tree_entries(node: tree_sitter::Node, out: &mut BTreeSet<Place>) {
    if matches!(node.kind(), "pair" | "assignment" | "function" | "function_definition") {
        let p = node.start_position();
        out.insert((p.row, p.column));
    }
    let mut cursor = node.walk();
    node.children(&mut cursor).for_each(|c| tree_entries(c, out));
}

fn first_error(node: tree_sitter::Node) -> Option<tree_sitter::Node> {
    if node.is_error() || node.is_missing() {
        return Some(node);
    }
    let mut cursor = node.walk();
    node.children(&mut cursor).filter(|c| c.has_error()).find_map(first_error)
}

/// What the grammar gets wrong in `src`, if anything.
fn compare(parser: &mut tree_sitter::Parser, src: &str) -> Result<(), String> {
    let tree = parser.parse(src, None).unwrap();
    let root = tree.root_node();
    if let Some(e) = first_error(root) {
        let p = e.start_position();
        return Err(format!("syntax error at line {}, column {}", p.row + 1, p.column + 1));
    }

    let lines: Vec<&str> = src.split('\n').collect();
    let (mut want, mut scalars) = (BTreeSet::new(), BTreeMap::new());
    for doc in gay_ys_front::read(src).map_err(|e| format!("the front end refuses it: {e}"))? {
        front_entries(&doc.composed.node, &lines, &mut want);
        front_scalars(&doc.ast, &lines, &mut scalars);
    }
    let mut got = BTreeSet::new();
    tree_entries(root, &mut got);
    if let Some((row, column)) = want.symmetric_difference(&got).next() {
        let who = if got.contains(&(*row, *column)) { "only the grammar" } else { "only the front end" };
        return Err(format!("{who} has an entry at line {}, column {}", row + 1, column + 1));
    }
    for ((row, column), code) in scalars {
        let at = tree_sitter::Point { row, column };
        let leaf = root.descendant_for_point_range(at, at).unwrap();
        let plain = leaf.kind() == "plain_scalar";
        let quoted = matches!(leaf.kind(), "\"" | "string" | "raw_string" | "block_scalar_header");
        if code == plain && !(quoted && !code) {
            let mode = if code { "code" } else { "text" };
            return Err(format!("line {}, column {} is {mode}, not {}", row + 1, column + 1, leaf.kind()));
        }
    }
    Ok(())
}

fn parser() -> tree_sitter::Parser {
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&tree_sitter_ys::LANGUAGE.into()).unwrap();
    parser
}

#[test]
fn every_ys_file_reads_as_the_front_end_reads_it() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    let mut files = Vec::new();
    ys_files(&root, &mut files);
    assert!(files.len() > 400, "found only {} files", files.len());

    let mut parser = parser();
    let mut problems = Vec::new();
    for file in &files {
        let mut src = std::fs::read_to_string(file).unwrap();
        // The prelude's and plugins' files are joined under one header when a game loads.
        if !src.lines().any(|l| l.starts_with("!ys-0")) {
            src.insert_str(0, HEADER);
        }
        if let Err(e) = compare(&mut parser, &src) {
            problems.push(format!("{}: {e}", file.strip_prefix(&root).unwrap().display()));
        }
    }
    assert!(problems.is_empty(), "{} of {} files:\n{}", problems.len(), files.len(), problems.join("\n"));
}

#[test]
fn queries_fit_the_grammar() {
    let language = tree_sitter_ys::LANGUAGE.into();
    for query in [tree_sitter_ys::HIGHLIGHTS_QUERY, tree_sitter_ys::INJECTIONS_QUERY] {
        tree_sitter::Query::new(&language, query).unwrap();
    }
}
