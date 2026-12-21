use std::array;
use std::f32::consts::{PI, TAU};

use super::color::Rgb;
use super::geometry::{
    self, LED_COUNT, RING, TWIST_LEFT, TWIST_RIGHT, button_leds, distance_from_base_mm, ring_angle,
    visible,
};
use super::tuning as k;
use crate::dash::wire::DashMotion;
use crate::dash::{DriveState, Link};
use crate::field::{CameraMode, MinimapCamera};

pub type StickLeds = [Rgb; LED_COUNT];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StickRole {
    /// The left stick, port 0.
    Rotation,
    /// The right stick, port 1.
    Driving,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StickControls {
    /// 0 X, 1 Y, 2 twist, 3 and 4 the small analog hat, 5 and 6 the levers, 7 the trim wheel.
    pub axes: [f32; 8],
    /// Bit `n - 1` is HID button `n`.
    pub buttons: u32,
}

impl StickControls {
    pub fn pressed(&self, button: u8) -> bool {
        (1..=32).contains(&button) && self.buttons & (1 << (button - 1)) != 0
    }

    /// `[right, away from the driver]`. HID Y grows toward the driver, as WPILib's `getY` reads it,
    /// so pushing the stick forward is negative Y.
    pub fn push(&self) -> [f32; 2] {
        [self.axes[0], -self.axes[1]]
    }

    /// Positive twists clockwise seen from above.
    pub fn twist(&self) -> f32 {
        self.axes[2]
    }
}

/// Field-relative, as in `/dash/motion`: blue-origin m/s, heading and yaw rate counter-clockwise.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RobotMotion {
    pub vx: f32,
    pub vy: f32,
    pub heading: f32,
    pub omega: f32,
}

