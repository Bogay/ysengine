//! A save over a YAML file that is there: only what changed is written again.
//!
//! The rest keeps its text: comments, blank lines, key order, quotes and what
//! stands on one line. An entity that changed keeps the lines of its own that
//! did not, and one written as `- {id: a, pos: [1, 2]}` stays on one line.
//!
//! The text is cut into the entries of its block maps and sequences by
//! indentation. Each piece is parsed alone and has to give the value it stands
//! for, and the whole result has to give the new data: anything this can't
//! follow (an anchor, a flow map over several lines, a document marker) is
//! written by yaml_out.rs instead, one value or the whole file.

#![expect(clippy::indexing_slicing, clippy::string_slice, reason = "every index here is into the lines and entries this file cut itself, and the fuzz target for saves over a file runs it")]

use crate::load::{load, yaml_order, Order, Yaml};
use crate::yaml_out::{block_entry, block_item, inline, is_flow, keys_by, number};
use serde_json::{Map, Value};
use std::collections::HashMap;

/// A changed value that was on one line stays there up to this width.
const WIDTH: usize = 120;

/// `new` written over a file with the text `old`; None when this can't follow
/// the text.
pub fn patch_yaml(old: &str, new: &Value) -> Option<String> {
    if old.contains('\r') {
        return None;
    }
    let was = parse(old)?;
    if same(&was, new) {
        return Some(old.to_string());
    }
    let lines: Vec<&str> = old.lines().collect();
    let text = node(&lines, 0, &was, new, &yaml_order(old)?)?.join("\n") + "\n";
    same(&parse(&text)?, new).then_some(text)
}

fn parse(text: &str) -> Option<Value> {
    load::<Yaml>(text).ok().map(|y| y.0)
}

/// Equal as the file would show it: 2.0 is 2.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => number(x) == number(y),
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same(x, y)),
        (Value::Object(x), Value::Object(y)) => x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w))),
        _ => a == b,
    }
}

/// One entry of a block map or sequence: the comments and blank lines above
/// it, and its own lines.
struct Piece<'a> {
    lead: Vec<&'a str>,
    body: Vec<&'a str>,
    value: Value,
}

fn indent_of(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

/// A blank line or a comment.
fn is_note(line: &str) -> bool {
    let t = line.trim_start();
    t.is_empty() || t.starts_with('#')
}

/// The entries at `indent`, and the comments after the last one.
fn split<'a>(lines: &[&'a str], indent: usize, seq: bool) -> Option<(Vec<Piece<'a>>, Vec<&'a str>)> {
    let starts: Vec<usize> = (0..lines.len())
        .filter(|&i| {
            let l = lines[i];
            let dash = l.trim_start() == "-" || l.trim_start().starts_with("- ");
            !is_note(l) && indent_of(l) == indent && dash == seq
        })
        .collect();
    // The notes just above line `end` that stand no deeper than the entries.
    let notes_from = |end: usize, floor: usize| {
        let mut at = end;
        while at > floor && is_note(lines[at - 1]) && (lines[at - 1].trim().is_empty() || indent_of(lines[at - 1]) <= indent) {
            at -= 1;
        }
        at
    };
    let first = *starts.first()?;
    if lines[..first].iter().any(|l| !is_note(l)) || lines[first][indent..].starts_with(['{', '[']) {
        return None;
    }
    let mut out = Vec::new();
    let mut lead = lines[..first].to_vec();
    for (n, &s) in starts.iter().enumerate() {
        let next = starts.get(n + 1).copied().unwrap_or(lines.len());
        let end = notes_from(next, s + 1);
        let body = lines[s..end].to_vec();
        let value = parse(&(body.join("\n") + "\n"))?;
        out.push(Piece { lead: std::mem::replace(&mut lead, lines[end..next].to_vec()), body, value });
    }
    Some((out, lead))
}

/// The lines of the block collection at `indent`, now `new`.
fn node(lines: &[&str], indent: usize, was: &Value, new: &Value, order: &Order) -> Option<Vec<String>> {
    match (was, new) {
        (Value::Object(w), Value::Object(n)) if !n.is_empty() => map(lines, indent, w, n, order),
        (Value::Array(w), Value::Array(n)) if !n.is_empty() => seq(lines, indent, w, n, order),
        _ => None,
    }
}

