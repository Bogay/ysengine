//! The ui a game describes, as plain YS data, turned into ratatui calls.
//!
//! A node is a map whose one "kind" key says what it is, as a draw command's
//! does (`rect:`, `text:`):
//!
//! - a layout, `rows: [...]` or `cols: [...]` (the constraints), with
//!   `children`, one node per constraint (fewer leaves the rest empty);
//! - a widget: `paragraph`, `list`, `clear` or `block`.
//!
//! Any node takes `id` (the game finds its area and state by it), `area:
//! [col row w h]` (drawn there, after the rest, for popups) and `block`
//! (a border and title around it). nil is an empty node.

use crate::read::{self, Fields, cells, count, show, style_of};
use ratatui_core::layout::{Alignment, Constraint, Flex, Layout, Rect};
use ratatui_core::terminal::Frame;
use ratatui_widgets::block::{Block, Padding};
use ratatui_widgets::borders::{BorderType, Borders};
use ratatui_widgets::clear::Clear;
use ratatui_widgets::list::{List, ListDirection, ListItem, ListState};
use ratatui_widgets::paragraph::{Paragraph, Wrap};
use ysc::eval::{R, err};
use ysc::value::Value;

/// How deep nodes may nest.
const MAX_DEPTH: usize = 64;

/// What a frame leaves behind besides its cells: each `id`'s area and each
/// stateful widget's state after drawing, in the order they were drawn.
#[derive(Default)]
pub struct Out {
    /// (id, area, layer): the layer is 0 for the tree, n for the n-th node
    /// placed with `area:` (and what is inside it).
    pub areas: Vec<(Value, Rect, usize)>,
    /// Each layer's area: the whole grid, then each placed node's.
    pub layers: Vec<Rect>,
    pub states: Vec<(Value, Vec<(&'static str, Value)>)>,
}

impl Out {
    /// Each visible item's index and area, for `tui-row`: a state's `rows`.
    pub fn rows(items: &[(usize, Rect)]) -> Value {
        Value::vec(
            items
                .iter()
                .map(|(i, r)| {
                    Value::vec(
                        [
                            *i as i64,
                            r.x as i64,
                            r.y as i64,
                            r.width as i64,
                            r.height as i64,
                        ]
                        .map(Value::Int)
                        .to_vec(),
                    )
                })
                .collect(),
        )
    }
}

const KINDS: [&str; 16] = [
    "rows",
    "cols",
    "paragraph",
    "list",
    "clear",
    "block",
    "table",
    "tabs",
    "gauge",
    "line-gauge",
    "sparkline",
    "bar-chart",
    "chart",
    "canvas",
    "scrollbar",
    "cells",
];
const COMMON: [&str; 3] = ["id", "area", "block"];

#[derive(Default)]
pub struct Walker {
    pub out: Out,
    /// Nodes with `area:`, drawn after the tree: (node, area, path).
    later: Vec<(Value, Rect, String)>,
    /// The layer being drawn (see [`Out::areas`]).
    layer: usize,
    /// Where a paragraph put the text cursor; a placed node drawn over it
    /// hides it.
    cursor: Option<(u16, u16)>,
}

impl Walker {
    /// Draw `ui` over the whole frame, then the nodes placed with `area:`
    /// (theirs too, in turn).
    pub fn draw(&mut self, f: &mut Frame, ui: &Value, fname: &str) -> R<()> {
        let full = f.area();
        self.out.layers.push(full);
        self.node(f, ui, full, &format!("{fname}: ui"), 0, false)?;
        let mut i = 0;
        while i < self.later.len() {
            let (v, area, path) = self.later[i].clone();
            self.layer = i + 1;
            self.out.layers.push(area);
            if self
                .cursor
                .is_some_and(|(x, y)| area.contains((x, y).into()))
            {
                self.cursor = None;
            }
            self.node(f, &v, area, &path, 0, true)?;
            i += 1;
        }
        if let Some(c) = self.cursor {
            f.set_cursor_position(c);
        }
        Ok(())
    }

    fn node(
        &mut self,
        f: &mut Frame,
        v: &Value,
        slot: Rect,
        path: &str,
        depth: usize,
        placed: bool,
    ) -> R<()> {
        if depth > MAX_DEPTH {
            return err(format!("{path}: nodes nest more than {MAX_DEPTH} deep"));
        }
        let m = match v {
            Value::Nil => return Ok(()),
            Value::Map(m) => m,
            other => {
                return err(format!(
                    "{path}: a node must be a map (such as {{paragraph: \"hi\"}}) or nil, got {}",
                    show(other)
                ));
            }
        };
        let kinds: Vec<&str> = m
            .iter()
            .filter_map(|(k, v)| {
                read::key_name(k).filter(|k| KINDS.contains(k) && !matches!(v, Value::Nil))
            })
            .collect();
        // `block` is a kind only when it is alone; otherwise it wraps the kind.
        let kinds: Vec<&str> = if kinds.len() > 1 {
            kinds.into_iter().filter(|k| *k != "block").collect()
        } else {
            kinds
        };
        let kind = match kinds.as_slice() {
            [k] => *k,
            [] => return err(format!("{path}: a node needs one of {}", KINDS.join(", "))),
            many => {
                return err(format!(
                    "{path}: a node is one thing, but this one has {}",
                    many.join(" and ")
                ));
            }
        };
        let known: Vec<&str> = COMMON
            .iter()
            .chain(match kind {
                "rows" | "cols" => &["children", "margin", "spacing", "flex"][..],
                "paragraph" => &["style", "wrap", "scroll", "align", "cursor"][..],
                "list" => &[
                    "style",
                    "selected",
                    "offset",
                    "highlight",
                    "symbol",
                    "direction",
                ][..],
                other => crate::widgets::fields(other),
            })
            .chain(std::iter::once(&kind))
            .copied()
            .collect();
        let fields = Fields::new(v, path, "a node", &known)?;
        if let Some(a) = fields.get("area")
            && !placed
        {
            let r = area(&fields.at("area"), a, f.area())?;
            self.later.push((without_area(v), r, path.to_string()));
            return Ok(());
        }
        if placed {
            // A popup covers what is under it.
            f.render_widget(Clear, slot);
        }
        if let Some(id) = fields.get("id") {
            if self.out.areas.iter().any(|(i, _, _)| i == id) {
                return err(format!(
                    "{path}.id: {} is the id of another node too",
                    show(id)
                ));
            }
            self.out.areas.push((id.clone(), slot, self.layer));
        }
        // A block wraps any kind; alone, it is the kind.
        let block = fields
            .get("block")
            .map(|b| block(&fields.at("block"), b))
            .transpose()?;
        let at = |k: &str| format!("{path}.{k}");
        match kind {
            "rows" | "cols" => {
                let inner = match block {
                    Some(b) => {
                        let inner = b.inner(slot);
                        f.render_widget(b, slot);
                        inner
                    }
                    None => slot,
                };
                self.layout(f, &fields, kind, inner, depth)
            }
            "block" => {
                if let Some(b) = block {
                    f.render_widget(b, slot);
                }
                Ok(())
            }
            "clear" => {
                f.render_widget(Clear, slot);
                if let Some(b) = block {
                    f.render_widget(b, slot);
                }
                Ok(())
            }
            "paragraph" => {
                let text = read::text(&at("paragraph"), fields.get("paragraph").unwrap())?;
                let mut p = Paragraph::new(text).style(style_of(&fields, "style")?);
                if let Some(b) = block {
                    p = p.block(b);
                }
                if let Some(w) = fields.get("wrap") {
                    match w {
                        Value::Bool(true) => p = p.wrap(Wrap { trim: false }),
                        Value::Bool(false) => {}
                        _ => {
                            read::name(&at("wrap"), w, &["trim"])?;
                            p = p.wrap(Wrap { trim: true });
                        }
                    }
                }
                if fields.get("scroll").is_some() {
                    p = p.scroll(paragraph_scroll(&fields, path)?);
                }
                let align = fields
                    .get("align")
                    .map(|a| alignment(&at("align"), a))
                    .transpose()?;
                if let Some(a) = align {
                    p = p.alignment(a);
                }
                if let Some(c) = fields.get("cursor") {
                    if fields
                        .get("wrap")
                        .is_some_and(|w| !matches!(w, Value::Bool(false)))
                    {
                        return err(format!("{path}: cursor can't go with wrap"));
                    }
                    let inner = block_inner(&fields, slot)?;
                    let text = read::text(&at("paragraph"), fields.get("paragraph").unwrap())?;
                    let (line, col, width) = text_cursor(&text, count(&at("cursor"), c)?);
                    let shift = match text
                        .lines
                        .get(line)
                        .and_then(|l| l.alignment)
                        .or(align)
                        .unwrap_or(Alignment::Left)
                    {
                        Alignment::Left => 0,
                        Alignment::Center => (inner.width as usize).saturating_sub(width) / 2,
                        Alignment::Right => (inner.width as usize).saturating_sub(width),
                    };
                    let (sy, sx) = paragraph_scroll(&fields, path)?;
                    let x = (inner.x as usize + shift + col).checked_sub(sx as usize);
                    let y = (inner.y as usize + line).checked_sub(sy as usize);
                    if let (Some(x), Some(y)) = (x, y)
                        && x < inner.right() as usize
                        && y < inner.bottom() as usize
                    {
                        self.cursor = Some((x as u16, y as u16));
                    }
                }
                f.render_widget(p, slot);
                Ok(())
            }
            "list" => {
                let items = read::seq(&at("list"), fields.get("list").unwrap())?;
                let items = items
                    .iter()
                    .enumerate()
                    .map(|(i, t)| read::text(&format!("{path}.list[{i}]"), t).map(ListItem::new))
                    .collect::<R<Vec<_>>>()?;
                let heights: Vec<usize> = items.iter().map(|i| i.height()).collect();
                let n = items.len();
                let mut l = List::new(items)
                    .style(style_of(&fields, "style")?)
                    .highlight_style(style_of(&fields, "highlight")?);
                if let Some(b) = block {
                    l = l.block(b);
                }
                if let Some(s) = fields.get("symbol") {
                    l = l.highlight_symbol(read::line(&at("symbol"), s)?);
                }
                let up = match fields.get("direction") {
                    Some(d) => {
                        read::name(&at("direction"), d, &["top-to-bottom", "bottom-to-top"])?
                            == "bottom-to-top"
                    }
                    None => false,
                };
                if up {
                    l = l.direction(ListDirection::BottomToTop);
                }
                let selected = fields
                    .get("selected")
                    .map(|s| count(&at("selected"), s))
                    .transpose()?;
                let offset = fields
                    .get("offset")
                    .map(|o| count(&at("offset"), o))
                    .transpose()?
                    .unwrap_or(0);
                let inner = block_inner(&fields, slot)?;
                let mut state = ListState::default()
                    .with_offset(offset.min(n.saturating_sub(1)))
                    .with_selected(selected);
                f.render_stateful_widget(l, slot, &mut state);
                if let Some(id) = fields.get("id") {
                    // Where each item went: only whole items are drawn,
                    // from the top, or from the bottom up.
                    let mut rows = vec![];
                    let mut used = 0u16;
                    for (i, h) in heights.iter().enumerate().skip(state.offset()) {
                        let h = (*h).min(u16::MAX as usize) as u16;
                        if used as usize + h as usize > inner.height as usize {
                            break;
                        }
                        let y = if up {
                            inner.bottom() - used - h
                        } else {
                            inner.y + used
                        };
                        rows.push((i, Rect::new(inner.x, y, inner.width, h)));
                        used += h;
                    }
                    let sel = state
                        .selected()
                        .map_or(Value::Nil, |s| Value::Int(s as i64));
                    self.out.states.push((
                        id.clone(),
                        vec![
                            ("selected", sel),
                            ("offset", Value::Int(state.offset() as i64)),
                            ("rows", Out::rows(&rows)),
                        ],
                    ));
                }
                Ok(())
            }
            other => crate::widgets::draw(other, &fields, f, slot, block, &mut self.out),
        }
    }

    fn layout(
        &mut self,
        f: &mut Frame,
        fields: &Fields,
        kind: &str,
        area: Rect,
        depth: usize,
    ) -> R<()> {
        let path = &fields.path;
        let at = |k: &str| format!("{path}.{k}");
        let cs = read::seq(&at(kind), fields.get(kind).unwrap())?;
        let constraints = cs
            .iter()
            .enumerate()
            .map(|(i, c)| constraint(&format!("{path}.{kind}[{i}]"), c))
            .collect::<R<Vec<_>>>()?;
        let mut layout = if kind == "rows" {
            Layout::vertical(constraints.clone())
        } else {
            Layout::horizontal(constraints.clone())
        };
        if let Some(m) = fields.get("margin") {
            let (h, v) = pair(&at("margin"), m)?;
            layout = layout.horizontal_margin(h).vertical_margin(v);
        }
        if let Some(s) = fields.get("spacing") {
            layout = layout.spacing(cells(&at("spacing"), s)?);
        }
        if let Some(fx) = fields.get("flex") {
            let names = [
                "start",
                "end",
                "center",
                "space-between",
                "space-around",
                "space-evenly",
                "legacy",
            ];
            layout = layout.flex(match read::name(&at("flex"), fx, &names)? {
                "start" => Flex::Start,
                "end" => Flex::End,
                "center" => Flex::Center,
                "space-between" => Flex::SpaceBetween,
                "space-around" => Flex::SpaceAround,
                "space-evenly" => Flex::SpaceEvenly,
                _ => Flex::Legacy,
            });
        }
        let children = match fields.get("children") {
            Some(c) => read::seq(&at("children"), c)?,
            None => vec![],
        };
        // Each child takes the next size, but for one placed with area:,
        // which takes none. A nil child past the sizes is nothing.
        let placed = |c: &Value| matches!(c, Value::Map(m) if m.iter().any(|(k, v)| read::key_name(k) == Some("area") && !matches!(v, Value::Nil)));
        let wanted = children.iter().filter(|c| !placed(c)).count();
        let last = children
            .iter()
            .rposition(|c| !placed(c) && !matches!(c, Value::Nil))
            .map_or(0, |i| i + 1);
        let used = children[..last].iter().filter(|c| !placed(c)).count();
        if used > constraints.len() {
            return err(format!(
                "{path}: {wanted} children to place but {} sizes in {kind}",
                constraints.len()
            ));
        }
        let areas = layout.split(area);
        let mut slot = 0;
        for (i, child) in children.iter().enumerate() {
            let at = if placed(child) {
                area
            } else {
                slot += 1;
                match areas.get(slot - 1) {
                    Some(a) => *a,
                    None => continue, // a nil past the sizes
                }
            };
            self.node(
                f,
                child,
                at,
                &format!("{path}.children[{i}]"),
                depth + 1,
                false,
            )?;
        }
        Ok(())
    }
}

/// A paragraph's `scroll`: a row, or `[row col]`; (0, 0) without one.
fn paragraph_scroll(fields: &Fields, path: &str) -> R<(u16, u16)> {
    scroll_of(fields, &format!("{path}.scroll"))
}

/// A node's `scroll` (paragraph, cells): a row, or `[row col]`; (0, 0)
/// without one. `scroll_path` is the field's path, for errors.
pub(crate) fn scroll_of(fields: &Fields, scroll_path: &str) -> R<(u16, u16)> {
    let path = scroll_path.strip_suffix(".scroll").unwrap_or(scroll_path);
    let at = |k: &str| format!("{path}.{k}");
    Ok(match fields.get("scroll") {
        None => (0, 0),
        Some(s @ (Value::Vec(_) | Value::List(_))) => {
            let s = read::seq(&at("scroll"), s)?;
            let (Some(y), Some(x), 2) = (s.first(), s.get(1), s.len()) else {
                return err(format!("{path}.scroll must be a row, or [row col]"));
            };
            (cells(&at("scroll[0]"), y)?, cells(&at("scroll[1]"), x)?)
        }
        Some(s) => (cells(&at("scroll"), s)?, 0),
    })
}

/// Where the `n`th character (grapheme) of `text` is, a newline counting as
/// one: (line, column in cells, that line's width). Past the end is the end
/// of the last line.
fn text_cursor(text: &ratatui_core::text::Text, mut n: usize) -> (usize, usize, usize) {
    use unicode_segmentation::UnicodeSegmentation;
    let last = text.lines.len().saturating_sub(1);
    for (i, line) in text.lines.iter().enumerate() {
        let s: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
        let gs: Vec<&str> = s.graphemes(true).collect();
        if n <= gs.len() || i == last {
            let col = gs.iter().take(n).map(|g| crate::grid::width(g)).sum();
            return (i, col, line.width());
        }
        n -= gs.len() + 1;
    }
    (0, 0, 0)
}

/// The area inside a node's block (all of it without one).
pub(crate) fn block_inner(fields: &Fields, slot: Rect) -> R<Rect> {
    Ok(match fields.get("block") {
        Some(b) => block(&fields.at("block"), b)?.inner(slot),
        None => slot,
    })
}

/// The node without its `area`, to draw where `area` put it.
fn without_area(v: &Value) -> Value {
    let Value::Map(m) = v else { return v.clone() };
    let pairs = m
        .iter()
        .filter(|(k, _)| read::key_name(k) != Some("area"))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    Value::map(ysc::map::Map::from_distinct(pairs))
}

/// `[col row w h]`, cut to the grid.
fn area(path: &str, v: &Value, grid: Rect) -> R<Rect> {
    let a = read::seq(path, v)?;
    if a.len() != 4 {
        return err(format!(
            "{path} must be [col row w h], got {} numbers",
            a.len()
        ));
    }
    let n = |i: usize| cells(&format!("{path}[{i}]"), &a[i]);
    Ok(Rect::new(n(0)?, n(1)?, n(2)?, n(3)?).intersection(grid))
}

/// A number, or `[horizontal vertical]`.
fn pair(path: &str, v: &Value) -> R<(u16, u16)> {
    match v {
        Value::Vec(_) | Value::List(_) => {
            let p = read::seq(path, v)?;
            match p.as_slice() {
                [h, v] => Ok((
                    cells(&format!("{path}[0]"), h)?,
                    cells(&format!("{path}[1]"), v)?,
                )),
                _ => err(format!("{path} must be a number or [horizontal vertical]")),
            }
        }
        _ => {
            let n = cells(path, v)?;
            Ok((n, n))
        }
    }
}

/// A size in a layout: `3` (cells), `'40%'`, `'1/3'`, `fill`, `'fill 2'`,
/// `'min 5'` or `'max 10'`.
pub(crate) fn constraint(path: &str, v: &Value) -> R<Constraint> {
    let bad = || {
        err(format!(
            "{path} must be a size: a number of cells, '40%', '1/3', fill, 'fill 2', 'min 5' or 'max 10', got {}",
            show(v)
        ))
    };
    let s = match v {
        Value::Int(_) | Value::Float(_) => return Ok(Constraint::Length(cells(path, v)?)),
        Value::Str(s) | Value::Kw(s) => s.trim(),
        _ => return bad(),
    };
    let n = |t: &str| t.trim().parse::<u32>().ok();
    let n16 = |t: &str| n(t).map(|x| x.min(u16::MAX as u32) as u16);
    if s == "fill" {
        return Ok(Constraint::Fill(1));
    }
    if let Some(p) = s.strip_suffix('%') {
        return n16(p)
            .filter(|p| *p <= 100)
            .map(Constraint::Percentage)
            .map_or_else(bad, Ok);
    }
    if let Some((a, b)) = s.split_once('/') {
        return match (n(a), n(b)) {
            (Some(a), Some(b)) if b > 0 => Ok(Constraint::Ratio(a, b)),
            _ => bad(),
        };
    }
    match s.split_once(' ') {
        Some(("fill", x)) => n16(x).map(Constraint::Fill).map_or_else(bad, Ok),
        Some(("min", x)) => n16(x).map(Constraint::Min).map_or_else(bad, Ok),
        Some(("max", x)) => n16(x).map(Constraint::Max).map_or_else(bad, Ok),
        _ => n16(s).map(Constraint::Length).map_or_else(bad, Ok),
    }
}

pub(crate) fn alignment(path: &str, v: &Value) -> R<Alignment> {
    Ok(match read::name(path, v, &["left", "center", "right"])? {
        "center" => Alignment::Center,
        "right" => Alignment::Right,
        _ => Alignment::Left,
    })
}

const BLOCK_KEYS: [&str; 9] = [
    "borders",
    "border-type",
    "border-style",
    "title",
    "title-bottom",
    "title-align",
    "title-style",
    "padding",
    "style",
];

const BORDER_TYPES: [(&str, BorderType); 12] = [
    ("plain", BorderType::Plain),
    ("rounded", BorderType::Rounded),
    ("double", BorderType::Double),
    ("thick", BorderType::Thick),
    ("light-double-dashed", BorderType::LightDoubleDashed),
    ("heavy-double-dashed", BorderType::HeavyDoubleDashed),
    ("light-triple-dashed", BorderType::LightTripleDashed),
    ("heavy-triple-dashed", BorderType::HeavyTripleDashed),
    ("light-quadruple-dashed", BorderType::LightQuadrupleDashed),
    ("heavy-quadruple-dashed", BorderType::HeavyQuadrupleDashed),
    ("quadrant-inside", BorderType::QuadrantInside),
    ("quadrant-outside", BorderType::QuadrantOutside),
];

/// A block: `{borders border-type border-style title title-bottom
/// title-align title-style padding style}`. `true` is a plain border all
/// round.
fn block(path: &str, v: &Value) -> R<Block<'static>> {
    if let Value::Bool(b) = v {
        return Ok(if *b { Block::bordered() } else { Block::new() });
    }
    let f = Fields::new(v, path, "a block", &BLOCK_KEYS)?;
    let mut b = Block::new()
        .style(style_of(&f, "style")?)
        .border_style(style_of(&f, "border-style")?)
        .title_style(style_of(&f, "title-style")?);
    if let Some(bs) = f.get("borders") {
        b = b.borders(borders(&f.at("borders"), bs)?);
    }
    if let Some(t) = f.get("border-type") {
        let names: Vec<&str> = BORDER_TYPES.iter().map(|(n, _)| *n).collect();
        let n = read::name(&f.at("border-type"), t, &names)?;
        b = b.border_type(BORDER_TYPES.iter().find(|(m, _)| *m == n).unwrap().1);
    }
    if let Some(t) = f.get("title") {
        b = b.title_top(read::line(&f.at("title"), t)?);
    }
    if let Some(t) = f.get("title-bottom") {
        b = b.title_bottom(read::line(&f.at("title-bottom"), t)?);
    }
    if let Some(a) = f.get("title-align") {
        b = b.title_alignment(alignment(&f.at("title-align"), a)?);
    }
    if let Some(p) = f.get("padding") {
        b = b.padding(padding(&f.at("padding"), p)?);
    }
    Ok(b)
}

/// `all`, `none`, a side, or a vector of sides.
fn borders(path: &str, v: &Value) -> R<Borders> {
    let names = ["all", "none", "top", "bottom", "left", "right"];
    let one = |p: &str, v: &Value| -> R<Borders> {
        Ok(match read::name(p, v, &names)? {
            "all" => Borders::ALL,
            "top" => Borders::TOP,
            "bottom" => Borders::BOTTOM,
            "left" => Borders::LEFT,
            "right" => Borders::RIGHT,
            _ => Borders::NONE,
        })
    };
    match v {
        Value::Bool(true) => Ok(Borders::ALL),
        Value::Bool(false) => Ok(Borders::NONE),
        Value::Vec(_) | Value::List(_) => {
            let sides = read::seq(path, v)?;
            sides
                .iter()
                .enumerate()
                .try_fold(Borders::NONE, |acc, (i, s)| {
                    Ok(acc | one(&format!("{path}[{i}]"), s)?)
                })
        }
        _ => one(path, v),
    }
}

/// A number all round, `[horizontal vertical]` or `[left right top bottom]`.
fn padding(path: &str, v: &Value) -> R<Padding> {
    match v {
        Value::Vec(_) | Value::List(_) => {
            let p = read::seq(path, v)?;
            let n = |i: usize| cells(&format!("{path}[{i}]"), &p[i]);
            match p.len() {
                2 => Ok(Padding::symmetric(n(0)?, n(1)?)),
                4 => Ok(Padding::new(n(0)?, n(1)?, n(2)?, n(3)?)),
                _ => err(format!(
                    "{path} must be a number, [horizontal vertical] or [left right top bottom]"
                )),
            }
        }
        _ => Ok(Padding::uniform(cells(path, v)?)),
    }
}
