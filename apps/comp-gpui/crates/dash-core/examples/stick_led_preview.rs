//! Renders the flightstick LED engine over the LED map photo, both sticks side by side, as an mp4
//! and a contact sheet, to judge the look before driving real sticks:
//! `cargo run --release -p dash-core --example stick_led_preview -- [--out DIR] [--photo PNG] [--hz N]`
//! `--hz` ticks the engine at that rate and holds each frame, as the stick link would.
//! `--transitions` instead renders each way into HUMAN, and the link lost while enabled, as a GIF
//! and a strip, from the frames the stick backend would send.
//! `--sends SCRIPT` prints those frames as text instead, one per line: the time, then 72 levels. Each
//! line of the script is a time, `up` or `down` for the link, and a drive state or `None`; `end`
//! after a time stops it.

use std::f32::consts::PI;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use dash_core::dash::{DriveState, Link};
use dash_core::flightstick::backend::{LedBackend, LedSetFrames, Pacing, Scene as LedScene};
use dash_core::stick_led::color::{linear_to_srgb, srgb_to_linear};
use dash_core::stick_led::geometry::{LEFT_BUTTONS, RIGHT_BUTTONS};
use dash_core::stick_led::{
    LED_COUNT, RobotMotion, StickControls, StickInput, StickLedEngine, StickLeds, StickPhase,
    StickRole, device_rgb, device_shown,
};
use tiny_skia::{
    FillRule, FilterQuality, Paint, PathBuilder, Pixmap, PixmapPaint, Rect, Stroke, Transform,
};

const FPS: f64 = 60.0;
const END_S: f64 = 68.4;

/// Where each LED's light shows in led-map.png, from `.specs/flightstick/led-map.json`. 5 and 6 sit
/// above the frame, where the estimated top of the grip loop would be.
const PHOTO_PX: [[f32; 2]; LED_COUNT] = [
    [1107.0, 109.0],
    [1074.0, 208.0],
    [950.0, 218.0],
    [909.0, 121.0],
    [896.0, 19.0],
    [969.0, -12.0],
    [1044.0, -12.0],
    [1118.0, 19.0],
    [738.0, 577.0],
    [740.0, 622.0],
    [738.0, 670.0],
    [737.0, 718.0],
    [914.0, 500.0],
    [1066.0, 506.0],
    [1079.0, 533.0],
    [1078.0, 592.0],
    [1032.0, 640.0],
    [954.0, 641.0],
    [901.0, 592.0],
    [899.0, 530.0],
    [1237.0, 568.0],
    [1240.0, 611.0],
    [1245.0, 656.0],
    [1250.0, 704.0],
];

const CROP_X: usize = 590;
const PHOTO_H: usize = 880;
/// Dark space above the photo for the top of the grip, which is out of frame.
const PAD_Y: usize = 70;
const PANEL_W: usize = 820;
const PANEL_H: usize = PAD_Y + PHOTO_H;
const TOP: usize = 56;
const BOTTOM: usize = 48;
const MARGIN: usize = 13;
const GAP: usize = 14;
const W: usize = MARGIN * 2 + GAP + PANEL_W * 2;
const H: usize = TOP + PANEL_H + BOTTOM;
const PHOTO_DARKEN: f32 = 0.10;
/// The next button's light guide picks up about half of a lit button's light.
const BUTTON_BLEED: f32 = 0.55;

const SHEET: [(f64, &str); 28] = [
    (1.8, "spinner, no robot"),
    (3.62, "connect: spinner brightens"),
    (3.65, "connect: the circle starts"),
    (3.8, "connect: up both sides"),
    (7.2, "disabled: off"),
    (9.25, "HUMAN: push right / left"),
    (13.08, "HUMAN: button presses"),
    (14.75, "FSD: the circle starts"),
    (14.9, "FSD: blue behind the white"),
    (17.4, "FSD: travel + turning"),
    (21.8, "leaving FSD: green grows"),
    (22.9, "back to green"),
    (24.2, "HOLD: grows in"),
    (26.0, "HOLD: orbiting dots"),
    (29.0, "TEST: grows in"),
    (30.0, "TEST: scanner + stick"),
    (34.0, "disable: shrinks back"),
    (37.8, "AUTO: streaming crests"),
    (42.8, "FSD: gentle swell"),
    (45.2, "leaving FSD: green grows"),
    (46.75, "FAULT: grows in faster"),
    (48.4, "FAULT: beacon + chase + wig-wag"),
    (51.6, "ESTOP: first tick, all red"),
    (51.85, "ESTOP: shockwave"),
    (54.7, "ESTOP: heartbeat"),
    (56.8, "ESTOP released: green grows"),
    (59.8, "link lost: spinner"),
    (62.15, "reconnect"),
];

struct Scene {
    from: f64,
    caption: &'static str,
}

