//! Finding words in many notes at once, and counting them.
//!
//! Matching folds case (by each character's first lower-case form, so
//! positions stay one character for one) and full-width ASCII (`ＡＢＣ１`
//! finds `abc1`), and needs no spaces between words, so it works the same
//! for Chinese and Japanese as for English. Positions are in characters,
//! as YS strings count them (`subs`, `count`).

use serde_json::{Value as J, json};

/// One character folded for matching.
pub fn fold(c: char) -> char {
    let c = match c as u32 {
        // Full-width ASCII to ASCII, and the ideographic space to a space.
        0xFF01..=0xFF5E => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
        0x3000 => ' ',
        _ => c,
    };
    c.to_lowercase().next().unwrap_or(c)
}

fn folded(s: &str) -> Vec<char> {
    s.chars().map(fold).collect()
}

/// A query's terms: words split at spaces, or `"quoted phrases"`.
pub fn terms(query: &str) -> Vec<Vec<char>> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut quoted = false;
    for c in query.chars() {
        if c == '"' {
            if !cur.is_empty() {
                out.push(folded(&cur));
                cur.clear();
            }
            quoted = !quoted;
        } else if !quoted && (c.is_whitespace() || c == '\u{3000}') {
            if !cur.is_empty() {
                out.push(folded(&cur));
                cur.clear();
            }
        } else {
            cur.push(c);
        }
    }
    if !cur.trim().is_empty() {
        out.push(folded(&cur));
    }
    out.retain(|t| !t.is_empty());
    out.sort();
    out.dedup();
    out
}

/// Where `needle` is in `hay`, every start (not overlapping).
fn find_all(hay: &[char], needle: &[char]) -> Vec<usize> {
    let mut out = vec![];
    if needle.is_empty() || needle.len() > hay.len() {
        return out;
    }
    let mut i = 0;
    while i + needle.len() <= hay.len() {
        if hay[i..i + needle.len()] == *needle {
            out.push(i);
            i += needle.len();
        } else {
            i += 1;
        }
    }
    out
}

pub struct Opts {
    pub max_hits: usize,
    pub limit: usize,
    pub context: usize,
}

/// Search `docs` (name, text) for every term of `query`. A note matches
/// when each term is in its name or its text. Each result:
/// `{"name" "score" "title" "count" "hits"}`, best first, where a hit is
/// `{"line" "col" "len" "snippet" "at"}`: the 1-based line, the column in
/// characters, the match's length, and the line cut to `context`
/// characters around it, with `at` the match's place in the snippet.
pub fn search(docs: &[(String, String)], query: &str, o: &Opts) -> Vec<J> {
    let terms = terms(query);
    if terms.is_empty() {
        return vec![];
    }
    let mut results: Vec<(i64, String, J)> = vec![];
    for (name, text) in docs {
        let fname = folded(name);
        let mut title_hits = 0;
        let mut found = vec![false; terms.len()];
        for (k, t) in terms.iter().enumerate() {
            if !find_all(&fname, t).is_empty() {
                title_hits += 1;
                found[k] = true;
            }
        }
        let mut hits = vec![];
        let mut count = 0usize;
        for (ln, line) in text.split('\n').enumerate() {
            let line = line.strip_suffix('\r').unwrap_or(line);
            let chars: Vec<char> = line.chars().collect();
            let fl: Vec<char> = chars.iter().map(|c| fold(*c)).collect();
            let mut on_line: Vec<(usize, usize)> = vec![];
            for (k, t) in terms.iter().enumerate() {
                for at in find_all(&fl, t) {
                    found[k] = true;
                    on_line.push((at, t.len()));
                }
            }
            on_line.sort();
            count += on_line.len();
            for (col, len) in on_line {
                if hits.len() >= o.max_hits {
                    break;
                }
                let from = col.saturating_sub(o.context);
                let to = (col + len + o.context).min(chars.len());
                let mut snip: String = chars[from..to].iter().collect();
                let mut at = col - from;
                if from > 0 {
                    snip.insert(0, '…');
                    at += 1;
                }
                if to < chars.len() {
                    snip.push('…');
                }
                hits.push(json!({"line": ln + 1, "col": col, "len": len, "snippet": snip, "at": at}));
            }
        }
        if found.iter().all(|f| *f) {
            let score = (title_hits * 100 + count) as i64;
            results.push((
                score,
                name.clone(),
                json!({"name": name, "score": score, "title": title_hits > 0, "count": count, "hits": hits}),
            ));
        }
    }
    results.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    results.into_iter().take(o.limit).map(|r| r.2).collect()
}

/// Chinese, Japanese and Korean characters: each counts as a word.
pub fn cjk(c: char) -> bool {
    matches!(c as u32,
        0x3040..=0x30FF       // kana
        | 0x3400..=0x4DBF     // CJK extension A
        | 0x4E00..=0x9FFF     // CJK unified ideographs
        | 0xF900..=0xFAFF     // compatibility ideographs
        | 0xAC00..=0xD7AF     // Hangul syllables
        | 0x20000..=0x3FFFF)  // the supplementary ideographic planes
}

/// `{"words" "chars" "cjk" "lines"}` of a text: words are runs of letters
/// and digits, and each CJK character is a word of its own (so a mixed
/// note counts as a reader would); `chars` leaves out whitespace.
pub fn words(text: &str) -> J {
    let (mut words, mut chars, mut cjk_n) = (0, 0, 0);
    let mut in_word = false;
    for c in text.chars() {
        if c.is_whitespace() {
            in_word = false;
            continue;
        }
        chars += 1;
        if cjk(c) {
            cjk_n += 1;
            words += 1;
            in_word = false;
        } else if c.is_alphanumeric() || c == '\'' || c == '_' {
            if !in_word {
                words += 1;
            }
            in_word = true;
        } else {
            in_word = false;
        }
    }
    let lines = if text.is_empty() { 0 } else { text.split('\n').count() };
    json!({"words": words, "chars": chars, "cjk": cjk_n, "lines": lines})
}