impl From<&DashMotion> for RobotMotion {
    fn from(m: &DashMotion) -> Self {
        Self {
            vx: m.vx,
            vy: m.vy,
            heading: m.heading,
            omega: m.omega,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StickInput {
    pub now_s: f64,
    pub link: Link,
    pub drive: Option<DriveState>,
    pub is_red: Option<bool>,
    pub motion: Option<RobotMotion>,
    pub controls: StickControls,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StickPhase {
    Waiting,
    Booting,
    Showing,
}

/// A field-relative vector as the driver sees it from their alliance wall, `[right, away]`, by the
/// HUD's driver camera (an unknown alliance views as blue).
pub fn driver_relative(vx: f32, vy: f32, is_red: Option<bool>) -> [f32; 2] {
    let theta = MinimapCamera::desired_theta(CameraMode::Driver, 0.0, is_red) as f32;
    let (s, c) = theta.sin_cos();
    [-vx * c - vy * s, vx * s - vy * c]
}

pub struct StickLedEngine {
    role: StickRole,
    phase: Phase,
    last_now: Option<f64>,
    stale_since: Option<f64>,
    buttons: u32,
    flashes: [Flash; 32],
    velocity: [f32; 2],
    omega: f32,
    heading: Option<f32>,
    motion_target: MotionTarget,
}

impl StickLedEngine {
    pub fn new(role: StickRole) -> Self {
        Self {
            role,
            phase: Phase::Start,
            last_now: None,
            stale_since: None,
            buttons: 0,
            flashes: [Flash::default(); 32],
            velocity: [0.0; 2],
            omega: 0.0,
            heading: None,
            motion_target: MotionTarget::default(),
        }
    }

    pub fn role(&self) -> StickRole {
        self.role
    }

    pub fn phase(&self) -> StickPhase {
        match self.phase {
            Phase::Start | Phase::Waiting(_) => StickPhase::Waiting,
            Phase::Boot(_) => StickPhase::Booting,
            Phase::Showing(_) => StickPhase::Showing,
        }
    }

    pub fn tick(&mut self, input: &StickInput) -> StickLeds {
        let now = input.now_s;
        let dt = self.last_now.map_or(0.0, |t| (now - t).max(0.0));
        self.last_now = Some(now);
        self.track_buttons(now, input.controls.buttons);
        self.track_motion(dt, input);
        let up = self.link_up(now, input.link);
        self.advance(now, up, Look::of(input.drive), input);
        self.compose(now, input)
    }

    fn link_up(&mut self, now: f64, link: Link) -> bool {
        if link != Link::Stale {
            self.stale_since = None;
        }
        match link {
            Link::Live => true,
            Link::Stale => {
                let since = *self.stale_since.get_or_insert(now);
                matches!(self.phase, Phase::Boot(_) | Phase::Showing(_))
                    && now - since < k::STALE_GRACE_S
            }
            Link::NoLink | Link::NoData => false,
        }
    }

    fn track_buttons(&mut self, now: f64, buttons: u32) {
        let pressed = buttons & !self.buttons;
        let released = self.buttons & !buttons;
        for (bit, flash) in self.flashes.iter_mut().enumerate() {
            if pressed & (1 << bit) != 0 {
                *flash = Flash {
                    pressed_at: Some(now),
                    released_at: None,
                };
            } else if released & (1 << bit) != 0 {
                flash.released_at = Some(now);
            }
        }
        self.buttons = buttons;
    }

    /// Each sample holds until the next tick, so the smoothing comes out the same at any tick rate.
    fn track_motion(&mut self, dt: f64, input: &StickInput) {
        let follow = |tau: f64| (1.0 - (-dt / tau).exp()) as f32;
        let (a, a_heading) = (follow(k::MOTION_SMOOTH_S), follow(k::HEADING_SMOOTH_S));
        let held = self.motion_target;
        for (v, target) in self.velocity.iter_mut().zip(held.velocity) {
            *v += (target - *v) * a;
        }
        self.omega += (held.omega - self.omega) * a;
        if let (Some(h), Some(target)) = (self.heading, held.heading) {
            self.heading = Some(h + wrap_pi(target - h) * a_heading);
        }
        self.motion_target = match input.motion {
            Some(m) => {
                let [right, away] = driver_relative(m.heading.cos(), m.heading.sin(), input.is_red);
                MotionTarget {
                    velocity: driver_relative(m.vx, m.vy, input.is_red),
                    omega: m.omega,
                    heading: Some(away.atan2(right)),
                }
            }
            None => MotionTarget {
                heading: held.heading,
                ..MotionTarget::default()
            },
        };
        if self.heading.is_none() {
            self.heading = self.motion_target.heading;
        }
    }

    fn advance(&mut self, now: f64, up: bool, look: Look, input: &StickInput) {
        let connect = |before: Option<Waiting>| {
            if look == Look::Estop {
                Phase::Showing(Showing::cut(now, look))
            } else {
                Phase::Boot(Boot { start: now, before })
            }
        };
        let next = match &self.phase {
            Phase::Start if up => connect(None),
            Phase::Start => Phase::Waiting(Waiting {
                since: now + k::LAUNCH_GRACE_S,
                from: dark(),
            }),
            Phase::Waiting(w) if up => connect((now >= w.since).then(|| w.clone())),
            Phase::Waiting(_) => return,
            Phase::Boot(_) | Phase::Showing(_) if !up => Phase::Waiting(Waiting {
                since: now,
                from: self.compose(now, input),
            }),
            Phase::Boot(_) if look == Look::Estop => Phase::Showing(Showing::cut(now, look)),
            Phase::Boot(b) if now - b.start >= b.end() => {
                let at = b.start + b.end();
                let dur = if look == Look::Off {
                    k::BOOT_FADE_OUT_S
                } else {
                    k::BOOT_SETTLE_S
                };
                Phase::Showing(Showing {
                    look,
                    entered: at,
                    transition: Transition::Fade {
                        from: b.frame(at),
                        start: at,
                        dur,
                    },
                    from_gains: Gains::NONE,
                })
            }
            Phase::Boot(_) => return,
            Phase::Showing(s) if s.look != look => Phase::Showing(s.change(now, look)),
            Phase::Showing(s)
                if !matches!(s.transition, Transition::Settled) && s.transition.done(now) =>
            {
                Phase::Showing(Showing {
                    transition: Transition::Settled,
                    ..s.clone()
                })
            }
            Phase::Showing(_) => return,
        };
        self.phase = next;
    }

    fn compose(&self, now: f64, input: &StickInput) -> StickLeds {
        let (mut out, gains) = match &self.phase {
            Phase::Start => (dark(), Gains::NONE),
            Phase::Waiting(w) => (w.frame(now), Gains::NONE),
            Phase::Boot(b) => (b.frame(now), Gains::NONE),
            Phase::Showing(s) => (s.base(now), s.gains(now)),
        };
        if gains.any() {
            let h = self.highlights(now, input, gains);
            for (c, h) in out.iter_mut().zip(h) {
                *c = c.mix(Rgb::WHITE, h * k::HIGHLIGHT_MAX);
            }
        }
        for (i, c) in out.iter_mut().enumerate() {
            *c = if visible(i) { c.clamped() } else { Rgb::BLACK };
        }
        out
    }

    fn highlights(&self, now: f64, input: &StickInput, g: Gains) -> [f32; LED_COUNT] {
        let mut h = [0.0f32; LED_COUNT];
        let mut add = |i: usize, a: f32| {
            let a = a.clamp(0.0, 1.0);
            h[i] = h[i] + a - h[i] * a;
        };
        if g.input > 0.0 {
            let [x, y] = input.controls.push();
            let amount = ramp(x.hypot(y).min(1.0), k::PUSH_DEADBAND, 1.0);
            if amount > 0.0 {
                let pos = ring_position(y.atan2(x));
                for (slot, &i) in RING.iter().enumerate() {
                    add(
                        i,
                        g.input * amount * lobe(ring_offset(pos, slot), k::RING_LOBE_LEDS),
                    );
                }
            }
            let twist = input.controls.twist();
            let amount = ramp(twist.abs(), k::TWIST_DEADBAND, 1.0) * k::TWIST_MAX;
            let side = if twist > 0.0 { TWIST_RIGHT } else { TWIST_LEFT };
            for (i, w) in side {
                add(i, g.input * amount * w);
            }
        }
        if g.buttons > 0.0 {
            for button in 1..=32u8 {
                let level = self.flashes[usize::from(button - 1)]
                    .level(now, input.controls.pressed(button));
                if level > 0.0 {
                    for &(i, w) in button_leds(button) {
                        add(i, g.buttons * level * w);
                    }
                }
            }
        }
        if g.motion > 0.0 {
            match self.role {
                StickRole::Driving => {
                    let [right, away] = self.velocity;
                    let amount = smooth(ramp(
                        right.hypot(away),
                        k::SPEED_DEADBAND_MPS,
                        k::SPEED_FULL_MPS,
                    ));
                    if amount > 0.0 {
                        let pos = ring_position(away.atan2(right));
                        for (slot, &i) in RING.iter().enumerate() {
                            add(
                                i,
                                g.motion * amount * lobe(ring_offset(pos, slot), k::RING_LOBE_LEDS),
                            );
                        }
                    }
                }
                StickRole::Rotation => {
                    let amount = smooth(ramp(self.omega.abs(), k::OMEGA_DEADBAND, k::OMEGA_FULL));
                    if let Some(head) = self.heading.filter(|_| amount > 0.0) {
                        let pos = ring_position(head);
                        for (slot, &i) in RING.iter().enumerate() {
                            let w = comet(
                                ring_offset(pos, slot),
                                self.omega < 0.0,
                                k::COMET_HEAD_LEDS,
                                k::COMET_TAIL_LEDS,
                                k::COMET_TAIL_LEVEL,
                            );
                            add(i, g.motion * amount * w);
                        }
                    }
                }
            }
        }
        h
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct MotionTarget {
    velocity: [f32; 2],
    omega: f32,
    heading: Option<f32>,
}

#[derive(Clone, Copy, Debug, Default)]
struct Flash {
    pressed_at: Option<f64>,
    released_at: Option<f64>,
}

impl Flash {
    fn level(&self, now: f64, held: bool) -> f32 {
        let Some(pressed) = self.pressed_at else {
            return 0.0;
        };
        let peak = (-(now - pressed).max(0.0) / k::FLASH_DECAY_S).exp() as f32;
        let sustain = match self.released_at {
            _ if held => k::FLASH_SUSTAIN,
            Some(r) => k::FLASH_SUSTAIN * (-(now - r).max(0.0) / k::FLASH_RELEASE_S).exp() as f32,
            None => 0.0,
        };
        let level = peak.max(sustain);
        if level < 1e-3 { 0.0 } else { level }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Gains {
    input: f32,
    buttons: f32,
    motion: f32,
}

impl Gains {
    const NONE: Gains = Gains {
        input: 0.0,
        buttons: 0.0,
        motion: 0.0,
    };

    fn any(self) -> bool {
        self.input > 0.0 || self.buttons > 0.0 || self.motion > 0.0
    }

    fn lerp(self, to: Gains, t: f32) -> Gains {
        let l = |a: f32, b: f32| a + (b - a) * t;
        Gains {
            input: l(self.input, to.input),
            buttons: l(self.buttons, to.buttons),
            motion: l(self.motion, to.motion),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Look {
    Off,
    Hold,
    Human,
    Ai,
    Test,
    Fault,
    Estop,
}

impl Look {
    fn of(drive: Option<DriveState>) -> Look {
        match drive {
            None | Some(DriveState::Parked) => Look::Off,
            Some(DriveState::Hold) => Look::Hold,
            Some(DriveState::Human) => Look::Human,
            Some(DriveState::Auto | DriveState::Fsd) => Look::Ai,
            Some(DriveState::Test) => Look::Test,
            Some(DriveState::Fault) => Look::Fault,
            Some(DriveState::Estop) => Look::Estop,
        }
    }

    fn gains(self) -> Gains {
        match self {
            Look::Human => Gains {
                input: 1.0,
                buttons: 1.0,
                motion: 0.0,
            },
            Look::Test => Gains {
                input: k::TEST_INPUT_GAIN,
                buttons: k::TEST_INPUT_GAIN,
                motion: 0.0,
            },
            Look::Ai => Gains {
                input: 0.0,
                buttons: 1.0,
                motion: 1.0,
            },
            Look::Off | Look::Hold | Look::Fault | Look::Estop => Gains::NONE,
        }
    }

    fn frame(self, age: f64) -> StickLeds {
        let wave = |period: f64| (0.5 + 0.5 * (TAU as f64 * age / period).cos()) as f32;
        match self {
            Look::Off => dark(),
            Look::Hold => filled(k::purple().at_level(
                k::HOLD_LEVEL
                    * (1.0 - k::HOLD_BREATH_DEPTH * (1.0 - wave(k::HOLD_BREATH_PERIOD_S))),
            )),
            Look::Human => filled(k::green().at_level(k::HUMAN_LEVEL)),
            Look::Ai => {
                let blue = k::ai_blue();
                array::from_fn(|i| {
                    let phase = (age / k::AI_RIPPLE_PERIOD_S) as f32
                        - distance_from_base_mm(i) / k::AI_RIPPLE_WAVELENGTH_MM;
                    let ripple = 0.5 + 0.5 * (TAU * phase).sin();
                    visible_only(
                        i,
                        blue.at_level(k::AI_LEVEL * (1.0 - k::AI_RIPPLE_DEPTH * ripple)),
                    )
                })
            }
            Look::Test => filled(k::purple().at_level(k::TEST_LEVEL)),
            Look::Fault => filled(
                k::amber()
                    .at_level(k::FAULT_LOW + (1.0 - k::FAULT_LOW) * wave(k::FAULT_PULSE_PERIOD_S)),
            ),
            Look::Estop => filled(k::red().at_level(k::ESTOP_LEVEL)),
        }
    }
}

#[derive(Clone, Debug)]
enum Transition {
    Settled,
    Fade {
        from: StickLeds,
        start: f64,
        dur: f64,
    },
    ThroughBlack {
        from: StickLeds,
        start: f64,
    },
    Grow {
        from: StickLeds,
        start: f64,
        white: bool,
    },
}

impl Transition {
    fn grow_color_start(white: bool) -> f64 {
        if white { k::GROW_COLOR_LAG_S } else { 0.0 }
    }

    fn done(&self, now: f64) -> bool {
        match *self {
            Transition::Settled => true,
            Transition::Fade { start, dur, .. } => now - start >= dur,
            Transition::ThroughBlack { start, .. } => {
                now - start >= k::LEAVE_AI_OUT_S + k::LEAVE_AI_DARK_S + k::LEAVE_AI_IN_S
            }
            Transition::Grow { start, white, .. } => {
                now - start >= Self::grow_color_start(white) + spread_s()
            }
        }
    }

    fn apply(&self, now: f64, target: &StickLeds) -> StickLeds {
        match self {
            Transition::Settled => *target,
            Transition::Fade { from, start, dur } => {
                let t = smooth(((now - start) / dur) as f32);
                array::from_fn(|i| from[i].mix(target[i], t))
            }
            Transition::ThroughBlack { from, start } => {
                let age = now - start;
                let into = age - k::LEAVE_AI_OUT_S - k::LEAVE_AI_DARK_S;
                if into < 0.0 {
                    let t = smooth((age / k::LEAVE_AI_OUT_S) as f32);
                    array::from_fn(|i| from[i].mix(Rgb::BLACK, t))
                } else {
                    let t = smooth((into / k::LEAVE_AI_IN_S) as f32);
                    array::from_fn(|i| Rgb::BLACK.mix(target[i], t))
                }
            }
            Transition::Grow { from, start, white } => {
                let age = now - start;
                grow(
                    from,
                    target,
                    white.then_some(age),
                    age - Self::grow_color_start(*white),
                )
            }
        }
    }

    fn gains(&self, now: f64, from: Gains, to: Gains) -> Gains {
        match *self {
            Transition::Settled => to,
            Transition::Fade { start, dur, .. } => {
                from.lerp(to, smooth(((now - start) / dur) as f32))
            }
            Transition::ThroughBlack { start, .. } => {
                let age = now - start;
                let into = age - k::LEAVE_AI_OUT_S - k::LEAVE_AI_DARK_S;
                if into < 0.0 {
                    from.lerp(Gains::NONE, smooth((age / k::LEAVE_AI_OUT_S) as f32))
                } else {
                    Gains::NONE.lerp(to, smooth((into / k::LEAVE_AI_IN_S) as f32))
                }
            }
            Transition::Grow { start, white, .. } => {
                let into = now - start - Self::grow_color_start(white);
                from.lerp(to, smooth((into / spread_s()) as f32))
            }
        }
    }
}

#[derive(Clone, Debug)]
struct Showing {
    look: Look,
    entered: f64,
    transition: Transition,
    from_gains: Gains,
}

impl Showing {
    fn cut(now: f64, look: Look) -> Showing {
        Showing {
            look,
            entered: now,
            transition: Transition::Settled,
            from_gains: Gains::NONE,
        }
    }

    fn base(&self, now: f64) -> StickLeds {
        self.transition
            .apply(now, &self.look.frame(now - self.entered))
    }

    fn gains(&self, now: f64) -> Gains {
        self.transition
            .gains(now, self.from_gains, self.look.gains())
    }

    fn change(&self, now: f64, to: Look) -> Showing {
        let from = self.base(now);
        let fade = |dur: f64| Transition::Fade {
            from,
            start: now,
            dur,
        };
        let transition = match (self.look, to) {
            (_, Look::Estop) => Transition::Settled,
            (Look::Ai, Look::Human) => Transition::ThroughBlack { from, start: now },
            (_, Look::Ai) => Transition::Grow {
                from,
                start: now,
                white: true,
            },
            (Look::Off | Look::Hold | Look::Fault, Look::Human) => Transition::Grow {
                from,
                start: now,
                white: false,
            },
            (Look::Estop, _) => fade(k::ESTOP_RELEASE_S),
            (_, Look::Off) => fade(k::DISABLE_FADE_S),
            (_, Look::Fault) => fade(k::FAULT_IN_S),
            _ => fade(k::CROSSFADE_S),
        };
        Showing {
            look: to,
            entered: now,
            transition,
            from_gains: self.gains(now),
        }
    }
}

#[derive(Clone, Debug)]
struct Waiting {
    since: f64,
    from: StickLeds,
}

impl Waiting {
    fn frame(&self, now: f64) -> StickLeds {
        let age = now - self.since;
        let spinner = spinner(age);
        let t = smooth((age / k::SPINNER_FADE_IN_S) as f32);
        array::from_fn(|i| self.from[i].mix(spinner[i], t))
    }
}

#[derive(Clone, Debug)]
struct Boot {
    start: f64,
    /// `None` when the robot was already there: the white grows from a dark stick.
    before: Option<Waiting>,
}

impl Boot {
    fn white_start(&self) -> f64 {
        if self.before.is_some() {
            k::BOOT_WHITE_DELAY_S
        } else {
            0.0
        }
    }

    fn green_start(&self) -> f64 {
        self.white_start() + k::GROW_COLOR_LAG_S
    }

    fn end(&self) -> f64 {
        self.green_start() + spread_s() + k::BOOT_GREEN_HOLD_S
    }

    fn frame(&self, now: f64) -> StickLeds {
        let age = now - self.start;
        let from = match &self.before {
            Some(w) => {
                let mut f = w.frame(now);
                let t = smooth((age / k::BOOT_BRIGHTEN_S) as f32);
                for i in RING {
                    f[i] = f[i].mix(Rgb::WHITE, t);
                }
                f
            }
            None => dark(),
        };
        let green = filled(k::green().at_level(k::HUMAN_LEVEL));
        grow(
            &from,
            &green,
            Some(age - self.white_start()),
            age - self.green_start(),
        )
    }
}

enum Phase {
    Start,
    Waiting(Waiting),
    Boot(Boot),
    Showing(Showing),
}

fn dark() -> StickLeds {
    [Rgb::BLACK; LED_COUNT]
}

fn visible_only(i: usize, c: Rgb) -> Rgb {
    if visible(i) { c } else { Rgb::BLACK }
}

fn filled(c: Rgb) -> StickLeds {
    array::from_fn(|i| visible_only(i, c))
}

fn spinner(age: f64) -> StickLeds {
    let pos = RING.len() as f32 * (age / k::SPINNER_PERIOD_S).rem_euclid(1.0) as f32;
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

fn spread_s() -> f64 {
    f64::from((geometry::farthest_mm() + k::SPREAD_EDGE_MM) / k::SPREAD_MM_PER_S)
}

fn spread(elapsed: f64, led: usize) -> f32 {
    if elapsed <= 0.0 {
        return 0.0;
    }
    let front = elapsed as f32 * k::SPREAD_MM_PER_S;
    smooth((front - distance_from_base_mm(led)) / k::SPREAD_EDGE_MM)
}

fn grow(
    from: &StickLeds,
    target: &StickLeds,
    white_elapsed: Option<f64>,
    color_elapsed: f64,
) -> StickLeds {
    array::from_fn(|i| {
        let mut c = from[i];
        if let Some(w) = white_elapsed {
            c = c.mix(Rgb::WHITE, spread(w, i));
        }
        c.mix(target[i], spread(color_elapsed, i))
    })
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn ramp(v: f32, from: f32, to: f32) -> f32 {
    ((v - from) / (to - from)).clamp(0.0, 1.0)
}

fn wrap_pi(a: f32) -> f32 {
    (a + PI).rem_euclid(TAU) - PI
}

/// Where `dir` falls along the ring, in LEDs clockwise from LED 12, between the measured angles of
/// the LEDs either side: the spacing is uneven, and this keeps a turning highlight moving smoothly.
fn ring_position(dir: f32) -> f32 {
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
fn ring_offset(pos: f32, slot: usize) -> f32 {
    let n = RING.len() as f32;
    (slot as f32 - pos + n / 2.0).rem_euclid(n) - n / 2.0
}

fn lobe(d: f32, width: f32) -> f32 {
    let x = d.abs() / width;
    if x >= 1.0 {
        0.0
    } else {
        0.5 + 0.5 * (PI * x).cos()
    }
}

fn comet(offset: f32, clockwise: bool, head: f32, tail: f32, tail_level: f32) -> f32 {
    let behind = if clockwise { -offset } else { offset };
    let t = if behind > 0.0 {
        (1.0 - behind / tail).max(0.0)
    } else {
        0.0
    };
    let tail = tail_level * t * t * smooth(behind);
    let head = lobe(offset, head);
    head + tail - head * tail
}
