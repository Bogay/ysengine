//! md-parse's blocks and md-search's hits on small documents.
use gay_markdown::{parse, search};
use serde_json::{Value as J, json};

fn blocks(t: &str) -> Vec<J> {
    parse::blocks(t)
}

#[test]
fn headings_paragraphs_and_styles() {
    let b = blocks("# Garden 庭\n\nSome **bold** and *it* and `code` and ~~gone~~.\nNext line.\n");
    assert_eq!(b[0]["kind"], "heading");
    assert_eq!(b[0]["level"], 1);
    assert_eq!(b[0]["text"], "Garden 庭");
    assert_eq!(b[0]["id"], "garden-庭");
    assert_eq!(b[0]["line"], 1);
    assert_eq!(b[1]["kind"], "para");
    assert_eq!(b[1]["line"], 3);
    assert_eq!(b[1]["end"], 4);
    let s = &b[1]["spans"];
    assert_eq!(s[0], json!({"text": "Some "}));
    assert_eq!(s[1], json!({"text": "bold", "b": true}));
    assert_eq!(s[3], json!({"text": "it", "i": true}));
    assert_eq!(s[5], json!({"text": "code", "code": true}));
    assert_eq!(s[7], json!({"text": "gone", "s": true}));
    // The soft break joins the lines with a space, in one span.
    assert_eq!(s[8], json!({"text": ". Next line."}));
}

#[test]
fn lists_and_tasks() {
    let b = blocks("- [ ] buy 茶\n- [x] water\n  - nested\n\n3. three\n4. four\n");
    assert_eq!(b[0]["bullet"], "-");
    assert_eq!(b[0]["task"], false);
    assert_eq!(b[0]["indent"], 1);
    assert_eq!(parse::spans_text(b[0]["spans"].as_array().unwrap()), "buy 茶");
    assert_eq!(b[1]["task"], true);
    assert_eq!(b[1]["line"], 2);
    assert_eq!(b[2]["indent"], 2);
    assert_eq!(b[2]["bullet"], "-");
    assert!(b[2].get("task").is_none());
    assert_eq!(b[3]["bullet"], "3.");
    assert_eq!(b[4]["bullet"], "4.");
    assert_eq!(b[4]["line"], 6);
}

#[test]
fn loose_list_items_and_quotes() {
    let b = blocks("- one\n\n  more\n- two\n\n> [!NOTE]\n> quoted *text*\n>\n> > deeper\n");
    assert_eq!(b[0]["bullet"], "-");
    assert!(b[1].get("bullet").is_none());
    assert_eq!(b[1]["indent"], 1);
    assert_eq!(b[2]["bullet"], "-");
    assert_eq!(b[3]["quote"], 1);
    assert_eq!(b[3]["alert"], "note");
    assert_eq!(b[4]["quote"], 2);
}

#[test]
fn code_tables_rules_and_meta() {
    let b = blocks("---\ntags: [a, b]\n---\n\n```rust title\nfn main() {}\n```\n\n| a | b |\n|:--|--:|\n| 1 | **2** |\n\n***\n");
    assert_eq!(b[0]["kind"], "meta");
    assert_eq!(b[0]["text"], "tags: [a, b]\n");
    assert_eq!(b[1]["kind"], "code");
    assert_eq!(b[1]["lang"], "rust");
    assert_eq!(b[1]["text"], "fn main() {}\n");
    assert_eq!(b[1]["line"], 5);
    assert_eq!(b[1]["end"], 7);
    assert_eq!(b[2]["kind"], "table");
    assert_eq!(b[2]["align"], json!(["left", "right"]));
    assert_eq!(b[2]["head"], json!([[{"text": "a"}], [{"text": "b"}]]));
    assert_eq!(b[2]["rows"], json!([[[{"text": "1"}], [{"text": "2", "b": true}]]]));
    assert_eq!(b[3]["kind"], "rule");
}

#[test]
fn links_wiki_images_and_footnotes() {
    let b = blocks("See [[Tea Notes]] and [the **site**](https://x.org) ![cat](cat.png).[^1]\n\n[^1]: A note.\n");
    let links = parse::links(&b);
    assert_eq!(links[0], json!({"href": "Tea Notes", "text": "Tea Notes", "line": 1, "wiki": true}));
    assert_eq!(links[1], json!({"href": "https://x.org", "text": "the site", "line": 1}));
    assert_eq!(links[2], json!({"href": "cat.png", "text": "cat", "line": 1, "image": true}));
    let s = b[0]["spans"].as_array().unwrap();
    assert!(s.iter().any(|x| x["note"] == "1"));
    assert_eq!(b[1]["footnote"], "1");
}

