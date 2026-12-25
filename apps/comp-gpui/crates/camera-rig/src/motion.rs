use std::f64::consts::PI;

use dash_core::field::wrap;

use crate::RigSettings;

/// Critically damped decay toward zero, integrated exactly.
#[derive(Clone, Copy, Debug, Default)]
pub struct Decay {
    pub value: f64,
    pub rate: f64,
}

impl Decay {
    pub fn step(&mut self, response: f64, dt: f64) {
        let c = self.rate + response * self.value;
        let k = (-response * dt).exp();
        self.value = (self.value + c * dt) * k;
        self.rate = (self.rate - response * c * dt) * k;
    }
}

/// The response that leaves 2% of a change after `seconds`.
pub fn response_for(seconds: f64) -> f64 {
    const SETTLE_2_PERCENT: f64 = 5.8339;
    SETTLE_2_PERCENT / seconds.max(1e-3)
}

/// The heading the AI camera sits behind.
#[derive(Clone, Copy, Debug, Default)]
pub struct ChaseHeading {
    pub angle: f64,
    rate: f64,
    spin: f64,
}

impl ChaseHeading {
    pub fn at(angle: f64) -> Self {
        Self {
            angle,
            ..Self::default()
        }
    }

    pub fn step(&mut self, heading: f64, yaw_rate: f64, s: &RigSettings, dt: f64) {
        self.spin += (yaw_rate - self.spin) * (1.0 - (-dt / s.spin_smoothing_s).exp());
        let error = wrap(heading - self.angle, -PI, PI);
        // Once a spinning robot laps the camera, the short way round points
        // against the spin. Following it would rock the view back and forth.
        let (follow_below, hold_above) = if error * self.spin < 0.0 {
            (0.0, s.spin_follow_below)
        } else {
            (s.spin_follow_below, s.spin_hold_above)
        };
        let follow = 1.0 - smoothstep(follow_below, hold_above, self.spin.abs());
        let wanted = (error * s.chase_response / 2.0).clamp(-s.chase_max_rate, s.chase_max_rate);
        self.rate += (wanted * follow - self.rate) * (1.0 - (-2.0 * s.chase_response * dt).exp());
        self.angle += self.rate * dt;
    }

    /// How far the camera will turn to get behind `heading`, unless a spin holds it.
    pub fn still_to_turn(&self, heading: f64, s: &RigSettings) -> f64 {
        if self.spin.abs() < s.spin_follow_below {
            wrap(heading - self.angle, -PI, PI)
        } else {
            0.0
        }
    }
}

fn smoothstep(low: f64, high: f64, v: f64) -> f64 {
    let t = ((v - low) / (high - low).max(1e-9)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
