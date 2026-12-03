//! The tui plugin, a native plugin: terminal-style UIs drawn with
//! [ratatui](https://ratatui.rs)'s widgets and layouts, on the desktop and in
//! the browser, with no terminal.
//!
//! ```yaml
//! defn config():
//!   requires: [tui]
//!
//! defn ui(s)::
//!   rows: [3, fill]
//!   children:
//!   - paragraph: hi
//!     block: true
//!   - list:: s.items
//!
//! g =: tui-buffer(ui(s) {"cols" 40 "rows" 12})
//! tui-text(g)      # the grid as text, for tests and the REPL
//! ```
//!
//! A game describes its ui as plain data, a tree of maps (`ui.rs`); the
//! plugin makes the ratatui calls, which draw through a `Terminal` into a
//! [`backend::GayBackend`], a grid of cells with no terminal behind it. The
//! grid comes back to YS as a flat value (`grid.rs`).
//!
//! The plugin keeps nothing between calls: a list's selection and scroll are
//! in the game's state and go into the ui each time, as everything does.
//! ratatui's layout cache is off, so nothing global either.

pub mod backend;
pub mod grid;
pub mod lint;
pub mod opts;
pub mod read;
pub mod ui;
pub mod view;
pub mod widgets;

use backend::{GayBackend, TuiError};
use gay_plugin::{NativeFunction, NativePlugin};
use opts::Opts;
use ratatui_core::buffer::Cell;
use ratatui_core::layout::{Position, Rect};
use ratatui_core::terminal::{Terminal, TerminalOptions, Viewport};
use ysc::eval::{R, err};
use ysc::value::Value;

/// The plugin, as `ysc_host::plugins` lists it.
pub struct Tui;

static FUNCTIONS: &[NativeFunction] = &[
    NativeFunction {
        name: "tui-buffer",
        args: "ui opts",
        min_args: 2,
        doc: "The ui (a tree of layout and widget maps) drawn into a grid of opts' cols x rows cells: {cols rows cell lines fg bg mods cursor}.",
        f: tui_buffer,
    },
    NativeFunction {
        name: "tui",
        args: "ui opts",
        min_args: 2,
        doc: "The ui drawn: {view areas states cursor cols rows cell x y}, view being the draw commands (one group at opts' x y), areas each id's [col row w h], states each list's and table's state after drawing.",
        f: tui,
    },
    NativeFunction {
        name: "tui-hit",
        args: "r x y",
        min_args: 3,
        doc: "For a result of tui and a point on the canvas (such as the mouse): {cell ids}, the cell [col row] there and the ids of the nodes over it, innermost first; nil off the grid.",
        f: tui_hit,
    },
    NativeFunction {
        name: "tui-row",
        args: "r id x y",
        min_args: 4,
        doc: "For a result of tui, a list's or table's id and a point on the canvas: the index of the item or row there, or nil.",
        f: tui_row,
    },
    NativeFunction {
        name: "tui-view",
        args: "g opts?",
        min_args: 1,
        doc: "The draw commands for a grid from tui-buffer, drawn with opts' font, colours and place.",
        f: tui_view,
    },
    NativeFunction {
        name: "tui-text",
        args: "g",
        min_args: 1,
        doc: "A grid from tui-buffer as text: its lines, without trailing spaces, joined by newlines.",
        f: tui_text,
    },
];

impl NativePlugin for Tui {
    fn name(&self) -> &'static str {
        "tui"
    }

    fn description(&self) -> &'static str {
        "Terminal-style UIs with ratatui's widgets and layouts, drawn into a grid of cells and onto the screen (tui, tui-hit, tui-row, tui-buffer, tui-view, tui-text)."
    }

    fn functions(&self) -> &'static [NativeFunction] {
        FUNCTIONS
    }

    fn rules(&self) -> &'static [gay_plugin::NativeRule] {
        lint::RULES
    }
}

/// What drawing a ui leaves: the cells, the cursor, and the ids' areas and
/// states.
pub struct Drawn {
    pub cells: Vec<Cell>,
    pub cursor: Option<Position>,
    pub out: ui::Out,
}

