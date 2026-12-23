//! Where the items of a list are, and which one a key leads to.
//!
//! All views of a folder use this. They differ in the size of a cell, in how
//! many of them are next to each other, and in the direction.

use egui::{Key, Rect, Vec2, pos2, vec2};
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    /// Lines are rows, which are filled from the left. More of them are below.
    Down,
    /// Lines are columns, which are filled from the top. More of them are to the
    /// right.
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grid {
    pub flow: Flow,
    pub cell: Vec2,
    /// Items in one line.
    per_line: usize,
    /// Whole lines that fit on the screen.
    lines: usize,
}

impl Grid {
    /// Fills an area of this size with cells.
    pub fn new(flow: Flow, area: Vec2, cell: Vec2) -> Self {
        let fit = |room: f32, size: f32| ((room / size) as usize).max(1);
        let across = fit(area.x, cell.x);
        let below = fit(area.y, cell.y);
        let (per_line, lines) = match flow {
            Flow::Down => (across, below),
            Flow::Right => (below, across),
        };
        Self {
            flow,
            cell,
            per_line,
            lines,
        }
    }

    /// Whether an item is in the same line in both.
    pub fn has_same_lines(&self, other: &Self) -> bool {
        (self.flow, self.per_line) == (other.flow, other.per_line)
    }

    /// How long all items are in the direction of scrolling.
    pub fn length(&self, count: usize) -> f32 {
        count.div_ceil(self.per_line) as f32 * self.thickness()
    }

    /// Size of a line in the direction of scrolling.
    fn thickness(&self) -> f32 {
        match self.flow {
            Flow::Down => self.cell.y,
            Flow::Right => self.cell.x,
        }
    }

    /// Where an item is, in `area` that shows what comes after `offset`.
    pub fn place(&self, index: usize, area: Rect, offset: Vec2) -> Rect {
        let (line, position) = (index / self.per_line, index % self.per_line);
        let (column, row) = match self.flow {
            Flow::Down => (position, line),
            Flow::Right => (line, position),
        };
        // Far down in long lists, the usual numbers are not exact enough, and the
        // rows would seem to jump.
        let start = |index: usize, size: f32, offset: f32| {
            (index as f64 * f64::from(size) - f64::from(offset)) as f32
        };
        let x = start(column, self.cell.x, offset.x);
        let y = start(row, self.cell.y, offset.y);
        Rect::from_min_size(pos2(area.min.x + x, area.min.y + y), self.cell)
    }

    /// The items that `viewport` shows, even if only in part.
    pub fn visible(&self, viewport: Rect, count: usize) -> Range<usize> {
        let (from, to) = match self.flow {
            Flow::Down => (viewport.top(), viewport.bottom()),
            Flow::Right => (viewport.left(), viewport.right()),
        };
        let first = (from / self.thickness()).floor().max(0.0) as usize;
        let last = (to / self.thickness()).ceil().max(0.0) as usize;
        let end = (last * self.per_line).min(count);
        (first * self.per_line).min(end)..end
    }

    /// Where a key takes the cursor. `None` if it means nothing in this list.
    pub fn step(&self, key: Key, cursor: usize, count: usize) -> Option<usize> {
        let last = count.saturating_sub(1);
        let page = self.lines.saturating_sub(1).max(1) as isize;
        Some(match (key, self.flow) {
            (Key::Home, _) => 0,
            (Key::End, _) => last,
            (Key::PageUp, _) => self.by_lines(-page, cursor, last),
            (Key::PageDown, _) => self.by_lines(page, cursor, last),
            (Key::ArrowUp, Flow::Down) | (Key::ArrowLeft, Flow::Right) => {
                self.by_lines(-1, cursor, last)
            }
            (Key::ArrowDown, Flow::Down) | (Key::ArrowRight, Flow::Right) => {
                self.by_lines(1, cursor, last)
            }
            // There is nothing at the side of a list with one column.
            (Key::ArrowLeft | Key::ArrowRight, Flow::Down) if self.per_line == 1 => return None,
            (Key::ArrowLeft, Flow::Down) | (Key::ArrowUp, Flow::Right) => cursor.saturating_sub(1),
            (Key::ArrowRight, Flow::Down) | (Key::ArrowDown, Flow::Right) => (cursor + 1).min(last),
            _ => return None,
        })
    }

    /// Moves to another line and stays at the same place in it.
    fn by_lines(&self, by: isize, cursor: usize, last: usize) -> usize {
        let line = cursor / self.per_line;
        let to = line.saturating_add_signed(by).min(last / self.per_line);
        if to != line {
            return (to * self.per_line + cursor % self.per_line).min(last);
        }
        match (self.flow, by < 0) {
            (Flow::Down, _) => cursor,
            // In columns, the way on leads to the first or last item.
            (Flow::Right, true) => 0,
            (Flow::Right, false) => last,
        }
    }
}