#[test]
fn plain_outline_and_html() {
    let t = "# A\n\ntext *x*\n\n## B\n\n- item\n";
    let b = blocks(t);
    assert_eq!(parse::plain(&b), "A\ntext x\nB\nitem");
    assert_eq!(parse::outline(&b), vec![json!({"level": 1, "text": "A", "line": 1, "id": "a"}), json!({"level": 2, "text": "B", "line": 5, "id": "b"})]);
    assert!(parse::html(t).contains("<h2>B</h2>"));
}

#[test]
fn weird_input_never_panics() {
    for t in ["", "\n\n", "- ", "> ", "|a|\n|-|", "[[", "```", "\r\n# x\r\n", "- [ ]", "1.\n2.", "![](", "<div>\n", "[^x]: y", "* * *"] {
        let b = blocks(t);
        let _ = parse::plain(&b);
        let _ = parse::links(&b);
    }
}

fn docs() -> Vec<(String, String)> {
    vec![
        ("tea".into(), "# Tea\nGreen tea 綠茶 is nice.\nＴＥＡ time\n".into()),
        ("garden".into(), "Plant tea in the 庭.\n".into()),
        ("other".into(), "nothing".into()),
    ]
}

#[test]
fn search_folds_and_ranks() {
    let o = search::Opts { max_hits: 5, limit: 50, context: 6 };
    let r = search::search(&docs(), "TEA", &o);
    assert_eq!(r.len(), 2);
    assert_eq!(r[0]["name"], "tea");
    assert_eq!(r[0]["title"], true);
    assert_eq!(r[0]["count"], 3);
    assert_eq!(r[0]["hits"][1], json!({"line": 2, "col": 6, "len": 3, "snippet": "Green tea 綠茶 is…", "at": 6}));
    assert_eq!(r[0]["hits"][2]["line"], 3);
    // Every word must be in the note; CJK needs no spaces.
    let r = search::search(&docs(), "tea 庭", &o);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0]["name"], "garden");
    let r = search::search(&docs(), "綠", &o);
    assert_eq!(r[0]["hits"][0]["col"], 10);
    assert!(search::search(&docs(), "  ", &o).is_empty());
    assert_eq!(search::search(&docs(), "\"green tea\"", &o).len(), 1);
}

#[test]
fn word_counts() {
    assert_eq!(search::words("Hello world, 你好！"), json!({"words": 4, "chars": 14, "cjk": 2, "lines": 1}));
    assert_eq!(search::words(""), json!({"words": 0, "chars": 0, "cjk": 0, "lines": 0}));
}

/// How long md-parse and md-search take on a long note (printed, not
/// checked: `cargo test -p gay-markdown --release -- --nocapture timing`).
#[test]
fn timing() {
    let mut t = String::from("# Stress\n\n");
    for i in 0..1000 {
        t.push_str(&format!("- [ ] line {i} with **bold** 綠茶 and [[Welcome]] `code` 抹茶の庭\n"));
    }
    let start = std::time::Instant::now();
    let b = blocks(&t);
    let parse = start.elapsed();
    let docs = vec![("s".to_string(), t.clone())];
    let start = std::time::Instant::now();
    let r = search::search(&docs, "綠茶 welcome", &search::Opts { max_hits: 5, limit: 50, context: 24 });
    let find = start.elapsed();
    assert_eq!(b.len(), 1001);
    assert_eq!(r[0]["count"], 2000);
    println!("1,000 lines: md-parse {parse:?}, md-search {find:?}");
}

#[test]
fn heading_ids_are_unique() {
    let b = blocks("# A\n\n# A\n\n# B {#a-1}\n\n# A\n");
    let ids: Vec<_> = b.iter().map(|h| h["id"].as_str().unwrap()).collect();
    // An id written as {#id} is kept as written, even when a slug took it.
    assert_eq!(ids, ["a", "a-1", "a-1", "a-2"]);
    assert!(b.iter().all(|h| h.get("explicit-id").is_none()));
}
