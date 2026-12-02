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
pub mod opts;
pub mod read;
pub mod ui;
pub mod view;
pub mod widgets;

use backend::{GayBackend, TuiError};
use gay_plugin::{NativeFunction, NativePlugin};
use opts::Opts;
use ratatui_core::layout::{Position, Rect};
use ratatui_core::terminal::{Terminal, TerminalOptions, Viewport};
use ratatui_core::buffer::Cell;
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
        doc: "The ui drawn: {view cursor cols rows cell}, view being the draw commands (one group at opts' x y).",
        f: tui,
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
        "Terminal-style UIs with ratatui's widgets and layouts, drawn into a grid of cells and onto the screen (tui, tui-buffer, tui-view, tui-text)."
    }

    fn functions(&self) -> &'static [NativeFunction] {
        FUNCTIONS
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
    let mut term = match Terminal::with_options(backend, TerminalOptions { viewport: Viewport::Fixed(area) }) {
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
    Ok(Drawn { cursor: b.cursor(), cells: std::mem::take(&mut b.cells), out: walker.out })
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
    let cursor = d.cursor.filter(|p| p.x < o.cols && p.y < o.rows).map(|p| (p.x, p.y));
    let pos = |c: Option<(u16, u16)>| c.map_or(Value::Nil, |(x, y)| Value::vec(vec![Value::Int(x as i64), Value::Int(y as i64)]));
    Ok(Value::map(ysc::map::Map::from_distinct(vec![
        (Value::str("view"), view::view(&cells, cursor, &o)),
        (Value::str("cursor"), pos(cursor)),
        (Value::str("cols"), Value::Int(o.cols as i64)),
        (Value::str("rows"), Value::Int(o.rows as i64)),
        (Value::str("cell"), Value::vec(vec![Value::Float(o.cell.0), Value::Float(o.cell.1)])),
    ])))
}

fn tui_view(a: &[Value]) -> R<Value> {
    const F: &str = "tui-view";
    let g = view::from_grid(F, &a[0])?;
    let empty = Value::map(ysc::map::Map::from_distinct(vec![]));
    let o = Opts::read_with(F, a.get(1).filter(|v| !matches!(v, Value::Nil)).unwrap_or(&empty), Some((g.cols, g.rows, g.cell)))?;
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
