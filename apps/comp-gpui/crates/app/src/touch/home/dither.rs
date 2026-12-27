//! The button's picture: blocks in a few flat colors, ordered-dithered between them. A block is a
//! quad, runs of one color are one quad, and the most common color is the background.

use gpui_kit::{Rgba, point};

use super::BUTTON;
use crate::theme::hex;

pub const CELL: f32 = 4.0;
pub const COLS: usize = (BUTTON.width / CELL) as usize;
pub const ROWS: usize = (BUTTON.height / CELL) as usize;

const GRAY: [Rgba; 4] = [hex(0x24262a), hex(0x2f3136), hex(0x3b3e44), hex(0x494c53)];
const BLUE: [Rgba; 4] = [hex(0x0f55d6), hex(0x1a73ff), hex(0x3282ff), hex(0x4f95ff)];
const SHADES: usize = GRAY.len();
pub const COLORS: [Rgba; 2 * SHADES] = [
    GRAY[0], GRAY[1], GRAY[2], GRAY[3], BLUE[0], BLUE[1], BLUE[2], BLUE[3],
];

/// How wide the edge of the growing blue is dithered, and its bright rim, in blocks.
const EDGE: f32 = 34.0;
const RIM: f32 = 9.0;

const BAYER: [[u8; 8]; 8] = [
    [0, 32, 8, 40, 2, 34, 10, 42],
    [48, 16, 56, 24, 50, 18, 58, 26],
    [12, 44, 4, 36, 14, 46, 6, 38],
    [60, 28, 52, 20, 62, 30, 54, 22],
    [3, 35, 11, 43, 1, 33, 9, 41],
    [51, 19, 59, 27, 49, 17, 57, 25],
    [15, 47, 7, 39, 13, 45, 5, 37],
    [63, 31, 55, 23, 61, 29, 53, 21],
];

/// A row's run of blocks in one of `COLORS`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    pub row: usize,
    pub from: usize,
    pub to: usize,
    pub color: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Picture {
    pub background: usize,
    pub runs: Vec<Run>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// Seconds of the drifting gradient.
    pub gray_at: f32,
    pub blue_at: f32,
    /// How far the blue has grown, 0 to 1, from this point of the button in design pixels.
    pub grown: f32,
    pub from: gpui_kit::Point<f32>,
}

fn wave(col: f32, row: f32, t: f32) -> f32 {
    let a = (col * 0.045 + row * 0.06 - t * 0.9).sin();
    let b = (col * 0.021 - row * 0.11 + t * 0.55).sin();
    0.5 + 0.3 * a + 0.2 * b
}

fn shade(wave: f32, threshold: f32) -> usize {
    ((wave * (SHADES - 1) as f32 + threshold) as usize).min(SHADES - 1)
}

/// The distance from `from` to the farthest corner, in blocks.
fn reach(from: gpui_kit::Point<f32>) -> f32 {
    let x = from.x.max(COLS as f32 - from.x);
    let y = from.y.max(ROWS as f32 - from.y);
    x.hypot(y)
}

fn color_at(look: &Look, center: gpui_kit::Point<f32>, front: f32, col: usize, row: usize) -> usize {
    let threshold = (f32::from(BAYER[row % 8][col % 8]) + 0.5) / 64.0;
    let (x, y) = (col as f32 + 0.5, row as f32 + 0.5);
    let behind = if look.grown <= 0.0 {
        -1.0
    } else if look.grown >= 1.0 {
        f32::MAX
    } else {
        front - (x - center.x).hypot(y - center.y) - threshold * EDGE
    };
    if behind < 0.0 {
        shade(wave(x, y, look.gray_at), threshold)
    } else if behind < RIM {
        2 * SHADES - 1
    } else {
        SHADES + shade(wave(x, y, look.blue_at), threshold)
    }
}

pub fn picture(look: &Look) -> Picture {
    let center = point(look.from.x / CELL, look.from.y / CELL);
    let front = look.grown * (reach(center) + EDGE);
    let mut cells = [[0u8; COLS]; ROWS];
    let mut count = [0usize; 2 * SHADES];
    for (row, line) in cells.iter_mut().enumerate() {
        for (col, cell) in line.iter_mut().enumerate() {
            let color = color_at(look, center, front, col, row);
            *cell = color as u8;
            count[color] += 1;
        }
    }
    let background = (0..count.len()).max_by_key(|&c| count[c]).unwrap_or(0);
    let mut runs = Vec::with_capacity(COLS * ROWS / 3);
    for (row, line) in cells.iter().enumerate() {
        let mut from = 0;
        for same in line.chunk_by(|a, b| a == b) {
            let (color, to) = (usize::from(same[0]), from + same.len());
            if color != background {
                runs.push(Run { row, from, to, color });
            }
            from = to;
        }
    }
    Picture { background, runs }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::Point;

    const CENTER: Point<f32> = Point { x: BUTTON.width * 0.5, y: BUTTON.height * 0.5 };

    fn look(grown: f32, from: Point<f32>) -> Look {
        Look { gray_at: 3.0, blue_at: 5.0, grown, from }
    }

    fn blue(p: &Picture) -> Vec<(usize, usize)> {
        let mut cells = vec![p.background; COLS * ROWS];
        for r in &p.runs {
            cells[r.row * COLS + r.from..r.row * COLS + r.to].fill(r.color);
        }
        let blue = |(i, c): (usize, usize)| (c >= SHADES).then_some((i % COLS, i / COLS));
        cells.into_iter().enumerate().filter_map(blue).collect()
    }

    #[test]
    fn off_has_no_blue_and_on_has_nothing_else() {
        assert!(blue(&picture(&look(0.0, CENTER))).is_empty());
        assert_eq!(blue(&picture(&look(1.0, CENTER))).len(), COLS * ROWS);
    }

    #[test]
    fn the_blue_grows_around_where_it_started_and_never_shrinks() {
        for from in [CENTER, point(96.0, 30.0), point(630.0, 100.0)] {
            let mut before = Vec::new();
            for step in 1..=20 {
                let cells = blue(&picture(&look(step as f32 / 20.0, from)));
                assert!(before.iter().all(|c| cells.contains(c)), "{from:?} at {step}");
                before = cells;
            }
            let early = blue(&picture(&look(0.12, from)));
            let mean = early.iter().map(|c| c.0 as f32 + 0.5).sum::<f32>() / early.len() as f32;
            assert!((mean * CELL - from.x).abs() < 60.0, "{from:?}: around {}", mean * CELL);
        }
    }

    #[test]
    fn a_picture_stays_cheap_to_draw() {
        for at in 0..200 {
            for grown in [0.0, 0.5, 1.0] {
                let t = at as f32 * 0.37;
                let look = Look { gray_at: t, blue_at: t, ..look(grown, CENTER) };
                let runs = picture(&look).runs.len();
                assert!(runs < 2600, "{runs} quads at {t} s, {grown} grown");
            }
        }
    }
}
