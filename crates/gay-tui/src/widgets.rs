//! The rest of ratatui's widgets, read from YS data: table, tabs, gauge,
//! line-gauge, sparkline, bar-chart, chart, canvas, scrollbar and cells.
//! (`ui.rs` has the layouts, paragraph, list, block and clear.)
//!
//! Everything is read and checked before ratatui sees it: numbers that
//! ratatui would panic on (a gauge past 1, a NaN bound) are clamped or are
//! an error here.

use crate::read::{self, Fields, cells, count, num, show, style_of};
use crate::ui::{Out, alignment, constraint};
use ratatui_core::layout::{Constraint, Rect};
use ratatui_core::style::{Color, Style};
use ratatui_core::symbols::{self, Marker};
use ratatui_core::terminal::Frame;
use ratatui_core::text::Line;
use ratatui_widgets::barchart::{Bar, BarChart, BarGroup};
use ratatui_widgets::block::Block;
use ratatui_widgets::canvas::{Canvas, Circle, Line as CLine, Points, Rectangle};
use ratatui_widgets::chart::{Axis, Chart, Dataset, GraphType};
use ratatui_widgets::gauge::{Gauge, LineGauge};
use ratatui_widgets::scrollbar::{Scrollbar, ScrollbarOrientation, ScrollbarState};
use ratatui_widgets::sparkline::{RenderDirection, Sparkline, SparklineBar};
use ratatui_widgets::table::{Cell, Row, Table, TableState};
use ratatui_widgets::tabs::Tabs;
use ysc::eval::{R, err};
use ysc::value::Value;

/// Each widget's fields, besides its kind and `id`, `area` and `block`.
pub fn fields(kind: &str) -> &'static [&'static str] {
    match kind {
        "table" => &[
            "style",
            "widths",
            "header",
            "footer",
            "selected",
            "offset",
            "highlight",
            "symbol",
            "column-spacing",
            "flex",
            "selected-column",
            "column-highlight",
            "cell-highlight",
        ],
        "tabs" => &["style", "selected", "highlight", "divider", "padding"],
        "gauge" => &["style", "label", "bar", "unicode"],
        "line-gauge" => &["style", "label", "filled", "unfilled", "line"],
        "sparkline" => &["style", "max", "direction", "absent"],
        "bar-chart" => &[
            "style",
            "max",
            "bar-width",
            "bar-gap",
            "group-gap",
            "bar-style",
            "value-style",
            "label-style",
            "direction",
        ],
        "chart" => &["style", "x-axis", "y-axis", "legend"],
        "canvas" => &["x-bounds", "y-bounds", "marker", "background"],
        "scrollbar" => &[
            "length",
            "viewport",
            "orientation",
            "thumb",
            "track",
            "arrows",
        ],
        "cells" => &["style", "styles", "palette", "scroll"],
        _ => &[],
    }
}

