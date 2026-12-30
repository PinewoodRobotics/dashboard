//! Where the robot's cameras saw balls, as a yellow glow on the carpet: one small picture that the
//! GPU enlarges, drawn again only while the map changes.

use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dash_core::dash::DashFuel;
use dash_core::dash::wire::{FUEL_CELL_M, FUEL_CELLS, FUEL_COLS, FUEL_PER_BALL, FUEL_ROWS};
use dash_core::field::frame::{FIELD_LENGTH_M, FIELD_WIDTH_M};
use dash_core::playback::Alliance;
use gpui_kit::{Bounds, Point, RenderImage};
use image::RgbaImage;

use super::field::on_panel;
use crate::anim;

/// The game ball of the 3D field, in BGR.
const YELLOW: [u8; 3] = [0x43, 0xcb, 0xfa];
/// However many balls there are, the field stays visible through them.
const MOST: f32 = 0.92;
const MANY: f32 = 0.6;
/// The GPU blends in sRGB, where a glow falls off too soon. Below 1 lifts its faint parts.
const LIFT: f32 = 0.7;
/// With fewer balls than the first in every square of 2 by 2 cells around it, a cell stays dark, so
/// that what is left of old sightings does not cover the field in blotches. A ball just seen
/// reaches the second however those cells share it.
const RESIDUE: Range<f32> = 0.4..0.9;
/// Yellow over blue is grey. So on the blue bump the glow is a purer yellow and brighter, and what
/// is under it goes over to the carpet's color sooner than the yellow comes in.
const YELLOW_ON_BLUE: [u8; 3] = [0x1e, 0xcd, 0xff];
const CARPET: [u8; 3] = [0x21, 0x1a, 0x18];
const BRIGHTENS: f32 = 1.8;
const HIDES: f32 = 5.0;
const BLUE_BUMP_X_M: Range<f64> = 4.02..5.22;
const BLUE_BUMP_Y_M: Range<f64> = 1.31..6.77;
/// The GPU blends color and alpha apart, so where both change at once there would be a bright line.
const BLUE_FADES_M: f64 = 0.4;

const PER_CELL: usize = 4;
/// One more pixel on each side, so that at the carpet's edges the GPU blends nothing else in.
const WIDE: usize = FUEL_ROWS * PER_CELL + 2;
const TALL: usize = FUEL_COLS * PER_CELL + 2;
const PIXEL_M: f64 = FUEL_CELL_M / PER_CELL as f64;

/// Slightly longer than the 0.2 s between two maps, so that one flows into the next.
const EASE: Duration = Duration::from_millis(230);
const DRAWN_EVERY: Duration = Duration::from_millis(30);
const FRAME: Duration = Duration::from_millis(16);

const EMPTY: [u8; FUEL_CELLS] = [0; FUEL_CELLS];

pub struct FuelMap {
    seen: [u8; FUEL_CELLS],
    from: Vec<f32>,
    to: Vec<f32>,
    since: Option<Instant>,
    drawn: Option<Instant>,
    bottom: Alliance,
    picture: Option<Arc<RenderImage>>,
}

impl Default for FuelMap {
    fn default() -> Self {
        Self {
            seen: EMPTY,
            from: vec![0.0; FUEL_CELLS],
            to: vec![0.0; FUEL_CELLS],
            since: None,
            drawn: None,
            bottom: Alliance::Red,
            picture: None,
        }
    }
}

impl FuelMap {
    pub fn easing(&self) -> bool {
        self.since.is_some()
    }

    /// The picture to draw now, the same one until it has to change.
    pub fn step(&mut self, fuel: Option<&Arc<DashFuel>>, bottom: Alliance) -> Option<Arc<RenderImage>> {
        let now = anim::now();
        let seen = fuel.map_or(&EMPTY, |f| &f.balls_20th);
        let turned = std::mem::replace(&mut self.bottom, bottom) != bottom;
        let new = *seen != self.seen;
        if new {
            self.from = self.balls(now);
            self.to = worth_showing(seen);
            self.seen = *seen;
            self.since = Some(now.checked_sub(FRAME).unwrap_or(now));
        }
        let due = self.easing() && self.drawn.is_none_or(|at| now - at >= DRAWN_EVERY);
        if turned || new || due {
            let balls = self.balls(now);
            self.since = self.since.filter(|at| now - *at < EASE);
            self.drawn = Some(now);
            self.picture = balls.iter().any(|b| *b > 0.0).then(|| {
                let frame = image::Frame::new(picture(&balls, bottom));
                Arc::new(RenderImage::new(vec![frame]))
            });
        }
        self.picture.clone()
    }

