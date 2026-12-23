use std::array;
use std::f32::consts::PI;

use super::color::Rgb;
use super::geometry::{LED_COUNT, RING, TWIST_LEFT, TWIST_RIGHT, button_leds};
use super::looks::{
    self, Front, Wave, Wipe, comet, dark, lobe, ramp, ring_offset, ring_position, smooth, wrap_pi,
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
    look: Look,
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
            look: Look::Off,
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
        self.look = Look::of(input.drive);
        self.advance(now, up, self.look, input);
        self.compose(now, input)
    }

    /// The state the last tick reached with nothing moving but a change of state settling in: no
    /// stick, button or motion highlights, and once [`Self::settling`] ends, the settled look.
    /// While waiting for the robot there is nothing to hold still: it is the spinner.
    pub fn still(&self) -> StickLeds {
        let now = self.last_now.unwrap_or(0.0);
        let f = match &self.phase {
            Phase::Start => dark(),
            Phase::Waiting(w) => w.frame(now),
            Phase::Boot(b) => b.frame(now),
            Phase::Showing(s) => s.still(now),
        };
        f.map(Rgb::clamped)
    }

    /// A change of state, or the connect sequence, is still playing out.
    pub fn settling(&self) -> bool {
        match &self.phase {
            Phase::Boot(_) => true,
            Phase::Showing(s) => s.transition != Transition::Settled,
            Phase::Start | Phase::Waiting(_) => false,
        }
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
                let transition = if look == Look::Off {
                    Transition::Fade(k::BOOT_FADE_OUT_S)
                } else {
                    Transition::Wipe(Wipe::spread())
                };
                Phase::Showing(Showing {
                    look,
                    entered: at,
                    transition,
                    from: Source::Frozen(Box::new(b.frame(at))),
                    from_gains: Gains::NONE,
                })
            }
            Phase::Boot(_) => return,
            Phase::Showing(s) if s.look != look => {
                Phase::Showing(s.change(now, look, wave_from(&input.controls)))
            }
            Phase::Showing(s)
                if s.transition != Transition::Settled
                    && now - s.entered >= s.transition.duration() =>
            {
                Phase::Showing(Showing::cut(s.entered, s.look))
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
        for c in &mut out {
            *c = c.clamped();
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

fn wave_from(controls: &StickControls) -> f32 {
    let [x, y] = controls.push();
    let twist = controls.twist();
    if x.hypot(y) > k::PUSH_DEADBAND {
        y.atan2(x)
    } else if twist.abs() > k::TWIST_DEADBAND {
        if twist > 0.0 { 0.0 } else { PI }
    } else {
        -PI / 2.0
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
    Auto,
    Fsd,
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
            Some(DriveState::Auto) => Look::Auto,
            Some(DriveState::Fsd) => Look::Fsd,
            Some(DriveState::Test) => Look::Test,
            Some(DriveState::Fault) => Look::Fault,
            Some(DriveState::Estop) => Look::Estop,
        }
    }

    fn is_ai(self) -> bool {
        matches!(self, Look::Auto | Look::Fsd)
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
            Look::Auto | Look::Fsd => Gains {
                input: 0.0,
                buttons: 1.0,
                motion: 1.0,
            },
            Look::Off | Look::Hold | Look::Fault | Look::Estop => Gains::NONE,
        }
    }

    fn frame(self, age: f64) -> StickLeds {
        match self {
            Look::Off => dark(),
            Look::Hold => looks::hold(age),
            Look::Human => looks::human(),
            Look::Auto => looks::auto(age),
            Look::Fsd => looks::fsd(age),
            Look::Test => looks::test(age),
            Look::Fault => looks::fault(age),
            Look::Estop => looks::estop(age),
        }
    }

    fn still(self) -> StickLeds {
        match self {
            Look::Off => dark(),
            Look::Hold => looks::filled(k::purple().at_level(k::HOLD_FLOOR)),
            Look::Human => looks::human(),
            Look::Auto => looks::filled(k::ai_blue().at_level(k::AUTO_LEVEL)),
            Look::Fsd => looks::filled(
                k::ai_blue().at_level(k::FSD_LEVEL * (1.0 - 0.5 * k::FSD_RIPPLE_DEPTH)),
            ),
            Look::Test => looks::filled(k::purple().at_level(k::TEST_FLOOR)),
            Look::Fault => looks::filled(k::amber().at_level(k::FAULT_FLOOR)),
            Look::Estop => looks::estop_still(),
        }
    }

    fn entry(self, from: Look, toward: f32) -> Transition {
        match (from, self) {
            (_, Look::Estop) => Transition::Settled,
            (_, Look::Human) => Transition::Wave(Wave::from_ring(toward)),
            (a, b) if a.is_ai() && b.is_ai() => Transition::Wipe(Wipe::spread()),
            (_, b) if b.is_ai() => Transition::Wipe(Wipe::grow()),
            (_, Look::Off) => Transition::Wipe(Wipe::timed(
                Front::In,
                k::DISABLE_FADE_S,
                k::DISABLE_EDGE_MM,
            )),
            (_, Look::Fault) => {
                Transition::Wipe(Wipe::timed(Front::Out, k::FAULT_IN_S, k::SPREAD_EDGE_MM))
            }
            (_, Look::Test) => {
                Transition::Wipe(Wipe::timed(Front::Across, k::TEST_IN_S, k::TEST_IN_EDGE_MM))
            }
            _ => Transition::Wipe(Wipe::spread()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Transition {
    Settled,
    Fade(f64),
    Wipe(Wipe),
    Wave(Wave),
}

impl Transition {
    fn duration(self) -> f64 {
        match self {
            Transition::Settled => 0.0,
            Transition::Fade(dur) => dur,
            Transition::Wipe(w) => w.duration(),
            Transition::Wave(w) => w.duration(),
        }
    }

    fn apply(self, age: f64, from: &StickLeds, to: &StickLeds) -> StickLeds {
        match self {
            Transition::Settled => *to,
            Transition::Fade(dur) => {
                let t = smooth((age / dur) as f32);
                array::from_fn(|i| from[i].mix(to[i], t))
            }
            Transition::Wipe(w) => w.apply(age, from, to),
            Transition::Wave(w) => w.apply(age, from, to),
        }
    }

    fn gains(self, age: f64, from: Gains, to: Gains) -> Gains {
        match self {
            Transition::Settled => to,
            Transition::Fade(dur) => from.lerp(to, smooth((age / dur) as f32)),
            Transition::Wipe(w) => from.lerp(to, w.progress(age)),
            Transition::Wave(w) => from.lerp(to, w.progress(age)),
        }
    }
}

/// What a transition takes over from: the previous look still animating, or a still frame.
#[derive(Clone, Debug)]
enum Source {
    Frozen(Box<StickLeds>),
    Live(Box<Showing>),
}

impl Source {
    fn frame(&self, now: f64) -> StickLeds {
        match self {
            Source::Frozen(f) => **f,
            Source::Live(s) => s.base(now),
        }
    }
}

/// Changes faster than transitions finish nest a source per change; past this many, the oldest
/// freezes so a flapping state cannot grow the chain without bound.
const MAX_LIVE_SOURCES: usize = 3;

#[derive(Clone, Debug)]
struct Showing {
    look: Look,
    entered: f64,
    transition: Transition,
    from: Source,
    from_gains: Gains,
}

impl Showing {
    fn cut(now: f64, look: Look) -> Showing {
        Showing {
            look,
            entered: now,
            transition: Transition::Settled,
            from: Source::Frozen(Box::new(dark())),
            from_gains: Gains::NONE,
        }
    }

    fn base(&self, now: f64) -> StickLeds {
        self.over(now, self.look.frame(now - self.entered))
    }

    fn still(&self, now: f64) -> StickLeds {
        self.over(now, self.look.still())
    }

    fn over(&self, now: f64, target: StickLeds) -> StickLeds {
        let age = now - self.entered;
        match self.transition {
            Transition::Settled => target,
            t if age >= t.duration() => target,
            t => t.apply(age, &self.from.frame(now), &target),
        }
    }

    fn gains(&self, now: f64) -> Gains {
        self.transition
            .gains(now - self.entered, self.from_gains, self.look.gains())
    }

    fn live_sources(&self) -> usize {
        match &self.from {
            Source::Live(s) if self.transition != Transition::Settled => 1 + s.live_sources(),
            _ => 0,
        }
    }

    fn change(&self, now: f64, to: Look, toward: f32) -> Showing {
        let transition = to.entry(self.look, toward);
        let from = if transition == Transition::Settled {
            Source::Frozen(Box::new(dark()))
        } else if self.live_sources() < MAX_LIVE_SOURCES {
            Source::Live(Box::new(self.clone()))
        } else {
            Source::Frozen(Box::new(self.base(now)))
        };
        Showing {
            look: to,
            entered: now,
            transition,
            from,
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
        Wipe::timed(Front::In, k::SPINNER_FADE_IN_S, k::SPREAD_EDGE_MM).apply(
            age,
            &self.from,
            &looks::spinner(age),
        )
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

    fn end(&self) -> f64 {
        self.white_start() + Wipe::grow().duration() + k::BOOT_GREEN_HOLD_S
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
        Wipe::grow().apply(age - self.white_start(), &from, &looks::human())
    }
}

enum Phase {
    Start,
    Waiting(Waiting),
    Boot(Boot),
    Showing(Showing),
}