pub fn draw(
    kind: &str,
    f: &Fields,
    frame: &mut Frame,
    slot: Rect,
    block: Option<Block<'static>>,
    out: &mut Out,
) -> R<()> {
    let at = |k: &str| f.at(k);
    let value = f.get(kind).unwrap();
    let path = at(kind);
    match kind {
        "table" => table(f, frame, slot, block, out),
        "tabs" => {
            let titles = read::seq(&path, value)?
                .iter()
                .enumerate()
                .map(|(i, t)| read::line(&format!("{path}[{i}]"), t))
                .collect::<R<Vec<_>>>()?;
            let n = titles.len();
            let mut t = Tabs::new(titles)
                .style(style_of(f, "style")?)
                .highlight_style(style_of(f, "highlight")?);
            let selected = f
                .get("selected")
                .map(|s| count(&at("selected"), s))
                .transpose()?;
            t = t.select(selected.filter(|s| *s < n));
            if let Some(d) = f.get("divider") {
                t = t.divider(read::span(&at("divider"), d)?);
            }
            if let Some(p) = f.get("padding") {
                let p = read::seq(&at("padding"), p)?;
                let [l, r] = p.as_slice() else {
                    return err(format!("{} must be [left right]", at("padding")));
                };
                t = t.padding(
                    read::span(&at("padding[0]"), l)?,
                    read::span(&at("padding[1]"), r)?,
                );
            }
            if let Some(b) = block {
                t = t.block(b);
            }
            frame.render_widget(t, slot);
            Ok(())
        }
        "gauge" => {
            let mut g = Gauge::default()
                .ratio(ratio(&path, value)?)
                .style(style_of(f, "style")?)
                .gauge_style(style_of(f, "bar")?);
            if let Some(l) = f.get("label") {
                g = g.label(read::span(&at("label"), l)?);
            }
            if let Some(u) = f.get("unicode") {
                g = g.use_unicode(read::boolean(&at("unicode"), u)?);
            }
            if let Some(b) = block {
                g = g.block(b);
            }
            frame.render_widget(g, slot);
            Ok(())
        }
        "line-gauge" => {
            let mut g = LineGauge::default()
                .ratio(ratio(&path, value)?)
                .style(style_of(f, "style")?);
            g = g
                .filled_style(style_of(f, "filled")?)
                .unfilled_style(style_of(f, "unfilled")?);
            if let Some(l) = f.get("label") {
                g = g.label(read::line(&at("label"), l)?);
            }
            if let Some(l) = f.get("line") {
                let sym = match read::name(&at("line"), l, &["plain", "thick", "double"])? {
                    "thick" => symbols::line::THICK_HORIZONTAL,
                    "double" => symbols::line::DOUBLE_HORIZONTAL,
                    _ => symbols::line::HORIZONTAL,
                };
                g = g.filled_symbol(sym).unfilled_symbol(sym);
            }
            if let Some(b) = block {
                g = g.block(b);
            }
            frame.render_widget(g, slot);
            Ok(())
        }
        "sparkline" => {
            let data = read::seq(&path, value)?
                .iter()
                .enumerate()
                .map(|(i, v)| match v {
                    Value::Nil => Ok(SparklineBar::from(None::<u64>)),
                    v => Ok(SparklineBar::from(Some(whole(&format!("{path}[{i}]"), v)?))),
                })
                .collect::<R<Vec<_>>>()?;
            let mut s = Sparkline::default().data(data).style(style_of(f, "style")?);
            if let Some(m) = f.get("max") {
                s = s.max(whole(&at("max"), m)?);
            }
            if let Some(d) = f.get("direction")
                && read::name(&at("direction"), d, &["left-to-right", "right-to-left"])?
                    == "right-to-left"
            {
                s = s.direction(RenderDirection::RightToLeft);
            }
            if let Some(a) = f.get("absent") {
                s = s.absent_value_style(read::style(&at("absent"), a)?);
            }
            if let Some(b) = block {
                s = s.block(b);
            }
            frame.render_widget(s, slot);
            Ok(())
        }
        "bar-chart" => bar_chart(f, frame, slot, block),
        "chart" => chart(f, frame, slot, block),
        "canvas" => canvas(f, frame, slot, block),
        "cells" => cell_grid(f, frame, slot, block),
        "scrollbar" => {
            let pos = count(&path, value)?;
            let len = f
                .get("length")
                .map(|l| count(&at("length"), l))
                .transpose()?
                .unwrap_or(0);
            let mut state = ScrollbarState::new(len).position(pos.min(len.saturating_sub(1)));
            if let Some(v) = f.get("viewport") {
                state = state.viewport_content_length(count(&at("viewport"), v)?);
            }
            let names = ["right", "left", "bottom", "top"];
            let o = match f.get("orientation") {
                Some(o) => read::name(&at("orientation"), o, &names)?,
                None => "right",
            };
            let mut s = Scrollbar::new(match o {
                "left" => ScrollbarOrientation::VerticalLeft,
                "bottom" => ScrollbarOrientation::HorizontalBottom,
                "top" => ScrollbarOrientation::HorizontalTop,
                _ => ScrollbarOrientation::VerticalRight,
            });
            s = s
                .thumb_style(style_of(f, "thumb")?)
                .track_style(style_of(f, "track")?);
            if let Some(a) = f.get("arrows")
                && !read::boolean(&at("arrows"), a)?
            {
                s = s.begin_symbol(None).end_symbol(None);
            }
            // A scrollbar has no block of its own: draw it, then the bar inside.
            let inner = match block {
                Some(b) => {
                    let inner = b.inner(slot);
                    frame.render_widget(b, slot);
                    inner
                }
                None => slot,
            };
            frame.render_stateful_widget(s, inner, &mut state);
            Ok(())
        }
        other => err(format!("{path}: {other} isn't a widget")),
    }
}

