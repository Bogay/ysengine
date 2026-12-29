//! `gay fmt`: lay out a YS file's text without changing what it means.
//!
//! This first version only touches whitespace that YS ignores, the layout
//! problems of `gay lint` (code/project.rs `layout_problems`) except long lines:
//!
//! - trailing spaces and tabs at the end of a line (not inside a block
//!   scalar, `|` or `>`, where they are part of the text),
//! - CRLF line ends become LF,
//! - the file ends with exactly one newline (blank lines at the end go).
//!
//! It is safe by construction and checked as well: the formatted text is
//! compiled with gay-ys-front and must give the same Clojure as the original,
//! or [`format()`] refuses and the file is left as it was. A file that doesn't
//! compile is refused too, since nothing could check the result.

/// Why a file was not formatted.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum FormatError {
    /// The original doesn't compile, so a change can't be checked.
    #[error("doesn't compile, so it is left as it is: {0}")]
    Syntax(String),
    /// The formatted text compiles to other code (a bug in the formatter).
    #[error("formatting would change what the code does, so it is left as it is (please report this)")]
    Changed,
}

/// The formatted text of a YS file, or why it can't be formatted. The text
/// comes back unchanged when it is already formatted.
pub fn format(text: &str) -> Result<String, FormatError> {
    let out = layout(text, true);
    if out == text {
        return Ok(out);
    }
    let before = compiled(text).map_err(FormatError::Syntax)?;
    if compiled(&out).is_ok_and(|after| after == before) {
        return Ok(out);
    }
    // A final `|+` block scalar keeps its blank lines as text: leave the
    // end of the file as it is and try again.
    let out = layout(text, false);
    match compiled(&out) {
        Ok(after) if after == before => Ok(out),
        _ => Err(FormatError::Changed),
    }
}

/// The Clojure a file compiles to (as code/read.rs reads it: a file without a
/// `!ys` tag is code).
fn compiled(text: &str) -> Result<String, String> {
    let headed = text.trim_start_matches('\u{feff}').starts_with("!ys");
    let src: std::borrow::Cow<str> = if headed { text.into() } else { format!("!ys-0\n{text}").into() };
    gay_ys_front::compile(&src).map_err(|e| e.message)
}

/// The whitespace changes, unchecked; with `end`, the end of the file too.
fn layout(text: &str, end: bool) -> String {
    if text.is_empty() {
        return String::new();
    }
    let inside = block_scalar_lines(text);
    let mut lines: Vec<String> = Vec::new();
    for (raw, inside) in text.split('\n').zip(inside) {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        // Inside a block scalar the whitespace is text: keep it all but a CR.
        lines.push(if inside { line } else { line.trim_end_matches([' ', '\t']) }.to_string());
    }
    if !end {
        return lines.join("\n");
    }
    // Blank lines at the end (and the "" after the last newline) go; one
    // newline ends the file. Trailing blanks inside a final block scalar
    // are text, but YAML's default clip chomping drops them anyway, and the
    // compile check catches `|+`.
    while lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    if lines.is_empty() {
        return String::new();
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// For each line of `text` (split at `\n`), whether it is in the body of a
/// block scalar (`|` or `>`), where trailing whitespace is part of the text:
/// the lines indented more than the header line, and blank lines among them.
/// `gay lint`'s layout rules and `fmt` both skip these lines.
pub fn block_scalar_lines(text: &str) -> Vec<bool> {
    let mut out = Vec::new();
    // The indentation of the block scalar's header line, while in one.
    let mut block: Option<usize> = None;
    for raw in text.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let indent = line.len() - line.trim_start_matches(' ').len();
        if let Some(b) = block
            && (line.trim().is_empty() || indent > b)
        {
            out.push(true);
            continue;
        }
        let kept = line.trim_end_matches([' ', '\t']);
        block = opens_block_scalar(kept).then_some(indent);
        out.push(false);
    }
    out
}

/// Whether a line (trailing whitespace gone) ends with a block scalar's
/// header: `|` or `>`, then an optional chomping (`+`/`-`) and indentation
/// digit in either order, then perhaps a comment.
fn opens_block_scalar(line: &str) -> bool {
    let code = match line.find(" #") {
        Some(i) => line[..i].trim_end(),
        None => line,
    };
    let t = code.trim_end_matches(|c: char| c == '+' || c == '-' || c.is_ascii_digit());
    let ind = &code[t.len()..];
    ind.len() <= 2 && (t.ends_with(" |") || t.ends_with(" >") || t == "|" || t == ">" || t.ends_with(":|") || t.ends_with(":>"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whitespace_goes_and_meaning_stays() {
        let src = "defn f(x):  \r\n  x + 1\t\r\n\n\n";
        assert_eq!(format(src).unwrap(), "defn f(x):\n  x + 1\n");
        assert_eq!(format("x =: 1").unwrap(), "x =: 1\n");
        let done = "defn f(x): x\n";
        assert_eq!(format(done).unwrap(), done);
        assert_eq!(format("").unwrap(), "");
        assert_eq!(format("\n\n").unwrap(), "");
    }

    #[test]
    fn block_scalars_keep_their_text() {
        let src = "defn f():\n  s =: |\n    two spaces  \n    end\n  =>: s   \n";
        let out = format(src).unwrap();
        assert_eq!(out, "defn f():\n  s =: |\n    two spaces  \n    end\n  =>: s\n");
        assert!(opens_block_scalar("  s =: |"));
        assert!(opens_block_scalar("text: >-"));
        assert!(opens_block_scalar("text: |2+ # a comment"));
        assert!(!opens_block_scalar("x =: a || b"));
        assert!(!opens_block_scalar("x =: 1"));
        assert_eq!(block_scalar_lines(src), vec![false, false, true, true, false, false]);
    }

    #[test]
    fn refuses_what_it_cannot_check() {
        // A syntax error: nothing could tell whether a change is safe.
        assert!(matches!(format("defn f(x):  \n  x =: \"a: b\" c\n  nope\n"), Err(FormatError::Syntax(_))));
        // `|+` keeps the blank lines at the end as text: dropping them
        // would change the string, so the end of the file stays.
        assert_eq!(format("s =: |+  \r\n  a\r\n\r\n\r\n").unwrap(), "s =: |+\n  a\n\n\n");
        // A file already formatted is fine even when it doesn't compile.
        assert_eq!(format("nope nope\n").unwrap(), "nope nope\n");
    }

    #[test]
    fn the_prelude_and_games_keep_their_code() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut n = 0;
        for dir in ["crates/gay-core/prelude", "editor/src", "examples/games/pong", "examples/games/delve"] {
            for e in std::fs::read_dir(root.join(dir)).unwrap().flatten() {
                let p = e.path();
                if p.extension().is_some_and(|x| x == "ys") {
                    let t = std::fs::read_to_string(&p).unwrap();
                    // Messy copies of real files format back to the original.
                    let messy = t.replace('\n', "  \r\n") + "\n\n";
                    let out = format(&messy).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
                    if !t.contains("|\n") && !t.contains(">\n") && !t.contains("|-\n") {
                        assert_eq!(out, t, "{}", p.display());
                    }
                    n += 1;
                }
            }
        }
        assert!(n > 20, "{n}");
    }
}