/// What stays of the comments above an entry that goes: those a blank line
/// sets apart from it, which are about more than the entry.
fn kept_lead<'a>(lead: &[&'a str]) -> Vec<&'a str> {
    let end = lead.iter().rposition(|l| l.trim().is_empty()).map_or(0, |i| i + 1);
    if lead[..end].iter().any(|l| !l.trim().is_empty()) {
        lead[..end].to_vec()
    } else {
        Vec::new()
    }
}

/// Hands the comments that stay from the entries that go (`gone`) to the next
/// entry that stays, or to the end.
fn pass_leads<'a>(pieces: &mut [Piece<'a>], tail: &mut Vec<&'a str>, gone: impl Fn(usize) -> bool) {
    let mut carry: Vec<&'a str> = Vec::new();
    for (i, p) in pieces.iter_mut().enumerate() {
        let lead = std::mem::take(&mut p.lead);
        if gone(i) {
            carry.extend(kept_lead(&lead));
        } else {
            p.lead = std::mem::take(&mut carry);
            p.lead.extend(lead);
        }
    }
    carry.append(tail);
    *tail = carry;
}

fn push(out: &mut Vec<String>, lines: &[&str]) {
    out.extend(lines.iter().map(|l| l.to_string()));
}

fn text_lines(text: String) -> Vec<String> {
    text.lines().map(str::to_string).collect()
}

fn map(lines: &[&str], indent: usize, was: &Map<String, Value>, new: &Map<String, Value>, order: &Order) -> Option<Vec<String>> {
    let (mut pieces, mut tail) = split(lines, indent, false)?;
    let mut names = Vec::new();
    for p in &pieces {
        let m = p.value.as_object().filter(|m| m.len() == 1)?;
        let (k, v) = m.iter().next()?;
        if !same(v, was.get(k)?) {
            return None;
        }
        names.push(k.clone());
    }
    if names.len() != was.len() {
        return None;
    }
    let mut out = Vec::new();
    // The comment at the top of the file is about the file, not its first key.
    if indent == 0 && !new.contains_key(&names[0]) {
        push(&mut out, &std::mem::take(&mut pieces[0].lead));
    }
    pass_leads(&mut pieces, &mut tail, |i| !new.contains_key(&names[i]));
    for (p, k) in pieces.iter().zip(&names) {
        let Some(v) = new.get(k) else { continue };
        push(&mut out, &p.lead);
        if same(&was[k], v) {
            push(&mut out, &p.body);
        } else {
            out.extend(entry(&p.body, indent, k, &was[k], v, order.key(k)));
        }
    }
    for k in keys_by(new, order).into_iter().filter(|k| !was.contains_key(*k)) {
        out.extend(fresh_entry(k, &new[k], indent, order.key(k)));
    }
    push(&mut out, &tail);
    Some(out)
}

fn fresh_entry(k: &str, v: &Value, indent: usize, order: &Order) -> Vec<String> {
    let mut s = String::new();
    block_entry(k, v, indent, order, &mut s);
    text_lines(s)
}

/// A map entry whose value changed.
fn entry(body: &[&str], indent: usize, k: &str, was: &Value, new: &Value, order: &Order) -> Vec<String> {
    changed_entry(body, k, was, new, order).unwrap_or_else(|| fresh_entry(k, new, indent, order))
}

fn changed_entry(body: &[&str], k: &str, was: &Value, new: &Value, order: &Order) -> Option<Vec<String>> {
    let line = body[0];
    // The colon after the key, which may be quoted.
    let colon = line.match_indices(':').map(|(i, _)| i).find(|&i| {
        matches!(line.as_bytes().get(i + 1), None | Some(b' '))
            && parse(&format!("{}: 0", &line[..i])).is_some_and(|v| v.as_object().is_some_and(|m| m.len() == 1 && m.contains_key(k)))
    })?;
    if is_note(&line[colon + 1..]) {
        let rest = &body[1..];
        let at = indent_of(rest.iter().find(|l| !is_note(l))?);
        let mut out = vec![line.to_string()];
        out.extend(node(rest, at, was, new, order)?);
        return Some(out);
    }
    one_line(body, colon + 1, new, order)
}

