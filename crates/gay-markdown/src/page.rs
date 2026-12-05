//! A Markdown page for a web site: `md-page`. The HTML pulldown-cmark
//! writes, with what a site needs around it: an id on every heading (the
//! same ids as the outline, so a table of contents links to them), the front
//! matter's text, the title and a summary, links to other `.md` files
//! pointed at the pages made from them, and raw HTML turned off unless the
//! text is trusted.

use crate::parse::{self, Lines};
use pulldown_cmark::{CowStr, Event, HeadingLevel, LinkType, Parser, Tag, TagEnd};
use serde_json::{Value as J, json};
use std::collections::{HashMap, HashSet};

/// What `md-page` does besides writing HTML.
#[derive(Clone, Debug, Default)]
pub struct Opts {
    /// Keep HTML written in the Markdown, and every link address, as it is.
    /// Off: HTML shows as text, a heading keeps only its id and classes
    /// from `{...}` (no `onclick=`), and a link or image whose address has a
    /// scheme other than http, https or mailto (`javascript:`, `data:`)
    /// gets an empty one. Turn it on only for text the site's authors wrote.
    pub raw_html: bool,
    /// Put this in place of `.md` at the end of a relative link's path
    /// (`guide.md#setup` with `".html"` is `guide.html#setup`).
    pub md_links: Option<String>,
}

/// Heading ids as GitHub gives them: the slug, then `-1`, `-2` for the
/// second and third heading with the same one. Ids written as `{#id}` are
/// kept and count as taken.
#[derive(Default)]
pub struct Ids {
    taken: HashSet<String>,
    /// The next number to try after each slug.
    next: HashMap<String, usize>,
}

impl Ids {
    /// The id for a heading: `explicit`, or a unique slug of its text.
    pub fn next(&mut self, explicit: Option<&str>, text: &str) -> String {
        if let Some(id) = explicit {
            self.taken.insert(id.to_string());
            return id.to_string();
        }
        let base = parse::slug(text);
        if self.taken.insert(base.clone()) {
            return base;
        }
        let n = self.next.entry(base.clone()).or_insert(1);
        loop {
            let id = format!("{base}-{n}");
            *n += 1;
            if self.taken.insert(id.clone()) {
                return id;
            }
        }
    }
}

fn level(l: HeadingLevel) -> u8 {
    l as u8
}

/// True for an address that is safe in a page built from untrusted text: no
/// scheme (a relative path, `/x`, `#x`, `?x`), or http, https or mailto.
pub fn safe_url(url: &str) -> bool {
    let t = url.trim_start();
    let end = t.find(['/', '?', '#']).unwrap_or(t.len());
    match t[..end].find(':') {
        None => true,
        Some(i) => {
            let scheme = t[..i].to_ascii_lowercase();
            matches!(scheme.as_str(), "http" | "https" | "mailto")
        }
    }
}

/// `url` with its `.md` replaced by `suffix`, when it is a relative link
/// (no scheme, not `//host`) whose path ends in `.md`.
pub fn md_link(url: &str, suffix: &str) -> Option<String> {
    if url.starts_with("//") {
        return None;
    }
    let end = url.find(['?', '#']).unwrap_or(url.len());
    let (path, rest) = url.split_at(end);
    if path.contains(':') {
        return None;
    }
    let stem = path.strip_suffix(".md").or_else(|| path.strip_suffix(".MD"))?;
    if stem.is_empty() || stem.ends_with('/') {
        return None;
    }
    Some(format!("{stem}{suffix}{rest}"))
}

/// A page: `{"html" "meta" "title" "summary" "outline"}`. `meta` is the front
/// matter's text (YAML between `---` lines at the top; nil when there is
/// none), `title` the first level-1 heading's text, `summary` the first
/// paragraph's text (outside lists and quotes), `outline` the headings
/// `[{"level" "text" "id" "line"}]`.
pub fn page(text: &str, o: &Opts) -> J {
    let lines = Lines::new(text);
    let mut events: Vec<(Event, usize)> = Parser::new_ext(text, parse::options()).into_offset_iter().map(|(e, r)| (e, r.start)).collect();

    let mut meta: Option<String> = None;
    let mut title: Option<String> = None;
    let mut summary: Option<String> = None;
    let mut outline = vec![];
    let mut ids = Ids::default();
    // Lists, quotes and footnotes the walk is inside: a summary is a
    // paragraph outside all of them.
    let mut depth = 0usize;

    let mut i = 0;
    while i < events.len() {
        match &events[i].0 {
            Event::Start(Tag::MetadataBlock(_)) => {
                let mut t = String::new();
                let mut j = i + 1;
                while j < events.len() && !matches!(events[j].0, Event::End(TagEnd::MetadataBlock(_))) {
                    if let Event::Text(s) = &events[j].0 {
                        t.push_str(s);
                    }
                    j += 1;
                }
                if meta.is_none() {
                    meta = Some(t);
                }
            }
            Event::Start(Tag::Heading { level: l, id, .. }) => {
                let l = *l;
                let explicit = id.as_ref().map(|s| s.to_string());
                let t = inline_text(&events[i + 1..], |e| matches!(e, Event::End(TagEnd::Heading(_))));
                let id = ids.next(explicit.as_deref(), &t);
                outline.push(json!({"level": level(l), "text": t, "id": id, "line": lines.line(events[i].1)}));
                if l == HeadingLevel::H1 && title.is_none() {
                    title = Some(t.clone());
                }
                if let Event::Start(Tag::Heading { id: slot, .. }) = &mut events[i].0 {
                    *slot = Some(CowStr::from(id));
                }
            }
            Event::Start(Tag::List(_) | Tag::BlockQuote(_) | Tag::FootnoteDefinition(_) | Tag::Table(_)) => depth += 1,
            Event::End(TagEnd::List(_) | TagEnd::BlockQuote(_) | TagEnd::FootnoteDefinition | TagEnd::Table) => depth = depth.saturating_sub(1),
            Event::Start(Tag::Paragraph) if depth == 0 && summary.is_none() => {
                let t = inline_text(&events[i + 1..], |e| matches!(e, Event::End(TagEnd::Paragraph)));
                if !t.trim().is_empty() {
                    summary = Some(t);
                }
            }
            _ => {}
        }
        i += 1;
    }

    let events = events.into_iter().map(|(e, _)| e).map(|e| rewrite(e, o));
    let mut html = String::new();
    pulldown_cmark::html::push_html(&mut html, events);
    json!({"html": html, "meta": meta, "title": title, "summary": summary, "outline": outline})
}