impl Default for Grid {
    /// Until it is known how much room there is.
    fn default() -> Self {
        Self::new(Flow::Down, vec2(100.0, 400.0), vec2(100.0, 20.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One column, as in the list with details: 10 rows and a bit.
    fn details() -> Grid {
        Grid::new(Flow::Down, vec2(500.0, 275.0), vec2(500.0, 27.0))
    }

    /// Columns with 10 rows. Three of them fit.
    fn brief() -> Grid {
        Grid::new(Flow::Right, vec2(500.0, 275.0), vec2(150.0, 27.0))
    }

    /// Rows with 4 pictures. Two of them fit.
    fn pictures() -> Grid {
        Grid::new(Flow::Down, vec2(500.0, 275.0), vec2(120.0, 130.0))
    }

    #[test]
    fn keys_move_the_cursor() {
        use Key::*;
        let steps = |grid: Grid, cursor, count| {
            let keys = [
                ArrowUp, ArrowDown, ArrowLeft, ArrowRight, PageUp, PageDown, Home, End,
            ];
            keys.map(|key| grid.step(key, cursor, count).map_or(-1, |to| to as i32))
        };
        let grid = details();
        assert_eq!(steps(grid, 0, 100), [0, 1, -1, -1, 0, 9, 0, 99]);
        assert_eq!(steps(grid, 50, 100), [49, 51, -1, -1, 41, 59, 0, 99]);
        assert_eq!(steps(grid, 95, 100), [94, 96, -1, -1, 86, 99, 0, 99]);
        assert_eq!(steps(grid, 99, 100), [98, 99, -1, -1, 90, 99, 0, 99]);
        // Columns 0-9, 10-19, 20-24
        let grid = brief();
        assert_eq!(steps(grid, 3, 25), [2, 4, 0, 13, 0, 23, 0, 24]);
        assert_eq!(steps(grid, 18, 25), [17, 19, 8, 24, 8, 24, 0, 24]);
        assert_eq!(steps(grid, 22, 25), [21, 23, 12, 24, 2, 24, 0, 24]);
        // Rows 0-3, 4-7, 8-9
        let grid = pictures();
        assert_eq!(steps(grid, 1, 10), [1, 5, 0, 2, 1, 5, 0, 9]);
        assert_eq!(steps(grid, 6, 10), [2, 9, 5, 7, 2, 9, 0, 9]);
        assert_eq!(steps(grid, 9, 10), [5, 9, 8, 9, 5, 9, 0, 9]);
        for grid in [details(), brief(), pictures()] {
            assert_eq!(steps(grid, 0, 0).map(|to| to.max(0)), [0; 8]);
            assert_eq!(steps(grid, 0, 1).map(|to| to.max(0)), [0; 8]);
            assert_eq!(grid.step(A, 0, 10), None);
        }
    }

    #[test]
    fn exactly_what_is_visible_is_drawn() {
        let area = Rect::from_min_size(pos2(40.0, 60.0), vec2(500.0, 275.0));
        for grid in [details(), brief(), pictures()] {
            for count in [0, 1, 9, 10, 11, 200] {
                for scrolled in [0.0, 13.0, 130.0, 131.0, 2000.0] {
                    let offset = match grid.flow {
                        Flow::Down => vec2(0.0, scrolled),
                        Flow::Right => vec2(scrolled, 0.0),
                    };
                    let viewport = Rect::from_min_size(offset.to_pos2(), area.size());
                    let drawn = grid.visible(viewport, count);
                    for index in 0..count {
                        let place = grid.place(index, area, offset);
                        let seen = place.intersect(area.expand(-0.01)).is_positive();
                        assert!(
                            !seen || drawn.contains(&index),
                            "{index} of {count} at {scrolled} in {grid:?}"
                        );
                    }
                    assert!(drawn.len() <= 60, "{drawn:?} in {grid:?}");
                }
            }
        }
    }

    #[test]
    fn everything_can_be_reached_by_scrolling() {
        let area = Rect::from_min_size(pos2(0.0, 0.0), vec2(500.0, 275.0));
        for grid in [details(), brief(), pictures()] {
            for count in [1, 10, 11, 25] {
                let end = grid.place(count - 1, area, Vec2::ZERO).max;
                let end = if grid.flow == Flow::Down {
                    end.y
                } else {
                    end.x
                };
                assert_eq!(grid.length(count), end);
            }
            assert_eq!(grid.length(0), 0.0);
        }
    }

    #[test]
    fn rows_do_not_jump_in_very_long_lists() {
        let area = Rect::from_min_size(pos2(0.0, 0.0), vec2(500.0, 275.0));
        let grid = details();
        let index = 3_000_001;
        let offset = vec2(0.0, 81_000_000.0);
        let place = |index| grid.place(index, area, offset).top();
        assert_eq!(place(index), 27.0);
        assert_eq!(place(index + 1) - place(index), 27.0);
    }

    #[test]
    fn tiny_areas_still_have_a_place() {
        for flow in [Flow::Down, Flow::Right] {
            let grid = Grid::new(flow, vec2(0.0, -5.0), vec2(120.0, 130.0));
            assert_eq!((grid.per_line, grid.lines), (1, 1));
        }
    }
}
