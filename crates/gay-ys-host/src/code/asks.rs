//! The `defn-of-asks` rule: a function whose whole body is one `asks:` block could be `defasks`
//! (docs/server.md, "Asks blocks").

use super::Problem;
use crate::rules::Config;

/// Add the rule's problems to a file's. Only in servers and scripts, whose lint reads `asks` as
/// `do` (gay-server-core's code.rs): a game has no `asks`.
pub(super) fn add(ps: &mut Vec<Problem>, path: &str, text: &str, config: &Config) {
    if !config.lint_as.contains_key("asks") {
        return;
    }
    ps.extend(defns_of_asks(text).into_iter().map(|(line, word, name)| Problem {
        file: path.to_string(),
        line,
        col: 1,
        end: word.len() as u32,
        severity: "warning",
        kind: "style",
        msg: format!("{name} is one asks: block: write {} {name}(..): and move its body out of the block", word.replacen("defn", "defasks", 1)),
        rule: "defn-of-asks",
    }));
    ps.sort_by_key(|p| (p.line, p.col));
}

/// The functions `defn-of-asks` names: the line (1-based), the word (`defn` or `defn-`) and the
/// name of each top-level one whose whole body is one `asks:` block. Read off the text, since the
/// code `defasks` compiles to is the same.
pub(super) fn defns_of_asks(text: &str) -> Vec<(u32, &str, &str)> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    for (i, pair) in lines.windows(2).enumerate() {
        let [head, first] = pair else { continue };
        let Some((word, rest)) = head.split_once(' ').filter(|(w, _)| matches!(*w, "defn" | "defn-")) else { continue };
        let block = *first == "  asks:";
        if !rest.ends_with("):") || !(block || first.starts_with("  asks: ")) {
            continue;
        }
        // Up to the next line at the left edge, everything is inside the block.
        let body = lines.iter().skip(i + 2).take_while(|l| l.is_empty() || l.starts_with(' '));
        if body.clone().all(|l| l.trim().is_empty() || (block && l.starts_with("    "))) {
            out.push((i as u32 + 1, word, rest.split('(').next().unwrap_or(rest)));
        }
    }
    out
}