/// The plain text of the inline events up to the first that `end` matches.
fn inline_text(events: &[(Event, usize)], end: impl Fn(&Event) -> bool) -> String {
    let mut t = String::new();
    for (e, _) in events {
        if end(e) {
            break;
        }
        match e {
            Event::Text(s) | Event::Code(s) | Event::InlineMath(s) => t.push_str(s),
            Event::SoftBreak | Event::HardBreak => t.push(' '),
            _ => {}
        }
    }
    t
}

/// One event as the page writes it: links rewritten, and with raw HTML off,
/// HTML as text and unsafe addresses emptied.
fn rewrite<'a>(e: Event<'a>, o: &Opts) -> Event<'a> {
    let fix = |url: CowStr<'a>, link_type: LinkType| -> CowStr<'a> {
        let mut url = url;
        if let (Some(suffix), false) = (&o.md_links, matches!(link_type, LinkType::WikiLink { .. }))
            && let Some(u) = md_link(&url, suffix)
        {
            url = CowStr::from(u);
        }
        if !o.raw_html && !safe_url(&url) {
            url = CowStr::from("");
        }
        url
    };
    match e {
        Event::Start(Tag::Link { link_type, dest_url, title, id }) => {
            Event::Start(Tag::Link { link_type, dest_url: fix(dest_url, link_type), title, id })
        }
        Event::Start(Tag::Image { link_type, dest_url, title, id }) => {
            Event::Start(Tag::Image { link_type, dest_url: fix(dest_url, link_type), title, id })
        }
        // Heading attributes (`# Hi {onclick=x}`) are raw HTML attributes:
        // only the id and classes stay, both escaped by the writer.
        Event::Start(Tag::Heading { level, id, classes, .. }) if !o.raw_html => Event::Start(Tag::Heading { level, id, classes, attrs: vec![] }),
        Event::Html(t) | Event::InlineHtml(t) if !o.raw_html => Event::Text(t),
        // An HTML block as text: a paragraph of it, so its lines stay apart
        // from what comes next.
        Event::Start(Tag::HtmlBlock) if !o.raw_html => Event::Start(Tag::Paragraph),
        Event::End(TagEnd::HtmlBlock) if !o.raw_html => Event::End(TagEnd::Paragraph),
        e => e,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_like_github() {
        let mut ids = Ids::default();
        assert_eq!(ids.next(None, "Setup"), "setup");
        assert_eq!(ids.next(None, "Setup"), "setup-1");
        assert_eq!(ids.next(None, "Setup"), "setup-2");
        assert_eq!(ids.next(Some("setup-3"), "x"), "setup-3");
        assert_eq!(ids.next(None, "Setup"), "setup-4");
        assert_eq!(ids.next(None, "Setup 1"), "setup-1-1");
    }

    #[test]
    fn urls() {
        for u in ["a.html", "/x", "#top", "?q=1", "https://x.org", "HTTP://x", "mailto:a@b", "dir/a:b.md", "./x:y"] {
            assert!(safe_url(u), "{u}");
        }
        for u in ["javascript:alert(1)", " JavaScript:x", "data:text/html,x", "vbscript:x", "file:///etc"] {
            assert!(!safe_url(u), "{u}");
        }
        assert_eq!(md_link("guide.md", ".html").as_deref(), Some("guide.html"));
        assert_eq!(md_link("../a/guide.md#setup", "/").as_deref(), Some("../a/guide/#setup"));
        assert_eq!(md_link("/docs/x.md?v=1", "").as_deref(), Some("/docs/x?v=1"));
        assert_eq!(md_link("https://x.org/a.md", ".html"), None);
        assert_eq!(md_link("//x.org/a.md", ".html"), None);
        assert_eq!(md_link("a.mdx", ".html"), None);
        assert_eq!(md_link(".md", ".html"), None);
        assert_eq!(md_link("#a.md", ".html"), None);
    }
}