    fn balls(&self, now: Instant) -> Vec<f32> {
        let there = self.since.map_or(1.0, |at| ((now - at).as_secs_f32() / EASE.as_secs_f32()).min(1.0));
        let between = |(from, to): (&f32, &f32)| from + (to - from) * there;
        self.from.iter().zip(&self.to).map(between).collect()
    }
}

fn opacity(balls: f32) -> f32 {
    if balls > 0.0 { MOST * (balls / (balls + MANY)).powf(LIFT) } else { 0.0 }
}

/// The balls in each cell, without the [`RESIDUE`].
fn worth_showing(balls_20th: &[u8; FUEL_CELLS]) -> Vec<f32> {
    let balls = |col: usize, row: usize| f32::from(balls_20th[row * FUEL_COLS + col]) / FUEL_PER_BALL;
    let square = |col: usize, row: usize| {
        let (right, below) = ((col + 1).min(FUEL_COLS - 1), (row + 1).min(FUEL_ROWS - 1));
        (col..=right).map(|c| (row..=below).map(|r| balls(c, r)).sum::<f32>()).sum::<f32>()
    };
    let shown = |i: usize| {
        let (col, row) = (i % FUEL_COLS, i / FUEL_COLS);
        let here = balls(col, row);
        if here == 0.0 {
            return 0.0;
        }
        let (left, above) = (col.saturating_sub(1), row.saturating_sub(1));
        let squares = [square(col, row), square(left, row), square(col, above), square(left, above)];
        let around = squares.into_iter().fold(0.0, f32::max);
        let sure = ((around - RESIDUE.start) / (RESIDUE.end - RESIDUE.start)).clamp(0.0, 1.0);
        here * sure * sure * (3.0 - 2.0 * sure)
    };
    (0..FUEL_CELLS).map(shown).collect()
}

/// 1 on the blue bump, 0 from [`BLUE_FADES_M`] away.
fn blueness(x_m: f64, y_m: f64) -> f32 {
    let away = |at: f64, bump: Range<f64>| (bump.start - at).max(at - bump.end).max(0.0);
    let away = away(x_m, BLUE_BUMP_X_M).max(away(y_m, BLUE_BUMP_Y_M));
    (1.0 - away / BLUE_FADES_M).max(0.0) as f32
}

/// In BGRA. Over the carpet it looks the same for any `blueness` below 1.
fn glow(opacity: f32, blueness: f32) -> [u8; 4] {
    if blueness == 0.0 {
        let [b, g, r] = YELLOW;
        return [b, g, r, (255.0 * opacity).round() as u8];
    }
    let (color, brightens) = if blueness == 1.0 { (YELLOW_ON_BLUE, BRIGHTENS) } else { (YELLOW, 1.0) };
    let hides = 1.0 + (HIDES - 1.0) * blueness;
    let bright = 1.0 - (1.0 - opacity).powf(brightens);
    let hidden = 1.0 - (1.0 - opacity).powf(hides);
    let yellow = if hidden > 0.0 { bright / hidden } else { brightens / hides };
    let mixed = |i: usize| f32::from(CARPET[i]) * (1.0 - yellow) + f32::from(color[i]) * yellow;
    [mixed(0), mixed(1), mixed(2), 255.0 * hidden].map(|v| v.round() as u8)
}

/// For each pixel, the four cells around it and how much of each: a cubic B-spline, which shows
/// neither the cells nor whether a ball lies in the middle of one or between several.
fn blends(cells: usize) -> Vec<([usize; 4], [f32; 4])> {
    let blend = |i: usize| {
        let at = (i as f32 - 0.5) / PER_CELL as f32 - 0.5;
        let t = at - at.floor();
        let near = [-1, 0, 1, 2].map(|k| (at.floor() as i32 + k).clamp(0, cells as i32 - 1) as usize);
        let share = [
            (1.0 - t).powi(3),
            3.0 * t.powi(3) - 6.0 * t * t + 4.0,
            -3.0 * t.powi(3) + 3.0 * t * t + 3.0 * t + 1.0,
            t.powi(3),
        ];
        (near, share.map(|v| v / 6.0))
    };
    (0..cells * PER_CELL + 2).map(blend).collect()
}