const SCENES: [Scene; 15] = [
    Scene {
        from: 0.0,
        caption: "1  Dashboard launched, no robot yet: loading spinner",
    },
    Scene {
        from: 3.2,
        caption: "2  Robot connects: spinner brightens, green grows, then shrinks to off",
    },
    Scene {
        from: 6.6,
        caption: "3  Disabled",
    },
    Scene {
        from: 7.8,
        caption: "4  Enabled, HUMAN: stick pushes light the ring, buttons flash",
    },
    Scene {
        from: 14.6,
        caption: "5  FSD: blue grows behind white; right ring = direction of travel, left ring = turning",
    },
    Scene {
        from: 21.6,
        caption: "6  FSD released: green grows over the blue",
    },
    Scene {
        from: 24.0,
        caption: "7  HOLD: two dots orbit the ring, one laps the grip",
    },
    Scene {
        from: 28.8,
        caption: "8  TEST: scanner sweeps left and right; stick and buttons show at 70%",
    },
    Scene {
        from: 33.8,
        caption: "9  Disabled: shrinks back to the base",
    },
    Scene {
        from: 35.4,
        caption: "10  AUTO (match autonomous): crests stream out from the base",
    },
    Scene {
        from: 40.4,
        caption: "11  FSD (driver-requested) for comparison: a gentle swell",
    },
    Scene {
        from: 46.6,
        caption: "12  FAULT: ring beacon, grip chase, buttons wig-wag with its side",
    },
    Scene {
        from: 51.6,
        caption: "13  ESTOP: all red at once, shockwave out, heartbeat collapsing in",
    },
    Scene {
        from: 58.2,
        caption: "14  Link lost: spinner; reconnecting replays the sequence into the current state",
    },
    Scene {
        from: 65.4,
        caption: "15  Disabled: shrinks to black",
    },
];

fn drive_at(t: f64) -> Option<DriveState> {
    Some(match t {
        t if t < 3.2 => return None,
        t if t < 7.8 => DriveState::Parked,
        t if t < 14.6 => DriveState::Human,
        t if t < 21.6 => DriveState::Fsd,
        t if t < 24.0 => DriveState::Human,
        t if t < 28.8 => DriveState::Hold,
        t if t < 33.8 => DriveState::Test,
        t if t < 35.4 => DriveState::Parked,
        t if t < 40.4 => DriveState::Auto,
        t if t < 45.0 => DriveState::Fsd,
        t if t < 46.6 => DriveState::Human,
        t if t < 51.6 => DriveState::Fault,
        t if t < 56.6 => DriveState::Estop,
        t if t < 65.4 => DriveState::Human,
        _ => DriveState::Parked,
    })
}

fn link_at(t: f64) -> Link {
    if t < 3.2 || (58.2..61.6).contains(&t) {
        Link::NoLink
    } else {
        Link::Live
    }
}

