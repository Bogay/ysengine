//! The YS grammar for the `tree-sitter` crate.

use tree_sitter_language::LanguageFn;

unsafe extern "C" {
    fn tree_sitter_ys() -> *const ();
}

/// The grammar, for `tree_sitter::Parser::set_language(&LANGUAGE.into())`.
// SAFETY: the function is the one src/parser.c defines for this grammar.
pub const LANGUAGE: LanguageFn = unsafe { LanguageFn::from_raw(tree_sitter_ys) };

pub const HIGHLIGHTS_QUERY: &str = include_str!("../../queries/highlights.scm");
pub const INJECTIONS_QUERY: &str = include_str!("../../queries/injections.scm");
