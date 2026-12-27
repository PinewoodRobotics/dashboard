//! The field from above with the blue wall at the top, and what the robot reports on it.

use std::collections::HashMap;
use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use dash_core::dash::wire::Alliance;
use dash_core::dash::{DriveState, PathShown, TrackedRobot};
use dash_core::field::frame::{FIELD_LENGTH_M, FIELD_WIDTH_M};
use gpui_kit::*;

use super::PANEL;
use crate::mock::MockData;
use crate::theme::{ACCENT, WHITE, alpha, hex};
use crate::widgets::dpx;

/// How much floor the picture shows past each side wall. `tools/field-top/bake.py` cuts it so.
const SIDE_M: f64 = 0.5;
pub const PX_PER_M: f64 = PANEL.width as f64 / (FIELD_WIDTH_M + 2.0 * SIDE_M);

const PATH_BLUE: Rgba = hex(0x1a73ff);
const PATH_GRAY: Rgba = hex(0xa3a7ad);
const PATH_CASING: Rgba = alpha(hex(0x000000), 0.55);
const BODY: Rgba = hex(0x15181d);
const RED: Rgba = hex(0xe0483f);
const BLUE: Rgba = hex(0x5b8df0);
const GRAY: Rgba = hex(0x9ba0a8);

const ROBOT_HALF_M: f32 = 0.44;
const OTHER_HALF_M: f32 = 0.45;
const CORNER_M: f32 = 0.1;
const BUMPER_PX: f32 = 6.0;
const PATH_PX: f32 = 9.0;
const PATH_FADE_PX: f32 = 100.0;

const HALO_PER_SIGMA: f64 = 1.5;
const HALO_M: (f64, f64) = (0.12, 1.0);
const SURE: f64 = 0.5;
const SETTLE_S: f64 = 0.08;
const SNAP_M: f64 = 1.5;
const RESTING_AFTER: Duration = Duration::from_millis(150);
/// Keeps a 120 Hz display at 60 frames a second.
const LEAST_FRAME: Duration = Duration::from_millis(12);
/// Smaller moves are not worth a frame.
const STEP_PX: f32 = 0.25;
const STEP_RAD: f32 = 0.005;

static PICTURE: LazyLock<Option<Arc<RenderImage>>> = LazyLock::new(|| {
    let bytes = include_bytes!("../../../assets/field/top.png");
    let mut picture = image::load_from_memory(bytes).ok()?.into_rgba8();
    for pixel in picture.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(picture)])))
});

pub fn prepare() {
    std::thread::spawn(|| PICTURE.is_some());
}

/// Field meters, blue origin, to design pixels in the panel. Looking down with the blue wall at
/// the top, x runs down the screen and y to the right.
pub fn on_panel(x_m: f64, y_m: f64) -> Point<f32> {
    let across = f64::from(PANEL.width) * 0.5 + (y_m - FIELD_WIDTH_M * 0.5) * PX_PER_M;
    let down = f64::from(PANEL.height) * 0.5 + (x_m - FIELD_LENGTH_M * 0.5) * PX_PER_M;
    point(across as f32, down as f32)
}

/// A field heading as a direction on the panel.
fn direction(heading: f32) -> Point<f32> {
    point(heading.sin(), heading.cos())
}

fn stepped(v: f32, step: f32) -> f32 {
    (v / step).round() * step
}