/// As it lies on the panel: x runs down it with the red wall at the bottom.
fn picture(balls: &[f32], bottom: Alliance) -> RgbaImage {
    let across = blends(FUEL_ROWS);
    let middle = |pixel: usize| (pixel as f64 - 0.5) * PIXEL_M;
    let mut pixels = Vec::with_capacity(TALL * WIDE);
    for (i, (cols, share)) in blends(FUEL_COLS).into_iter().enumerate() {
        let line: [f32; FUEL_ROWS] = std::array::from_fn(|row| {
            let cell = |k: usize| balls[row * FUEL_COLS + cols[k]] * share[k];
            cell(0) + cell(1) + cell(2) + cell(3)
        });
        pixels.extend(across.iter().enumerate().map(|(j, (rows, share))| {
            let cell = |k: usize| line[rows[k]] * share[k];
            glow(opacity(cell(0) + cell(1) + cell(2) + cell(3)), blueness(middle(i), middle(j)))
        }));
    }
    if !bottom.is_red() {
        pixels.reverse();
    }
    RgbaImage::from_raw(WIDE as u32, TALL as u32, pixels.into_flattened()).unwrap_or_default()
}

fn on_field(bottom: Alliance, from: Point<f64>, to: Point<f64>) -> Bounds<f32> {
    let (a, b) = (on_panel(bottom, from.x, from.y), on_panel(bottom, to.x, to.y));
    Bounds::from_corners(a.min(&b), a.max(&b))
}

/// Where the picture lies on the panel, in design pixels. It reaches past the [`carpet`].
pub fn area(bottom: Alliance) -> Bounds<f32> {
    let end = |cells: usize| cells as f64 * FUEL_CELL_M + PIXEL_M;
    on_field(bottom, Point::new(-PIXEL_M, -PIXEL_M), Point::new(end(FUEL_COLS), end(FUEL_ROWS)))
}

pub fn carpet(bottom: Alliance) -> Bounds<f32> {
    on_field(bottom, Point::default(), Point::new(FIELD_LENGTH_M, FIELD_WIDTH_M))
}

#[cfg(test)]
mod tests {
    use dash_core::dash::FuelSource;

    use super::super::field::PX_PER_M;
    use super::super::picture as field_picture;
    use super::*;
    use crate::anim::held;

    fn map(cells: &[(usize, usize, u8)]) -> Arc<DashFuel> {
        let mut map = DashFuel::unseen(FuelSource::SimulatedCameras);
        for &(col, row, balls) in cells {
            map.balls_20th[row * FUEL_COLS + col] = balls;
        }
        Arc::new(map)
    }

    fn settled(cells: &[(usize, usize, u8)], bottom: Alliance) -> Arc<RenderImage> {
        let _held = held::hold();
        let (mut fuel, map) = (FuelMap::default(), map(cells));
        fuel.step(Some(&map), bottom);
        held::pass(300);
        fuel.step(Some(&map), bottom).unwrap()
    }

    /// How strong the picture is at a place on the panel.
    fn strength(picture: &RenderImage, bottom: Alliance, at: Point<f32>) -> u8 {
        let area = area(bottom);
        let x = ((at.x - area.origin.x) / area.size.width * WIDE as f32) as usize;
        let y = ((at.y - area.origin.y) / area.size.height * TALL as f32) as usize;
        picture.as_bytes(0).unwrap()[(y * WIDE + x) * 4 + 3]
    }

    #[test]
    fn a_cell_glows_where_a_robot_in_it_would_be_drawn() {
        for bottom in Alliance::BOTH {
            for (col, row) in [(10, 5), (60, 28), (0, 0), (66, 0), (0, 32)] {
                let picture = settled(&[(col, row, 100)], bottom);
                let middle = |cell: usize| (cell as f64 + 0.5) * FUEL_CELL_M;
                let at = |x_m, y_m| strength(&picture, bottom, on_panel(bottom, x_m, y_m));
                let (x, y) = (middle(col), middle(row));
                let strongest = *picture.as_bytes(0).unwrap().iter().skip(3).step_by(4).max().unwrap();
                assert!(strongest > 100 && f32::from(at(x, y)) > 0.9 * f32::from(strongest), "{bottom:?} {col} {row}");
                let (far_x, far_y) = (if col < 33 { x + 0.8 } else { x - 0.8 }, if row < 16 { y + 0.8 } else { y - 0.8 });
                assert_eq!((at(far_x, y), at(x, far_y)), (0, 0), "{bottom:?} {col} {row}");
                assert_eq!(at(FIELD_LENGTH_M - x.min(16.4), FIELD_WIDTH_M - y.min(7.9)), 0, "{bottom:?} {col} {row}");
            }
        }
    }