/// Draw `ui` into a fresh grid of `o.cols` x `o.rows`; errors start with
/// `fname`.
pub fn draw(fname: &str, ui: &Value, o: &Opts) -> R<Drawn> {
    let area = Rect::new(0, 0, o.cols, o.rows);
    let px = |p: f64| p.round().clamp(1.0, u16::MAX as f64) as u16;
    let backend = GayBackend::new(o.cols, o.rows, (px(o.cell.0), px(o.cell.1)));
    let mut term = match Terminal::with_options(
        backend,
        TerminalOptions {
            viewport: Viewport::Fixed(area),
        },
    ) {
        Ok(t) => t,
        Err(e) => return err(e.0),
    };
    let mut walker = ui::Walker::default();
    // A YS error can't go through ratatui as it is, so it waits here.
    let mut failed = None;
    let drawn = term.try_draw(|f| {
        walker.draw(f, ui, fname).map_err(|e| {
            failed = Some(e);
            TuiError(String::new())
        })
    });
    if let Some(e) = failed {
        return Err(e);
    }
    if let Err(e) = drawn {
        return err(format!("{fname}: {}", e.0));
    }
    let b = term.backend_mut();
    Ok(Drawn {
        cursor: b.cursor(),
        cells: std::mem::take(&mut b.cells),
        out: walker.out,
    })
}

fn tui_buffer(a: &[Value]) -> R<Value> {
    const F: &str = "tui-buffer";
    let o = Opts::read(F, &a[1])?;
    let d = draw(F, &a[0], &o)?;
    Ok(grid::value(&d.cells, d.cursor, &o))
}

fn tui(a: &[Value]) -> R<Value> {
    const F: &str = "tui";
    let o = Opts::read(F, &a[1])?;
    let d = draw(F, &a[0], &o)?;
    let cells = view::from_cells(&d.cells, &o);
    let cursor = d
        .cursor
        .filter(|p| p.x < o.cols && p.y < o.rows)
        .map(|p| (p.x, p.y));
    let pos = |c: Option<(u16, u16)>| {
        c.map_or(Value::Nil, |(x, y)| {
            Value::vec(vec![Value::Int(x as i64), Value::Int(y as i64)])
        })
    };
    let rect = |r: &Rect| {
        Value::vec(
            [r.x, r.y, r.width, r.height]
                .map(|n| Value::Int(n as i64))
                .to_vec(),
        )
    };
    let map = |pairs: Vec<(Value, Value)>| Value::map(ysc::map::Map::from_distinct(pairs));
    let areas = map(d
        .out
        .areas
        .iter()
        .map(|(id, r, _)| (id.clone(), rect(r)))
        .collect());
    let states = map(d
        .out
        .states
        .iter()
        .map(|(id, s)| {
            (
                id.clone(),
                map(s.iter().map(|(k, v)| (Value::str(k), v.clone())).collect()),
            )
        })
        .collect());
    // For tui-hit: [layer id] per area, in the order drawn, and the layers.
    let hits = Value::vec(
        d.out
            .areas
            .iter()
            .map(|(id, _, l)| Value::vec(vec![Value::Int(*l as i64), id.clone()]))
            .collect(),
    );
    let layers = Value::vec(d.out.layers.iter().map(rect).collect());
    Ok(map(vec![
        (Value::str("view"), view::view(&cells, cursor, &o)),
        (Value::str("areas"), areas),
        (Value::str("states"), states),
        (Value::str("cursor"), pos(cursor)),
        (Value::str("cols"), Value::Int(o.cols as i64)),
        (Value::str("rows"), Value::Int(o.rows as i64)),
        (
            Value::str("cell"),
            Value::vec(vec![Value::Float(o.cell.0), Value::Float(o.cell.1)]),
        ),
        (Value::str("x"), Value::Float(o.x)),
        (Value::str("y"), Value::Float(o.y)),
        (Value::str("hits"), hits),
        (Value::str("layers"), layers),
    ]))
}

/// A field of a result of `tui`.
fn field<'a>(fname: &str, r: &'a Value, k: &str) -> R<&'a Value> {
    match r {
        Value::Map(m) => match m.get(&Value::str(k)) {
            Some(v) => Ok(v),
            None => err(format!("{fname}: want a result of tui, with {k}")),
        },
        other => err(format!(
            "{fname}: want a result of tui, got {}",
            read::show(other)
        )),
    }
}

/// `[col row w h]` from a result of `tui`.
fn rect_of(fname: &str, v: &Value) -> R<Rect> {
    let n = read::seq(fname, v)?
        .iter()
        .map(|n| read::cells(fname, n))
        .collect::<R<Vec<u16>>>()?;
    match n.as_slice() {
        [x, y, w, h] => Ok(Rect::new(*x, *y, *w, *h)),
        _ => err(format!(
            "{fname}: want a result of tui, an area of [col row w h]"
        )),
    }
}

