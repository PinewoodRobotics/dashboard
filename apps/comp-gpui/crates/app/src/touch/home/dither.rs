//! The button's picture: blocks in a few flat colors, ordered-dithered between them.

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

/// Indices into `COLORS`, by row and column.
pub type Picture = [[u8; COLS]; ROWS];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// Seconds of the drifting gradient.
    pub gray_at: f32,
    pub blue_at: f32,
    /// How far the blue has grown, 0 to 1, from this point of the button in design pixels.
    pub grown: f32,
    pub from: gpui_kit::Point<f32>,
}

/// `sin(col * per_col + row * per_row + phase)` of every block, from the sines of its column and
/// of its row.
struct Ripple {
    cols: [(f32, f32); COLS],
    rows: [(f32, f32); ROWS],
}

impl Ripple {
    fn new(per_col: f32, per_row: f32, phase: f32) -> Self {
        Self {
            cols: std::array::from_fn(|col| ((col as f32 + 0.5) * per_col).sin_cos()),
            rows: std::array::from_fn(|row| ((row as f32 + 0.5) * per_row + phase).sin_cos()),
        }
    }

    fn at(&self, col: usize, row: usize) -> f32 {
        let ((sin_c, cos_c), (sin_r, cos_r)) = (self.cols[col], self.rows[row]);
        sin_c * cos_r + cos_c * sin_r
    }
}

struct Wave(Ripple, Ripple);

impl Wave {
    fn new(t: f32) -> Self {
        Self(Ripple::new(0.045, 0.06, -t * 0.9), Ripple::new(0.021, -0.11, t * 0.55))
    }

    fn at(&self, col: usize, row: usize) -> f32 {
        0.5 + 0.3 * self.0.at(col, row) + 0.2 * self.1.at(col, row)
    }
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

pub fn picture(look: &Look) -> Picture {
    let center = point(look.from.x / CELL, look.from.y / CELL);
    let front = look.grown * (reach(center) + EDGE);
    let (gray, blue) = (Wave::new(look.gray_at), Wave::new(look.blue_at));
    let color_at = |col: usize, row: usize| {
        let threshold = (f32::from(BAYER[row % 8][col % 8]) + 0.5) / 64.0;
        let behind = if look.grown <= 0.0 {
            -1.0
        } else if look.grown >= 1.0 {
            f32::MAX
        } else {
            let (x, y) = (col as f32 + 0.5, row as f32 + 0.5);
            front - (x - center.x).hypot(y - center.y) - threshold * EDGE
        };
        if behind < 0.0 {
            shade(gray.at(col, row), threshold)
        } else if behind < RIM {
            2 * SHADES - 1
        } else {
            SHADES + shade(blue.at(col, row), threshold)
        }
    };
    std::array::from_fn(|row| std::array::from_fn(|col| color_at(col, row) as u8))
}

/// The picture's pixels in BGRA, with block edges at these pixels.
pub fn pixels(picture: &Picture, cols: &[u32; COLS + 1], rows: &[u32; ROWS + 1]) -> Vec<u8> {
    let colors = COLORS.map(|c| [c.b, c.g, c.r, c.a].map(|v| (v * 255.0).round() as u8));
    let at = |edge: u32| edge as usize * 4;
    let width = at(cols[COLS]);
    let mut pixels = vec![0; width * rows[ROWS] as usize];
    for (line, edges) in picture.iter().zip(rows.windows(2)) {
        let (top, bottom) = (edges[0] as usize * width, edges[1] as usize * width);
        let Some((first, rest)) = pixels[top..bottom].split_at_mut_checked(width) else {
            continue;
        };
        for (color, edges) in line.iter().zip(cols.windows(2)) {
            for pixel in first[at(edges[0])..at(edges[1])].as_chunks_mut().0 {
                *pixel = colors[usize::from(*color)];
            }
        }
        for copy in rest.chunks_exact_mut(width) {
            copy.copy_from_slice(first);
        }
    }
    pixels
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
        let blue = |(i, c): (usize, &u8)| (usize::from(*c) >= SHADES).then_some((i % COLS, i / COLS));
        p.as_flattened().iter().enumerate().filter_map(blue).collect()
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
    fn the_waves_are_the_sines_they_stand_for() {
        for t in [0.0, 3.7, 900.0] {
            let wave = Wave::new(t);
            for (col, row) in [(0, 0), (77, 13), (COLS - 1, ROWS - 1)] {
                let (x, y) = (col as f32 + 0.5, row as f32 + 0.5);
                let a = (x * 0.045 + y * 0.06 - t * 0.9).sin();
                let b = (x * 0.021 - y * 0.11 + t * 0.55).sin();
                assert!((wave.at(col, row) - (0.5 + 0.3 * a + 0.2 * b)).abs() < 1e-3);
            }
        }
    }

    #[test]
    fn blocks_fill_the_pixels_between_their_edges() {
        for scale in [0.05, 0.9, 1.0, 1.51, 2.0] {
            let edge = |i: usize| (i as f32 * CELL * scale).round() as u32;
            let (cols, rows) = (std::array::from_fn(edge), std::array::from_fn(edge));
            let picture = picture(&look(0.5, CENTER));
            let pixels = pixels(&picture, &cols, &rows);
            let (width, height) = (cols[COLS] as usize, rows[ROWS] as usize);
            assert_eq!(pixels.len(), width * height * 4);
            for (row, col) in [(0, 0), (12, 80), (ROWS - 1, COLS - 1)] {
                let color = COLORS[usize::from(picture[row][col])];
                for y in rows[row]..rows[row + 1] {
                    for x in cols[col]..cols[col + 1] {
                        let at = (y as usize * width + x as usize) * 4;
                        assert_eq!(pixels[at + 2], (color.r * 255.0).round() as u8);
                    }
                }
            }
        }
    }
}
