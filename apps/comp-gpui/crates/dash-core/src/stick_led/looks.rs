use std::array;
use std::f32::consts::{PI, TAU};

use super::color::Rgb;
use super::engine::StickLeds;
use super::geometry::{
    self, GRIP_LOOP, LED_COUNT, LEFT_BUTTONS, RIGHT_BUTTONS, RING, distance_from_base_mm, gap_mm,
    grip_loop_offset, position_mm, ring_angle, x_mm,
};
use super::tuning as k;

pub fn dark() -> StickLeds {
    [Rgb::BLACK; LED_COUNT]
}

pub fn filled(c: Rgb) -> StickLeds {
    [c; LED_COUNT]
}

pub fn human() -> StickLeds {
    filled(k::green().at_level(k::HUMAN_LEVEL))
}

pub fn spinner(age: f64) -> StickLeds {
    let pos = RING.len() as f32 * cycle(age, k::SPINNER_PERIOD_S);
    let mut f = dark();
    for (slot, &i) in RING.iter().enumerate() {
        let w = comet(
            ring_offset(pos, slot),
            true,
            k::SPINNER_HEAD_LEDS,
            k::SPINNER_TAIL_LEDS,
            k::SPINNER_TAIL_LEVEL,
        );
        f[i] = Rgb::WHITE
            .at_level(k::SPINNER_BACKGROUND + (k::SPINNER_HEAD - k::SPINNER_BACKGROUND) * w);
    }
    f
}

pub fn fsd(age: f64) -> StickLeds {
    let blue = k::ai_blue();
    array::from_fn(|i| {
        let phase = (age / k::FSD_RIPPLE_PERIOD_S) as f32
            - distance_from_base_mm(i) / k::FSD_RIPPLE_WAVELENGTH_MM;
        let ripple = 0.5 + 0.5 * (TAU * phase).sin();
        blue.at_level(k::FSD_LEVEL * (1.0 - k::FSD_RIPPLE_DEPTH * ripple))
    })
}

pub fn auto(age: f64) -> StickLeds {
    let (blue, crest_blue) = (k::ai_blue(), k::auto_crest());
    array::from_fn(|i| {
        let phase = (age / k::AUTO_CREST_PERIOD_S) as f32
            - distance_from_base_mm(i) / k::AUTO_CREST_WAVELENGTH_MM;
        let crest = (0.5 + 0.5 * (TAU * phase).cos()).powi(k::AUTO_CREST_SHARPNESS);
        blue.mix(crest_blue, crest)
            .at_level(k::AUTO_LEVEL + (1.0 - k::AUTO_LEVEL) * crest)
    })
}

pub fn waiting_still() -> StickLeds {
    let mut f = dark();
    for i in RING {
        f[i] = Rgb::WHITE.at_level(k::STILL_WAITING_LEVEL);
    }
    f
}

pub fn estop_still() -> StickLeds {
    let red = k::red();
    array::from_fn(|i| {
        red.at_level(if RING.contains(&i) {
            k::ESTOP_CORE
        } else {
            k::ESTOP_FLOOR
        })
    })
}

/// Dots orbit the ring clockwise with trails, and one laps the grip, over a soft glow.
pub fn hold(age: f64) -> StickLeds {
    let purple = k::purple();
    let level = |w: f32| {
        purple
            .at_level(k::HOLD_FLOOR + (1.0 - k::HOLD_FLOOR) * w)
            .mix(Rgb::WHITE, k::HOLD_DOT_WHITE * w * w)
    };
    let mut f = filled(level(0.0));
    let n = RING.len() as f32;
    let pos = n * cycle(age, k::HOLD_ORBIT_PERIOD_S);
    for (slot, &i) in RING.iter().enumerate() {
        let w = (0..k::HOLD_DOTS).fold(0.0, |w, dot| {
            let head = pos + dot as f32 * n / k::HOLD_DOTS as f32;
            screen(
                w,
                comet(
                    ring_offset(head, slot),
                    true,
                    k::HOLD_DOT_LEDS,
                    k::HOLD_TRAIL_LEDS,
                    k::HOLD_TRAIL_LEVEL,
                ),
            )
        });
        f[i] = level(w);
    }
    let (along, length) = geometry::grip_loop_mm();
    let head = length * cycle(age, k::HOLD_ORBIT_PERIOD_S);
    for (n, &i) in GRIP_LOOP.iter().enumerate() {
        f[i] = level(comet(
            grip_loop_offset(along[n], head, length),
            true,
            k::HOLD_LOOP_DOT_MM,
            k::HOLD_LOOP_TRAIL_MM,
            k::HOLD_TRAIL_LEVEL,
        ));
    }
    f
}

