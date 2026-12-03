//! A line's text once its expressions have values: `{0}` filled in, Yarn's
//! `[select]`, `[plural]` and `[ordinal]` replaced, the character's name
//! split off, and the markup kept for rich text (or removed, for the plain
//! text).

/// A value as Yarn shows it: numbers without a needless `.0`, booleans as
/// `True` and `False`.
pub fn num(f: f64) -> String {
    if f.fract() == 0.0 && f.abs() < 1e15 {
        format!("{}", f as i64)
    } else {
        format!("{f}")
    }
}

/// Put values into a template's `{0}`, `{1}`... Escapes (`\{`) stay for
/// the markup step; the values go in as they are.
pub fn fill(template: &str, values: &[String]) -> String {
    let cs: Vec<char> = template.chars().collect();
    let mut out = String::with_capacity(template.len());
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        if c == '\\' && i + 1 < cs.len() {
            out.push(c);
            out.push(cs[i + 1]);
            i += 2;
            continue;
        }
        if c == '{'
            && let Some(len) = cs[i + 1..].iter().position(|&d| d == '}')
        {
            let inner: String = cs[i + 1..i + 1 + len].iter().collect();
            if let Ok(n) = inner.parse::<usize>() {
                out.push_str(values.get(n).map(String::as_str).unwrap_or(""));
                i += len + 2;
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

/// A shown line.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Line {
    /// The whole text, markup removed: `Mae: Hello!`.
    pub full: String,
    /// Without the character's name: `Hello!`.
    pub text: String,
    /// The character's name (`Mae`), or empty.
    pub speaker: String,
    /// `text` with its markup, for rich text: `[b]Hello[/b]!`.
    pub rich: String,
}

/// Where the character's name ends: the first unescaped `:` before any
/// markup, and the whitespace after it.
fn speaker_end(cs: &[char]) -> Option<(usize, usize)> {
    let mut i = 0;
    while i < cs.len() {
        match cs[i] {
            '\\' => i += 2,
            '[' => return None,
            ':' => {
                let mut j = i + 1;
                while j < cs.len() && cs[j].is_whitespace() {
                    j += 1;
                }
                return (i > 0).then_some((i, j));
            }
            _ => i += 1,
        }
    }
    None
}

/// A filled line's text, its name and its markup.
pub fn line(filled: &str, locale: &str) -> Line {
    let cs: Vec<char> = filled.chars().collect();
    let full = markup(&cs, locale);
    match speaker_end(&cs) {
        Some((colon, body)) => {
            let name = markup(&cs[..colon], locale).plain.trim().to_string();
            let rest = markup(&cs[body..], locale);
            if name.is_empty() {
                return Line {
                    full: full.plain.clone(),
                    text: full.plain,
                    speaker: String::new(),
                    rich: full.rich,
                };
            }
            Line {
                full: full.plain,
                text: rest.plain,
                speaker: name,
                rich: rest.rich,
            }
        }
        None => Line {
            full: full.plain.clone(),
            text: full.plain,
            speaker: String::new(),
            rich: full.rich,
        },
    }
}

struct Marked {
    plain: String,
    rich: String,
}

/// A tag's parts: `[name=value attr=x attr2="y z"/]`.
struct Tag {
    name: String,
    attrs: Vec<(String, String)>,
    closing: bool,
    self_closing: bool,
}

fn parse_tag(inner: &[char]) -> Option<Tag> {
    let mut i = 0;
    let closing = inner.first() == Some(&'/');
    if closing {
        i = 1;
    }
    let start = i;
    while i < inner.len() && !inner[i].is_whitespace() && inner[i] != '=' && inner[i] != '/' {
        i += 1;
    }
    let name: String = inner[start..i].iter().collect();
    if name.is_empty() && !closing {
        return None;
    }
    let mut attrs = Vec::new();
    let mut self_closing = false;
    let mut first = true;
    loop {
        while i < inner.len() && inner[i].is_whitespace() {
            i += 1;
        }
        if i >= inner.len() {
            break;
        }
        if inner[i] == '/' && i + 1 == inner.len() {
            self_closing = true;
            break;
        }
        // name=value, or the tag's own =value right after its name.
        let key = if first && inner[i] == '=' {
            name.clone()
        } else {
            let ks = i;
            while i < inner.len()
                && !inner[i].is_whitespace()
                && inner[i] != '='
                && !(inner[i] == '/' && i + 1 == inner.len())
            {
                i += 1;
            }
            inner[ks..i].iter().collect()
        };
        first = false;
        let mut val = String::new();
        if i < inner.len() && inner[i] == '=' {
            i += 1;
            if i < inner.len() && inner[i] == '"' {
                i += 1;
                while i < inner.len() && inner[i] != '"' {
                    if inner[i] == '\\' && i + 1 < inner.len() {
                        i += 1;
                    }
                    val.push(inner[i]);
                    i += 1;
                }
                i += 1;
            } else {
                while i < inner.len()
                    && !inner[i].is_whitespace()
                    && !(inner[i] == '/' && i + 1 == inner.len())
                {
                    val.push(inner[i]);
                    i += 1;
                }
            }
        }
        if key.is_empty() {
            i += 1;
            continue;
        }
        attrs.push((key, val));
    }
    Some(Tag {
        name,
        attrs,
        closing,
        self_closing,
    })
}

fn rich_escape(s: &str, out: &mut String) {
    for c in s.chars() {
        if c == '[' || c == ']' {
            out.push('\\');
        }
        out.push(c);
    }
}

fn markup(cs: &[char], locale: &str) -> Marked {
    let mut plain = String::new();
    let mut rich = String::new();
    let mut i = 0;
    let mut nomarkup = false;
    while i < cs.len() {
        let c = cs[i];
        if c == '\\' && i + 1 < cs.len() {
            let e = cs[i + 1];
            plain.push(e);
            if e == '[' || e == ']' {
                rich.push('\\');
            }
            rich.push(e);
            i += 2;
            continue;
        }
        if c == '['
            && let Some(len) = cs[i + 1..].iter().position(|&d| d == ']')
        {
            let inner = &cs[i + 1..i + 1 + len];
            let raw: String = cs[i..i + len + 2].iter().collect();
            let after = i + len + 2;
            match parse_tag(inner) {
                Some(t) if nomarkup && !(t.closing && t.name == "nomarkup") => {}
                Some(t) if t.name == "nomarkup" => {
                    nomarkup = !t.closing;
                    rich.push_str(&raw);
                    i = after;
                    continue;
                }
                Some(t) if t.closing => {
                    rich.push_str(&raw);
                    i = after;
                    continue;
                }
                Some(t)
                    if t.self_closing
                        && matches!(t.name.as_str(), "select" | "plural" | "ordinal") =>
                {
                    let r = replace(&t, locale);
                    plain.push_str(&r);
                    rich_escape(&r, &mut rich);
                    i = after;
                    continue;
                }
                Some(t) => {
                    rich.push_str(&raw);
                    i = after;
                    // A self-closing tag between spaces takes one with it.
                    if t.self_closing
                        && (i - len - 2 == 0 || plain.ends_with(' '))
                        && cs.get(i) == Some(&' ')
                    {
                        i += 1;
                    }
                    continue;
                }
                None => {}
            }
        }
        plain.push(c);
        if nomarkup || c != '[' && c != ']' {
            rich.push(c);
        } else {
            rich.push('\\');
            rich.push(c);
        }
        i += 1;
    }
    Marked { plain, rich }
}

/// `[select value=v a=".." other=".."/]` and the plural forms: the text
/// picked, with `%` as the value.
fn replace(t: &Tag, locale: &str) -> String {
    let get = |k: &str| {
        t.attrs
            .iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.as_str())
    };
    let value = get("value").unwrap_or("");
    let key = match t.name.as_str() {
        "select" => value.to_string(),
        kind => match value.trim().parse::<f64>() {
            Ok(n) => (if kind == "plural" {
                cardinal(locale, n)
            } else {
                ordinal(locale, n)
            })
            .to_string(),
            Err(_) => "other".to_string(),
        },
    };
    let form = get(&key).or_else(|| get("other")).unwrap_or("");
    form.replace('%', value)
}

fn lang(locale: &str) -> String {
    locale
        .split(['-', '_'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

/// The CLDR cardinal plural category of `n` in this language (the common
/// languages; others count like English).
pub fn cardinal(locale: &str, n: f64) -> &'static str {
    let whole = n.fract() == 0.0;
    let i = n.abs().trunc() as u64;
    let (m10, m100) = (i % 10, i % 100);
    match lang(locale).as_str() {
        "ja" | "zh" | "ko" | "th" | "vi" | "id" | "ms" | "lo" | "my" | "km" | "yue" => "other",
        "fr" | "pt" | "hi" | "bn" | "fa" | "zu" | "am" => {
            if i <= 1 {
                "one"
            } else {
                "other"
            }
        }
        "ru" | "uk" | "be" | "sr" | "hr" | "bs" => {
            if !whole {
                "other"
            } else if m10 == 1 && m100 != 11 {
                "one"
            } else if (2..=4).contains(&m10) && !(12..=14).contains(&m100) {
                "few"
            } else {
                "many"
            }
        }
        "pl" => {
            if !whole {
                "other"
            } else if i == 1 {
                "one"
            } else if (2..=4).contains(&m10) && !(12..=14).contains(&m100) {
                "few"
            } else {
                "many"
            }
        }
        "cs" | "sk" => {
            if !whole {
                "many"
            } else if i == 1 {
                "one"
            } else if (2..=4).contains(&i) {
                "few"
            } else {
                "other"
            }
        }
        "ar" => {
            if !whole {
                "other"
            } else if i == 0 {
                "zero"
            } else if i == 1 {
                "one"
            } else if i == 2 {
                "two"
            } else if (3..=10).contains(&m100) {
                "few"
            } else if (11..=99).contains(&m100) {
                "many"
            } else {
                "other"
            }
        }
        "he" => {
            if whole && i == 1 {
                "one"
            } else if whole && i == 2 {
                "two"
            } else {
                "other"
            }
        }
        _ => {
            if whole && i == 1 {
                "one"
            } else {
                "other"
            }
        }
    }
}

/// The CLDR ordinal category (1st, 2nd, 3rd, 4th in English).
pub fn ordinal(locale: &str, n: f64) -> &'static str {
    let i = n.abs().trunc() as u64;
    let (m10, m100) = (i % 10, i % 100);
    match lang(locale).as_str() {
        "en" | "" => {
            if m10 == 1 && m100 != 11 {
                "one"
            } else if m10 == 2 && m100 != 12 {
                "two"
            } else if m10 == 3 && m100 != 13 {
                "few"
            } else {
                "other"
            }
        }
        "fr" | "ms" | "vi" => {
            if i == 1 {
                "one"
            } else {
                "other"
            }
        }
        _ => "other",
    }
}

/// A filled command's words: escapes resolved, "quoted text" one word.
pub fn words(filled: &str) -> Vec<String> {
    let cs: Vec<char> = filled.chars().collect();
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut have = false;
    let mut quoted = false;
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        if c == '\\' && i + 1 < cs.len() {
            cur.push(cs[i + 1]);
            have = true;
            i += 2;
            continue;
        }
        if c == '"' {
            quoted = !quoted;
            have = true;
        } else if c.is_whitespace() && !quoted {
            if have {
                out.push(std::mem::take(&mut cur));
                have = false;
            }
        } else {
            cur.push(c);
            have = true;
        }
        i += 1;
    }
    if have {
        out.push(cur);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines() {
        let l = line(&fill("Mae: Hi {0}, [b]friend[/b]!", &["Ana".into()]), "en");
        assert_eq!(
            l,
            Line {
                full: "Mae: Hi Ana, friend!".into(),
                text: "Hi Ana, friend!".into(),
                speaker: "Mae".into(),
                rich: "Hi Ana, [b]friend[/b]!".into()
            }
        );
        let l = line(r"Character\: no name \{0\} \[a\]", "en");
        assert_eq!(l.full, "Character: no name {0} [a]");
        assert_eq!(l.speaker, "");
        assert_eq!(l.rich, r"Character: no name {0} \[a\]");
        assert_eq!(line(r"Mae: ¯\\_(ツ)_/¯", "en").full, r"Mae: ¯\_(ツ)_/¯");
    }

    #[test]
    fn replacement_markers() {
        let s = |t: &str| line(t, "en").full;
        assert_eq!(s("[select value=male male=\"he\" other=\"they\"/]"), "he");
        assert_eq!(s("[select value=x male=\"he\" other=\"they\"/]"), "they");
        assert_eq!(
            s("[plural value=1 one=\"% apple\" other=\"% apples\"/]"),
            "1 apple"
        );
        assert_eq!(
            s("[plural value=3 one=\"% apple\" other=\"% apples\"/]"),
            "3 apples"
        );
        assert_eq!(
            s("I came [ordinal value=3 one=\"%st\" two=\"%nd\" few=\"%rd\" other=\"%th\"/]!"),
            "I came 3rd!"
        );
        assert_eq!(
            s(r#"[select value=other other="other\: %"/]"#),
            "other: other"
        );
        assert_eq!(
            line(
                "[plural value=2 one=\"a\" few=\"b\" many=\"c\" other=\"d\"/]",
                "ru"
            )
            .full,
            "b"
        );
        assert_eq!(
            line(
                "[plural value=5 one=\"a\" few=\"b\" many=\"c\" other=\"d\"/]",
                "ru"
            )
            .full,
            "c"
        );
        assert_eq!(s("A [pause/] B"), "A B");
        assert_eq!(s("[nomarkup][b][/nomarkup]"), "[b]");
    }

    #[test]
    fn numbers_and_words() {
        assert_eq!(num(1.0), "1");
        assert_eq!(num(45.1), "45.1");
        assert_eq!(num(-0.5), "-0.5");
        assert_eq!(
            words(r#"say "hello there" 2 \"x"#),
            ["say", "hello there", "2", "\"x"]
        );
        assert_eq!(fill(r"\{0\} {0}", &["a".into()]), r"\{0\} a");
    }
}