fn smooth(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn keyed(keys: &[(f64, f64)], t: f64) -> f64 {
    let Some(i) = keys.iter().position(|&(kt, _)| kt > t) else {
        return keys.last().map_or(0.0, |k| k.1);
    };
    if i == 0 {
        return keys[0].1;
    }
    let (t0, v0) = keys[i - 1];
    let (t1, v1) = keys[i];
    v0 + (v1 - v0) * smooth((t - t0) / (t1 - t0))
}

fn pushes(keys: &[(f64, f64, f64)], t: f64) -> [f32; 2] {
    let x: Vec<(f64, f64)> = keys.iter().map(|k| (k.0, k.1)).collect();
    let y: Vec<(f64, f64)> = keys.iter().map(|k| (k.0, k.2)).collect();
    [keyed(&x, t) as f32, keyed(&y, t) as f32]
}

fn held(presses: &[(f64, f64, u8)], t: f64) -> u32 {
    presses
        .iter()
        .filter(|&&(at, len, _)| (at..at + len).contains(&t))
        .fold(0, |bits, &(_, _, b)| bits | 1 << (b - 1))
}

/// Stick pushes `(time, x, y)`, twist keys `(time, twist)` and presses `(time, length, button)`.
type StickScript = (Vec<(f64, f64, f64)>, Vec<(f64, f64)>, Vec<(f64, f64, u8)>);

fn controls(role: StickRole, t: f64) -> StickControls {
    let mut c = StickControls::default();
    let (push, twist, presses): StickScript = match role {
        StickRole::Driving => (
            vec![
                (8.8, 0.0, 0.0),
                (9.2, 1.0, 0.0),
                (9.5, 1.0, 0.0),
                (9.9, 0.0, -1.0),
                (10.3, 0.0, -1.0),
                (10.8, -1.0, 0.0),
                (11.2, -1.0, 0.0),
                (11.6, 0.0, 0.0),
                (12.0, 0.35, 0.35),
                (12.3, 0.35, 0.35),
                (12.6, 0.7, 0.7),
                (12.8, 0.0, 0.0),
                (29.6, 0.0, 0.0),
                (30.0, 1.0, 0.0),
                (30.4, 1.0, 0.0),
                (30.8, 0.0, -1.0),
                (31.2, 0.0, -1.0),
                (31.6, 0.0, 0.0),
            ],
            vec![],
            vec![
                (12.95, 0.15, 1),
                (13.35, 0.15, 6),
                (13.75, 0.3, 8),
                (14.15, 0.15, 20),
                (17.0, 0.15, 3),
                (32.1, 0.15, 1),
                (32.6, 0.15, 6),
                (33.1, 0.3, 18),
            ],
        ),
        StickRole::Rotation => (
            vec![
                (9.0, 0.0, 0.0),
                (9.4, -0.8, -0.6),
                (9.8, -0.8, -0.6),
                (10.2, 0.0, 0.0),
                (10.6, 0.0, 1.0),
                (11.0, 0.0, 1.0),
                (11.4, 0.0, 0.0),
                (31.4, 0.0, 0.0),
                (31.8, -1.0, 0.0),
                (32.2, -1.0, 0.0),
                (32.6, 0.0, 0.0),
            ],
            vec![
                (11.6, 0.0),
                (11.9, 1.0),
                (12.1, 1.0),
                (12.4, -1.0),
                (12.6, -1.0),
                (12.8, 0.0),
                (29.6, 0.0),
                (29.9, 1.0),
                (30.4, 1.0),
                (30.8, 0.0),
            ],
            vec![
                (13.0, 0.35, 18),
                (13.5, 0.15, 3),
                (13.9, 0.15, 19),
                (14.2, 0.2, 16),
                (18.0, 0.2, 18),
                (33.0, 0.35, 18),
            ],
        ),
    };
    let [x, y] = pushes(&push, t);
    c.axes[0] = x;
    c.axes[1] = y;
    c.axes[2] = keyed(&twist, t) as f32;
    c.buttons = held(&presses, t);
    c
}

struct Drive {
    heading: Vec<f32>,
}

const MOTION_DT: f64 = 0.001;

impl Drive {
    fn new() -> Self {
        let mut heading = vec![0.0f32];
        let mut h = 0.0f32;
        let mut t = 0.0;
        while t < END_S + 1.0 {
            h += Self::omega(t) * MOTION_DT as f32;
            heading.push(h);
            t += MOTION_DT;
        }
        Self { heading }
    }

    fn speed(t: f64) -> f32 {
        keyed(
            &[
                (15.4, 0.0),
                (16.4, 3.0),
                (20.4, 3.0),
                (21.3, 0.0),
                (35.8, 0.0),
                (36.6, 2.6),
                (44.0, 2.6),
                (44.8, 0.0),
            ],
            t,
        ) as f32
    }

    /// Direction of travel as the driver sees it, counter-clockwise from their right.
    fn direction(t: f64) -> f32 {
        keyed(
            &[
                (15.4, 90.0),
                (16.6, 90.0),
                (17.8, 20.0),
                (18.6, 20.0),
                (19.6, 160.0),
                (20.4, 200.0),
                (35.4, 90.0),
                (37.4, 90.0),
                (38.6, 340.0),
                (40.0, 340.0),
                (41.4, 450.0),
                (43.0, 450.0),
                (44.0, 560.0),
            ],
            t,
        )
        .to_radians() as f32
    }

    fn omega(t: f64) -> f32 {
        keyed(
            &[
                (16.0, 0.0),
                (16.5, 2.2),
                (17.5, 2.2),
                (17.9, -2.6),
                (19.0, -2.6),
                (19.5, 1.2),
                (20.6, 1.2),
                (21.2, 0.0),
                (36.0, 0.0),
                (36.6, -2.0),
                (38.4, -2.0),
                (38.9, 1.8),
                (41.0, 1.8),
                (41.5, -2.4),
                (43.6, -2.4),
                (44.4, 0.0),
            ],
            t,
        ) as f32
    }

    fn motion(&self, t: f64) -> RobotMotion {
        let (s, d) = (Self::speed(t), Self::direction(t));
        let (right, away) = (s * d.cos(), s * d.sin());
        let i = ((t / MOTION_DT) as usize).min(self.heading.len() - 1);
        RobotMotion {
            vx: away,
            vy: -right,
            heading: self.heading[i],
            omega: Self::omega(t),
        }
    }
}

fn input(role: StickRole, drive: &Drive, t: f64) -> StickInput {
    StickInput {
        now_s: t,
        link: link_at(t),
        drive: drive_at(t),
        is_red: Some(false),
        motion: Some(drive.motion(t)),
        controls: controls(role, t),
    }
}

struct Glow {
    radius: i32,
    kernel: Vec<f32>,
}

impl Glow {
    fn new() -> Self {
        let radius = 110;
        let side = (radius * 2 + 1) as usize;
        let mut kernel = vec![0.0; side * side];
        for dy in -radius..=radius {
            for dx in -radius..=radius {
                let r2 = (dx * dx + dy * dy) as f32;
                let g = |sigma: f32| (-r2 / (2.0 * sigma * sigma)).exp();
                kernel[(dy + radius) as usize * side + (dx + radius) as usize] =
                    1.5 * g(5.0) + 0.45 * g(15.0) + 0.09 * g(40.0);
            }
        }
        Self { radius, kernel }
    }
}

fn shown_leds(leds: &StickLeds) -> StickLeds {
    let mut shown = leds.map(device_shown);
    for column in [LEFT_BUTTONS, RIGHT_BUTTONS] {
        for (n, &i) in column.iter().enumerate() {
            let mut c = shown[i];
            for m in [n.wrapping_sub(1), n + 1] {
                if let Some(&j) = column.get(m) {
                    c = c + device_shown(leds[j]) * BUTTON_BLEED;
                }
            }
            shown[i] = c * (1.0 / (1.0 + BUTTON_BLEED));
        }
    }
    shown
}

fn render_panel(photo: &[[f32; 3]], glow: &Glow, leds: &StickLeds, out: &mut [[f32; 3]]) {
    out.copy_from_slice(photo);
    let shown = shown_leds(leds);
    let side = (glow.radius * 2 + 1) as usize;
    for (&[px, py], c) in PHOTO_PX.iter().zip(shown) {
        if c.max_channel() <= 0.0 {
            continue;
        }
        let cx = px as i32 - CROP_X as i32;
        let cy = py as i32 + PAD_Y as i32;
        for dy in -glow.radius..=glow.radius {
            let y = cy + dy;
            if y < 0 || y >= PANEL_H as i32 {
                continue;
            }
            let row = (dy + glow.radius) as usize * side;
            for dx in -glow.radius..=glow.radius {
                let x = cx + dx;
                if x < 0 || x >= PANEL_W as i32 {
                    continue;
                }
                let k = glow.kernel[row + (dx + glow.radius) as usize];
                let p = &mut out[y as usize * PANEL_W + x as usize];
                p[0] += c.r * k;
                p[1] += c.g * k;
                p[2] += c.b * k;
            }
        }
    }
}

fn soft_clip(x: f32) -> f32 {
    const KNEE: f32 = 0.75;
    if x <= KNEE {
        x
    } else {
        KNEE + (1.0 - KNEE) * (1.0 - (-(x - KNEE) / (1.0 - KNEE)).exp())
    }
}

struct Encoder {
    lut: Vec<u8>,
}

impl Encoder {
    const STEPS: usize = 8192;

    fn new() -> Self {
        let lut = (0..=Self::STEPS)
            .map(|i| {
                (linear_to_srgb(soft_clip(i as f32 / Self::STEPS as f32 * 2.0)) * 255.0).round()
                    as u8
            })
            .collect();
        Self { lut }
    }

    fn encode(&self, v: f32) -> u8 {
        let i = ((v.max(0.0) / 2.0) * Self::STEPS as f32) as usize;
        self.lut[i.min(Self::STEPS)]
    }
}

struct Font<'a> {
    face: ttf_parser::Face<'a>,
}

