//! The button's picture: blocks in a few flat colors, ordered-dithered between them.

use gpui_kit::{Point, Rgba, point};

use crate::theme::hex;

/// The side of a block in design pixels, before it is rounded to whole pixels of the display.
pub const CELL: f32 = 4.0;

const GRAY: [Rgba; 6] =
    [hex(0x25272c), hex(0x2e3137), hex(0x383b42), hex(0x43474f), hex(0x555963), hex(0x6a6f7a)];
const BLUE: [Rgba; 5] = [hex(0x0c48b4), hex(0x1260e6), hex(0x1a73ff), hex(0x2f80ff), hex(0x458dff)];
/// The drifting gradient runs through this many shades. The grays above them and the blue below
/// them are for presses.
const SHADES: usize = 4;
const DEEP: usize = BLUE.len() - SHADES;
const COLORS: [Rgba; GRAY.len() + BLUE.len()] = [
    GRAY[0], GRAY[1], GRAY[2], GRAY[3], GRAY[4], GRAY[5], BLUE[0], BLUE[1], BLUE[2], BLUE[3],
    BLUE[4],
];

/// How wide the edge of a growing color is dithered, and the bright rim of the blue, in blocks.
const EDGE: f32 = 34.0;
const RIM: f32 = 9.0;
/// The first and last blocks around the finger, skipped: a few alone look like a fault.
const QUIET: f32 = 8.0;
/// A [`Front`] spread no farther than this shows nothing yet, wherever on the button it starts.
pub const UNSEEN: f32 = 0.035;
const PRESS_EDGE: f32 = 24.0;
/// How far the gray lights up ahead of the blue.
const AHEAD: f32 = 14.0;
const AHEAD_EDGE: f32 = 16.0;
const AHEAD_LIFT: f32 = 1.2;
const DIM: f32 = 1.4;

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

/// Blocks of whole display pixels, so that all are the same size at any size of the window. The
/// last ones may be cut off.
#[derive(Clone, Copy, Debug)]
pub struct Grid {
    pub width: usize,
    pub height: usize,
    /// Display pixels a side.
    block: usize,
    /// The same in blocks of [`CELL`], the unit of everything drawn.
    step: f32,
}

impl Grid {
    /// `scale` is the display pixels in a design pixel.
    pub fn new(width: usize, height: usize, scale: f32) -> Self {
        let block = (CELL * scale).round().max(1.0);
        Self { width, height, block: block as usize, step: block / (CELL * scale) }
    }

    pub fn cols(&self) -> usize {
        self.width.div_ceil(self.block)
    }

    pub fn rows(&self) -> usize {
        self.height.div_ceil(self.block)
    }

    fn middle(&self, i: usize) -> f32 {
        (i as f32 + 0.5) * self.step
    }

    /// The distance from `from` to the farthest corner.
    fn reach(&self, from: Point<f32>) -> f32 {
        let far = |at: f32, blocks: usize| at.max(blocks as f32 * self.step - at);
        far(from.x, self.cols()).hypot(far(from.y, self.rows()))
    }
}

/// A finger's mark on the gray or on the blue, which spreads like the blue does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Press {
    /// In design pixels of the button.
    pub from: Point<f32>,
    /// How far the edge is out, in blocks.
    pub front: f32,
    /// In shades, lighter on the gray and darker on the blue.
    pub lift: f32,
    /// Lighter on both.
    pub ring: f32,
    pub on_blue: bool,
}

/// A color that grows from a point, in design pixels of the button, over what was there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Front {
    pub blue: bool,
    pub from: Point<f32>,
    /// 0 to 1, where it covers the button.
    pub spread: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    /// Seconds of the drifting gradient.
    pub gray_at: f32,
    pub blue_at: f32,
    /// Whether the button is blue under the fronts.
    pub blue: bool,
    /// Each over the ones before it.
    pub fronts: Vec<Front>,
    pub presses: Vec<Press>,
    /// How far the gray has gone dark for want of a robot, 0 to 1.
    pub dim: f32,
}

/// `sin(col * per_col + row * per_row + phase)` of every block, from the sines of its column and
/// of its row.
struct Ripple {
    cols: Vec<(f32, f32)>,
    rows: Vec<(f32, f32)>,
}

impl Ripple {
    fn new(grid: &Grid, per_col: f32, per_row: f32, phase: f32) -> Self {
        Self {
            cols: (0..grid.cols()).map(|col| (grid.middle(col) * per_col).sin_cos()).collect(),
            rows: (0..grid.rows()).map(|row| (grid.middle(row) * per_row + phase).sin_cos()).collect(),
        }
    }

    fn at(&self, col: usize, row: usize) -> f32 {
        let ((sin_c, cos_c), (sin_r, cos_r)) = (self.cols[col], self.rows[row]);
        sin_c * cos_r + cos_c * sin_r
    }
}