    #[test]
    fn the_picture_covers_the_carpet_and_is_cut_there() {
        let m = PX_PER_M as f32;
        let near = |a: f32, b: f32| assert!((a - b).abs() < 0.01, "{a}, not {b}");
        for bottom in Alliance::BOTH {
            let (area, carpet) = (area(bottom), carpet(bottom));
            near(carpet.size.width, 8.069 * m);
            near(carpet.size.height, 16.541 * m);
            near(area.size.width, (8.25 + 0.125) * m);
            near(area.size.height, (16.75 + 0.125) * m);
            let blue_corner = on_panel(bottom, 0.0, 0.0);
            let over = if bottom.is_red() { carpet.origin - area.origin } else { area.bottom_right() - carpet.bottom_right() };
            near(over.x, 0.0625 * m);
            near(over.y, 0.0625 * m);
            let corner = if bottom.is_red() { carpet.origin } else { carpet.bottom_right() };
            assert_eq!(corner, blue_corner);
        }
        let edge = settled(&[(66, 10, 40)], Alliance::Red);
        assert!(strength(&edge, Alliance::Red, on_panel(Alliance::Red, 16.5, 2.625)) > 60, "a ball at the wall");
    }

    #[test]
    fn a_ball_is_quiet_wherever_it_lies_and_a_pile_strong_but_see_through() {
        let strongest = |cells: &[(usize, usize, u8)]| {
            let picture = settled(cells, Alliance::Red);
            let alpha = picture.as_bytes(0).unwrap().iter().skip(3).step_by(4).max().copied().unwrap();
            f32::from(alpha) / 255.0
        };
        let inside = strongest(&[(30, 10, 20)]);
        let between = strongest(&[(30, 10, 5), (31, 10, 5), (30, 11, 5), (31, 11, 5)]);
        assert!((0.3..0.5).contains(&inside) && (0.3..0.5).contains(&between), "{inside} {between}");
        let pile: Vec<_> = (0..25).map(|i| (30 + i % 5, 10 + i / 5, 90)).collect();
        assert!((0.65..MOST).contains(&strongest(&pile)));
        let most: Vec<_> = pile.iter().map(|&(col, row, _)| (col, row, 255)).collect();
        assert!(strongest(&most) < MOST);
    }

    /// The panel in BGR at one pixel to a design pixel, as the field, the glow and the tall pieces
    /// painted in this order make it, and before the glow.
    fn panel(balls: u8, bottom: Alliance) -> [RgbaImage; 2] {
        let cells: Vec<_> = (0..FUEL_CELLS).map(|i| (i % FUEL_COLS, i / FUEL_COLS, balls)).collect();
        let glow = settled(&cells, bottom);
        let field = field_picture::load(bottom, (640, 1238)).unwrap();
        let pixels = |image: &RenderImage| {
            let size = image.size(0).map(|v| i32::from(v) as u32);
            RgbaImage::from_raw(size.width, size.height, image.as_bytes(0).unwrap().to_vec()).unwrap()
        };
        let over = |under: &mut image::Rgba<u8>, [b, g, r, a]: [u8; 4]| {
            let share = f32::from(a) / 255.0;
            for (under, over) in under.0.iter_mut().zip([b, g, r]) {
                *under = (f32::from(over) * share + f32::from(*under) * (1.0 - share)).round() as u8;
            }
        };
        let before = pixels(&field.field);
        let mut after = before.clone();
        let (glow, area) = (pixels(&glow), area(bottom));
        for (x, y, pixel) in after.enumerate_pixels_mut() {
            let col = (x as f32 + 0.5 - area.origin.x) / area.size.width * WIDE as f32;
            let row = (y as f32 + 0.5 - area.origin.y) / area.size.height * TALL as f32;
            if (0.0..WIDE as f32).contains(&col) && (0.0..TALL as f32).contains(&row) {
                over(pixel, glow.get_pixel(col as u32, row as u32).0);
            }
        }
        for piece in &field.tall {
            let at = piece.image_area.origin;
            let (left, top) = ((at.x * 640.0).round(), (at.y * 1238.0).round());
            for (x, y, pixel) in pixels(&piece.image).enumerate_pixels() {
                over(after.get_pixel_mut(left as u32 + x, top as u32 + y), pixel.0);
            }
        }
        [before, after]
    }