struct Outline<'p> {
    pb: &'p mut PathBuilder,
    x: f32,
    y: f32,
    scale: f32,
}

impl ttf_parser::OutlineBuilder for Outline<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.pb
            .move_to(self.x + x * self.scale, self.y - y * self.scale);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.pb
            .line_to(self.x + x * self.scale, self.y - y * self.scale);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let s = self.scale;
        self.pb.quad_to(
            self.x + x1 * s,
            self.y - y1 * s,
            self.x + x * s,
            self.y - y * s,
        );
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let s = self.scale;
        self.pb.cubic_to(
            self.x + x1 * s,
            self.y - y1 * s,
            self.x + x2 * s,
            self.y - y2 * s,
            self.x + x * s,
            self.y - y * s,
        );
    }

    fn close(&mut self) {
        self.pb.close();
    }
}

impl Font<'_> {
    fn text(&self, pixmap: &mut Pixmap, s: &str, x: f32, baseline: f32, size: f32, rgba: [u8; 4]) {
        let scale = size / f32::from(self.face.units_per_em());
        let mut pb = PathBuilder::new();
        let mut pen = x;
        for ch in s.chars() {
            let Some(id) = self.face.glyph_index(ch) else {
                continue;
            };
            self.face.outline_glyph(
                id,
                &mut Outline {
                    pb: &mut pb,
                    x: pen,
                    y: baseline,
                    scale,
                },
            );
            pen += f32::from(self.face.glyph_hor_advance(id).unwrap_or(0)) * scale;
        }
        if let Some(path) = pb.finish() {
            let mut paint = Paint::default();
            paint.set_color_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]);
            paint.anti_alias = true;
            pixmap.fill_path(
                &path,
                &paint,
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
    }
}

fn paint(rgba: [u8; 4]) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]);
    p.anti_alias = true;
    p
}

fn state_text(t: f64, phase: StickPhase) -> String {
    let link = match link_at(t) {
        Link::Live => "linked",
        _ => "no link",
    };
    let state = drive_at(t).map_or("no state", |d| d.name());
    let phase = match phase {
        StickPhase::Waiting => "  |  waiting",
        StickPhase::Booting => "  |  connect sequence",
        StickPhase::Showing => "",
    };
    format!("{state}  |  {link}{phase}")
}

