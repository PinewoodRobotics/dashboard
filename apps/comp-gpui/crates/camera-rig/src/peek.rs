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

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Either side of home.
    pub yaw: f64,
    /// Offsets from home.
    pub pitch: [f64; 2],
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

#[derive(Clone, Debug)]
pub struct Peek {
    turn: Turn,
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
}

impl Default for Peek {
    fn default() -> Self {
        Self {
            turn: Turn::HOME,
            pool: [0.0; 2],
            dragged: [0.0; 2],
            moved: false,
            drag_left_s: 0.0,
            touched: false,
            fingers: Vec::new(),
            idle_s: 0.0,
            returning: None,
        }
    }
}

impl Peek {
    pub fn turn(&self) -> Turn {
        self.turn
    }

    /// Change per second of the way home, 0 while a finger or a glide moves the view.
    pub fn return_rate(&self, s: &RigSettings) -> Turn {
        let (from, rate) = self.returning.map_or((Turn::HOME, 0.0), |ret| {
            let left = 1.0 - ret.t / s.peek_return_s;
            (ret.from, -3.0 * left * left / s.peek_return_s)
        });
        Turn {
            yaw: from.yaw * rate,
            pitch: from.pitch * rate,
            zoom: (from.zoom - 1.0) * rate,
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
    pub fn step(&mut self, dt: f64, limits: Limits, s: &RigSettings) {
        // While the view was hidden, the input may have come at the very end.
        let dt = if std::mem::take(&mut self.touched) {
            dt.min(MAX_FRAME_S)
        } else {
            dt
        };
        if let Some(ret) = &mut self.returning {
            ret.t += dt;
            self.go_home(s);
            return;
        }

        self.glide(dt);
        self.turn.yaw = self.turn.yaw.clamp(-limits.yaw, limits.yaw);
        self.turn.pitch = self.turn.pitch.clamp(limits.pitch[0], limits.pitch[1]);

        if !self.fingers.is_empty() || (self.turn == Turn::HOME && self.pool == [0.0; 2]) {
            return;
        }
        self.idle_s += dt;
        let over = self.idle_s - s.peek_wait_s;
        if over >= -1e-9 {
            self.pool = [0.0; 2];
            self.returning = Some(Return {
                t: over.max(0.0),
                from: Turn {
                    yaw: wrap(self.turn.yaw, -PI, PI),
                    ..self.turn
                },
            });
            self.go_home(s);
        }
    }

    /// Shows the share of the pool that is due after `dt`, exactly, with what
    /// was dragged spread evenly over that time.
    fn glide(&mut self, dt: f64) {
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
        self.turn.pitch += shown[1];
    }

    fn go_home(&mut self, s: &RigSettings) {
        let Some(ret) = self.returning else { return };
        if ret.t >= s.peek_return_s {
            self.returning = None;
            self.turn = Turn::HOME;
        } else {
            self.turn = ret.from.scaled((1.0 - ret.t / s.peek_return_s).powi(3));
        }
    }
}