    #[test]
    fn what_is_tall_stands_above_a_field_full_of_balls_and_the_rest_glows() {
        for bottom in Alliance::BOTH {
            let [before, after] = panel(255, bottom);
            let change = |x_m: f64, y_m: f64| {
                let at = on_panel(bottom, x_m, y_m);
                let of = |image: &RgbaImage| image.get_pixel(at.x as u32, at.y as u32).0;
                of(&before).iter().zip(of(&after)).map(|(a, b)| a.abs_diff(b)).max().unwrap()
            };
            let (middle_x, middle_y) = (FIELD_LENGTH_M / 2.0, FIELD_WIDTH_M / 2.0);
            for end in [-1.0, 1.0] {
                let at = |x_m: f64, y_m: f64| change(middle_x + end * x_m, middle_y + end * y_m);
                for i in 0..=110 {
                    for j in 0..=110 {
                        let (x, y) = (3.1 + 0.01 * f64::from(i), -0.55 + 0.01 * f64::from(j));
                        assert_eq!(at(x, y), 0, "hub, {bottom:?} {end} {x} {y}");
                    }
                }
                for (x, y) in [(7.6, 0.0), (7.6, 0.56), (7.3, 0.28), (8.0, 0.28), (3.65, 2.6), (3.65, -2.6)] {
                    assert_eq!(at(x, y), 0, "tower or trench, {bottom:?} {end} {x} {y}");
                }
                // The one end of a trench is wider, on the same side of the field for both.
                let (wide, narrow) = (middle_y + 2.85, middle_y - 2.85);
                for x in [3.52, 3.78].map(|x| middle_x + end * x) {
                    assert_eq!(change(x, wide), 0, "trench, {bottom:?} {x}");
                    assert!(change(x, narrow) > 100, "beside the trench, {bottom:?} {x}");
                }
                for (x, y) in [(2.6, 0.0), (4.4, 0.3), (3.4, 0.9), (3.4, -0.9), (3.4, 2.3), (6.5, 0.4), (7.9, -1.9)] {
                    assert!(at(x, y) > 100, "carpet or bump, {bottom:?} {end} {x} {y}: {}", at(x, y));
                }
            }
        }
    }

    #[test]
    fn one_new_ball_shows_however_it_is_split_and_what_is_left_of_old_ones_does_not() {
        for right in 0..=20 {
            for down in 0..=20 {
                let share = |a: u32, b: u32| (f64::from(a * b) / 20.0).round() as u8;
                for (col, row) in [(30, 10), (0, 0), (FUEL_COLS - 2, FUEL_ROWS - 2)] {
                    let cells = [
                        (col, row, share(20 - right, 20 - down)),
                        (col + 1, row, share(right, 20 - down)),
                        (col, row + 1, share(20 - right, down)),
                        (col + 1, row + 1, share(right, down)),
                    ];
                    let shown = worth_showing(&map(&cells).balls_20th);
                    for (col, row, balls) in cells {
                        let shown = shown[row * FUEL_COLS + col];
                        assert!(shown > 0.95 * f32::from(balls) / FUEL_PER_BALL - 0.001, "{cells:?}: {shown}");
                    }
                }
            }
        }
        let residue: Vec<_> = (0..FUEL_CELLS).map(|i| (i % FUEL_COLS, i / FUEL_COLS, (i % 3) as u8)).collect();
        let _held = held::hold();
        let mut fuel = FuelMap::default();
        for _ in 0..2 {
            assert!(fuel.step(Some(&map(&residue)), Alliance::Red).is_none());
            held::pass(300);
        }
        assert!(worth_showing(&map(&[(30, 10, 7)]).balls_20th).iter().all(|balls| *balls == 0.0));
    }

