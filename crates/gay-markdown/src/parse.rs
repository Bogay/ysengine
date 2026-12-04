//! Markdown text to blocks of styled spans, with pulldown-cmark.
//!
//! A document is a flat list of blocks, in reading order, so a game draws
//! it top to bottom without walking a tree. Nesting shows as numbers on
//! each block: `"indent"` (how many lists it is inside) and `"quote"` (how
//! many block quotes). The first block of a list item carries the item's
//! `"bullet"` (`"-"`, `"3."`) and, for a task, `"task"` true or false.
//! Every block has the 1-based `"line"` it starts on and the `"end"` line,
//! so a click in a preview can find the source line.

use pulldown_cmark::{
    Alignment, BlockQuoteKind, CodeBlockKind, Event, HeadingLevel, LinkType, MetadataBlockKind, Options, Parser, Tag, TagEnd,
};
use serde_json::{Map, Value as J, json};

/// The extensions every call turns on: GitHub's (tables, task lists,
/// strikethrough, alerts), footnotes, `[[wiki links]]`, `{#id}` heading
/// attributes and a YAML front matter block.
pub fn options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_HEADING_ATTRIBUTES
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
        | Options::ENABLE_GFM
        | Options::ENABLE_WIKILINKS
}

/// Byte offset to 1-based line.
pub struct Lines(Vec<usize>);

impl Lines {
    pub fn new(text: &str) -> Lines {
        let mut starts = vec![0];
        starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
        Lines(starts)
    }

    pub fn line(&self, byte: usize) -> usize {
        match self.0.binary_search(&byte) {
            Ok(i) => i + 1,
            Err(i) => i,
        }
    }
}

/// The style a span of text is in: the innermost tags around it.
#[derive(Clone, Default)]
struct Style {
    b: bool,
    i: bool,
    s: bool,
    sup: bool,
    sub: bool,
    link: Option<(String, bool)>,
}

/// A block being built.
struct Block {
    kind: &'static str,
    line: usize,
    end: usize,
    spans: Vec<J>,
    extra: Map<String, J>,
    /// Text of a code, html or metadata block.
    text: String,
}

/// A table being built: rows of cells of spans.
#[derive(Default)]
struct Table {
    align: Vec<J>,
    head: Vec<J>,
    rows: Vec<J>,
    row: Vec<J>,
    in_head: bool,
    line: usize,
}

/// Where a list item is: its bullet waits for the item's first block.
struct Item {
    bullet: String,
    task: Option<bool>,
    used: bool,
}

struct Builder<'a> {
    lines: &'a Lines,
    blocks: Vec<J>,
    cur: Option<Block>,
    styles: Vec<Style>,
    /// Ordered lists' next numbers (None: a bullet list).
    lists: Vec<Option<u64>>,
    items: Vec<Item>,
    quotes: Vec<Option<&'static str>>,
    footnote: Option<String>,
    table: Option<Table>,
    /// Link and image text is gathered here until the tag ends.
    image: Option<(String, String)>,
}

