use std::f64::consts::PI;

use dash_core::field::wrap;

const SPACING_M: f64 = 0.04;
const ACCEL: f64 = 3.5;
const TURN_RATE: f64 = 3.0;
const TURN_ACCEL: f64 = 18.0;
const SUBSTEPS: u32 = 10;

/// A smooth curve through points, resampled evenly.
pub struct Curve(Vec<[f64; 2]>);

impl Curve {
    pub fn new(through: &[[f64; 2]]) -> Self {
        let last = through.len() - 1;
        let mut dense = Vec::new();
        for i in 0..last {
            let [a, b, c, d] =
                [i.saturating_sub(1), i, i + 1, (i + 2).min(last)].map(|i| through[i]);
            for k in 0..200 {
                let t = f64::from(k) / 200.0;
                dense.push([0, 1].map(|n| catmull_rom(a[n], b[n], c[n], d[n], t)));
            }
        }
        dense.push(through[last]);
        let mut points = vec![dense[0]];
        let mut since = 0.0;
        for pair in dense.windows(2) {
            since += (pair[1][0] - pair[0][0]).hypot(pair[1][1] - pair[0][1]);
            if since >= SPACING_M {
                since -= SPACING_M;
                points.push(pair[1]);
            }
        }
        Self(points)
    }

    pub fn points(&self) -> impl Iterator<Item = [f64; 2]> + '_ {
        self.0.iter().copied()
    }

    fn length(&self) -> f64 {
        (self.0.len() - 1) as f64 * SPACING_M
    }

    fn at(&self, along: f64) -> [f64; 2] {
        let index = (along / SPACING_M).clamp(0.0, (self.0.len() - 1) as f64);
        let i = (index as usize).min(self.0.len() - 2);
        let (a, b, t) = (self.0[i], self.0[i + 1], index - i as f64);
        [0, 1].map(|n| a[n] + (b[n] - a[n]) * t)
    }

    fn direction(&self, along: f64) -> [f64; 2] {
        let (a, b) = (self.at(along - 0.2), self.at(along + 0.2));
        let length = (b[0] - a[0]).hypot(b[1] - a[1]).max(1e-9);
        [(b[0] - a[0]) / length, (b[1] - a[1]) / length]
    }
}

fn catmull_rom(a: f64, b: f64, c: f64, d: f64, t: f64) -> f64 {
    0.5 * (2.0 * b
        + (c - a) * t
        + (2.0 * a - 5.0 * b + 4.0 * c - d) * t * t
        + (3.0 * b - a - 3.0 * c + d) * t * t * t)
}

#[derive(Clone, Copy)]
pub enum Heading {
    Hold(f64),
    AlongPath,
    Spin(f64),
}

pub struct Robot {
    curve: Curve,
    along: f64,
    speed: f64,
    /// Distance from the curve and its rate, which die out after a change of curve.
    off: [f64; 2],
    off_rate: [f64; 2],
    pub heading: f64,
    turn_rate: f64,
}

impl Robot {
    pub fn at(curve: &Curve, heading: f64) -> Self {
        Self {
            curve: Curve(curve.0.clone()),
            along: 0.0,
            speed: 0.0,
            off: [0.0; 2],
            off_rate: [0.0; 2],
            heading,
            turn_rate: 0.0,
        }
    }

    pub fn position(&self) -> [f64; 2] {
        let on = self.curve.at(self.along);
        [on[0] + self.off[0], on[1] + self.off[1]]
    }

    /// Goes over to another curve without a jump in position or velocity.
    pub fn take(&mut self, curve: &Curve) {
        let position = self.position();
        let old = self.curve.direction(self.along);
        let new = curve.direction(0.0);
        for n in 0..2 {
            self.off_rate[n] += (old[n] - new[n]) * self.speed;
            self.off[n] = position[n] - curve.at(0.0)[n];
        }
        self.curve = Curve(curve.0.clone());
        self.along = 0.0;
    }

    pub fn step(&mut self, speed: f64, heading: Heading, dt: f64) {
        const SETTLE: f64 = 4.0;
        let dt = dt / f64::from(SUBSTEPS);
        for _ in 0..SUBSTEPS {
            let left = (self.curve.length() - self.along).max(0.0);
            let goal = speed.min((2.0 * ACCEL * 0.6 * left).sqrt());
            self.speed += (goal - self.speed).clamp(-ACCEL * dt, ACCEL * dt);
            self.along += self.speed * dt;
            for n in 0..2 {
                let pull = -SETTLE * SETTLE * self.off[n] - 2.0 * SETTLE * self.off_rate[n];
                self.off_rate[n] += pull * dt;
                self.off[n] += self.off_rate[n] * dt;
            }
            let towards = |goal: f64, now: f64| {
                let left = wrap(goal - now, -PI, PI);
                (left * 5.0).clamp(-TURN_RATE, TURN_RATE)
            };
            let goal = match heading {
                Heading::Hold(goal) => towards(goal, self.heading),
                Heading::AlongPath => {
                    let [x, y] = self.curve.direction(self.along + 0.3);
                    towards(y.atan2(x), self.heading)
                }
                Heading::Spin(rate) => rate,
            };
            self.turn_rate += (goal - self.turn_rate).clamp(-TURN_ACCEL * dt, TURN_ACCEL * dt);
            self.heading += self.turn_rate * dt;
        }
    }
}
