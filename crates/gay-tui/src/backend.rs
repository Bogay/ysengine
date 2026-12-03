//! The GAY Engine ratatui backend: a terminal that is only a grid of cells.
//!
//! ratatui draws through a `Terminal`, which hands the cells that changed to
//! its `Backend`. Here the backend keeps them in a grid, which the plugin then
//! gives YS as a value (`tui-buffer`) or turns into draw commands. There is no
//! real terminal behind it, so it works the same on the desktop and in the
//! browser.
//!
//! Each call makes a fresh `Terminal` over a fresh `GayBackend`, draws once
//! and drops both: a native plugin keeps nothing between calls. The
//! terminal's first frame is diffed against an empty buffer, so every cell
//! that isn't a blank lands here, and the rest are already blank.

use core::fmt;
use ratatui_core::backend::{Backend, ClearType, WindowSize};
use ratatui_core::buffer::Cell;
use ratatui_core::layout::{Position, Size};

/// What went wrong drawing: a YS error from reading the ui, carried out of
/// ratatui's draw callback as the backend's error.
#[derive(Debug)]
pub struct TuiError(pub String);

impl fmt::Display for TuiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl core::error::Error for TuiError {}

/// A grid of `cols` x `rows` cells, row by row.
pub struct GayBackend {
    cols: u16,
    rows: u16,
    /// The size of a cell in pixels, for `window_size`.
    cell: (u16, u16),
    pub cells: Vec<Cell>,
    cursor: Position,
    cursor_shown: bool,
}

impl GayBackend {
    pub fn new(cols: u16, rows: u16, cell: (u16, u16)) -> GayBackend {
        GayBackend {
            cols,
            rows,
            cell,
            cells: vec![Cell::default(); cols as usize * rows as usize],
            cursor: Position::ORIGIN,
            cursor_shown: false,
        }
    }

    /// Where the frame put the cursor, if it showed one.
    pub fn cursor(&self) -> Option<Position> {
        self.cursor_shown.then_some(self.cursor)
    }

    fn index(&self, x: u16, y: u16) -> Option<usize> {
        (x < self.cols && y < self.rows).then(|| y as usize * self.cols as usize + x as usize)
    }

    fn blank(&mut self, from: usize, to: usize) {
        let to = to.min(self.cells.len());
        if from < to {
            self.cells[from..to].iter_mut().for_each(Cell::reset);
        }
    }
}

impl Backend for GayBackend {
    type Error = TuiError;

    fn draw<'a, I>(&mut self, content: I) -> Result<(), TuiError>
    where
        I: Iterator<Item = (u16, u16, &'a Cell)>,
    {
        for (x, y, cell) in content {
            if let Some(i) = self.index(x, y) {
                self.cells[i] = cell.clone();
            }
        }
        Ok(())
    }

    fn hide_cursor(&mut self) -> Result<(), TuiError> {
        self.cursor_shown = false;
        Ok(())
    }

    fn show_cursor(&mut self) -> Result<(), TuiError> {
        self.cursor_shown = true;
        Ok(())
    }

    fn get_cursor_position(&mut self) -> Result<Position, TuiError> {
        Ok(self.cursor)
    }

    fn set_cursor_position<P: Into<Position>>(&mut self, position: P) -> Result<(), TuiError> {
        self.cursor = position.into();
        Ok(())
    }

    fn clear(&mut self) -> Result<(), TuiError> {
        self.blank(0, self.cells.len());
        Ok(())
    }

    fn clear_region(&mut self, clear_type: ClearType) -> Result<(), TuiError> {
        let cols = self.cols as usize;
        let here = self
            .index(
                self.cursor.x.min(self.cols.saturating_sub(1)),
                self.cursor.y.min(self.rows.saturating_sub(1)),
            )
            .unwrap_or(0);
        let line = here - here % cols.max(1);
        match clear_type {
            ClearType::All => self.blank(0, self.cells.len()),
            ClearType::AfterCursor => self.blank(here + 1, self.cells.len()),
            ClearType::BeforeCursor => self.blank(0, here),
            ClearType::CurrentLine => self.blank(line, line + cols),
            ClearType::UntilNewLine => self.blank(here, line + cols),
        }
        Ok(())
    }

    fn size(&self) -> Result<Size, TuiError> {
        Ok(Size::new(self.cols, self.rows))
    }

    fn window_size(&mut self) -> Result<WindowSize, TuiError> {
        let px = Size::new(
            self.cols.saturating_mul(self.cell.0),
            self.rows.saturating_mul(self.cell.1),
        );
        Ok(WindowSize {
            columns_rows: Size::new(self.cols, self.rows),
            pixels: px,
        })
    }

    fn flush(&mut self) -> Result<(), TuiError> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui_core::layout::Rect;
    use ratatui_core::terminal::{Terminal, TerminalOptions, Viewport};
    use ratatui_core::text::Line;

    #[test]
    fn a_frame_lands_in_the_grid() {
        let opts = TerminalOptions {
            viewport: Viewport::Fixed(Rect::new(0, 0, 6, 2)),
        };
        let mut t = Terminal::with_options(GayBackend::new(6, 2, (8, 16)), opts).unwrap();
        t.draw(|f| {
            f.render_widget(Line::from("hi"), Rect::new(1, 1, 5, 1));
            f.set_cursor_position((3, 1));
        })
        .unwrap();
        let b = t.backend();
        let row1: String = b.cells[6..12].iter().map(|c| c.symbol()).collect();
        assert_eq!(row1, " hi   ");
        assert_eq!(b.cursor(), Some(Position::new(3, 1)));
        assert_eq!(b.cells.len(), 12);
    }

    #[test]
    fn clearing_regions() {
        let mut b = GayBackend::new(3, 2, (8, 8));
        let x = Cell::new("x");
        let all: Vec<(u16, u16, &Cell)> = (0..6).map(|i| (i % 3, i / 3, &x)).collect();
        b.draw(all.into_iter()).unwrap();
        b.set_cursor_position((1, 0)).unwrap();
        b.clear_region(ClearType::UntilNewLine).unwrap();
        let s: String = b.cells.iter().map(|c| c.symbol()).collect();
        assert_eq!(s, "x  xxx");
        b.clear_region(ClearType::AfterCursor).unwrap();
        let s: String = b.cells.iter().map(|c| c.symbol()).collect();
        assert_eq!(s, "x     ");
        // Out-of-grid writes are dropped, not a panic.
        b.draw([(9, 9, &x)].into_iter()).unwrap();
    }
}
