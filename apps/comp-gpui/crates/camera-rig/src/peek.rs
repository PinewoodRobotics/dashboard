//! Looking around by dragging: a turn and zoom on top of wherever the rig has
//! the camera, with the physics of three.js `OrbitControls` as the Electron
//! dashboard set it up, made independent of the frame rate.

use std::f64::consts::PI;

use dash_core::field::wrap;

use crate::{MAX_FRAME_S, RigSettings};

/// `OrbitControls` damps 8% per update. It updates once per frame and once more
/// per pointer move, so a drag settles faster than a glide. The first rate is
/// exact at 60 Hz, the second fitted to the original's 92 ms lag behind a finger.
const GLIDE_RATE: f64 = 5.0029;
const DRAG_RATE: f64 = 10.888;
/// A move counts as dragging for this long, for screens that draw more often
/// than they report touches.
const DRAG_S: f64 = 1.0 / 60.0;
const ZOOM_SPEED: f64 = 0.8;
/// Time constants of the stretch's spring in its settle time. The 0.3% still
/// left by then is dropped.
const SETTLE_RATES: f64 = 8.0;

/// `surface` tells the windows showing the view apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FingerId {
    pub surface: u32,
    pub id: u64,
}

/// Positions and wheel steps are logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PeekInput {
    Down { finger: FingerId, x: f64, y: f64 },
    Move { finger: FingerId, x: f64, y: f64 },
    Up { finger: FingerId },
    Wheel { delta_y: f64 },
    TrackpadPinch { scale: f64 },
}

#[derive(Clone, Copy, Debug)]
struct Finger {
    id: FingerId,
    at: [f64; 2],
}

/// How far the view is from home; `zoom` multiplies the distance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Turn {
    pub yaw: f64,
    pub pitch: f64,
    pub zoom: f64,
}

impl Turn {
    pub const HOME: Self = Self {
        yaw: 0.0,
        pitch: 0.0,
        zoom: 1.0,
    };