struct Wave(Ripple, Ripple);

impl Wave {
    fn new(grid: &Grid, t: f32) -> Self {
        Self(Ripple::new(grid, 0.045, 0.06, -t * 0.9), Ripple::new(grid, 0.021, -0.11, t * 0.55))
    }

    fn at(&self, col: usize, row: usize) -> f32 {
        0.5 + 0.3 * self.0.at(col, row) + 0.2 * self.1.at(col, row)
    }
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn blocks(p: Point<f32>) -> Point<f32> {
    point(p.x / CELL, p.y / CELL)
}

impl Press {
    /// The shades it adds to a block this far from the finger.
    fn at(&self, away: f32, threshold: f32) -> f32 {
        // The blocks that round up to the next shade come first, or the edge would be striped.
        let behind = self.front - away - (1.0 - threshold) * PRESS_EDGE;
        match behind {
            ..0.0 => 0.0,
            ..RIM if self.on_blue => 2.0 * self.ring,
            ..RIM => self.lift + self.ring,
            _ if self.on_blue => -self.lift,
            _ => self.lift,
        }
    }
}

/// The color of every block, row by row, as indices into `COLORS`.
pub fn picture(look: &Look, grid: &Grid) -> Vec<u8> {
    let edge = |front: &Front| {
        let from = blocks(front.from);
        let out = match front.spread {
            1.0.. => f32::INFINITY,
            spread => (spread * (grid.reach(from) + EDGE + QUIET) - QUIET).max(0.0),
        };
        (front.blue, from, out)
    };
    let fronts: Vec<(bool, Point<f32>, f32)> = look.fronts.iter().rev().map(edge).collect();
    let presses: Vec<(Point<f32>, Press)> = look.presses.iter().map(|p| (blocks(p.from), *p)).collect();
    let (gray, blue) = (Wave::new(grid, look.gray_at), Wave::new(grid, look.blue_at));
    let color_at = |row: usize, col: usize| {
        // Squeezed, so that no lone blocks speckle a shade that is all but flat.
        let threshold = 0.06 + 0.88 * (f32::from(BAYER[row % 8][col % 8]) + 0.5) / 64.0;
        let from = |p: Point<f32>| (grid.middle(col) - p.x).hypot(grid.middle(row) - p.y);
        let shade = |value: f32, shades: usize| ((value + threshold).max(0.0) as usize).min(shades - 1);
        let pressed = |on_blue: bool| {
            let marks = presses.iter().filter(|(_, press)| press.on_blue == on_blue);
            let marks = marks.map(|(at, press)| press.at(from(*at), threshold));
            marks.fold(0.0, |most: f32, mark| if mark.abs() > most.abs() { mark } else { most })
        };
        let (mut is_blue, mut lift, mut rim) = (look.blue, pressed(false), false);
        for &(over, center, front) in &fronts {
            let away = from(center);
            let behind = front - away - threshold * EDGE;
            if behind >= 0.0 {
                is_blue = over;
                if over {
                    rim |= behind < RIM;
                } else {
                    lift = lift.max(AHEAD_LIFT * (1.0 - smooth(behind / AHEAD_EDGE)));
                }
                break;
            }
            if over {
                let ahead = front + (front * 0.4).min(AHEAD);
                lift = lift.max(AHEAD_LIFT * smooth((ahead - away) / AHEAD_EDGE));
            } else {
                rim |= behind >= -RIM.min(front);
            }
        }
        if is_blue && rim {
            return COLORS.len() - 1;
        }
        if is_blue {
            let value = DEEP as f32 + blue.at(col, row) * (SHADES - 1) as f32 + pressed(true);
            return GRAY.len() + shade(value, BLUE.len());
        }
        let value = gray.at(col, row) * (SHADES - 1) as f32 + lift - DIM * look.dim;
        shade(value, GRAY.len())
    };
    let cells = (0..grid.rows()).flat_map(|row| (0..grid.cols()).map(move |col| (row, col)));
    cells.map(|(row, col)| color_at(row, col) as u8).collect()
}

#[cfg(test)]
pub fn is_blue(color: u8) -> bool {
    usize::from(color) >= GRAY.len()
}

/// The picture's pixels in BGRA.
pub fn pixels(picture: &[u8], grid: &Grid) -> Vec<u8> {
    let colors = COLORS.map(|c| [c.b, c.g, c.r, c.a].map(|v| (v * 255.0).round() as u8));
    let mut pixels = Vec::with_capacity(grid.width * grid.height * 4);
    for (i, line) in picture.chunks_exact(grid.cols().max(1)).enumerate() {
        let start = pixels.len();
        for (col, color) in line.iter().enumerate() {
            let wide = grid.block.min(grid.width - col * grid.block);
            pixels.extend(std::iter::repeat_n(colors[usize::from(*color)], wide).flatten());
        }
        let row = start..pixels.len();
        for _ in 1..grid.block.min(grid.height - i * grid.block) {
            pixels.extend_from_within(row.clone());
        }
    }
    pixels
}

#[cfg(test)]
mod tests {
    use super::super::BUTTON;
    use super::*;