fn heading_level(l: HeadingLevel) -> u8 {
    match l {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

fn alert(k: BlockQuoteKind) -> &'static str {
    match k {
        BlockQuoteKind::Note => "note",
        BlockQuoteKind::Tip => "tip",
        BlockQuoteKind::Important => "important",
        BlockQuoteKind::Warning => "warning",
        BlockQuoteKind::Caution => "caution",
    }
}

/// A heading's anchor as GitHub makes it: lower case, spaces to `-`, other
/// punctuation dropped; letters of every script stay.
pub fn slug(text: &str) -> String {
    let mut s = String::new();
    for c in text.trim().chars() {
        if c.is_alphanumeric() || c == '_' || c == '-' {
            s.extend(c.to_lowercase());
        } else if c.is_whitespace() {
            s.push('-');
        }
    }
    s
}

/// The plain text of a list of spans.
pub fn spans_text(spans: &[J]) -> String {
    spans.iter().filter_map(|s| s["text"].as_str()).collect()
}

impl<'a> Builder<'a> {
    fn style(&self) -> Style {
        self.styles.last().cloned().unwrap_or_default()
    }

    fn push_style(&mut self, f: impl FnOnce(&mut Style)) {
        let mut s = self.style();
        f(&mut s);
        self.styles.push(s);
    }

    /// Start a block, ending any open one (inline text outside a block,
    /// as in a tight list item, gets an implicit paragraph).
    fn open(&mut self, kind: &'static str, line: usize) {
        self.close();
        let mut extra = Map::new();
        if !self.lists.is_empty() {
            extra.insert("indent".into(), json!(self.lists.len()));
        }
        if !self.quotes.is_empty() {
            extra.insert("quote".into(), json!(self.quotes.len()));
            if let Some(a) = self.quotes.iter().rev().flatten().next() {
                extra.insert("alert".into(), json!(a));
            }
        }
        if let Some(it) = self.items.last_mut()
            && !it.used
        {
            it.used = true;
            extra.insert("bullet".into(), json!(it.bullet));
            if let Some(t) = it.task {
                extra.insert("task".into(), json!(t));
            }
        }
        if let Some(f) = self.footnote.take() {
            extra.insert("footnote".into(), json!(f));
        }
        self.cur = Some(Block { kind, line, end: line, spans: vec![], extra, text: String::new() });
    }

    fn close(&mut self) {
        let Some(b) = self.cur.take() else { return };
        let mut m = Map::new();
        m.insert("kind".into(), json!(b.kind));
        m.insert("line".into(), json!(b.line));
        m.insert("end".into(), json!(b.end.max(b.line)));
        match b.kind {
            "code" | "html" | "meta" => {
                m.insert("text".into(), json!(b.text));
            }
            "rule" => {}
            _ => {
                if b.kind == "heading" {
                    m.insert("text".into(), json!(spans_text(&b.spans)));
                }
                m.insert("spans".into(), J::Array(merge_spans(b.spans)));
            }
        }
        if b.kind == "heading" && !b.extra.contains_key("id") {
            let t = m["text"].as_str().unwrap_or_default().to_string();
            m.insert("id".into(), json!(slug(&t)));
        }
        m.extend(b.extra);
        self.blocks.push(J::Object(m));
    }

    fn ensure_block(&mut self, line: usize) {
        if self.cur.is_none() && self.table.is_none() {
            self.open("para", line);
        }
    }

    /// Add a span of inline text in the current style.
    fn span(&mut self, text: &str, line: usize, end: usize, code: bool) {
        if let Some(img) = &mut self.image {
            img.1.push_str(text);
            return;
        }
        let st = self.style();
        let mut m = Map::new();
        m.insert("text".into(), json!(text));
        if st.b {
            m.insert("b".into(), json!(true));
        }
        if st.i {
            m.insert("i".into(), json!(true));
        }
        if st.s {
            m.insert("s".into(), json!(true));
        }
        if st.sup {
            m.insert("sup".into(), json!(true));
        }
        if st.sub {
            m.insert("sub".into(), json!(true));
        }
        if code {
            m.insert("code".into(), json!(true));
        }
        if let Some((href, wiki)) = st.link {
            m.insert("link".into(), json!(href));
            if wiki {
                m.insert("wiki".into(), json!(true));
            }
        }
        self.add(J::Object(m), line, end);
    }

    fn add(&mut self, span: J, line: usize, end: usize) {
        if let Some(t) = &mut self.table {
            if let Some(J::Array(cell)) = t.row.last_mut() {
                cell.push(span);
            }
            return;
        }
        self.ensure_block(line);
        if let Some(b) = &mut self.cur {
            b.spans.push(span);
            b.end = b.end.max(end);
        }
    }

    fn event(&mut self, ev: Event, start: usize, stop: usize) {
        let line = self.lines.line(start);
        let end = self.lines.line(stop.saturating_sub(1).max(start));
        match ev {
            Event::Start(tag) => self.start(tag, line, end),
            Event::End(tag) => self.end(tag, end),
            Event::Text(t) => match &mut self.cur {
                Some(b) if matches!(b.kind, "code" | "html" | "meta") => {
                    b.text.push_str(&t);
                    b.end = b.end.max(end);
                }
                _ => self.span(&t, line, end, false),
            },
            Event::Code(t) => self.span(&t, line, end, true),
            Event::InlineMath(t) | Event::DisplayMath(t) => self.span(&t, line, end, true),
            Event::Html(t) | Event::InlineHtml(t) => match &mut self.cur {
                Some(b) if b.kind == "html" => {
                    b.text.push_str(&t);
                    b.end = b.end.max(end);
                }
                _ => self.span(&t, line, end, true),
            },
            Event::FootnoteReference(label) => {
                let span = json!({"text": format!("[{label}]"), "note": label.to_string(), "sup": true});
                self.add(span, line, end);
            }
            Event::SoftBreak => self.span(" ", line, end, false),
            Event::HardBreak => self.span("\n", line, end, false),
            Event::Rule => {
                self.open("rule", line);
                self.close();
            }
            Event::TaskListMarker(done) => {
                if let Some(it) = self.items.last_mut() {
                    it.task = Some(done);
                }
                // The marker comes inside the item's first paragraph, which
                // may already be open: put the task on it.
                if let Some(b) = &mut self.cur
                    && b.extra.contains_key("bullet")
                {
                    b.extra.insert("task".into(), json!(done));
                }
            }
        }
    }

    fn start(&mut self, tag: Tag, line: usize, end: usize) {
        match tag {
            Tag::Paragraph => {
                if self.table.is_none() && !matches!(&self.cur, Some(b) if b.kind == "para" && b.spans.is_empty()) {
                    self.open("para", line);
                }
            }
            Tag::Heading { level, id, .. } => {
                self.open("heading", line);
                if let Some(b) = &mut self.cur {
                    b.extra.insert("level".into(), json!(heading_level(level)));
                    if let Some(id) = id {
                        b.extra.insert("id".into(), json!(id.to_string()));
                        b.extra.insert("explicit-id".into(), json!(true));
                    }
                }
            }
            Tag::BlockQuote(kind) => {
                self.close();
                self.quotes.push(kind.map(alert));
            }
            Tag::CodeBlock(kind) => {
                self.open("code", line);
                if let (Some(b), CodeBlockKind::Fenced(lang)) = (&mut self.cur, kind) {
                    let lang = lang.split_whitespace().next().unwrap_or_default().to_string();
                    if !lang.is_empty() {
                        b.extra.insert("lang".into(), json!(lang));
                    }
                }
            }
            Tag::HtmlBlock => self.open("html", line),
            Tag::MetadataBlock(kind) => {
                self.open("meta", line);
                if let Some(b) = &mut self.cur {
                    let k = match kind {
                        MetadataBlockKind::YamlStyle => "yaml",
                        MetadataBlockKind::PlusesStyle => "toml",
                    };
                    b.extra.insert("format".into(), json!(k));
                }
            }
            Tag::List(first) => {
                self.close();
                self.lists.push(first);
            }
            Tag::Item => {
                self.close();
                let bullet = match self.lists.last_mut() {
                    Some(Some(n)) => {
                        let b = format!("{n}.");
                        *n += 1;
                        b
                    }
                    _ => "-".to_string(),
                };
                self.items.push(Item { bullet, task: None, used: false });
            }
            Tag::FootnoteDefinition(label) => {
                self.close();
                self.footnote = Some(label.to_string());
            }
            Tag::DefinitionList | Tag::DefinitionListTitle | Tag::DefinitionListDefinition => self.open("para", line),
            Tag::Table(align) => {
                self.close();
                let align = align
                    .iter()
                    .map(|a| {
                        json!(match a {
                            Alignment::None => "none",
                            Alignment::Left => "left",
                            Alignment::Center => "center",
                            Alignment::Right => "right",
                        })
                    })
                    .collect();
                self.table = Some(Table { align, line, ..Table::default() });
            }
            Tag::TableHead => {
                if let Some(t) = &mut self.table {
                    t.in_head = true;
                    t.row.clear();
                }
            }
            Tag::TableRow => {
                if let Some(t) = &mut self.table {
                    t.row.clear();
                }
            }
            Tag::TableCell => {
                if let Some(t) = &mut self.table {
                    t.row.push(J::Array(vec![]));
                }
            }
            Tag::Emphasis => self.push_style(|s| s.i = true),
            Tag::Strong => self.push_style(|s| s.b = true),
            Tag::Strikethrough => self.push_style(|s| s.s = true),
            Tag::Superscript => self.push_style(|s| s.sup = true),
            Tag::Subscript => self.push_style(|s| s.sub = true),
            Tag::Link { link_type, dest_url, .. } => {
                let wiki = matches!(link_type, LinkType::WikiLink { .. });
                let href = dest_url.to_string();
                self.push_style(|s| s.link = Some((href, wiki)));
            }
            Tag::Image { dest_url, .. } => {
                self.ensure_block(line);
                let _ = end;
                self.image = Some((dest_url.to_string(), String::new()));
            }
        }
    }

    fn end(&mut self, tag: TagEnd, end: usize) {
        match tag {
            TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::CodeBlock | TagEnd::HtmlBlock | TagEnd::MetadataBlock(_) => {
                if let Some(b) = &mut self.cur {
                    b.end = b.end.max(end);
                }
                if self.table.is_none() {
                    self.close();
                }
            }
            TagEnd::DefinitionList | TagEnd::DefinitionListTitle | TagEnd::DefinitionListDefinition => self.close(),
            TagEnd::BlockQuote(_) => {
                self.close();
                self.quotes.pop();
            }
            TagEnd::List(_) => {
                self.close();
                self.lists.pop();
            }
            TagEnd::Item => {
                // An empty item still shows its bullet.
                if self.items.last().is_some_and(|i| !i.used) {
                    self.open("para", end);
                }
                self.close();
                self.items.pop();
            }
            TagEnd::FootnoteDefinition => {
                self.close();
                self.footnote = None;
            }
            TagEnd::Table => {
                if let Some(t) = self.table.take() {
                    let mut m = Map::new();
                    m.insert("kind".into(), json!("table"));
                    m.insert("line".into(), json!(t.line));
                    m.insert("end".into(), json!(end.max(t.line)));
                    m.insert("align".into(), J::Array(t.align));
                    m.insert("head".into(), J::Array(t.head));
                    m.insert("rows".into(), J::Array(t.rows));
                    if !self.lists.is_empty() {
                        m.insert("indent".into(), json!(self.lists.len()));
                    }
                    if !self.quotes.is_empty() {
                        m.insert("quote".into(), json!(self.quotes.len()));
                    }
                    self.blocks.push(J::Object(m));
                }
            }
            TagEnd::TableHead => {
                if let Some(t) = &mut self.table {
                    let row = std::mem::take(&mut t.row).into_iter().map(merge_cell).collect();
                    t.head = row;
                    t.in_head = false;
                }
            }
            TagEnd::TableRow => {
                if let Some(t) = &mut self.table
                    && !t.in_head
                {
                    let row = std::mem::take(&mut t.row).into_iter().map(merge_cell).collect();
                    t.rows.push(J::Array(row));
                }
            }
            TagEnd::TableCell => {}
            TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough | TagEnd::Superscript | TagEnd::Subscript | TagEnd::Link => {
                self.styles.pop();
            }
            TagEnd::Image => {
                if let Some((src, alt)) = self.image.take() {
                    let mut span = json!({"text": alt, "image": src});
                    if let Some((href, _)) = self.style().link {
                        span["link"] = json!(href);
                    }
                    self.add(span, end, end);
                }
            }
        }
    }
}

fn merge_cell(c: J) -> J {
    match c {
        J::Array(spans) => J::Array(merge_spans(spans)),
        other => other,
    }
}

/// Join neighbouring spans that have the same style (a soft break makes
/// a new text event, so a paragraph would otherwise be a span per line).
fn merge_spans(spans: Vec<J>) -> Vec<J> {
    let mut out: Vec<J> = Vec::with_capacity(spans.len());
    for s in spans {
        if let (Some(J::Object(last)), J::Object(cur)) = (out.last_mut(), &s) {
            let same = last.len() == cur.len()
                && !last.contains_key("image")
                && !cur.contains_key("image")
                && !last.contains_key("note")
                && !cur.contains_key("note")
                && cur.iter().all(|(k, v)| k == "text" || last.get(k) == Some(v));
            if same {
                let t = format!("{}{}", last["text"].as_str().unwrap_or_default(), cur["text"].as_str().unwrap_or_default());
                last.insert("text".into(), json!(t));
                continue;
            }
        }
        out.push(s);
    }
    out
}

/// A Markdown document's blocks, as JSON.
pub fn blocks(text: &str) -> Vec<J> {
    let lines = Lines::new(text);
    let mut b = Builder {
        lines: &lines,
        blocks: vec![],
        cur: None,
        styles: vec![],
        lists: vec![],
        items: vec![],
        quotes: vec![],
        footnote: None,
        table: None,
        image: None,
    };
    for (ev, range) in Parser::new_ext(text, options()).into_offset_iter() {
        b.event(ev, range.start, range.end);
    }
    b.close();
    // Unique ids, as md-page gives the headings in its HTML.
    let mut ids = crate::page::Ids::default();
    for blk in b.blocks.iter_mut().filter(|blk| blk["kind"] == "heading") {
        let explicit = blk.get("explicit-id").is_some();
        let id = blk["id"].as_str().unwrap_or_default().to_string();
        let id = if explicit { ids.next(Some(&id), "") } else { ids.next(None, blk["text"].as_str().unwrap_or_default()) };
        if let J::Object(m) = blk {
            m.remove("explicit-id");
            m.insert("id".into(), json!(id));
        }
    }
    b.blocks
}

/// The headings: `{"level" "text" "line" "id"}` each.
pub fn outline(blocks: &[J]) -> Vec<J> {
    blocks
        .iter()
        .filter(|b| b["kind"] == "heading")
        .map(|b| json!({"level": b["level"], "text": b["text"], "line": b["line"], "id": b["id"]}))
        .collect()
}

/// Every link and image: `{"href" "text" "line"}`, with `"wiki"` true for
/// `[[wiki links]]` and `"image"` true for images.
pub fn links(blocks: &[J]) -> Vec<J> {
    let mut out = vec![];
    let mut each = |spans: &J, line: &J| {
        let mut prev: Option<String> = None;
        for s in spans.as_array().into_iter().flatten() {
            if let Some(src) = s["image"].as_str() {
                out.push(json!({"href": src, "text": s["text"], "line": line, "image": true}));
                prev = None;
            } else if let Some(h) = s["link"].as_str() {
                // One link may be several spans (a bold word inside it).
                if prev.as_deref() == Some(h) {
                    if let Some(J::Object(last)) = out.last_mut() {
                        let t = format!("{}{}", last["text"].as_str().unwrap_or_default(), s["text"].as_str().unwrap_or_default());
                        last.insert("text".into(), json!(t));
                    }
                    continue;
                }
                let mut l = json!({"href": h, "text": s["text"], "line": line});
                if s["wiki"] == true {
                    l["wiki"] = json!(true);
                }
                out.push(l);
                prev = Some(h.to_string());
            } else {
                prev = None;
            }
        }
    };
    for b in blocks {
        each(&b["spans"], &b["line"]);
        for row in b["head"].as_array().into_iter().chain(b["rows"].as_array().into_iter().flatten().filter_map(|r| r.as_array())) {
            for cell in row.iter() {
                each(cell, &b["line"]);
            }
        }
    }
    out
}

/// The document's text without markup: one line per block (code blocks
/// keep their lines, table cells are joined by tabs).
pub fn plain(blocks: &[J]) -> String {
    let mut out: Vec<String> = vec![];
    for b in blocks {
        match b["kind"].as_str() {
            Some("code") | Some("html") => out.push(b["text"].as_str().unwrap_or_default().trim_end_matches('\n').to_string()),
            Some("meta") | Some("rule") => {}
            Some("table") => {
                let rows = b["head"].as_array().map(|h| vec![J::Array(h.clone())]).unwrap_or_default();
                for row in rows.iter().chain(b["rows"].as_array().into_iter().flatten()) {
                    let cells: Vec<String> =
                        row.as_array().into_iter().flatten().map(|c| spans_text(c.as_array().map(Vec::as_slice).unwrap_or(&[]))).collect();
                    out.push(cells.join("\t"));
                }
            }
            _ => out.push(spans_text(b["spans"].as_array().map(Vec::as_slice).unwrap_or(&[]))),
        }
    }
    out.join("\n")
}

/// The document as HTML, as pulldown-cmark writes it.
pub fn html(text: &str) -> String {
    let mut out = String::new();
    pulldown_cmark::html::push_html(&mut out, Parser::new_ext(text, options()));
    out
}