    fn scaled(self, share: f64) -> Self {
        Self {
            yaw: self.yaw * share,
            pitch: self.pitch * share,
            zoom: 1.0 + (self.zoom - 1.0) * share,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Return {
    t: f64,
    from: Turn,
}

/// Share of the way home still to go, `u` of the way through the return.
fn still_to_go(u: f64) -> f64 {
    (1.0 - u) * (1.0 - u) * (1.0 + 2.0 * u)
}

/// Pitch offsets from home, lowest first.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PitchRange {
    /// A drag past these only stretches the view.
    pub limits: [f64; 2],
    /// Furthest the view stretches past each.
    pub stretch: [f64; 2],
}

impl PitchRange {
    const OUTWARD: [f64; 2] = [-1.0, 1.0];

    /// The limit `pitch` is past, and how far.
    fn past(&self, pitch: f64) -> Option<(usize, f64)> {
        let [lowest, highest] = self.limits;
        if pitch > highest {
            Some((1, pitch - highest))
        } else if pitch < lowest {
            Some((0, lowest - pitch))
        } else {
            None
        }
    }

    /// Share of the furthest stretch for a finger `over` past the limit.
    fn stretched(&self, side: usize, over: f64, s: &RigSettings) -> f64 {
        let give = s.peek_stretch_stiffness * self.stretch[side];
        if give > 0.0 {
            over / (over + give)
        } else {
            0.0
        }
    }

    fn reach_at(&self, side: usize, share: f64, s: &RigSettings) -> f64 {
        let give = s.peek_stretch_stiffness * self.stretch[side];
        let over = give * share / (1.0 - share.min(1.0 - 1e-9));
        self.limits[side] + Self::OUTWARD[side] * over
    }

    /// Outwards the stretch grows ever slower, but back it shrinks at the rate
    /// it started at, so that turning back never waits on the finger to undo
    /// all it pulled.
    fn moved(&self, reach: f64, by: f64, s: &RigSettings) -> f64 {
        let Some((side, over)) = self.past(reach) else {
            return reach + by;
        };
        let outward = Self::OUTWARD[side];
        if by * outward >= 0.0 {
            return reach + by;
        }
        let stretch = self.stretch[side] * self.stretched(side, over, s);
        let back = by.abs() / s.peek_stretch_stiffness;
        if back < stretch && self.stretch[side] > 0.0 {
            self.reach_at(side, (stretch - back) / self.stretch[side], s)
        } else {
            let beyond = (back - stretch) * s.peek_stretch_stiffness;
            self.limits[side] - outward * beyond
        }
    }

    fn shown(&self, reach: f64, s: &RigSettings) -> f64 {
        match self.past(reach) {
            None => reach,
            Some((side, over)) => {
                let shown = self.stretch[side] * self.stretched(side, over, s);
                self.limits[side] + Self::OUTWARD[side] * shown
            }
        }
    }

    fn reach_for(&self, pitch: f64, s: &RigSettings) -> f64 {
        match self.past(pitch) {
            Some((side, over)) if self.stretch[side] > 0.0 => {
                self.reach_at(side, over / self.stretch[side], s)
            }
            Some((side, _)) => self.limits[side],
            None => pitch,
        }
    }
}

/// A stretch springing back from rest, critically damped.
#[derive(Clone, Copy, Debug)]
struct Settle {
    t: f64,
    side: usize,
    from: f64,
}

#[derive(Clone, Debug)]
pub struct Peek {
    turn: Turn,
    /// The pitch dragged to, of which only what is within the limits is shown
    /// in full.
    reach: f64,
    /// Yaw and pitch that were dragged but not shown yet.
    pool: [f64; 2],
    /// Yaw and pitch dragged since the last step.
    dragged: [f64; 2],
    moved: bool,
    drag_left_s: f64,
    /// There was input since the last step.
    touched: bool,
    fingers: Vec<Finger>,
    idle_s: f64,
    returning: Option<Return>,
    settle: Option<Settle>,
}

impl Default for Peek {
    fn default() -> Self {
        Self {
            turn: Turn::HOME,
            reach: 0.0,
            pool: [0.0; 2],
            dragged: [0.0; 2],
            moved: false,
            drag_left_s: 0.0,
            touched: false,
            fingers: Vec::new(),
            idle_s: 0.0,
            returning: None,
            settle: None,
        }
    }
}

impl Peek {
    pub fn turn(&self) -> Turn {
        self.turn
    }

    pub fn is_held(&self) -> bool {
        !self.fingers.is_empty()
    }

    /// Change per second, of the glide or of the way home. A stretch's pitch
    /// does not glide.
    pub fn rate(&self, s: &RigSettings) -> Turn {
        let Some(ret) = self.returning else {
            let stretched = self.turn.pitch != self.reach;
            return Turn {
                yaw: GLIDE_RATE * self.pool[0],
                pitch: if stretched {
                    0.0
                } else {
                    GLIDE_RATE * self.pool[1]
                },
                zoom: 0.0,
            };
        };
        let u = ret.t / s.peek_return_s;
        let rate = -6.0 * u * (1.0 - u) / s.peek_return_s;
        Turn {
            yaw: ret.from.yaw * rate,
            pitch: ret.from.pitch * rate,
            zoom: (ret.from.zoom - 1.0) * rate,
        }
    }

    pub fn input(&mut self, input: PeekInput, zoom_limits: [f64; 2], s: &RigSettings) {
        match input {
            PeekInput::Down { finger, x, y } => {
                self.fingers.retain(|f| f.id != finger);
                self.fingers.push(Finger {
                    id: finger,
                    at: [x, y],
                });
                self.settle = None;
                self.interrupt();
            }
            PeekInput::Move { finger, x, y } => {
                let Some(index) = self.fingers.iter().position(|f| f.id == finger) else {
                    return;
                };
                let spread = self.spread();
                let from = std::mem::replace(&mut self.fingers[index].at, [x, y]);
                match (self.fingers.len(), spread, self.spread()) {
                    (1, ..) => {
                        self.dragged[0] -= s.peek_rad_per_px * (x - from[0]);
                        self.dragged[1] -= s.peek_rad_per_px * (y - from[1]);
                        self.moved = true;
                        self.touched = true;
                    }
                    (2, Some(before), Some(after)) => {
                        self.zoom_by((after / before).powf(-ZOOM_SPEED), zoom_limits);
                    }
                    _ => {}
                }
            }
            PeekInput::Up { finger } => {
                let before = self.fingers.len();
                self.fingers.retain(|f| f.id != finger);
                if self.fingers.len() < before {
                    self.interrupt();
                }
            }
            PeekInput::Wheel { delta_y } => self.wheel(delta_y, zoom_limits),
            // Chromium reports a pinch as a wheel step of -100 ln(scale), which
            // OrbitControls multiplies by 10.
            PeekInput::TrackpadPinch { scale } if scale > 0.0 => {
                self.wheel(-1000.0 * scale.ln(), zoom_limits)
            }
            PeekInput::TrackpadPinch { .. } => {}
        }
    }

    pub fn release_surface(&mut self, surface: u32) {
        let before = self.fingers.len();
        self.fingers.retain(|f| f.id.surface != surface);
        if self.fingers.len() < before {
            self.interrupt();
        }
    }

    /// Stops a return and starts the wait for the next one over. A glide goes on.
    fn interrupt(&mut self) {
        self.returning = None;
        self.idle_s = 0.0;
        self.drag_left_s = 0.0;
        self.touched = true;
    }

    /// `None` unless two fingers are down, far enough apart to measure.
    fn spread(&self) -> Option<f64> {
        let [a, b] = self.fingers.as_slice() else {
            return None;
        };
        let spread = (a.at[0] - b.at[0]).hypot(a.at[1] - b.at[1]);
        (spread >= 1.0).then_some(spread)
    }

    fn wheel(&mut self, delta_y: f64, zoom_limits: [f64; 2]) {
        if self.fingers.is_empty() && delta_y != 0.0 {
            self.interrupt();
            self.zoom_by(0.95f64.powf(-ZOOM_SPEED * delta_y / 100.0), zoom_limits);
        }
    }

    fn zoom_by(&mut self, factor: f64, [nearest, farthest]: [f64; 2]) {
        self.turn.zoom = (self.turn.zoom * factor).clamp(nearest, farthest);
    }

    /// `dt` is the real time since the last step, however long that was.
    pub(crate) fn step(&mut self, dt: f64, pitch: PitchRange, s: &RigSettings) {
        // While the view was hidden, the input may have come at the very end.
        let dt = if std::mem::take(&mut self.touched) {
            dt.min(MAX_FRAME_S)
        } else {
            dt
        };
        if let Some(ret) = &mut self.returning {
            ret.t += dt;
            self.go_home(s);
            self.reach = pitch.reach_for(self.turn.pitch, s);
            return;
        }

        if self.fingers.is_empty()
            && self.settle.is_none()
            && let Some((side, over)) = pitch.past(self.reach)
        {
            self.pool[1] = 0.0;
            self.settle = Some(Settle {
                t: 0.0,
                side,
                from: pitch.stretched(side, over, s),
            });
        }
        self.let_go_of_the_edge(pitch);
        let by = self.glide(dt);
        self.reach = pitch.moved(self.reach, by, s);
        self.settle_or_stop(dt, pitch, s);
        self.turn.pitch = pitch.shown(self.reach, s);

        if !self.fingers.is_empty() || (self.turn == Turn::HOME && self.pool == [0.0; 2]) {
            return;
        }
        self.idle_s += dt;
        let over = self.idle_s - s.peek_wait_s;
        if over >= -1e-9 {
            self.pool = [0.0; 2];
            self.settle = None;
            self.returning = Some(Return {
                t: over.max(0.0),
                from: Turn {
                    yaw: wrap(self.turn.yaw, -PI, PI),
                    ..self.turn
                },
            });
            self.go_home(s);
            self.reach = pitch.reach_for(self.turn.pitch, s);
        }
    }

    /// A finger turning back at a limit moves the view back at once, instead
    /// of first waiting for what it dragged outwards to be shown.
    fn let_go_of_the_edge(&mut self, pitch: PitchRange) {
        let [lowest, highest] = pitch.limits;
        let [pool, dragged] = [self.pool[1], self.dragged[1]];
        if (self.reach >= highest && pool > 0.0 && dragged < 0.0)
            || (self.reach <= lowest && pool < 0.0 && dragged > 0.0)
        {
            self.pool[1] = 0.0;
        }
    }

    /// Springs a stretch back once the fingers are up. A glide alone stops at
    /// the limit.
    fn settle_or_stop(&mut self, dt: f64, pitch: PitchRange, s: &RigSettings) {
        if let Some(settle) = &mut self.settle {
            settle.t += dt;
            let settle = *settle;
            if settle.t >= s.peek_settle_s {
                self.settle = None;
                self.reach = pitch.limits[settle.side];
            } else {
                let rate = SETTLE_RATES / s.peek_settle_s;
                let share = settle.from * (1.0 + rate * settle.t) * (-rate * settle.t).exp();
                self.reach = pitch.reach_at(settle.side, share, s);
            }
        } else if self.fingers.is_empty()
            && let Some((side, _)) = pitch.past(self.reach)
        {
            self.reach = pitch.limits[side];
            if self.pool[1] * PitchRange::OUTWARD[side] > 0.0 {
                self.pool[1] = 0.0;
            }
        }
    }

    /// Shows the share of the pool that is due after `dt`, exactly, with what
    /// was dragged spread evenly over that time. Turns the yaw and returns the
    /// pitch, which may only stretch.
    fn glide(&mut self, dt: f64) -> f64 {
        let drag_s = if std::mem::take(&mut self.moved) {
            self.drag_left_s = (DRAG_S - dt).max(0.0);
            dt
        } else {
            let drag_s = self.drag_left_s.min(dt);
            self.drag_left_s -= drag_s;
            drag_s
        };
        let decay = DRAG_RATE * drag_s + GLIDE_RATE * (dt - drag_s);
        let kept = (-decay).exp();
        let kept_of_new = if decay > 1e-9 {
            (1.0 - kept) / decay
        } else {
            1.0
        };
        let dragged = std::mem::take(&mut self.dragged);
        let shown: [f64; 2] = std::array::from_fn(|i| {
            let pool = self.pool[i] * kept + dragged[i] * kept_of_new;
            let shown = self.pool[i] + dragged[i] - pool;
            self.pool[i] = pool;
            shown
        });
        self.turn.yaw += shown[0];
        shown[1]
    }

    fn go_home(&mut self, s: &RigSettings) {
        let Some(ret) = self.returning else { return };
        if ret.t >= s.peek_return_s {
            self.returning = None;
            self.turn = Turn::HOME;
        } else {
            self.turn = ret.from.scaled(still_to_go(ret.t / s.peek_return_s));
        }
    }
}