    const CENTER: Point<f32> = Point { x: BUTTON.width * 0.5, y: BUTTON.height * 0.5 };
    const FINGER: Point<f32> = Point { x: 100.0, y: 30.0 };

    fn grid() -> Grid {
        grid_at(1.0)
    }

    fn grid_at(scale: f32) -> Grid {
        let px = |v: f32| (v * scale).round() as usize;
        Grid::new(px(BUTTON.width), px(BUTTON.height), scale)
    }

    fn look(grown: f32, from: Point<f32>) -> Look {
        over(false, vec![Front { blue: true, from, spread: grown }])
    }

    fn over(blue: bool, fronts: Vec<Front>) -> Look {
        Look { gray_at: 3.0, blue_at: 5.0, blue, fronts, presses: Vec::new(), dim: 0.0 }
    }

    fn pressed(grown: f32, front: f32) -> Look {
        let press = Press { from: FINGER, front, lift: 1.5, ring: 1.0, on_blue: false };
        Look { presses: vec![press], ..look(grown, FINGER) }
    }

    fn blue(p: &[u8]) -> Vec<(usize, usize)> {
        let cols = grid().cols();
        let blue = |(i, c): (usize, &u8)| (usize::from(*c) >= GRAY.len()).then_some((i % cols, i / cols));
        p.iter().enumerate().filter_map(blue).collect()
    }

    fn contrast(a: Rgba, b: Rgba) -> f32 {
        let linear = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        let light = |c: Rgba| 0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b) + 0.05;
        (light(a) / light(b)).max(light(b) / light(a))
    }

    #[test]
    fn off_has_no_blue_and_on_has_nothing_else() {
        assert!(blue(&picture(&look(0.0, CENTER), &grid())).is_empty());
        assert_eq!(blue(&picture(&look(1.0, CENTER), &grid())).len(), 160 * 26);
    }

    #[test]
    fn the_blue_grows_around_where_it_started_and_never_shrinks() {
        for from in [CENTER, point(96.0, 30.0), point(630.0, 100.0)] {
            let mut before = Vec::new();
            for step in 1..=20 {
                let cells = blue(&picture(&look(step as f32 / 20.0, from), &grid()));
                assert!(before.iter().all(|c| cells.contains(c)), "{from:?} at {step}");
                before = cells;
            }
            let early = blue(&picture(&look(0.12, from), &grid()));
            let mean = early.iter().map(|c| c.0 as f32 + 0.5).sum::<f32>() / early.len() as f32;
            assert!((mean * CELL - from.x).abs() < 60.0, "{from:?}: around {}", mean * CELL);
        }
    }

    #[test]
    fn a_press_is_gray_lights_only_around_the_finger_and_starts_from_nothing() {
        let still = picture(&look(0.0, FINGER), &grid());
        assert_eq!(picture(&pressed(0.0, 0.0), &grid()), still);
        let press = picture(&pressed(0.0, 38.0), &grid());
        assert!(blue(&press).is_empty());
        let lit = press.iter().zip(&still).enumerate().filter(|(_, (a, b))| a != b);
        let away = |i: usize| ((i % 160) as f32 + 0.5 - 25.0).hypot((i / 160) as f32 + 0.5 - 7.5);
        assert!(lit.clone().count() > 700);
        assert!(lit.clone().all(|(i, (a, b))| a > b && away(i) < 38.0));
    }

    #[test]
    fn the_gray_spreads_from_the_finger_until_no_blue_is_left() {
        let stopped = |spread: f32| picture(&over(true, vec![Front { blue: false, from: FINGER, spread }]), &grid());
        assert_eq!(stopped(0.0), picture(&look(1.0, FINGER), &grid()));
        assert_eq!(stopped(1.0), picture(&look(0.0, FINGER), &grid()));
        let mut before = blue(&stopped(0.0));
        for step in 1..=20 {
            let cells = blue(&stopped(step as f32 / 20.0));
            assert!(cells.iter().all(|c| before.contains(c)), "at {step}");
            before = cells;
        }
        let half = blue(&stopped(0.5));
        assert!(half.contains(&(150, 13)) && !half.contains(&(25, 7)));
    }