/// A scanner bar sweeps left and right across every LED by its x.
pub fn test(age: f64) -> StickLeds {
    let purple = k::purple();
    let (lo, hi) = geometry::x_range_mm();
    let phase = TAU * cycle(age, k::TEST_SCAN_PERIOD_S);
    let bar = lo + (hi - lo) * (0.5 - 0.5 * phase.cos());
    let rightward = phase.sin() >= 0.0;
    array::from_fn(|i| {
        let w = comet(
            x_mm(i) - bar,
            rightward,
            k::TEST_SCAN_MM,
            k::TEST_SCAN_TRAIL_MM,
            k::TEST_SCAN_TRAIL_LEVEL,
        );
        purple.at_level(k::TEST_FLOOR + (1.0 - k::TEST_FLOOR) * w)
    })
}

/// A rotating beacon on the ring, a chase lapping the grip loop, and the button columns wig-wagging
/// with whichever side of the grip the chase is on.
pub fn fault(age: f64) -> StickLeds {
    let amber = k::amber();
    let level = |w: f32| amber.at_level(k::FAULT_FLOOR + (1.0 - k::FAULT_FLOOR) * w);
    let mut f = filled(level(0.0));
    let n = RING.len() as f32;
    let pos = n * cycle(age, k::FAULT_BEACON_PERIOD_S);
    for (slot, &i) in RING.iter().enumerate() {
        let w = (0..k::FAULT_BEACON_ARMS).fold(0.0f32, |w, arm| {
            let head = pos + arm as f32 * n / k::FAULT_BEACON_ARMS as f32;
            w.max(lobe(ring_offset(head, slot), k::FAULT_BEACON_LEDS))
        });
        f[i] = level(w);
    }
    let (along, length) = geometry::grip_loop_mm();
    let head = length * cycle(age, k::FAULT_CHASE_PERIOD_S);
    for (n, &i) in GRIP_LOOP.iter().enumerate() {
        f[i] = level(comet(
            grip_loop_offset(along[n], head, length),
            true,
            k::FAULT_CHASE_MM,
            k::FAULT_CHASE_TRAIL_MM,
            k::FAULT_CHASE_TRAIL_LEVEL,
        ));
    }
    let (lo, hi) = GRIP_LOOP
        .iter()
        .map(|&i| x_mm(i))
        .fold((f32::MAX, f32::MIN), |(lo, hi), x| (lo.min(x), hi.max(x)));
    let [x, _, _] = geometry::grip_loop_point(head);
    let swing = (lo + hi - 2.0 * x) / (hi - lo);
    let left = smooth(0.5 + swing * k::FAULT_WIGWAG_SHARPNESS);
    let right = smooth(0.5 - swing * k::FAULT_WIGWAG_SHARPNESS);
    for (column, w) in [(LEFT_BUTTONS, left), (RIGHT_BUTTONS, right)] {
        for i in column {
            f[i] = level(w);
        }
    }
    f
}