/// A character grid (a roguelike map): `cells` is rows of characters, one a
/// cell; `styles` gives each character an index into `palette`, as a row of
/// digits and letters or a vector of numbers. Runs of one style go to the
/// buffer as one string, so a big map costs about what its characters do.
fn cell_grid(f: &Fields, frame: &mut Frame, slot: Rect, block: Option<Block<'static>>) -> R<()> {
    let at = |k: &str| f.at(k);
    let rows = read::seq(&at("cells"), f.get("cells").unwrap())?;
    let styles = f
        .get("styles")
        .map(|s| read::seq(&at("styles"), s))
        .transpose()?
        .unwrap_or_default();
    let palette = match f.get("palette") {
        Some(p) => read::seq(&at("palette"), p)?
            .iter()
            .enumerate()
            .map(|(i, s)| read::style(&format!("{}[{i}]", at("palette")), s))
            .collect::<R<Vec<_>>>()?,
        None => vec![],
    };
    let (sy, sx) = crate::ui::scroll_of(f, &at("scroll"))?;
    let inner = match block {
        Some(b) => {
            let inner = b.inner(slot);
            frame.render_widget(b, slot);
            inner
        }
        None => slot,
    };
    let buf = frame.buffer_mut();
    buf.set_style(inner, style_of(f, "style")?);
    for (y, row) in rows
        .iter()
        .enumerate()
        .skip(sy as usize)
        .take(inner.height as usize)
    {
        let rpath = format!("{}[{y}]", at("cells"));
        let Value::Str(chars) = row else {
            return err(format!("{rpath} must be a string, got {}", show(row)));
        };
        let spath = format!("{}[{y}]", at("styles"));
        let index = row_styles(&spath, styles.get(y).unwrap_or(&Value::Nil))?;
        let style = |i: usize| -> R<Style> {
            let n = index.get(i).copied().unwrap_or(0);
            match palette.get(n) {
                Some(s) => Ok(*s),
                None if palette.is_empty() && n == 0 => Ok(Style::default()),
                None => err(format!(
                    "{spath}[{i}] is {n}, but the palette has {} styles",
                    palette.len()
                )),
            }
        };
        let screen_y = inner.y + (y - sy as usize) as u16;
        let mut x = inner.x;
        let mut run = String::new();
        let mut start = 0;
        let mut flush = |run: &mut String, start: usize, x: &mut u16| -> R<()> {
            if !run.is_empty() && *x < inner.right() {
                *x = buf
                    .set_stringn(
                        *x,
                        screen_y,
                        &*run,
                        (inner.right() - *x) as usize,
                        style(start)?,
                    )
                    .0;
            }
            run.clear();
            Ok(())
        };
        for (i, c) in chars.chars().enumerate().skip(sx as usize) {
            if x >= inner.right() {
                break;
            }
            if !run.is_empty()
                && index.get(i).copied().unwrap_or(0) != index.get(start).copied().unwrap_or(0)
            {
                flush(&mut run, start, &mut x)?;
            }
            if run.is_empty() {
                start = i;
            }
            run.push(c);
        }
        flush(&mut run, start, &mut x)?;
    }
    Ok(())
}

/// A row's style indices: a string of `0`-`9`, `a`-`z`, `A`-`Z` (0 to 61),
/// a vector of numbers, or nil (all 0).
fn row_styles(path: &str, v: &Value) -> R<Vec<usize>> {
    match v {
        Value::Nil => Ok(vec![]),
        Value::Str(s) => s
            .chars()
            .enumerate()
            .map(|(i, c)| match c {
                '0'..='9' => Ok(c as usize - '0' as usize),
                'a'..='z' => Ok(c as usize - 'a' as usize + 10),
                'A'..='Z' => Ok(c as usize - 'A' as usize + 36),
                _ => err(format!(
                    "{path}[{i}] must be a digit or a letter (a style's index), got {c:?}"
                )),
            })
            .collect(),
        v => read::seq(path, v)?
            .iter()
            .enumerate()
            .map(|(i, n)| count(&format!("{path}[{i}]"), n))
            .collect(),
    }
}

