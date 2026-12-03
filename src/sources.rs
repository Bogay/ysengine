//! The game's source files joined into one program, and its errors mapped
//! back: a runtime error names a line of the joined source (`L12`,
//! `ys:12:3`), which [`SourceMap`] turns into the game file and its own line
//! (`src/a.ys:3:3`).
//!
//! No IO, so the browser runs the same code: web/engine compiles this file
//! with `#[path]` (`joinSources`, `fixLines`, `fixSites` there).

/// The text without its `!ys` header line (and a leading byte order mark).
pub fn strip_header(text: &str) -> &str {
    let t = text.trim_start_matches('\u{feff}');
    match t.split_once('\n') {
        Some((first, rest)) if first.trim_start().starts_with("!ys") => rest,
        _ if t.trim_start().starts_with("!ys") => "",
        _ => t,
    }
}

/// Where each game file sits in the joined source: (name, joined line of
/// its first body line, body lines, header lines stripped before it).
pub struct SourceMap(pub Vec<(String, i64, i64, i64)>);

/// Join the game's files (name, text) without their `!ys` headers, the first
/// starting at joined line `first`. Each body ends with a newline.
pub fn join_sources(first: i64, files: &[(String, String)]) -> (String, SourceMap) {
    let mut out = String::new();
    let mut map = Vec::new();
    let mut line = first + 1;
    for (name, text) in files {
        let body = strip_header(text);
        let header = text.trim_start_matches('\u{feff}').lines().count() as i64
            - body.lines().count() as i64;
        let n = body.lines().count() as i64;
        map.push((name.clone(), line, n, header.max(0)));
        out.push_str(body);
        if !body.ends_with('\n') {
            out.push('\n');
        }
        line += n;
    }
    (out, SourceMap(map))
}

impl SourceMap {
    /// The game file and its own line for line `n` of the joined source,
    /// or None when `n` is outside the game's files (prelude, driver).
    pub fn map_line(&self, n: i64) -> Option<(&str, i64)> {
        self.0
            .iter()
            .find(|(_, start, len, _)| n >= *start && n < start + len)
            .map(|(name, start, _, header)| (name.as_str(), n - start + 1 + header))
    }

    /// Does the message have a line number inside one of the game's files?
    pub fn has_position(&self, msg: &str) -> bool {
        let has_l = msg.match_indices('L').any(|(i, _)| {
            let digits: String = msg[i + 1..]
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            digits
                .parse::<i64>()
                .is_ok_and(|n| self.map_line(n).is_some())
        });
        let has_ys = msg.match_indices("ys:").any(|(i, _)| {
            let digits: String = msg[i + 3..]
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            digits
                .parse::<i64>()
                .is_ok_and(|n| self.map_line(n).is_some())
        });
        has_l || has_ys
    }

    /// Rewrite `ys:<n>:<col>` / `(ys:<n>:<col>)` and `<n> | ` snippet lines using `self`.
    /// Returns `(rewritten, had_ys_prefix)`.
    pub fn fix_spanned(&self, msg: &str) -> (String, bool) {
        let mut out_lines: Vec<String> = Vec::new();
        let mut had_ys = false;
        let mut snippet_width: Option<(usize, usize)> = None;
        // A snippet belongs to the header line just before it: only one under
        // a `ys:` header has a game line (under `prelude:87:3` it is the
        // prelude's own line, and stays as it is).
        let mut after_ys_header = false;

        for line in msg.split('\n') {
            let follows_ys = std::mem::take(&mut after_ys_header);
            // Check for stack frame: `  ... (ys:<n>:<col>)` or `  ... (ys:<n>)`
            if line.starts_with("  ") && line.contains(" (ys:") {
                let mut fixed_line = String::new();
                let mut rest = line;
                while let Some(i) = rest.find(" (ys:") {
                    fixed_line.push_str(&rest[..i]);
                    let after = &rest[i + 5..];
                    let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
                    let after_line = &after[digits.len()..];
                    let (col_part, tail) = if let Some(c_rest) = after_line.strip_prefix(':') {
                        let col_digits: String =
                            c_rest.chars().take_while(|c| c.is_ascii_digit()).collect();
                        if !col_digits.is_empty() && c_rest[col_digits.len()..].starts_with(')') {
                            (Some(col_digits.clone()), &c_rest[col_digits.len() + 1..])
                        } else {
                            (None, after_line)
                        }
                    } else if let Some(stripped) = after_line.strip_prefix(')') {
                        (None, stripped)
                    } else {
                        (None, after_line)
                    };
                    if let Ok(n) = digits.parse::<i64>()
                        && (after_line.starts_with(')') || col_part.is_some())
                    {
                        if let Some((name, m)) = self.map_line(n) {
                            match col_part {
                                Some(col) => fixed_line.push_str(&format!(" ({name}:{m}:{col})")),
                                None => fixed_line.push_str(&format!(" ({name}:{m})")),
                            }
                        }
                        rest = tail;
                        continue;
                    }
                    fixed_line.push_str(" (ys:");
                    rest = after;
                }
                fixed_line.push_str(rest);
                out_lines.push(fixed_line);
                snippet_width = None;
                continue;
            }

            // Check for snippet line: `  <n> | ...`
            if let Some(after_ws) = line.strip_prefix("  ") {
                let digits: String = after_ws
                    .chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect();
                if follows_ys
                    && !digits.is_empty()
                    && let Some(rest_after_bar) = after_ws[digits.len()..].strip_prefix(" | ")
                    && let Ok(n) = digits.parse::<i64>()
                    && let Some((_, m)) = self.map_line(n)
                {
                    let m_str = m.to_string();
                    snippet_width = Some((digits.len(), m_str.len()));
                    out_lines.push(format!("  {m_str} | {rest_after_bar}"));
                    continue;
                }
                if let Some((old_w, new_w)) = snippet_width.take() {
                    let expected_prefix = format!("  {} | ", " ".repeat(old_w));
                    if let Some(rest_after_bar) = line.strip_prefix(&expected_prefix) {
                        out_lines.push(format!("  {} | {rest_after_bar}", " ".repeat(new_w)));
                        continue;
                    }
                }
            } else {
                snippet_width = None;
            }

            // Check for header or inline `ys:<n>:<col>`
            if let Some(rest_after_ys) = line.strip_prefix("ys:") {
                let digits: String = rest_after_ys
                    .chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect();
                if let Ok(n) = digits.parse::<i64>()
                    && let Some((name, m)) = self.map_line(n)
                {
                    had_ys = true;
                    after_ys_header = true;
                    out_lines.push(format!("{name}:{m}{}", &rest_after_ys[digits.len()..]));
                    continue;
                }
            }

            out_lines.push(line.to_string());
        }

        (out_lines.join("\n"), had_ys)
    }