/// Solid red on the first tick, then a white-hot shockwave runs out from the base and leaves a
/// heartbeat behind it: a double beat that collapses from the grip into the ring, where two sweeps
/// split from the far side and meet in front of the driver.
pub fn estop(age: f64) -> StickLeds {
    let red = k::red();
    let full = red.at_level(1.0);
    let far = geometry::farthest_mm();
    let beat_front = |since: f64| far + k::ESTOP_BEAT_MM - since as f32 * k::ESTOP_BEAT_MM_PER_S;
    let beat = |since: f64, d: f32| {
        if since < 0.0 {
            0.0
        } else {
            lobe(d - beat_front(since), k::ESTOP_BEAT_MM)
        }
    };
    let ring_mm = RING.iter().map(|&i| distance_from_base_mm(i)).sum::<f32>() / RING.len() as f32;
    let lands = f64::from((far + k::ESTOP_BEAT_MM - ring_mm) / k::ESTOP_BEAT_MM_PER_S);
    let into = age - k::ESTOP_BEAT_START_S;
    let since = into.rem_euclid(k::ESTOP_BEAT_PERIOD_S);
    let beating = into >= 0.0;
    let sweep = ((since - lands) / k::ESTOP_SWEEP_S) as f32;
    let sweeping = beating && (0.0..1.0).contains(&sweep);
    let far_side = ring_position(PI / 2.0);
    let half = RING.len() as f32 / 2.0;
    let mut held: StickLeds = array::from_fn(|i| {
        let d = distance_from_base_mm(i);
        let pulse = if beating {
            beat(since, d).max(k::ESTOP_BEAT_SECOND * beat(since - k::ESTOP_BEAT_GAP_S, d))
        } else {
            0.0
        };
        let rest = if RING.contains(&i) {
            k::ESTOP_CORE
        } else {
            k::ESTOP_FLOOR
        };
        red.at_level(rest + (1.0 - rest) * pulse).mix(
            Rgb::WHITE,
            pulse * (k::ESTOP_BEAT_WHITE + k::ESTOP_BEAT_CORE_WHITE * (1.0 - d / far).max(0.0)),
        )
    });
    if sweeping {
        let fade = 1.0 - smooth((sweep - 0.75) / 0.25);
        for (slot, &i) in RING.iter().enumerate() {
            let w = [1.0, -1.0].into_iter().fold(0.0f32, |w, dir| {
                let head = far_side + dir * half * smooth(sweep);
                w.max(lobe(ring_offset(head, slot), k::ESTOP_SWEEP_LEDS))
            }) * fade;
            held[i] = held[i]
                .mix(full, w)
                .mix(Rgb::WHITE, k::ESTOP_SWEEP_WHITE * w);
        }
    }
    array::from_fn(|i| {
        let d = distance_from_base_mm(i);
        let passed = age as f32 * k::ESTOP_SHOCK_MM_PER_S - d - k::ESTOP_SHOCK_MM;
        let settle = smooth(passed / k::ESTOP_SHOCK_SETTLE_MM);
        full.mix(held[i], settle).mix(
            Rgb::WHITE,
            k::ESTOP_SHOCK_WHITE * lobe(passed, k::ESTOP_SHOCK_MM),
        )
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Front {
    /// Out from the base ring to the top of the grip.
    Out,
    /// From the top of the grip in to the base ring.
    In,
    /// From the driver's left to their right.
    Across,
}

impl Front {
    fn mm(self, led: usize) -> f32 {
        match self {
            Front::Out => distance_from_base_mm(led),
            Front::In => geometry::farthest_mm() - distance_from_base_mm(led),
            Front::Across => x_mm(led) - geometry::x_range_mm().0,
        }
    }

    fn span_mm(self) -> f32 {
        match self {
            Front::Out | Front::In => geometry::farthest_mm(),
            Front::Across => {
                let (lo, hi) = geometry::x_range_mm();
                hi - lo
            }
        }
    }
}

/// One look replacing another along a moving front, optionally with white running ahead of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wipe {
    pub front: Front,
    pub mm_per_s: f32,
    pub edge_mm: f32,
    pub white: bool,
}

impl Wipe {
    pub fn spread() -> Wipe {
        Wipe {
            front: Front::Out,
            mm_per_s: k::SPREAD_MM_PER_S,
            edge_mm: k::SPREAD_EDGE_MM,
            white: false,
        }
    }

    pub fn grow() -> Wipe {
        Wipe {
            white: true,
            ..Wipe::spread()
        }
    }

    /// A wipe whose front crosses everything in `dur_s`.
    pub fn timed(front: Front, dur_s: f64, edge_mm: f32) -> Wipe {
        Wipe {
            front,
            mm_per_s: (front.span_mm() + edge_mm) / dur_s as f32,
            edge_mm,
            white: false,
        }
    }

    fn sweep_s(self) -> f64 {
        f64::from((self.front.span_mm() + self.edge_mm) / self.mm_per_s)
    }

    fn color_start(self) -> f64 {
        if self.white { k::GROW_COLOR_LAG_S } else { 0.0 }
    }

    pub fn duration(self) -> f64 {
        self.color_start() + self.sweep_s()
    }

    fn reached(self, elapsed: f64, led: usize) -> f32 {
        if elapsed <= 0.0 {
            return 0.0;
        }
        smooth((elapsed as f32 * self.mm_per_s - self.front.mm(led)) / self.edge_mm)
    }

    pub fn apply(self, age: f64, from: &StickLeds, to: &StickLeds) -> StickLeds {
        array::from_fn(|i| {
            let mut c = from[i];
            if self.white {
                c = c.mix(Rgb::WHITE, self.reached(age, i));
            }
            c.mix(to[i], self.reached(age - self.color_start(), i))
        })
    }

    pub fn progress(self, age: f64) -> f32 {
        smooth(((age - self.color_start()) / self.sweep_s()) as f32)
    }
}

/// One look replacing another as a wave across the base from a point on the ring, then up the
/// grip, over [`k::WAVE_S`]. The nearest LEDs change on the first frame; ahead of the front the
/// old look goes dark first.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wave {
    origin: [f32; 3],
    mm_per_s: f32,
}

impl Wave {
    /// `dir` as [`ring_angle`] measures it.
    pub fn from_ring(dir: f32) -> Wave {
        let r = geometry::ring_radius_mm();
        let origin = [r * dir.cos(), r * dir.sin(), 0.0];
        let wave = Wave {
            origin,
            mm_per_s: 0.0,
        };
        let reach = (0..LED_COUNT).map(|i| wave.mm(i)).fold(0.0, f32::max);
        Wave {
            origin,
            mm_per_s: (reach + k::WAVE_EDGE_MM - k::WAVE_HEAD_START_MM) / k::WAVE_S as f32,
        }
    }

    pub fn duration(self) -> f64 {
        k::WAVE_S
    }

    /// The grip climbs by height alone, so its loop fills evenly however the base was crossed.
    fn mm(self, led: usize) -> f32 {
        let at = position_mm(led);
        if GRIP_LOOP.contains(&led) {
            self.origin[0].hypot(self.origin[1]).hypot(at[2])
        } else {
            gap_mm(self.origin, at)
        }
    }

    fn past_mm(self, age: f64, led: usize) -> f32 {
        k::WAVE_HEAD_START_MM + age.max(0.0) as f32 * self.mm_per_s - self.mm(led)
    }

    pub fn apply(self, age: f64, from: &StickLeds, to: &StickLeds) -> StickLeds {
        let fade = k::WAVE_FADE_DEPTH * smooth((age / k::WAVE_FADE_S) as f32);
        array::from_fn(|i| {
            let past = self.past_mm(age, i);
            let dark = smooth((past + k::WAVE_DARK_MM) / k::WAVE_DARK_MM).max(fade);
            from[i]
                .mix(Rgb::BLACK, dark)
                .mix(to[i], smooth(past / k::WAVE_EDGE_MM))
        })
    }

    pub fn progress(self, age: f64) -> f32 {
        smooth((age / k::WAVE_S) as f32)
    }
}

fn cycle(age: f64, period: f64) -> f32 {
    (age / period).rem_euclid(1.0) as f32
}

fn screen(a: f32, b: f32) -> f32 {
    a + b - a * b
}

pub fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub fn ramp(v: f32, from: f32, to: f32) -> f32 {
    ((v - from) / (to - from)).clamp(0.0, 1.0)
}

pub fn wrap_pi(a: f32) -> f32 {
    (a + PI).rem_euclid(TAU) - PI
}

/// Where `dir` falls along the ring, in LEDs clockwise from LED 12, between the measured angles of
/// the LEDs either side: the spacing is uneven, and this keeps a turning highlight moving smoothly.
pub fn ring_position(dir: f32) -> f32 {
    for slot in 0..RING.len() {
        let a = ring_angle(RING[slot]);
        let b = ring_angle(RING[(slot + 1) % RING.len()]);
        let span = (a - b).rem_euclid(TAU);
        let off = (a - dir).rem_euclid(TAU);
        if off <= span {
            return slot as f32 + off / span;
        }
    }
    0.0
}

/// From ring position `pos` to `slot`, in LEDs, positive clockwise.
pub fn ring_offset(pos: f32, slot: usize) -> f32 {
    let n = RING.len() as f32;
    (slot as f32 - pos + n / 2.0).rem_euclid(n) - n / 2.0
}

pub fn lobe(d: f32, width: f32) -> f32 {
    let x = d.abs() / width;
    if x >= 1.0 {
        0.0
    } else {
        0.5 + 0.5 * (PI * x).cos()
    }
}

/// A head at offset 0 with a tail behind it, `forward` being the way it moves (positive offsets
/// ahead). Any unit, so long as `head` and `tail` share it.
pub fn comet(offset: f32, forward: bool, head: f32, tail: f32, tail_level: f32) -> f32 {
    let behind = if forward { -offset } else { offset };
    let t = if behind > 0.0 {
        (1.0 - behind / tail).max(0.0)
    } else {
        0.0
    };
    let tail = tail_level * t * t * smooth(behind / head);
    screen(lobe(offset, head), tail)
}