    #[test]
    fn the_glow_is_yellow_on_the_blue_bump_too() {
        let over = |field: [u8; 3], opacity: f32, blueness: f32| {
            let [b, g, r, a] = glow(opacity, blueness).map(f32::from);
            let seen = |glow: f32, field: u8| glow * a / 255.0 + f32::from(field) * (1.0 - a / 255.0);
            [seen(b, field[0]), seen(g, field[1]), seen(r, field[2])]
        };
        let bump = [0xd7, 0x48, 0x33];
        for opacity in [0.3, 0.45, 0.6, 0.9] {
            let [b, g, r] = over(bump, opacity, 1.0);
            assert!(r > 1.8 * b && g > 1.4 * b, "{opacity}: {b} {g} {r}");
        }
        assert!(glow(0.01, 1.0)[3] < 15, "it begins softly");
        for opacity in [0.0, 0.1, 0.35, 0.6, 0.9] {
            let (far, near) = (over(CARPET, opacity, 0.0), over(CARPET, opacity, 0.9));
            assert!(far.iter().zip(&near).all(|(a, b)| (a - b).abs() < 1.5), "{opacity}: {far:?} {near:?}");
        }
        for (x_m, y_m) in [(4.1, 1.4), (5.2, 6.7), (4.6, 3.0)] {
            assert_eq!(blueness(x_m, y_m), 1.0, "{x_m} {y_m}");
        }
        for (x_m, y_m) in [(3.95, 3.0), (5.3, 3.0), (4.6, 1.25), (4.6, 6.85)] {
            assert!((0.5..1.0).contains(&blueness(x_m, y_m)), "{x_m} {y_m}");
        }
        for (x_m, y_m) in [(3.6, 3.0), (5.7, 3.0), (4.6, 0.8), (4.6, 7.3), (11.9, 3.0)] {
            assert_eq!(blueness(x_m, y_m), 0.0, "{x_m} {y_m}");
        }
    }

    #[test]
    fn a_map_eases_in_and_out_and_then_stays_as_it_is() {
        let _held = held::hold();
        let bottom = Alliance::Red;
        let mut fuel = FuelMap::default();
        assert!(fuel.step(None, bottom).is_none() && !fuel.easing());
        assert!(fuel.step(Some(&map(&[])), bottom).is_none() && !fuel.easing(), "nothing seen is nothing drawn");

        let seen = map(&[(30, 10, 100)]);
        let at = on_panel(bottom, 7.625, 2.625);
        let run = |fuel: &mut FuelMap, map: Option<&Arc<DashFuel>>| -> Vec<u8> {
            let step = |_| {
                let picture = fuel.step(map, bottom);
                held::pass(16);
                picture.map_or(0, |p| strength(&p, bottom, at))
            };
            (0..20).map(step).collect()
        };
        let into = run(&mut fuel, Some(&seen));
        assert!(into[0] > 0 && into[0] < into[19] / 2 && into.is_sorted(), "{into:?}");
        assert!(!fuel.easing());
        let kept = fuel.step(Some(&seen), bottom).unwrap();
        let mut older = (*seen).clone();
        older.conf[7] = 9;
        assert_eq!(fuel.step(Some(&Arc::new(older)), bottom).unwrap(), kept, "the same balls");
        let out = run(&mut fuel, None);
        assert!(out[0] > into[19] / 2 && out[19] == 0 && out.is_sorted_by(|a, b| a >= b), "{out:?}");
        assert!(fuel.step(None, bottom).is_none() && !fuel.easing());
    }

    #[test]
    fn a_new_map_goes_on_from_what_is_shown() {
        let _held = held::hold();
        let mut fuel = FuelMap::default();
        fuel.step(Some(&map(&[(20, 10, 100)])), Alliance::Red);
        held::pass(100);
        let before = fuel.balls(anim::now());
        fuel.step(Some(&map(&[(40, 10, 100)])), Alliance::Red);
        let after = fuel.balls(anim::now());
        assert!(before.iter().zip(&after).all(|(a, b)| (a - b).abs() < 0.4));
    }

    #[test]
    #[ignore = "measures"]
    fn cost_of_a_picture() {
        let balls: Vec<f32> = (0..FUEL_CELLS).map(|i| (i % 7) as f32).collect();
        let started = Instant::now();
        for _ in 0..500 {
            std::hint::black_box(picture(&balls, Alliance::Blue));
        }
        let drawn = started.elapsed() / 500;
        let seen = std::array::from_fn(|i| (i % 7) as u8 * 20);
        let started = Instant::now();
        for _ in 0..500 {
            std::hint::black_box(worth_showing(std::hint::black_box(&seen)));
        }
        eprintln!("{drawn:?} each, and {:?} for each new map", started.elapsed() / 500);
    }
}