fn stepped_at(p: Point<f32>) -> Point<f32> {
    p.map(|v| stepped(v, STEP_PX))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Us {
    pub at: Point<f32>,
    pub heading: f32,
    pub live: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Other {
    pub at: Point<f32>,
    pub heading: Option<f32>,
    pub color: Rgba,
    pub halo: f32,
    pub sure: bool,
    pub opacity: f32,
}

/// Everything drawn on the field, in design pixels on the panel.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shown {
    pub us: Option<Us>,
    pub path: Vec<Point<f32>>,
    pub self_driving: bool,
    pub others: Vec<Other>,
}

/// Where each robot is drawn, following its track without the jumps of new sightings.
#[derive(Default)]
struct Placed {
    at: HashMap<u8, [f64; 2]>,
    stepped: Option<Instant>,
}

impl Placed {
    fn step(&mut self, robots: &[TrackedRobot]) {
        let now = Instant::now();
        let dt = self.stepped.replace(now).map_or(1.0, |t| (now - t).as_secs_f64());
        let k = 1.0 - (-dt / SETTLE_S).exp();
        self.at = robots
            .iter()
            .map(|r| {
                let to = r.position_m;
                let from = self.at.get(&r.id).copied().unwrap_or(to);
                let far = (to[0] - from[0]).hypot(to[1] - from[1]) > SNAP_M;
                let at = if far {
                    to
                } else {
                    [from[0] + (to[0] - from[0]) * k, from[1] + (to[1] - from[1]) * k]
                };
                (r.id, at)
            })
            .collect();
    }
}

fn other(r: &TrackedRobot, at: [f64; 2], fade: f32) -> Other {
    let seen = 0.4 + 0.6 * r.confidence.unwrap_or(0.5).clamp(0.0, 1.0);
    let dim = if r.coasting { 0.6 } else { 1.0 };
    let halo = (HALO_PER_SIGMA * r.sigma_m.max(0.0)).clamp(HALO_M.0, HALO_M.1);
    Other {
        at: stepped_at(on_panel(at[0], at[1])),
        heading: r.heading_rad.map(|h| stepped(h as f32, STEP_RAD)),
        color: match r.alliance {
            Alliance::Red => RED,
            Alliance::Blue => BLUE,
            _ => GRAY,
        },
        halo: stepped((halo * PX_PER_M) as f32, 1.0),
        sure: r.confidence.is_some_and(|c| c >= SURE),
        opacity: stepped((seen * dim) as f32 * fade, 0.02),
    }
}

impl Shown {
    fn of(d: &MockData, placed: &mut Placed) -> Self {
        let robots = d.dash.robots();
        placed.step(&robots.robots);
        let view = d.dash.robot();
        let others = robots.robots.iter();
        Self {
            us: view.pose.map(|p| Us {
                at: stepped_at(on_panel(p.x, p.y)),
                heading: stepped(p.heading as f32, STEP_RAD),
                live: view.pose_is_live,
            }),
            path: match d.dash.path_shown() {
                PathShown::Rolling(points) => points
                    .iter()
                    .map(|[x, y]| stepped_at(on_panel(f64::from(*x), f64::from(*y))))
                    .collect(),
                _ => Vec::new(),
            },
            self_driving: matches!(view.state, Some(DriveState::Fsd | DriveState::Auto)),
            others: others.map(|r| other(r, placed.at[&r.id], robots.opacity)).collect(),
        }
    }
}

pub struct FieldView {
    data: Entity<MockData>,
    placed: Placed,
    pub shown: Shown,
    visible: bool,
    moved: Option<Instant>,
}

impl FieldView {
    pub fn new(data: Entity<MockData>, cx: &mut Context<Self>) -> Self {
        cx.observe(&data, |this, _, cx| this.follow(cx)).detach();
        let mut placed = Placed::default();
        let shown = Shown::of(data.read(cx), &mut placed);
        Self { data, placed, shown, visible: true, moved: None }
    }

    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.visible = visible;
        self.follow(cx);
    }

    fn follow(&mut self, cx: &mut Context<Self>) {
        if !self.visible {
            return;
        }
        let shown = Shown::of(self.data.read(cx), &mut self.placed);
        if shown != self.shown {
            self.shown = shown;
            self.moved = Some(Instant::now());
            cx.notify();
        }
    }

    /// Robot values come at 50 Hz. While something moves, every frame of the display shows where
    /// it is by then.
    fn follow_frames(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.visible || self.moved.is_none_or(|at| at.elapsed() > RESTING_AFTER) {
            return;
        }
        cx.on_next_frame(window, |this, window, cx| {
            if this.moved.is_some_and(|at| at.elapsed() >= LEAST_FRAME) {
                this.data.update(cx, |d, _| {
                    let now = d.now_us();
                    d.dash.step(now);
                });
                let before = this.moved;
                this.follow(cx);
                if this.moved != before {
                    return;
                }
            }
            this.follow_frames(window, cx);
        });
    }
}