/// A fraction 0 to 1 (a gauge's); outside that it is clamped, as ratatui
/// would panic.
fn ratio(path: &str, v: &Value) -> R<f64> {
    Ok(num(path, v)?.clamp(0.0, 1.0))
}

/// A whole number 0 or more, as ratatui's u64 data.
fn whole(path: &str, v: &Value) -> R<u64> {
    let n = num(path, v)?;
    if n < 0.0 {
        return err(format!("{path} must be 0 or more, got {n}"));
    }
    Ok(n.round().min(u32::MAX as f64) as u64)
}

/// `[a b]`, finite, a < b.
fn bounds(path: &str, v: &Value) -> R<[f64; 2]> {
    let b = read::seq(path, v)?;
    let [a, z] = b.as_slice() else {
        return err(format!("{path} must be [low high]"));
    };
    let (a, z) = (
        num(&format!("{path}[0]"), a)?,
        num(&format!("{path}[1]"), z)?,
    );
    if a >= z {
        return err(format!(
            "{path} must be [low high] with low below high, got [{a} {z}]"
        ));
    }
    Ok([a, z])
}

fn point(path: &str, v: &Value) -> R<(f64, f64)> {
    let p = read::seq(path, v)?;
    let [x, y] = p.as_slice() else {
        return err(format!("{path} must be [x y]"));
    };
    Ok((
        num(&format!("{path}[0]"), x)?,
        num(&format!("{path}[1]"), y)?,
    ))
}

fn marker(path: &str, v: &Value) -> R<Marker> {
    let names = [
        "braille",
        "dot",
        "block",
        "bar",
        "half-block",
        "quadrant",
        "sextant",
        "octant",
    ];
    Ok(match read::name(path, v, &names)? {
        "dot" => Marker::Dot,
        "block" => Marker::Block,
        "bar" => Marker::Bar,
        "half-block" => Marker::HalfBlock,
        "quadrant" => Marker::Quadrant,
        "sextant" => Marker::Sextant,
        "octant" => Marker::Octant,
        _ => Marker::Braille,
    })
}

/// A table row: a vector of cells (text), or `{cells style height}`; and
/// its height.
fn row(path: &str, v: &Value) -> R<(Row<'static>, u16)> {
    let (cells_v, style, height) = match v {
        Value::Map(_) => {
            let f = Fields::new(v, path, "a row", &["cells", "style", "height"])?;
            let Some(c) = f.get("cells") else {
                return err(format!("{path}: a row map needs cells"));
            };
            let h = f
                .get("height")
                .map(|h| cells(&f.at("height"), h))
                .transpose()?;
            (c.clone(), style_of(&f, "style")?, h)
        }
        _ => (v.clone(), Style::new(), None),
    };
    let cs = read::seq(path, &cells_v)?
        .iter()
        .enumerate()
        .map(|(i, c)| read::text(&format!("{path}[{i}]"), c).map(Cell::new))
        .collect::<R<Vec<_>>>()?;
    let h = height.map_or(1, |h| h.clamp(1, crate::opts::MAX_SIDE));
    Ok((Row::new(cs).style(style).height(h), h))
}