    #[test]
    fn a_color_grows_over_one_still_growing_without_a_jump() {
        let other = point(400.0, 80.0);
        for started in [true, false] {
            let below = Front { blue: started, from: FINGER, spread: 0.6 };
            let shown = |spread: f32| {
                let front = Front { blue: !started, from: other, spread };
                picture(&over(!started, vec![below, front]), &grid())
            };
            let alone = picture(&over(!started, vec![below]), &grid());
            assert_eq!(shown(0.0), alone);
            assert_eq!(shown(1.0), picture(&over(!started, Vec::new()), &grid()));
            let old = |p: &[u8]| {
                let cells = blue(p);
                let all = (0..26).flat_map(|row| (0..160).map(move |col| (col, row)));
                all.filter(|c| cells.contains(c) == started).collect::<Vec<_>>()
            };
            let mut before = old(&alone);
            for step in 1..=20 {
                let cells = old(&shown(step as f32 / 20.0));
                assert!(cells.iter().all(|c| before.contains(c)), "{started} at {step}");
                before = cells;
            }
        }
    }

    #[test]
    fn a_front_that_counts_as_unseen_changes_nothing() {
        for scale in [0.4, 1.0, 1.51] {
            for from in [CENTER, FINGER, point(0.0, 0.0), point(640.0, 104.0)] {
                for blue in [true, false] {
                    let front = Front { blue, from, spread: UNSEEN };
                    let grid = grid_at(scale);
                    let without = picture(&over(!blue, Vec::new()), &grid);
                    assert!(picture(&over(!blue, vec![front]), &grid) == without, "{scale} {from:?} {blue}");
                }
            }
        }
    }

    #[test]
    fn a_press_on_the_blue_stays_blue_and_marks_only_around_the_finger() {
        let press = Press { from: FINGER, front: 38.0, lift: 1.5, ring: 1.0, on_blue: true };
        let marked = |grown| picture(&Look { presses: vec![press], ..look(grown, FINGER) }, &grid());
        assert_eq!(marked(0.0), picture(&look(0.0, FINGER), &grid()));
        let (still, pressed) = (picture(&look(1.0, FINGER), &grid()), marked(1.0));
        assert_eq!(blue(&pressed).len(), 160 * 26);
        let changed = pressed.iter().zip(&still).enumerate().filter(|(_, (a, b))| a != b);
        let away = |i: usize| ((i % 160) as f32 + 0.5 - 25.0).hypot((i / 160) as f32 + 0.5 - 7.5);
        assert!(changed.clone().count() > 700);
        assert!(changed.clone().all(|(i, _)| away(i) < 38.0));
    }

    #[test]
    fn a_press_flows_into_the_blue() {
        let changed = |a: &[u8], b: &[u8]| a.iter().zip(b).filter(|(a, b)| a != b).count();
        let mut before = picture(&pressed(0.0, 38.0), &grid());
        for step in 1..=100 {
            let now = picture(&pressed(step as f32 / 100.0, 38.0), &grid());
            assert!(changed(&before, &now) < 260, "{} blocks change at {step}", changed(&before, &now));
            before = now;
        }
    }

    #[test]
    fn white_words_can_be_read_on_every_shade() {
        let white = crate::theme::WHITE;
        assert!(GRAY.iter().all(|c| contrast(white, *c) > 4.5));
        assert!(BLUE.iter().all(|c| contrast(white, *c) > 3.0), "large text");
        let dark = picture(&Look { dim: 1.0, ..look(0.0, CENTER) }, &grid());
        let brightest = GRAY[usize::from(*dark.iter().max().unwrap())];
        assert!(contrast(crate::theme::ZINC_400, brightest) > 4.0);
    }

    #[test]
    fn the_waves_are_the_sines_they_stand_for() {
        for t in [0.0, 3.7, 900.0] {
            let wave = Wave::new(&grid(), t);
            for (col, row) in [(0, 0), (77, 13), (159, 25)] {
                let (x, y) = (col as f32 + 0.5, row as f32 + 0.5);
                let a = (x * 0.045 + y * 0.06 - t * 0.9).sin();
                let b = (x * 0.021 - y * 0.11 + t * 0.55).sin();
                assert!((wave.at(col, row) - (0.5 + 0.3 * a + 0.2 * b)).abs() < 1e-3);
            }
        }
    }

    #[test]
    fn blocks_are_square_and_fill_the_button_at_any_scale() {
        for scale in [0.05, 0.9, 1.0, 1.51, 2.0] {
            let grid = grid_at(scale);
            let picture = picture(&look(0.5, CENTER), &grid);
            let pixels = pixels(&picture, &grid);
            assert_eq!(pixels.len(), grid.width * grid.height * 4, "{scale}");
            for y in 0..grid.height {
                for x in 0..grid.width {
                    let color = COLORS[usize::from(picture[y / grid.block * grid.cols() + x / grid.block])];
                    assert_eq!(pixels[(y * grid.width + x) * 4 + 2], (color.r * 255.0).round() as u8);
                }
            }
        }
    }
}