impl Render for FieldView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow_frames(window, cx);
        let shown = self.shown.clone();
        canvas(|_, _, _| {}, move |panel, _, window, _| paint(&shown, panel, window)).size_full()
    }
}

/// Puts design pixels of the panel on the window.
#[derive(Clone, Copy)]
struct Pen {
    origin: Point<Pixels>,
    scale: Pixels,
}

impl Pen {
    fn at(&self, p: Point<f32>) -> Point<Pixels> {
        self.origin + point(self.scale * p.x, self.scale * p.y)
    }

    fn fill(&self, outline: &[Point<f32>], color: Rgba, window: &mut Window) {
        let mut path = PathBuilder::fill();
        path.add_polygon(&outline.iter().map(|p| self.at(*p)).collect::<Vec<_>>(), true);
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    }

    /// A smooth line through every point.
    fn stroke(&self, line: &[Point<f32>], color: Background, width: f32, window: &mut Window) {
        let mut path = PathBuilder::stroke(self.scale * width);
        path.move_to(self.at(line[0]));
        let last = line.len() - 1;
        for i in 0..last {
            let toward = |at: Point<f32>, a: Point<f32>, b: Point<f32>, k: f32| {
                self.at(point(at.x + (b.x - a.x) * k, at.y + (b.y - a.y) * k))
            };
            let (from, to) = (line[i], line[i + 1]);
            let leaving = toward(from, line[i.saturating_sub(1)], to, 1.0 / 6.0);
            let arriving = toward(to, from, line[(i + 2).min(last)], -1.0 / 6.0);
            path.cubic_bezier_to(self.at(to), leaving, arriving);
        }
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    }
}

/// A square with rounded corners, turned to a field heading.
fn square(at: Point<f32>, half: f32, corner: f32, heading: f32) -> Vec<Point<f32>> {
    const AROUND: usize = 6;
    let (ahead, inner) = (direction(heading), half - corner);
    let turned = |x: f32, y: f32| point(at.x + ahead.x * x + ahead.y * y, at.y + ahead.y * x - ahead.x * y);
    let corners = [(inner, inner), (-inner, inner), (-inner, -inner), (inner, -inner)];
    let mut outline = Vec::with_capacity(4 * (AROUND + 1));
    for (i, (x, y)) in corners.into_iter().enumerate() {
        for step in 0..=AROUND {
            let a = FRAC_PI_2 * (i as f32 + step as f32 / AROUND as f32);
            outline.push(turned(x + corner * a.cos(), y + corner * a.sin()));
        }
    }
    outline
}

fn wedge(at: Point<f32>, half: f32, heading: f32) -> [Point<f32>; 3] {
    let tip = |turn: f32, reach: f32| {
        let d = direction(heading + turn);
        point(at.x + d.x * half * reach, at.y + d.y * half * reach)
    };
    let back = PI - FRAC_PI_4;
    [tip(0.0, 0.62), tip(back, 0.5), tip(-back, 0.5)]
}