fn table(
    f: &Fields,
    frame: &mut Frame,
    slot: Rect,
    block: Option<Block<'static>>,
    out: &mut Out,
) -> R<()> {
    let at = |k: &str| f.at(k);
    let rows = read::seq(&at("table"), f.get("table").unwrap())?;
    let (rows, heights): (Vec<_>, Vec<_>) = rows
        .iter()
        .enumerate()
        .map(|(i, r)| row(&format!("{}[{i}]", at("table")), r))
        .collect::<R<Vec<_>>>()?
        .into_iter()
        .unzip();
    let header = f.get("header").map(|h| row(&at("header"), h)).transpose()?;
    let footer = f.get("footer").map(|h| row(&at("footer"), h)).transpose()?;
    let columns = match (f.get("header"), f.get("table")) {
        (Some(h), _) => read::seq(&at("header"), &row_cells(h))?.len(),
        (None, Some(t)) => read::seq(&at("table"), t)?.first().map_or(Ok(0), |r| {
            read::seq(&at("table[0]"), &row_cells(r)).map(|c| c.len())
        })?,
        _ => 0,
    };
    let widths: Vec<Constraint> = match f.get("widths") {
        Some(w) => read::seq(&at("widths"), w)?
            .iter()
            .enumerate()
            .map(|(i, c)| constraint(&format!("{}[{i}]", at("widths")), c))
            .collect::<R<_>>()?,
        None => vec![Constraint::Fill(1); columns.max(1)],
    };
    let n = rows.len();
    let mut t = Table::new(rows, widths)
        .style(style_of(f, "style")?)
        .row_highlight_style(style_of(f, "highlight")?);
    t = t
        .column_highlight_style(style_of(f, "column-highlight")?)
        .cell_highlight_style(style_of(f, "cell-highlight")?);
    let (top, bottom) = (
        header.as_ref().map_or(0, |h| h.1),
        footer.as_ref().map_or(0, |h| h.1),
    );
    if let Some((h, _)) = header {
        t = t.header(h);
    }
    if let Some((r, _)) = footer {
        t = t.footer(r);
    }
    if let Some(s) = f.get("symbol") {
        t = t.highlight_symbol(read::text(&at("symbol"), s)?);
    }
    if let Some(s) = f.get("column-spacing") {
        t = t.column_spacing(cells(&at("column-spacing"), s)?.min(slot.width));
    }
    let inner = crate::ui::block_inner(f, slot)?;
    if let Some(b) = block {
        t = t.block(b);
    }
    let selected = f
        .get("selected")
        .map(|s| count(&at("selected"), s))
        .transpose()?;
    let column = f
        .get("selected-column")
        .map(|s| count(&at("selected-column"), s))
        .transpose()?;
    let offset = f
        .get("offset")
        .map(|o| count(&at("offset"), o))
        .transpose()?
        .unwrap_or(0);
    let mut state = TableState::new()
        .with_offset(offset.min(n.saturating_sub(1)))
        .with_selected(selected)
        .with_selected_column(column);
    frame.render_stateful_widget(t, slot, &mut state);
    if let Some(id) = f.get("id") {
        let opt = |o: Option<usize>| o.map_or(Value::Nil, |s| Value::Int(s as i64));
        // Where each row went: from the offset down, the last one cut.
        let mut y = inner.y.saturating_add(top);
        let end = inner.bottom().saturating_sub(bottom);
        let mut visible = vec![];
        for (i, h) in heights.iter().enumerate().skip(state.offset()) {
            if y >= end {
                break;
            }
            visible.push((i, Rect::new(inner.x, y, inner.width, (*h).min(end - y))));
            y = y.saturating_add(*h);
        }
        let s = vec![
            ("selected", opt(state.selected())),
            ("offset", Value::Int(state.offset() as i64)),
            ("selected-column", opt(state.selected_column())),
            ("rows", Out::rows(&visible)),
        ];
        out.states.push((id.clone(), s));
    }
    Ok(())
}

/// A row's cells, whether the row is a vector or `{cells ...}`.
fn row_cells(v: &Value) -> Value {
    match v {
        Value::Map(m) => m
            .get(&Value::str("cells"))
            .or_else(|| m.get(&Value::kw("cells")))
            .cloned()
            .unwrap_or(Value::Nil),
        _ => v.clone(),
    }
}

/// Bars: `[label value]` or `{label value style value-style text}`; a
/// group is `{group: label, bars: [...]}`.
fn bar(path: &str, v: &Value) -> R<Bar<'static>> {
    match v {
        Value::Map(_) => {
            let f = Fields::new(
                v,
                path,
                "a bar",
                &["label", "value", "style", "value-style", "text"],
            )?;
            let Some(value) = f.get("value") else {
                return err(format!("{path}: a bar needs a value"));
            };
            let mut b = Bar::new(whole(&f.at("value"), value)?)
                .style(style_of(&f, "style")?)
                .value_style(style_of(&f, "value-style")?);
            if let Some(l) = f.get("label") {
                b = b.label(read::line(&f.at("label"), l)?);
            }
            if let Some(t) = f.get("text") {
                b = b.text_value(match t {
                    Value::Str(s) => s.to_string(),
                    other => ysc::value::pr_str(other),
                });
            }
            Ok(b)
        }
        _ => {
            let p = read::seq(path, v)?;
            let [l, n] = p.as_slice() else {
                return err(format!(
                    "{path} must be [label value] or a map, got {}",
                    show(v)
                ));
            };
            Ok(Bar::new(whole(&format!("{path}[1]"), n)?)
                .label(read::line(&format!("{path}[0]"), l)?))
        }
    }
}