/// A small dial in the panel corner: the stick's deflection, and in FSD the robot's travel
/// (right stick) or heading and turn rate (left stick), as the driver sees them.
fn draw_dial(
    pixmap: &mut Pixmap,
    font: &Font,
    role: StickRole,
    inp: &StickInput,
    ox: f32,
    oy: f32,
) {
    let r = 38.0;
    let (cx, cy) = (ox + PANEL_W as f32 - 70.0, oy + PANEL_H as f32 - 76.0);
    let stroke = Stroke {
        width: 1.5,
        ..Stroke::default()
    };
    if let Some(c) = PathBuilder::from_circle(cx, cy, r) {
        pixmap.stroke_path(
            &c,
            &paint([255, 255, 255, 90]),
            &stroke,
            Transform::identity(),
            None,
        );
    }
    let [x, away] = inp.controls.push();
    if let Some(dot) = PathBuilder::from_circle(cx + x * r, cy - away * r, 4.5) {
        pixmap.fill_path(
            &dot,
            &paint([255, 255, 255, 230]),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
    font.text(
        pixmap,
        "stick",
        cx - 15.0,
        cy + r + 20.0,
        13.0,
        [255, 255, 255, 140],
    );
    let ai = matches!(inp.drive, Some(DriveState::Fsd | DriveState::Auto));
    let Some(m) = inp.motion.filter(|_| ai) else {
        return;
    };
    let blue = paint([90, 160, 255, 230]);
    let thick = Stroke {
        width: 3.0,
        ..Stroke::default()
    };
    let mut pb = PathBuilder::new();
    match role {
        StickRole::Driving => {
            let [right, away] = dash_core::stick_led::driver_relative(m.vx, m.vy, inp.is_red);
            let k = r / 3.5;
            pb.move_to(cx, cy);
            pb.line_to(cx + right * k, cy - away * k);
            font.text(
                pixmap,
                "travel",
                cx - 108.0,
                cy + 5.0,
                13.0,
                [90, 160, 255, 200],
            );
        }
        StickRole::Rotation => {
            let [right, away] =
                dash_core::stick_led::driver_relative(m.heading.cos(), m.heading.sin(), inp.is_red);
            let a = away.atan2(right);
            pb.move_to(cx, cy);
            pb.line_to(cx + a.cos() * r, cy - a.sin() * r);
            let sweep = (m.omega * 0.35).clamp(-PI, PI);
            let steps = 16;
            for n in 0..=steps {
                let b = a + sweep * n as f32 / steps as f32;
                let (px, py) = (cx + b.cos() * (r + 8.0), cy - b.sin() * (r + 8.0));
                if n == 0 {
                    pb.move_to(px, py);
                } else {
                    pb.line_to(px, py);
                }
            }
            font.text(
                pixmap,
                "heading, turn",
                cx - 150.0,
                cy + 5.0,
                13.0,
                [90, 160, 255, 200],
            );
        }
    }
    if let Some(path) = pb.finish() {
        pixmap.stroke_path(&path, &blue, &thick, Transform::identity(), None);
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut out = root.join("models/stick-led-preview");
    let mut photo_path = root.join("../../.specs/flightstick/led-map.png");
    let mut hz = FPS;
    let mut transitions = false;
    let mut sends = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--out" => out = PathBuf::from(args.next().ok_or("--out DIR")?),
            "--photo" => photo_path = PathBuf::from(args.next().ok_or("--photo PNG")?),
            "--hz" => hz = args.next().ok_or("--hz N")?.parse()?,
            "--transitions" => transitions = true,
            "--sends" => sends = Some(PathBuf::from(args.next().ok_or("--sends SCRIPT")?)),
            _ => return Err(format!("unknown argument {a}").into()),
        }
    }
    if let Some(script) = sends {
        return print_sends(&std::fs::read_to_string(script)?);
    }
    std::fs::create_dir_all(&out)?;

    let photo = Pixmap::load_png(&photo_path)?;
    let mut base = vec![[0.0f32; 3]; PANEL_W * PANEL_H];
    for y in 0..PHOTO_H {
        for x in 0..PANEL_W {
            let p = photo.pixel((CROP_X + x) as u32, y as u32).unwrap();
            let lin = |v: u8| srgb_to_linear(f32::from(v) / 255.0) * PHOTO_DARKEN;
            base[(PAD_Y + y) * PANEL_W + x] = [lin(p.red()), lin(p.green()), lin(p.blue())];
        }
    }

    let font_data = std::fs::read(root.join("crates/app/assets/fonts/Inter-500.ttf"))?;
    let font = Font {
        face: ttf_parser::Face::parse(&font_data, 0)?,
    };
    let glow = Glow::new();
    let encoder = Encoder::new();
    if transitions {
        return render_transitions(&out, &base, &glow, &encoder, &font);
    }
    let drive = Drive::new();
    let roles = [StickRole::Rotation, StickRole::Driving];
    let mut engines = roles.map(StickLedEngine::new);
    let mut shown: [StickLeds; 2] = [[Default::default(); LED_COUNT]; 2];
    let mut next_tick = 0u64;

    let mp4 = out.join("stick-leds.mp4");
    let mut ffmpeg = Command::new("ffmpeg")
        .args([
            "-y",
            "-loglevel",
            "error",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "-s",
        ])
        .arg(format!("{W}x{H}"))
        .args([
            "-r", "60", "-i", "-", "-c:v", "libx264", "-preset", "slow", "-crf", "16",
        ])
        .args(["-pix_fmt", "yuv420p", "-movflags", "+faststart"])
        .arg(&mp4)
        .stdin(Stdio::piped())
        .spawn()?;
    let mut pipe = ffmpeg.stdin.take().unwrap();

    let mut sheet_frames: Vec<(Pixmap, &str)> = Vec::new();
    let mut panels = [
        vec![[0.0f32; 3]; PANEL_W * PANEL_H],
        vec![[0.0f32; 3]; PANEL_W * PANEL_H],
    ];
    let frames = (END_S * FPS).round() as u64;
    for n in 0..frames {
        let t = n as f64 / FPS;
        while (next_tick as f64) / hz <= t + 1e-9 {
            let tick_t = next_tick as f64 / hz;
            for (k, engine) in engines.iter_mut().enumerate() {
                shown[k] = engine.tick(&input(roles[k], &drive, tick_t));
            }
            next_tick += 1;
        }

        std::thread::scope(|s| {
            for (k, panel) in panels.iter_mut().enumerate() {
                let (base, glow, leds) = (&base, &glow, &shown[k]);
                s.spawn(move || render_panel(base, glow, leds, panel));
            }
        });

        let mut pixmap = Pixmap::new(W as u32, H as u32).unwrap();
        pixmap.fill(tiny_skia::Color::from_rgba8(12, 12, 14, 255));
        let data = pixmap.data_mut();
        for (k, panel) in panels.iter().enumerate() {
            let ox = MARGIN + k * (PANEL_W + GAP);
            for y in 0..PANEL_H {
                for x in 0..PANEL_W {
                    let p = panel[y * PANEL_W + x];
                    let o = ((TOP + y) * W + ox + x) * 4;
                    data[o] = encoder.encode(p[0]);
                    data[o + 1] = encoder.encode(p[1]);
                    data[o + 2] = encoder.encode(p[2]);
                    data[o + 3] = 255;
                }
            }
        }

        for (k, role) in roles.iter().enumerate() {
            let ox = (MARGIN + k * (PANEL_W + GAP)) as f32;
            let title = match role {
                StickRole::Rotation => "LEFT STICK  ·  rotation, port 0",
                StickRole::Driving => "RIGHT STICK  ·  driving, port 1",
            };
            font.text(
                &mut pixmap,
                title,
                ox + 4.0,
                36.0,
                20.0,
                [235, 235, 240, 255],
            );
            let inp = input(*role, &drive, t);
            font.text(
                &mut pixmap,
                &state_text(t, engines[k].phase()),
                ox + 16.0,
                TOP as f32 + 32.0,
                17.0,
                [255, 255, 255, 220],
            );
            draw_dial(&mut pixmap, &font, *role, &inp, ox, TOP as f32);
            for i in [5, 6] {
                let [px, py] = PHOTO_PX[i];
                font.text(
                    &mut pixmap,
                    &i.to_string(),
                    ox + px - CROP_X as f32 - 7.0,
                    (TOP + PAD_Y) as f32 + py - 22.0,
                    24.0,
                    [150, 138, 80, 255],
                );
            }
        }
        let scene = SCENES.iter().rev().find(|s| t >= s.from).unwrap();
        font.text(
            &mut pixmap,
            scene.caption,
            MARGIN as f32 + 4.0,
            (H - 17) as f32,
            18.0,
            [220, 220, 228, 255],
        );
        let clock = format!("{t:5.2} s  ·  engine {hz:.0} Hz");
        font.text(
            &mut pixmap,
            &clock,
            (W - 230) as f32,
            (H - 17) as f32,
            16.0,
            [160, 160, 170, 255],
        );
        let progress = Rect::from_xywh(0.0, (H - 3) as f32, (W as f64 * t / END_S) as f32, 3.0);
        if let Some(r) = progress {
            pixmap.fill_rect(r, &paint([255, 255, 255, 70]), Transform::identity(), None);
        }

        if let Some(&(_, label)) = SHEET.iter().find(|(st, _)| (*st * FPS).round() as u64 == n) {
            sheet_frames.push((pixmap.clone(), label));
        }
        pipe.write_all(pixmap.data())?;
    }
    drop(pipe);
    if !ffmpeg.wait()?.success() {
        return Err("ffmpeg failed".into());
    }

    let (cols, scale) = (4, 0.5f32);
    let (tw, th) = ((W as f32 * scale) as u32, (H as f32 * scale) as u32);
    let label_h = 30;
    let rows = sheet_frames.len().div_ceil(cols) as u32;
    let mut sheet = Pixmap::new(tw * cols as u32, (th + label_h) * rows).unwrap();
    sheet.fill(tiny_skia::Color::from_rgba8(12, 12, 14, 255));
    for (i, (frame, label)) in sheet_frames.iter().enumerate() {
        let (cx, cy) = ((i % cols) as u32 * tw, (i / cols) as u32 * (th + label_h));
        sheet.draw_pixmap(
            0,
            0,
            frame.as_ref(),
            &PixmapPaint {
                quality: FilterQuality::Bicubic,
                ..PixmapPaint::default()
            },
            Transform::from_row(scale, 0.0, 0.0, scale, cx as f32, (cy + label_h) as f32),
            None,
        );
        font.text(
            &mut sheet,
            label,
            cx as f32 + 10.0,
            cy as f32 + 22.0,
            17.0,
            [240, 240, 245, 255],
        );
    }
    let sheet_path = out.join("stick-leds-contact-sheet.png");
    sheet.save_png(&sheet_path)?;
    println!("{}\n{}", mp4.display(), sheet_path.display());
    Ok(())
}

struct Change {
    file: &'static str,
    caption: &'static str,
    before: DriveState,
    link: Link,
    link_after: Link,
    role: StickRole,
    push: [f32; 2],
    twist: f32,
    lasts: f64,
}

const CHANGES: [Change; 7] = [
    Change {
        file: "enable",
        caption: "Enabled into HUMAN",
        before: DriveState::Parked,
        link: Link::Live,
        link_after: Link::Live,
        role: StickRole::Driving,
        push: [0.0, 0.0],
        twist: 0.0,
        lasts: 0.48,
    },
    Change {
        file: "takeover-fsd",
        caption: "Takeover from FSD, stick pushed forward and right",
        before: DriveState::Fsd,
        link: Link::Live,
        link_after: Link::Live,
        role: StickRole::Driving,
        push: [0.55, 0.55],
        twist: 0.0,
        lasts: 0.48,
    },
    Change {
        file: "auto-to-teleop",
        caption: "AUTO straight to HUMAN",
        before: DriveState::Auto,
        link: Link::Live,
        link_after: Link::Live,
        role: StickRole::Driving,
        push: [0.0, 0.0],
        twist: 0.0,
        lasts: 0.48,
    },
    Change {
        file: "hold-to-human",
        caption: "HOLD (between AUTO and teleop) to HUMAN",
        before: DriveState::Hold,
        link: Link::Live,
        link_after: Link::Live,
        role: StickRole::Driving,
        push: [0.0, 0.0],
        twist: 0.0,
        lasts: 0.48,
    },
    Change {
        file: "takeover-twist",
        caption: "Takeover from FSD on the rotation stick, twisted left",
        before: DriveState::Fsd,
        link: Link::Live,
        link_after: Link::Live,
        role: StickRole::Rotation,
        push: [0.0, 0.0],
        twist: -0.6,
        lasts: 0.48,
    },
    Change {
        file: "link-restored",
        caption: "Link restored while enabled in HUMAN: the connect sequence",
        before: DriveState::Human,
        link: Link::NoLink,
        link_after: Link::Live,
        role: StickRole::Driving,
        push: [0.0, 0.0],
        twist: 0.0,
        lasts: 1.8,
    },
    Change {
        file: "link-lost-enabled",
        caption: "Link lost while enabled in HUMAN: the spinner at 30 Hz",
        before: DriveState::Human,
        link: Link::Live,
        link_after: Link::NoLink,
        role: StickRole::Driving,
        push: [0.0, 0.0],
        twist: 0.0,
        lasts: 1.8,
    },
];

const CHANGE_AT: f64 = 4.0;
const LEAD_S: f64 = 0.4;
const TAIL_S: f64 = 0.6;
const GIF_FPS: f64 = 30.0;
const GIF_SCALE: f32 = 0.5;
const STRIP_AGES: [f64; 9] = [-0.1, 0.0, 0.067, 0.133, 0.2, 0.3, 0.4, 0.5, 0.6];
const STRIP_SCALE: f32 = 0.27;

fn change_input(c: &Change, t: f64) -> StickInput {
    let after = t >= CHANGE_AT;
    let mut controls = StickControls::default();
    if after {
        controls.axes[0] = c.push[0];
        controls.axes[1] = -c.push[1];
        controls.axes[2] = c.twist;
    }
    StickInput {
        now_s: t,
        link: if after { c.link_after } else { c.link },
        drive: Some(if after { DriveState::Human } else { c.before }),
        is_red: Some(false),
        motion: Some(RobotMotion {
            vx: 2.0,
            vy: 0.8,
            heading: 0.4,
            omega: 1.2,
        }),
        controls,
    }
}

/// The engine and the backend the app runs, ticked every 4 ms.
struct Stick {
    engine: StickLedEngine,
    backend: LedSetFrames,
}

impl Stick {
    fn new(role: StickRole) -> Self {
        Self {
            engine: StickLedEngine::new(role),
            backend: LedSetFrames::default(),
        }
    }

    /// The frame that goes out on this tick, if one does.
    fn tick(&mut self, input: &StickInput) -> Option<StickLeds> {
        let animated = self.engine.tick(input);
        let still = self.engine.still();
        let settling = self.engine.settling();
        let enabled = input.drive.is_some_and(DriveState::is_enabled)
            && self.engine.phase() != StickPhase::Waiting;
        let reports = self.backend.tick(&LedScene {
            now_s: input.now_s,
            enabled,
            drive: input.drive,
            animated: &animated,
            still: &still,
            settling,
        });
        (!reports.is_empty()).then(|| match Pacing::of(enabled, input.drive, settling) {
            Pacing::Animate { .. } => animated,
            Pacing::Settling { .. } | Pacing::Still => still,
        })
    }
}

const TICK_S: f64 = 0.004;

fn stick_frames(c: &Change, times: &[f64]) -> Vec<StickLeds> {
    let mut stick = Stick::new(c.role);
    let mut shown: StickLeds = [Default::default(); LED_COUNT];
    let mut out = Vec::new();
    let mut tick = 0u64;
    for &want in times {
        while tick as f64 * TICK_S <= want + 1e-9 {
            if let Some(sent) = stick.tick(&change_input(c, tick as f64 * TICK_S)) {
                shown = sent;
            }
            tick += 1;
        }
        out.push(shown);
    }
    out
}

fn print_sends(script: &str) -> Result<(), Box<dyn std::error::Error>> {
    let mut keys = Vec::new();
    let mut end = 0.0;
    for line in script.lines().filter(|l| !l.trim().is_empty()) {
        let words: Vec<&str> = line.split_whitespace().collect();
        let at: f64 = words[0].parse()?;
        match words[1..] {
            ["end"] => end = at,
            [link @ ("up" | "down"), state] => {
                let link = if link == "up" {
                    Link::Live
                } else {
                    Link::NoLink
                };
                let drive = DriveState::ALL
                    .into_iter()
                    .find(|d| format!("{d:?}") == state);
                if drive.is_none() && state != "None" {
                    return Err(format!("unknown drive state {state}").into());
                }
                keys.push((at, link, drive));
            }
            _ => return Err(format!("bad line: {line}").into()),
        }
    }
    let mut stick = Stick::new(StickRole::Driving);
    for tick in 0..(end / TICK_S).round() as u64 {
        let now_s = tick as f64 * TICK_S;
        let &(_, link, drive) = keys
            .iter()
            .rev()
            .find(|k| now_s >= k.0 - 1e-9)
            .ok_or("the script starts at 0")?;
        let sent = stick.tick(&StickInput {
            now_s,
            link,
            drive,
            is_red: Some(false),
            motion: None,
            controls: StickControls::default(),
        });
        if let Some(leds) = sent {
            let levels = leds.map(|c| device_rgb(c).map(|l| l.to_string()).join(" "));
            println!("{now_s:.3} {}", levels.join(" "));
        }
    }
    Ok(())
}

fn panel_pixmap(base: &[[f32; 3]], glow: &Glow, encoder: &Encoder, leds: &StickLeds) -> Pixmap {
    let mut panel = vec![[0.0f32; 3]; PANEL_W * PANEL_H];
    render_panel(base, glow, leds, &mut panel);
    let mut pixmap = Pixmap::new(PANEL_W as u32, PANEL_H as u32).unwrap();
    for (o, p) in pixmap.data_mut().chunks_exact_mut(4).zip(&panel) {
        o.copy_from_slice(&[
            encoder.encode(p[0]),
            encoder.encode(p[1]),
            encoder.encode(p[2]),
            255,
        ]);
    }
    pixmap
}

fn scaled(src: &Pixmap, scale: f32, x: f32, y: f32, onto: &mut Pixmap) {
    onto.draw_pixmap(
        0,
        0,
        src.as_ref(),
        &PixmapPaint {
            quality: FilterQuality::Bicubic,
            ..PixmapPaint::default()
        },
        Transform::from_row(scale, 0.0, 0.0, scale, x, y),
        None,
    );
}

fn render_transitions(
    out: &std::path::Path,
    base: &[[f32; 3]],
    glow: &Glow,
    encoder: &Encoder,
    font: &Font,
) -> Result<(), Box<dyn std::error::Error>> {
    let (gw, gh) = (
        (PANEL_W as f32 * GIF_SCALE) as u32,
        (PANEL_H as f32 * GIF_SCALE) as u32 + 40,
    );
    for c in &CHANGES {
        let span = LEAD_S + c.lasts + TAIL_S;
        let n = (span * GIF_FPS).round() as usize;
        let times: Vec<f64> = (0..n)
            .map(|i| CHANGE_AT - LEAD_S + i as f64 / GIF_FPS)
            .collect();
        let frames = stick_frames(c, &times);

        let gif = out.join(format!("{}.gif", c.file));
        let mut ffmpeg = Command::new("ffmpeg")
            .args([
                "-y",
                "-loglevel",
                "error",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgba",
                "-s",
            ])
            .arg(format!("{gw}x{gh}"))
            .args(["-r", &format!("{GIF_FPS}"), "-i", "-", "-vf"])
            .arg("split[a][b];[a]palettegen=stats_mode=full[p];[b][p]paletteuse=dither=sierra2_4a")
            .args(["-loop", "0"])
            .arg(&gif)
            .stdin(Stdio::piped())
            .spawn()?;
        let mut pipe = ffmpeg.stdin.take().unwrap();
        for (t, leds) in times.iter().zip(&frames) {
            let mut frame = Pixmap::new(gw, gh).unwrap();
            frame.fill(tiny_skia::Color::from_rgba8(12, 12, 14, 255));
            let panel = panel_pixmap(base, glow, encoder, leds);
            scaled(&panel, GIF_SCALE, 0.0, 40.0, &mut frame);
            font.text(&mut frame, c.caption, 8.0, 17.0, 12.0, [235, 235, 240, 255]);
            let age = t - CHANGE_AT;
            let label = if age < -1e-9 {
                format!("{:+.2} s, before", age)
            } else {
                format!("{:+.2} s after the change", age.abs())
            };
            font.text(&mut frame, &label, 8.0, 34.0, 12.0, [160, 160, 170, 255]);
            pipe.write_all(frame.data())?;
        }
        drop(pipe);
        if !ffmpeg.wait()?.success() {
            return Err("ffmpeg failed".into());
        }

        let ages: Vec<f64> = STRIP_AGES
            .iter()
            .copied()
            .chain(
                (c.lasts > 0.5)
                    .then_some([0.9, 1.2, 1.5, 1.8])
                    .into_iter()
                    .flatten(),
            )
            .collect();
        let strip_times: Vec<f64> = ages.iter().map(|a| CHANGE_AT + a).collect();
        let strip_frames = stick_frames(c, &strip_times);
        let (tw, th) = (
            (PANEL_W as f32 * STRIP_SCALE) as u32,
            (PANEL_H as f32 * STRIP_SCALE) as u32,
        );
        let top = 52;
        let mut strip = Pixmap::new(tw * ages.len() as u32, th + top).unwrap();
        strip.fill(tiny_skia::Color::from_rgba8(12, 12, 14, 255));
        font.text(&mut strip, c.caption, 8.0, 20.0, 15.0, [235, 235, 240, 255]);
        for (k, (age, leds)) in ages.iter().zip(&strip_frames).enumerate() {
            let x = (k as u32 * tw) as f32;
            let panel = panel_pixmap(base, glow, encoder, leds);
            scaled(&panel, STRIP_SCALE, x, top as f32, &mut strip);
            let label = if *age < 0.0 {
                "before".to_string()
            } else if *age == 0.0 {
                "change tick".to_string()
            } else {
                format!("+{:.0} ms", age * 1e3)
            };
            font.text(
                &mut strip,
                &label,
                x + 8.0,
                44.0,
                13.0,
                [170, 170, 180, 255],
            );
        }
        let png = out.join(format!("{}-strip.png", c.file));
        strip.save_png(&png)?;
        println!("{}\n{}", gif.display(), png.display());
    }
    Ok(())
}