/// Where the path starts to fade out: its solid points and its fading ones, which share one.
fn split_path(path: &[Point<f32>]) -> (Vec<Point<f32>>, Vec<Point<f32>>) {
    let length = |a: Point<f32>, b: Point<f32>| (b.x - a.x).hypot(b.y - a.y);
    let total: f32 = path.windows(2).map(|w| length(w[0], w[1])).sum();
    let solid = total - PATH_FADE_PX.min(total * 0.35);
    let mut gone = 0.0;
    for (i, w) in path.windows(2).enumerate() {
        let step = length(w[0], w[1]);
        if gone + step >= solid && step > 0.0 {
            let t = (solid - gone) / step;
            let cut = point(w[0].x + (w[1].x - w[0].x) * t, w[0].y + (w[1].y - w[0].y) * t);
            let mut near = path[..=i].to_vec();
            near.push(cut);
            let mut far = vec![cut];
            far.extend_from_slice(&path[i + 1..]);
            return (near, far);
        }
        gone += step;
    }
    (path.to_vec(), Vec::new())
}

fn paint_path(path: &[Point<f32>], color: Rgba, width: f32, pen: Pen, window: &mut Window) {
    let (near, far) = split_path(path);
    pen.stroke(&near, color.into(), width, window);
    let (Some(a), Some(b)) = (far.first(), far.last()) else {
        return;
    };
    let angle = (b.x - a.x).atan2(a.y - b.y).to_degrees().rem_euclid(360.0);
    let fade = linear_gradient(
        angle,
        linear_color_stop(color, 0.0),
        linear_color_stop(alpha(color, 0.0), 1.0),
    );
    pen.stroke(&far, fade, width, window);
}

fn paint_other(o: &Other, pen: Pen, window: &mut Window) {
    let half = OTHER_HALF_M * PX_PER_M as f32;
    let around = |reach: f32| {
        Bounds::centered_at(pen.at(o.at), size(pen.scale * (2.0 * reach), pen.scale * (2.0 * reach)))
    };
    let halo = BoxShadow {
        color: alpha(o.color, 0.42 * o.opacity).into(),
        offset: point(px(0.), px(0.)),
        blur_radius: pen.scale * o.halo,
        spread_radius: pen.scale * (o.halo * 0.5),
        inset: false,
    };
    window.paint_drop_shadows(around(half), Corners::all(pen.scale * half), &[halo]);
    let body = alpha(BODY, o.opacity * if o.sure { 0.8 } else { 0.25 });
    let rim = alpha(o.color, o.opacity * 0.9);
    match o.heading {
        None => window.paint_quad(quad(
            around(half),
            pen.scale * half,
            body,
            pen.scale * if o.sure { BUMPER_PX } else { 3.0 },
            rim,
            BorderStyle::Solid,
        )),
        Some(heading) => {
            let corner = CORNER_M * PX_PER_M as f32;
            pen.fill(&square(o.at, half, corner, heading), rim, window);
            pen.fill(&square(o.at, half - BUMPER_PX, corner - 2.0, heading), body, window);
            pen.fill(&wedge(o.at, half, heading), rim, window);
        }
    }
}

fn paint_us(us: &Us, pen: Pen, window: &mut Window) {
    let half = ROBOT_HALF_M * PX_PER_M as f32;
    let corner = CORNER_M * PX_PER_M as f32;
    let (bumper, front) = if us.live {
        (ACCENT, WHITE)
    } else {
        (alpha(GRAY, 0.55), alpha(GRAY, 0.55))
    };
    let inner = square(us.at, half - BUMPER_PX, corner - 2.0, us.heading);
    pen.fill(&square(us.at, half, corner, us.heading), bumper, window);
    pen.fill(&inner, BODY, window);
    pen.fill(&wedge(us.at, half, us.heading), front, window);
}

fn paint(shown: &Shown, panel: Bounds<Pixels>, window: &mut Window) {
    let pen = Pen { origin: panel.origin, scale: dpx(window, 1.0) };
    window.with_content_mask(Some(ContentMask { bounds: panel }), |window| {
        if let Some(picture) = &*PICTURE {
            let _ = window.paint_image(panel, panel, Corners::default(), picture.clone(), 0, false);
        }
        if shown.path.len() >= 2 {
            let color = if shown.self_driving { PATH_BLUE } else { PATH_GRAY };
            paint_path(&shown.path, PATH_CASING, PATH_PX + 5.0, pen, window);
            paint_path(&shown.path, color, PATH_PX, pen, window);
        }
        for o in &shown.others {
            paint_other(o, pen, window);
        }
        if let Some(us) = &shown.us {
            paint_us(us, pen, window);
        }
    });
}