fn bar_chart(f: &Fields, frame: &mut Frame, slot: Rect, block: Option<Block<'static>>) -> R<()> {
    let at = |k: &str| f.at(k);
    let path = at("bar-chart");
    let items = read::seq(&path, f.get("bar-chart").unwrap())?;
    let grouped = items.iter().any(|v| matches!(v, Value::Map(m) if m.get(&Value::str("bars")).is_some() || m.get(&Value::kw("bars")).is_some()));
    let mut c = BarChart::default().style(style_of(f, "style")?);
    if grouped {
        for (i, g) in items.iter().enumerate() {
            let p = format!("{path}[{i}]");
            let gf = Fields::new(g, &p, "a group of bars", &["group", "bars"])?;
            let bars = gf
                .get("bars")
                .map(|b| read::seq(&gf.at("bars"), b))
                .transpose()?
                .unwrap_or_default();
            let bars = bars
                .iter()
                .enumerate()
                .map(|(j, b)| bar(&format!("{p}.bars[{j}]"), b))
                .collect::<R<Vec<_>>>()?;
            let mut group = BarGroup::new(bars);
            if let Some(l) = gf.get("group") {
                group = group.label(read::line(&gf.at("group"), l)?);
            }
            c = c.data(group);
        }
    } else {
        let bars = items
            .iter()
            .enumerate()
            .map(|(i, b)| bar(&format!("{path}[{i}]"), b))
            .collect::<R<Vec<_>>>()?;
        c = c.data(BarGroup::new(bars));
    }
    if let Some(m) = f.get("max") {
        c = c.max(whole(&at("max"), m)?);
    }
    // ratatui's bar chart runs past its area (a panic) when a bar or gap
    // is wider than the area, so they are cut to it.
    let room = slot.width.max(slot.height).max(1);
    if let Some(w) = f.get("bar-width") {
        c = c.bar_width(cells(&at("bar-width"), w)?.clamp(1, room));
    }
    if let Some(g) = f.get("bar-gap") {
        c = c.bar_gap(cells(&at("bar-gap"), g)?.min(room));
    }
    if let Some(g) = f.get("group-gap") {
        c = c.group_gap(cells(&at("group-gap"), g)?.min(room));
    }
    c = c
        .bar_style(style_of(f, "bar-style")?)
        .value_style(style_of(f, "value-style")?)
        .label_style(style_of(f, "label-style")?);
    if let Some(d) = f.get("direction")
        && read::name(&at("direction"), d, &["vertical", "horizontal"])? == "horizontal"
    {
        c = c.direction(ratatui_core::layout::Direction::Horizontal);
    }
    if let Some(b) = block {
        c = c.block(b);
    }
    frame.render_widget(c, slot);
    Ok(())
}

/// A chart's axis: `{title bounds labels style align}`.
fn axis(path: &str, v: &Value) -> R<Axis<'static>> {
    let f = Fields::new(
        v,
        path,
        "an axis",
        &["title", "bounds", "labels", "style", "align"],
    )?;
    let mut a = Axis::default().style(style_of(&f, "style")?);
    if let Some(t) = f.get("title") {
        a = a.title(read::line(&f.at("title"), t)?);
    }
    if let Some(b) = f.get("bounds") {
        a = a.bounds(bounds(&f.at("bounds"), b)?);
    }
    if let Some(l) = f.get("labels") {
        let labels = read::seq(&f.at("labels"), l)?
            .iter()
            .enumerate()
            .map(|(i, l)| read::line(&format!("{}[{i}]", f.at("labels")), l))
            .collect::<R<Vec<_>>>()?;
        a = a.labels(labels);
    }
    if let Some(al) = f.get("align") {
        a = a.labels_alignment(alignment(&f.at("align"), al)?);
    }
    Ok(a)
}

