//! Made-up balls on the field of the run, as cameras at both ends of the robot would map them for
//! `/dash/game/fuel`. The robot takes in the ones it drives over.

use dash_core::dash::wire::{FUEL_CELL_M, FUEL_CELLS, FUEL_COLS, FUEL_PER_BALL, FUEL_ROWS};
use dash_core::field::wrap;
use protocol::FieldPose;

use crate::{DURATION_S, DriveSim};
use std::f64::consts::PI;

pub const HZ: f64 = 5.0;
const HALF_VIEW: f64 = 0.65;
const RANGE_M: f64 = 6.0;
const FADE_S: f64 = 3.0;
const TAKES_IN_M: f64 = 0.45;

pub struct Fuel(Vec<Vec<u8>>);

impl Fuel {
    pub fn new(sim: &DriveSim) -> Self {
        let mut balls = balls();
        let mut estimate = vec![0.0; FUEL_CELLS];
        let mut age_s = vec![f64::INFINITY; FUEL_CELLS];
        let values = (0..(DURATION_S * HZ) as usize).map(|i| {
            let Some(pose) = sim.state(i as f64 / HZ).pose else {
                return Vec::new();
            };
            balls.retain(|&[x, y]| (x - pose.x).hypot(y - pose.y) > TAKES_IN_M);
            let there = spread(&balls);
            for cell in 0..FUEL_CELLS {
                if sees(&pose, cell) {
                    (estimate[cell], age_s[cell]) = (there[cell], 0.0);
                } else {
                    age_s[cell] += 1.0 / HZ;
                }
            }
            let cells = estimate.iter().zip(&age_s);
            cells
                .map(|(balls, age_s)| {
                    (balls * (-age_s / FADE_S).exp() * f64::from(FUEL_PER_BALL)).round() as u8
                })
                .collect()
        });
        Self(values.collect())
    }

    /// The newest value published after `since` and by `t`, if there is one. It is empty while the
    /// robot's data is lost.
    pub fn balls_20th(&self, since: Option<f64>, t: f64) -> Option<&[u8]> {
        let index = |t: f64| (t.max(0.0) * HZ + 1e-6) as usize;
        let is_new = since.is_none_or(|since| index(since) < index(t));
        is_new.then(|| &self.0[index(t).min(self.0.len() - 1)][..])
    }
}

fn balls() -> Vec<[f64; 2]> {
    let heap = |count: u32, radius: f64, x: f64, y: f64| {
        (0..count).map(move |i| {
            let i = f64::from(i);
            let r = radius * (i / f64::from(count)).powf(0.75);
            [x + r * (i * 2.4).cos(), y + r * (i * 2.4).sin()]
        })
    };
    let loose = (0..60).map(|i| {
        let i = f64::from(i);
        [
            (i * 0.618).fract() * 16.0 + 0.27,
            (i * 0.755).fract() * 7.5 + 0.27,
        ]
    });
    heap(150, 1.3, 8.3, 4.0)
        .chain(heap(45, 0.8, 9.9, 1.2))
        .chain(heap(60, 0.9, 7.2, 7.1))
        .chain(heap(35, 0.7, 2.2, 5.8))
        .chain(heap(35, 0.7, 14.3, 2.3))
        .chain(loose)
        .filter(|&[x, y]| (0.1..16.4).contains(&x) && (0.1..7.95).contains(&y))
        .collect()
}

/// Each ball on the four cells around it.
fn spread(balls: &[[f64; 2]]) -> Vec<f64> {
    let mut there = vec![0.0; FUEL_CELLS];
    for ball in balls {
        let [x, y] = ball.map(|at| at / FUEL_CELL_M - 0.5);
        let (col, row) = (x.floor(), y.floor());
        for (c, along) in [(col, 1.0 - (x - col)), (col + 1.0, x - col)] {
            for (r, across) in [(row, 1.0 - (y - row)), (row + 1.0, y - row)] {
                if (0.0..FUEL_COLS as f64).contains(&c) && (0.0..FUEL_ROWS as f64).contains(&r) {
                    there[r as usize * FUEL_COLS + c as usize] += along * across;
                }
            }
        }
    }
    there
}

fn sees(pose: &FieldPose, cell: usize) -> bool {
    let [dx, dy] = [
        ((cell % FUEL_COLS) as f64 + 0.5) * FUEL_CELL_M - pose.x,
        ((cell / FUEL_COLS) as f64 + 0.5) * FUEL_CELL_M - pose.y,
    ];
    let off = wrap(dy.atan2(dx) - pose.heading, -PI, PI).abs();
    dx.hypot(dy) < RANGE_M && off.min(PI - off) < HALF_VIEW
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_map_comes_five_times_a_second_and_goes_with_the_robots_data() {
        let fuel = Fuel::new(&DriveSim::new(false));
        let step = 0.01;
        let values = (1..(DURATION_S / step) as usize)
            .filter_map(|i| fuel.balls_20th(Some((i - 1) as f64 * step), i as f64 * step))
            .count();
        assert_eq!(values, (DURATION_S * HZ) as usize - 1);
        let most = |t| fuel.balls_20th(None, t).unwrap().iter().max().copied();
        assert!((40..200).contains(&most(5.0).unwrap()), "{:?}", most(5.0));
        assert_eq!(most(20.0), None);
    }
}