#[cfg(test)]
mod tests {
    use dash_core::dash::Sample;
    use dash_core::dash::wire::{DashMotion, DashRobot};

    use super::*;
    use crate::mock::Scenario;

    fn close(a: Point<f32>, x: f32, y: f32) {
        assert!((a.x - x).abs() < 0.3 && (a.y - y).abs() < 0.3, "{a:?}, not {x}, {y}");
    }

    #[std::prelude::v1::test]
    fn blue_is_at_the_top_and_the_field_is_not_mirrored() {
        let (left, top) = (on_panel(0.0, 0.0).x, on_panel(0.0, 0.0).y);
        close(on_panel(0.0, 0.0), 35.3, 35.4);
        close(on_panel(16.541, 8.069), 604.7, 1202.6);
        assert!(on_panel(1.0, 0.0).y > top, "away from the blue wall is down");
        assert!(on_panel(0.0, 1.0).x > left, "a blue driver's left is the right of the screen");
    }

    /// Turning left is counterclockwise from above, and stays so on the screen.
    #[std::prelude::v1::test]
    fn headings_turn_the_right_way() {
        let near = |d: Point<f32>, x: f32, y: f32| assert!((d.x - x).hypot(d.y - y) < 1e-6);
        near(direction(0.0), 0.0, 1.0);
        near(direction(FRAC_PI_2), 1.0, 0.0);
        near(direction(PI), 0.0, -1.0);
        let us = on_panel(3.0, 4.0);
        let ahead = on_panel(3.0 + 0.6, 4.0 + 0.8);
        let d = direction(0.8f32.atan2(0.6));
        near(d, (ahead.x - us.x) / PX_PER_M as f32, (ahead.y - us.y) / PX_PER_M as f32);
    }

    #[std::prelude::v1::test]
    fn our_robot_is_where_it_says_and_ghosted_once_that_is_old() {
        let mut d = MockData::new(Scenario::Teleop);
        d.put(Sample::Motion(DashMotion { x: 2.0, y: 6.0, heading: 1.0, localized: true, ..Default::default() }));
        let us = |d: &MockData| Shown::of(d, &mut Placed::default()).us.unwrap();
        close(us(&d).at, on_panel(2.0, 6.0).x, on_panel(2.0, 6.0).y);
        assert!(us(&d).live && (us(&d).heading - 1.0).abs() < STEP_RAD);
        d.dash.set_connected(false);
        assert!(!us(&d).live);
        assert!(Shown::of(&d, &mut Placed::default()).path.is_empty());
        assert_eq!(Shown::of(&MockData::new(Scenario::NoData), &mut Placed::default()), Shown::default());
    }

    #[std::prelude::v1::test]
    fn a_vaguer_robot_gets_a_wider_halo() {
        let mut d = MockData::new(Scenario::Teleop);
        let at = |id, sigma_5cm, conf_pct| DashRobot {
            id,
            alliance: Alliance::Red,
            x_cm: 500,
            y_cm: 300,
            vx_dmps: 0,
            vy_dmps: 0,
            heading_2deg: -128,
            sigma_5cm,
            conf_pct,
            age_ds: 0,
        };
        d.put(Sample::Robots(vec![at(1, 2, 90), at(2, 10, 20)]));
        let others = Shown::of(&d, &mut Placed::default()).others;
        assert!(others[1].halo > 3.0 * others[0].halo);
        assert!(others[0].sure && !others[1].sure && others[1].opacity < others[0].opacity);
    }
}