fn chart(f: &Fields, frame: &mut Frame, slot: Rect, block: Option<Block<'static>>) -> R<()> {
    let at = |k: &str| f.at(k);
    let path = at("chart");
    struct Set {
        name: Option<Line<'static>>,
        data: Vec<(f64, f64)>,
        marker: Marker,
        kind: GraphType,
        style: Style,
    }
    let sets = read::seq(&path, f.get("chart").unwrap())?
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let p = format!("{path}[{i}]");
            let df = Fields::new(
                d,
                &p,
                "a dataset",
                &["name", "data", "marker", "type", "style"],
            )?;
            let data = df
                .get("data")
                .map(|d| read::seq(&df.at("data"), d))
                .transpose()?
                .unwrap_or_default();
            let data = data
                .iter()
                .enumerate()
                .map(|(j, pt)| point(&format!("{p}.data[{j}]"), pt))
                .collect::<R<Vec<_>>>()?;
            Ok(Set {
                name: df
                    .get("name")
                    .map(|n| read::line(&df.at("name"), n))
                    .transpose()?,
                data,
                marker: df
                    .get("marker")
                    .map(|m| marker(&df.at("marker"), m))
                    .transpose()?
                    .unwrap_or(Marker::Braille),
                kind: match df
                    .get("type")
                    .map(|t| read::name(&df.at("type"), t, &["scatter", "line", "bar"]))
                    .transpose()?
                {
                    Some("line") => GraphType::Line,
                    Some("bar") => GraphType::Bar,
                    _ => GraphType::Scatter,
                },
                style: style_of(&df, "style")?,
            })
        })
        .collect::<R<Vec<Set>>>()?;
    let datasets = sets
        .iter()
        .map(|s| {
            let mut d = Dataset::default()
                .data(&s.data)
                .marker(s.marker)
                .graph_type(s.kind)
                .style(s.style);
            if let Some(n) = &s.name {
                d = d.name(n.clone());
            }
            d
        })
        .collect();
    let mut c = Chart::new(datasets).style(style_of(f, "style")?);
    if let Some(a) = f.get("x-axis") {
        c = c.x_axis(axis(&at("x-axis"), a)?);
    }
    if let Some(a) = f.get("y-axis") {
        c = c.y_axis(axis(&at("y-axis"), a)?);
    }
    if let Some(l) = f.get("legend") {
        use ratatui_widgets::chart::LegendPosition as L;
        let names = [
            "top-right",
            "top-left",
            "top",
            "bottom-right",
            "bottom-left",
            "bottom",
            "left",
            "right",
            "none",
        ];
        c = c.legend_position(match read::name(&at("legend"), l, &names)? {
            "top-left" => Some(L::TopLeft),
            "top" => Some(L::Top),
            "bottom-right" => Some(L::BottomRight),
            "bottom-left" => Some(L::BottomLeft),
            "bottom" => Some(L::Bottom),
            "left" => Some(L::Left),
            "right" => Some(L::Right),
            "none" => None,
            _ => Some(L::TopRight),
        });
    }
    if let Some(b) = block {
        c = c.block(b);
    }
    frame.render_widget(c, slot);
    Ok(())
}