    /// Turn "L<n>" or "ys:<n>:<col>" positions in a YS error into the line
    /// numbers of the file they fall in, and name that file (the first one
    /// mentioned).
    pub fn fix(&self, msg: &str) -> String {
        let (spanned, had_ys) = self.fix_spanned(msg);
        if had_ys {
            return spanned;
        }
        let mut out = String::new();
        let mut rest = spanned.as_str();
        let mut file: Option<&str> = None;
        while let Some(i) = rest.find('L') {
            out.push_str(&rest[..i + 1]);
            rest = &rest[i + 1..];
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if !digits.is_empty() {
                let n: i64 = digits.parse().unwrap_or(0);
                match self.map_line(n) {
                    Some((name, m)) => {
                        file.get_or_insert(name);
                        out.push_str(&m.to_string());
                    }
                    None => out.push_str(&digits),
                }
                rest = &rest[digits.len()..];
            }
        }
        out.push_str(rest);
        format!("{}: {out}", file.unwrap_or("main.ys"))
    }

    /// Turn each call site's "(L<n>)" or "(ys:<n>:<col>)" in a ysc error into
    /// "(file L<m>)" or "(file:<m>:<col>)", and drop those outside the game's
    /// files (the prelude and the driver, which the game author didn't
    /// write). Also rewrites `ys:<n>:<col>` headers and `<n> | ` snippets.
    pub fn fix_sites(&self, msg: &str) -> String {
        let (spanned, _) = self.fix_spanned(msg);
        let mut out = String::new();
        let mut rest = spanned.as_str();
        while let Some(i) = rest.find(" (L") {
            out.push_str(&rest[..i]);
            let after = &rest[i + 3..];
            let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
            let close = after[digits.len()..].starts_with(')');
            match digits.parse::<i64>() {
                Ok(n) if close => {
                    if let Some((name, m)) = self.map_line(n) {
                        out.push_str(&format!(" ({name} L{m})"));
                    }
                    rest = &after[digits.len() + 1..];
                }
                _ => {
                    out.push_str(" (L");
                    rest = after;
                }
            }
        }
        out.push_str(rest);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Joined lines 11-12 are src/a.ys 2-3, 13 is src/b.ys 1, 14-15 main.ys 2-3.
    fn map() -> SourceMap {
        SourceMap(vec![
            ("src/a.ys".into(), 11, 2, 1),
            ("src/b.ys".into(), 13, 1, 0),
            ("main.ys".into(), 14, 2, 1),
        ])
    }

    #[test]
    fn call_sites_name_the_game_file() {
        let got = map().fix_sites("boom\n  in a, calling b (L12)\n  in update, calling a (L15)\n  in engine-tick, calling update (L99)");
        assert_eq!(
            got,
            "boom\n  in a, calling b (src/a.ys L3)\n  in update, calling a (main.ys L3)\n  in engine-tick, calling update"
        );
        let got = map().fix_sites(
            "ys:12:3: boom\n  12 | y: 2\n     |   ^\n  in a, calling b (ys:12:3)\n  in engine-tick, calling update (ys:99:1)",
        );
        assert_eq!(
            got,
            "src/a.ys:3:3: boom\n  3 | y: 2\n    |   ^\n  in a, calling b (src/a.ys:3:3)\n  in engine-tick, calling update"
        );
    }

    #[test]
    fn joins_without_headers() {
        let files = [
            (
                "src/a.ys".to_string(),
                "\u{feff}!ys-0\nx =: 1\ny =: 2".to_string(),
            ),
            ("main.ys".to_string(), "!ys-0\n\nz =: 3\n".to_string()),
        ];
        let (body, map) = join_sources(3, &files);
        assert_eq!(body, "x =: 1\ny =: 2\n\nz =: 3\n");
        assert_eq!(
            map.0,
            vec![
                ("src/a.ys".to_string(), 4, 2, 1),
                ("main.ys".to_string(), 6, 2, 1)
            ]
        );
        assert_eq!(map.map_line(5), Some(("src/a.ys", 3)));
        assert_eq!(map.map_line(7), Some(("main.ys", 3)));
        assert_eq!(map.map_line(8), None);
        assert_eq!(map.fix("bad at L7"), "main.ys: bad at L3");
        assert_eq!(map.fix("bad at L99"), "main.ys: bad at L99");
    }
}