/// The cell under canvas point (x, y), or None off the grid.
fn cell_at(fname: &str, r: &Value, x: &Value, y: &Value) -> R<Option<Position>> {
    let n = |k: &str| read::num(&format!("{fname}: r.{k}"), field(fname, r, k)?);
    let cell = read::seq(fname, field(fname, r, "cell")?)?;
    let [cw, ch] = cell.as_slice() else {
        return err(format!("{fname}: want a result of tui, with cell [w h]"));
    };
    let (cw, ch) = (read::num(fname, cw)?, read::num(fname, ch)?);
    let (x, y) = (
        read::num(&format!("{fname}: x"), x)?,
        read::num(&format!("{fname}: y"), y)?,
    );
    let col = ((x - n("x")?) / cw).floor();
    let row = ((y - n("y")?) / ch).floor();
    if !(col >= 0.0 && row >= 0.0 && col < n("cols")? && row < n("rows")?) {
        return Ok(None);
    }
    Ok(Some(Position::new(col as u16, row as u16)))
}

fn tui_hit(a: &[Value]) -> R<Value> {
    const F: &str = "tui-hit";
    let r = &a[0];
    let Some(p) = cell_at(F, r, &a[1], &a[2])? else {
        return Ok(Value::Nil);
    };
    // The top layer there covers the rest.
    let layers = read::seq(F, field(F, r, "layers")?)?
        .iter()
        .map(|l| rect_of(F, l))
        .collect::<R<Vec<_>>>()?;
    let top = layers.iter().rposition(|l| l.contains(p)).unwrap_or(0);
    let Value::Map(areas) = field(F, r, "areas")? else {
        return err(format!("{F}: want a result of tui"));
    };
    let mut ids = vec![];
    for h in read::seq(F, field(F, r, "hits")?)?.iter().rev() {
        let h = read::seq(F, h)?;
        let [layer, id] = h.as_slice() else {
            return err(format!("{F}: want a result of tui"));
        };
        if read::count(F, layer)? == top
            && areas
                .get(id)
                .map(|a| rect_of(F, a))
                .transpose()?
                .is_some_and(|a| a.contains(p))
        {
            ids.push(id.clone());
        }
    }
    let cell = Value::vec(vec![Value::Int(p.x as i64), Value::Int(p.y as i64)]);
    Ok(Value::map(ysc::map::Map::from_distinct(vec![
        (Value::str("cell"), cell),
        (Value::str("ids"), Value::vec(ids)),
    ])))
}

fn tui_row(a: &[Value]) -> R<Value> {
    const F: &str = "tui-row";
    let r = &a[0];
    let Value::Map(states) = field(F, r, "states")? else {
        return err(format!("{F}: want a result of tui"));
    };
    let Some(Value::Map(state)) = states.get(&a[1]) else {
        return err(format!(
            "{F}: no list or table with id {} was drawn",
            read::show(&a[1])
        ));
    };
    let Some(p) = cell_at(F, r, &a[2], &a[3])? else {
        return Ok(Value::Nil);
    };
    let Some(rows) = state.get(&Value::str("rows")) else {
        return Ok(Value::Nil);
    };
    for row in read::seq(F, rows)? {
        let row = read::seq(F, &row)?;
        let [i, rest @ ..] = row.as_slice() else {
            continue;
        };
        if rect_of(F, &Value::vec(rest.to_vec()))?.contains(p) {
            return Ok(i.clone());
        }
    }
    Ok(Value::Nil)
}

fn tui_view(a: &[Value]) -> R<Value> {
    const F: &str = "tui-view";
    let g = view::from_grid(F, &a[0])?;
    let empty = Value::map(ysc::map::Map::from_distinct(vec![]));
    let o = Opts::read_with(
        F,
        a.get(1)
            .filter(|v| !matches!(v, Value::Nil))
            .unwrap_or(&empty),
        Some((g.cols, g.rows, g.cell)),
    )?;
    Ok(view::view(&g.cells, g.cursor, &o))
}

fn tui_text(a: &[Value]) -> R<Value> {
    let lines = grid::read_lines("tui-text", &a[0])?;
    let text: Vec<&str> = lines.iter().map(|l| l.trim_end()).collect();
    Ok(Value::str(&text.join("\n")))
}

/// Test helpers: ysc's errors aren't `Debug`, so `unwrap` can't show them.
#[cfg(test)]
pub(crate) mod t {
    use ysc::eval::{Flow, R};

    pub fn message(e: &Flow) -> String {
        match e {
            Flow::Throw(t) => ysc::core::ex_message(&t.value),
            Flow::Recur => "recur".into(),
        }
    }

    pub trait Check<T> {
        /// The value, or a panic with the error's message.
        fn ok_(self) -> T;
        /// The error's message, or a panic.
        fn msg(self) -> String;
    }

    impl<T> Check<T> for R<T> {
        fn ok_(self) -> T {
            self.unwrap_or_else(|e| panic!("{}", message(&e)))
        }
        fn msg(self) -> String {
            match self {
                Ok(_) => panic!("expected an error"),
                Err(e) => message(&e),
            }
        }
    }
}