/// A shape on a canvas, read before ratatui's paint callback runs.
enum Shape {
    Line(f64, f64, f64, f64, Color),
    Rect(f64, f64, f64, f64, Color),
    Circle(f64, f64, f64, Color),
    Points(Vec<(f64, f64)>, Color),
    Label(f64, f64, Line<'static>),
}

fn shape(path: &str, v: &Value) -> R<Shape> {
    let kinds = ["line", "rect", "circle", "points", "label"];
    let f = Fields::new(
        v,
        path,
        "a canvas shape",
        &[
            "line", "rect", "circle", "points", "label", "color", "x", "y",
        ],
    )?;
    let mut given = kinds.iter().copied().filter(|k| f.has(k));
    let kind = given.next();
    if let Some(other) = given.next() {
        return err(format!(
            "{path}: a canvas shape is one of {}, not both {} and {other}",
            kinds.join(", "),
            kind.unwrap_or_default()
        ));
    }
    if kind != Some("label")
        && let Some(k) = ["x", "y"].into_iter().find(|k| f.has(k))
    {
        return err(format!("{}: only a label takes x and y", f.at(k)));
    }
    let color = match f.get("color") {
        Some(c) => read::color(&f.at("color"), c)?,
        None => Color::Reset,
    };
    let nums = |k: &str, n: usize| -> R<Vec<f64>> {
        let v = read::seq(&f.at(k), f.get(k).unwrap())?;
        if v.len() != n {
            return err(format!("{} must be {n} numbers", f.at(k)));
        }
        v.iter()
            .enumerate()
            .map(|(i, x)| num(&format!("{}[{i}]", f.at(k)), x))
            .collect()
    };
    Ok(match kind {
        Some("line") => {
            let n = nums("line", 4)?;
            Shape::Line(n[0], n[1], n[2], n[3], color)
        }
        Some("rect") => {
            let n = nums("rect", 4)?;
            Shape::Rect(n[0], n[1], n[2], n[3], color)
        }
        Some("circle") => {
            let n = nums("circle", 3)?;
            Shape::Circle(n[0], n[1], n[2].abs(), color)
        }
        Some("points") => {
            let p = read::seq(&f.at("points"), f.get("points").unwrap())?;
            Shape::Points(
                p.iter()
                    .enumerate()
                    .map(|(i, pt)| point(&format!("{}[{i}]", f.at("points")), pt))
                    .collect::<R<_>>()?,
                color,
            )
        }
        Some(_) => {
            let x = f
                .get("x")
                .map(|x| num(&f.at("x"), x))
                .transpose()?
                .unwrap_or(0.0);
            let y = f
                .get("y")
                .map(|y| num(&f.at("y"), y))
                .transpose()?
                .unwrap_or(0.0);
            let mut l = read::line(&f.at("label"), f.get("label").unwrap())?;
            if color != Color::Reset {
                l = l.style(Style::new().fg(color));
            }
            Shape::Label(x, y, l)
        }
        None => {
            return err(format!(
                "{path}: a canvas shape is one of {}",
                kinds.join(", ")
            ));
        }
    })
}

fn canvas(f: &Fields, frame: &mut Frame, slot: Rect, block: Option<Block<'static>>) -> R<()> {
    let at = |k: &str| f.at(k);
    let path = at("canvas");
    let shapes = read::seq(&path, f.get("canvas").unwrap())?
        .iter()
        .enumerate()
        .map(|(i, s)| shape(&format!("{path}[{i}]"), s))
        .collect::<R<Vec<_>>>()?;
    let xb = f
        .get("x-bounds")
        .map(|b| bounds(&at("x-bounds"), b))
        .transpose()?
        .unwrap_or([0.0, slot.width.max(1) as f64]);
    let yb = f
        .get("y-bounds")
        .map(|b| bounds(&at("y-bounds"), b))
        .transpose()?
        .unwrap_or([0.0, slot.height.max(1) as f64]);
    let mut c = Canvas::default()
        .x_bounds(xb)
        .y_bounds(yb)
        .marker(
            f.get("marker")
                .map(|m| marker(&at("marker"), m))
                .transpose()?
                .unwrap_or(Marker::Braille),
        )
        .paint(|ctx| {
            for s in &shapes {
                match s {
                    Shape::Line(x1, y1, x2, y2, c) => ctx.draw(&CLine::new(*x1, *y1, *x2, *y2, *c)),
                    Shape::Rect(x, y, w, h, c) => ctx.draw(&Rectangle::new(*x, *y, *w, *h, *c)),
                    Shape::Circle(x, y, r, c) => ctx.draw(&Circle::new(*x, *y, *r, *c)),
                    Shape::Points(p, c) => ctx.draw(&Points::new(p, *c)),
                    Shape::Label(x, y, l) => ctx.print(*x, *y, l.clone()),
                }
            }
        });
    if let Some(b) = f.get("background") {
        c = c.background_color(read::color(&at("background"), b)?);
    }
    if let Some(b) = block {
        c = c.block(b);
    }
    frame.render_widget(c, slot);
    Ok(())
}