/// A value on one line, from byte `at` of it, written again on that line with
/// the comment after it.
fn one_line(body: &[&str], at: usize, new: &Value, order: &Order) -> Option<Vec<String>> {
    let [line] = body else { return None };
    let whole = parse(line)?;
    let note = line
        .match_indices(" #")
        .map(|(i, _)| i)
        .find(|&i| i >= at && parse(&line[..i]).is_some_and(|v| same(&v, &whole)))
        .unwrap_or(line.len());
    let note = &line[line[..note].trim_end().len()..];
    let text = format!("{} {}{}", &line[..at], inline(new, order), note.trim_end());
    // An empty [] says nothing about how its items should stand.
    let old = line[at..].trim_start();
    let collection = old.starts_with(['{', '[']) && !old.starts_with("[]") && !old.starts_with("{}");
    (is_flow(new) || (collection && text.len() <= WIDTH.max(line.len()))).then(|| vec![text])
}

fn seq(lines: &[&str], indent: usize, was: &[Value], new: &[Value], order: &Order) -> Option<Vec<String>> {
    let (mut pieces, mut tail) = split(lines, indent, true)?;
    let read = |p: &Piece, w: &Value| p.value.as_array().is_some_and(|a| a.len() == 1 && same(&a[0], w));
    if pieces.len() != was.len() || !pieces.iter().zip(was).all(|(p, w)| read(p, w)) {
        return None;
    }
    let from = matches(was, new);
    let mut stays = vec![false; was.len()];
    from.iter().flatten().for_each(|&i| stays[i] = true);
    pass_leads(&mut pieces, &mut tail, |i| !stays[i]);
    // A new item is written as the last one is: on one line or not.
    let short = pieces.last().is_some_and(|p| p.body.len() == 1 && p.body[0].trim_start_matches([' ', '-']).starts_with('{'));
    let mut out = Vec::new();
    for (item, i) in new.iter().zip(from) {
        let Some(i) = i else {
            let line = format!("{}- {}", " ".repeat(indent), inline(item, &Order::Leaf));
            if short && line.len() <= WIDTH {
                out.push(line);
            } else {
                out.extend(fresh_item(item, indent, &Order::Leaf));
            }
            continue;
        };
        let p = &pieces[i];
        push(&mut out, &p.lead);
        if same(&was[i], item) {
            push(&mut out, &p.body);
        } else {
            let sub = match order {
                Order::List(items) => items.get(i).map_or(&Order::Leaf, |(_, o)| o),
                _ => &Order::Leaf,
            };
            out.extend(changed_item(&p.body, indent, &was[i], item, sub).unwrap_or_else(|| fresh_item(item, indent, sub)));
        }
    }
    push(&mut out, &tail);
    Some(out)
}

fn fresh_item(v: &Value, indent: usize, order: &Order) -> Vec<String> {
    let mut s = String::new();
    block_item(v, indent, order, &mut s);
    text_lines(s)
}

fn changed_item(body: &[&str], indent: usize, was: &Value, new: &Value, order: &Order) -> Option<Vec<String>> {
    // The item without its dash is a block of its own, further in.
    let first = format!("{} {}", &body[0][..indent], &body[0][indent + 1..]);
    if is_note(&first) {
        return None;
    }
    let mut inner = vec![first.as_str()];
    inner.extend(&body[1..]);
    if let Some(mut out) = node(&inner, indent_of(&first), was, new, order) {
        if out[0].len() <= indent + 1 {
            return None;
        }
        out[0].replace_range(indent..indent + 1, "-");
        return Some(out);
    }
    if was.is_object() && !first.trim_start().starts_with('{') {
        return None;
    }
    one_line(body, indent + 1, new, order)
}

/// For each new item, the old one it was: by `id`; without one, by what the
/// lists start and end with in common; else by place, when they are as long.
fn matches(was: &[Value], new: &[Value]) -> Vec<Option<usize>> {
    let id = |v: &Value| v.get("id").and_then(Value::as_str).map(str::to_string);
    let mut ids: HashMap<String, usize> = HashMap::new();
    for (i, w) in was.iter().enumerate() {
        if let Some(k) = id(w) {
            ids.entry(k).or_insert(i);
        }
    }
    let mut from: Vec<Option<usize>> = new.iter().map(|v| id(v).and_then(|k| ids.remove(&k))).collect();
    let mut used = vec![false; was.len()];
    from.iter().flatten().for_each(|&i| used[i] = true);
    let mut olds: Vec<usize> = (0..was.len()).filter(|&i| !used[i]).collect();
    let mut news: Vec<usize> = (0..new.len()).filter(|&j| from[j].is_none()).collect();
    let head = olds.iter().zip(&news).take_while(|&(&i, &j)| same(&was[i], &new[j])).count();
    for (i, j) in olds.drain(..head).zip(news.drain(..head)) {
        from[j] = Some(i);
    }
    let end = olds.iter().rev().zip(news.iter().rev()).take_while(|&(&i, &j)| same(&was[i], &new[j])).count();
    let (olds_end, news_end) = (olds.split_off(olds.len() - end), news.split_off(news.len() - end));
    for (i, j) in olds_end.into_iter().zip(news_end) {
        from[j] = Some(i);
    }
    if was.len() == new.len() {
        for (i, j) in olds.into_iter().zip(news) {
            from[j] = Some(i);
        }
    }
    from
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const CELLAR: &str = "\
# A dark cellar.
# Two lines about it.
size: [640, 360]   # the screen
ambient: \"#262630\"

entities:
- {id: floor, pos: [320.0, 180], look: {rect: [640, 360], color: '#8a7a68'}}
# the way out
- {id: door, pos: [10, 20], tags: [exit]}   # locked

# ---- lights

- id: torch
  pos: [60, 300]
  look:
  # the flame
  - {circle: 5, color: '#ffc061'}
  - light: 90   # px
    color: '#ffb45a'
# the end
joints: []
";

    /// `edit` on the text's data, saved over the text.
    fn after(text: &str, edit: impl Fn(&mut Value)) -> String {
        let mut v = parse(text).unwrap();
        edit(&mut v);
        let out = patch_yaml(text, &v).expect("patched");
        assert!(same(&parse(&out).unwrap(), &v));
        out
    }

    fn cellar(edit: impl Fn(&mut Value), swaps: &[(&str, &str)]) {
        let mut want = CELLAR.to_string();
        for (a, b) in swaps {
            assert_eq!(want.matches(a).count(), 1, "{a}");
            want = want.replace(a, b);
        }
        assert_eq!(after(CELLAR, edit), want);
    }

    #[test]
    fn only_what_changed_is_written_again() {
        cellar(|_| {}, &[]);
        cellar(|v| v["entities"][0]["pos"] = json!([1, 2.5]), &[("[320.0, 180]", "[1, 2.5]")]);
        cellar(|v| v["entities"][1]["pos"] = json!([1, 2]), &[("[10, 20]", "[1, 2]")]);
        cellar(|v| v["entities"][2]["look"][1]["light"] = json!(200), &[("light: 90", "light: 200")]);
        cellar(|v| v["size"] = json!([1, 2]), &[("[640, 360]   #", "[1, 2]   #")]);
        cellar(|v| v["entities"][2]["rot"] = json!(1), &[("color: '#ffb45a'\n", "color: '#ffb45a'\n  rot: 1\n")]);
        cellar(|v| v["entities"][2]["id"] = json!("lamp"), &[("id: torch", "id: lamp")]);
        cellar(|v| v["joints"] = json!([{"a": "x", "to": [1, 2]}]), &[("joints: []", "joints:\n- a: x\n  to: [1, 2]")]);
    }

    #[test]
    fn entries_come_and_go_with_their_comments() {
        let add = |v: &mut Value| v["entities"].as_array_mut().unwrap().push(json!({"id": "new", "pos": [1, 2]}));
        cellar(add, &[("color: '#ffb45a'\n", "color: '#ffb45a'\n- id: new\n  pos: [1, 2]\n")]);
        let del = |i: usize| move |v: &mut Value| drop(v["entities"].as_array_mut().unwrap().remove(i));
        cellar(del(1), &[("# the way out\n- {id: door, pos: [10, 20], tags: [exit]}   # locked\n", "")]);
        // A heading set apart by a blank line stays.
        let torch = &CELLAR[CELLAR.find("- id: torch").unwrap()..CELLAR.find("# the end").unwrap()];
        cellar(del(2), &[(torch, "")]);
        // The file's own comment outlives its first key.
        cellar(|v| drop(v.as_object_mut().unwrap().remove("size")), &[("size: [640, 360]   # the screen\n", "")]);
        // Items that move take their comments along.
        let out = after("# all\nentities:\n# one\n- {id: a, x: 1}\n# two\n- {id: b, x: 2}\n", |v| v["entities"].as_array_mut().unwrap().reverse());
        assert_eq!(out, "# all\nentities:\n# two\n- {id: b, x: 2}\n# one\n- {id: a, x: 1}\n");
        // A new item follows the last one's style.
        let out = after("entities:\n  - {id: a, look: {rect: [1, 2]}}\n", |v| v["entities"].as_array_mut().unwrap().push(json!({"id": "b", "look": {"rect": [3, 4]}})));
        assert_eq!(out, "entities:\n  - {id: a, look: {rect: [1, 2]}}\n  - {id: b, look: {rect: [3, 4]}}\n");
    }

    #[test]
    fn lists_without_ids_are_matched_by_what_stays() {
        let t = "rows:\n- abc   # top\n- def\n- ghi # low\n";
        assert_eq!(after(t, |v| v["rows"][1] = json!("xyz")), t.replace("def", "xyz"));
        assert_eq!(after(t, |v| drop(v["rows"].as_array_mut().unwrap().remove(1))), t.replace("- def\n", ""));
        assert_eq!(after(t, |v| v["rows"].as_array_mut().unwrap().insert(1, json!("new"))), t.replace("- def", "- new\n- def"));
        assert_eq!(after("- - 1\n  - 2 # b\n- 3\n", |v| v[0][0] = json!(5)), "- - 5\n  - 2 # b\n- 3\n");
    }

    #[test]
    fn text_it_cannot_follow_is_written_whole_or_in_part() {
        // Block text and a flow map over lines: only that value is written again.
        let t = "# a\ntext: |\n  one\n  # not a comment\nm: {a: 1,\n  b: {c: 2}}\nz: 1 # z\n";
        assert_eq!(after(t, |v| v["z"] = json!(2)), t.replace("z: 1", "z: 2"));
        assert_eq!(after(t, |v| v["text"] = json!("x")), t.replace("|\n  one\n  # not a comment\n", "x\n"));
        assert_eq!(after(t, |v| v["m"]["b"]["c"] = json!(3)), t.replace(" {a: 1,\n  b: {c: 2}}", "\n  a: 1\n  b: {c: 3}"));
        // An alias, a document marker, Windows line ends, no map at all: the caller writes the file.
        for t in ["a: &x [1]\nb: *x\nc: 1\n", "---\nc: 1\n", "c: 1\r\n", "{c: 1}\n", "", "# only\n"] {
            assert_eq!(patch_yaml(t, &json!({"c": 2})), None, "{t:?}");
        }
        assert_eq!(patch_yaml("a: 1\n", &json!({})), None);
        assert_eq!(patch_yaml("a: 1\n", &json!([1])), None);
    }

    /// Every pair of these documents: the data is always the new one's.
    #[test]
    fn any_change_reads_back_as_the_new_data() {
        let docs = [
            CELLAR,
            "entities:\n- id: torch\n  pos: [1, 2]\n- {id: floor}\njoints:\n  a: 1\n",
            "'odd: key': 1\n\"b # c\": '# not'\nentities: {a: [1, {b: c}]}\n",
            "entities: 'text # here' # there\nsize:\n",
            "entities:\n-\n  id: door\n  tags:\n    - a\n    - b\n-   id: x\n    k: null\n",
            "entities:\n  # deep\n  - id: floor\n    # first\n    look: {a: 1}\n\n\n",
        ];
        for a in docs {
            for b in docs {
                let v = parse(b).unwrap();
                if let Some(out) = patch_yaml(a, &v) {
                    assert!(same(&parse(&out).unwrap(), &v), "{a}\n{b}\n{out}");
                    assert_eq!(patch_yaml(&out, &v).as_deref(), Some(out.as_str()));
                }
            }
        }
    }
}
