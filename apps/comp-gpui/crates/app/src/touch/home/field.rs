//! The field from above with our own wall at the bottom, and what the robot reports on it.

use std::collections::HashMap;
use std::f32::consts::{FRAC_PI_4, PI, SQRT_2};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use dash_core::dash::wire::Alliance as Bumper;
use dash_core::dash::{DriveState, PathShown, TrackedRobot};
use dash_core::field::frame::{FIELD_LENGTH_M, FIELD_WIDTH_M};
use dash_core::playback::Alliance;
use gpui_kit::*;

use super::fuel::{self, FuelMap};
use super::picture::{self, FieldPicture};
use super::PANEL;
use crate::anim;
use crate::mock::MockData;
use crate::theme::{ACCENT, WHITE, alpha, hex};
use crate::widgets::dpx;

/// How much floor the pictures show past each side wall. `tools/field-top/bake.py` cuts them so.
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

/// Field meters, blue origin, to design pixels in the panel. With the red wall at the bottom, x
/// runs down the screen and y to the right. With the blue one there, both run the other way.
pub fn on_panel(bottom: Alliance, x_m: f64, y_m: f64) -> Point<f32> {
    let px_per_m = if bottom.is_red() { PX_PER_M } else { -PX_PER_M };
    let across = f64::from(PANEL.width) * 0.5 + (y_m - FIELD_WIDTH_M * 0.5) * px_per_m;
    let down = f64::from(PANEL.height) * 0.5 + (x_m - FIELD_LENGTH_M * 0.5) * px_per_m;
    point(across as f32, down as f32)
}

/// A field heading as one on the panel, where 0 faces down.
fn heading_on_panel(bottom: Alliance, heading: f64) -> f32 {
    let turned = if bottom.is_red() { heading } else { heading + std::f64::consts::PI };
    stepped(turned as f32, STEP_RAD)
}

/// A heading on the panel as a direction.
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
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub bottom: Alliance,
    pub us: Option<Us>,
    pub path: Vec<Point<f32>>,
    pub self_driving: bool,
    pub others: Vec<Other>,
    pub fuel: Option<Arc<RenderImage>>,
}

/// Where each robot is drawn, following its track without the jumps of new sightings, and the
/// balls between two maps of them.
#[derive(Default)]
struct Eased {
    at: HashMap<u8, [f64; 2]>,
    stepped: Option<Instant>,
    fuel: FuelMap,
}

impl Eased {
    fn step(&mut self, robots: &[TrackedRobot]) {
        let now = anim::now();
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

fn other(r: &TrackedRobot, bottom: Alliance, at: [f64; 2], fade: f32) -> Other {
    let seen = 0.4 + 0.6 * r.confidence.unwrap_or(0.5).clamp(0.0, 1.0);
    let dim = if r.coasting { 0.6 } else { 1.0 };
    let halo = (HALO_PER_SIGMA * r.sigma_m.max(0.0)).clamp(HALO_M.0, HALO_M.1);
    Other {
        at: stepped_at(on_panel(bottom, at[0], at[1])),
        heading: r.heading_rad.map(|h| heading_on_panel(bottom, h)),
        color: match r.alliance {
            Bumper::Red => RED,
            Bumper::Blue => BLUE,
            _ => GRAY,
        },
        halo: stepped((halo * PX_PER_M) as f32, 1.0),
        sure: r.confidence.is_some_and(|c| c >= SURE),
        opacity: stepped((seen * dim) as f32 * fade, 0.02),
    }
}

impl Shown {
    fn path_color(&self) -> Rgba {
        if self.self_driving { PATH_BLUE } else { PATH_GRAY }
    }

    fn of(d: &MockData, bottom: Alliance, eased: &mut Eased) -> Self {
        let robots = d.dash.robots();
        eased.step(&robots.robots);
        let view = d.dash.robot();
        let others = robots.robots.iter();
        Self {
            bottom,
            us: view.pose.map(|p| Us {
                at: stepped_at(on_panel(bottom, p.x, p.y)),
                heading: heading_on_panel(bottom, p.heading),
                live: view.pose_is_live,
            }),
            path: match d.dash.path_shown() {
                PathShown::Rolling(points) => points
                    .iter()
                    .map(|[x, y]| stepped_at(on_panel(bottom, f64::from(*x), f64::from(*y))))
                    .collect(),
                _ => Vec::new(),
            },
            self_driving: matches!(view.state, Some(DriveState::Fsd | DriveState::Auto)),
            others: others.map(|r| other(r, bottom, eased.at[&r.id], robots.opacity)).collect(),
            fuel: eased.fuel.step(d.dash.fuel(), bottom),
        }
    }
}

pub struct FieldView {
    data: Entity<MockData>,
    eased: Eased,
    pub shown: Shown,
    live: bool,
    visible: bool,
    moved: Option<Instant>,
    frame_asked: bool,
    /// The alliance the robot last reported. What is drawn follows once its picture is ready.
    ours: Alliance,
    bottom: Alliance,
    /// The picture with `bottom` at the bottom.
    pub picture: Option<FieldPicture>,
    painted: Option<FieldPicture>,
    painted_fuel: Option<Arc<RenderImage>>,
    loading: Option<Task<()>>,
}

fn reported_alliance(d: &MockData) -> Option<Alliance> {
    d.dash.robot().is_red.map(Alliance::from_red)
}

impl FieldView {
    pub fn new(data: Entity<MockData>, cx: &mut Context<Self>) -> Self {
        cx.observe(&data, |this, _, cx| {
            if !this.moving() {
                this.follow(cx);
            }
        })
        .detach();
        let mut eased = Eased::default();
        let d = data.read(cx);
        let ours = reported_alliance(d).unwrap_or(Alliance::Red);
        picture::prepare(ours);
        let shown = Shown::of(d, ours, &mut eased);
        let live = d.dash.is_live();
        Self {
            data,
            eased,
            shown,
            live,
            visible: true,
            moved: None,
            frame_asked: false,
            ours,
            bottom: ours,
            picture: None,
            painted: None,
            painted_fuel: None,
            loading: None,
        }
    }

    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        self.visible = visible;
        if visible {
            self.eased.fuel = FuelMap::default();
            self.follow(cx);
        }
    }

    /// Has our wall at the bottom, at once if no picture was drawn yet.
    fn turn(&mut self, cx: &mut Context<Self>) {
        self.ours = reported_alliance(self.data.read(cx)).unwrap_or(self.ours);
        if self.ours == self.bottom {
            return;
        }
        if let Some(picture) = &self.picture {
            let size = picture::size_of(picture);
            self.load(self.ours, size, cx);
        } else {
            picture::prepare(self.ours);
            self.bottom = self.ours;
        }
    }

    fn load(&mut self, bottom: Alliance, size: (u32, u32), cx: &mut Context<Self>) {
        if self.loading.is_some() {
            return;
        }
        let loaded = cx.background_spawn(async move { picture::load(bottom, size) });
        self.loading = Some(cx.spawn(async move |this, cx| {
            let loaded = loaded.await;
            let _ = this.update(cx, |this, cx| {
                this.loading = None;
                if bottom == this.ours && loaded.is_some() {
                    this.bottom = bottom;
                    this.picture = loaded;
                    if this.visible {
                        cx.notify();
                    }
                }
                this.follow(cx);
            });
        }));
    }

    fn paint_picture(&mut self, panel: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let scale = window.scale_factor();
        let pixel = |v: Pixels| (f32::from(v) * scale - 0.5).ceil();
        let width = (pixel(panel.right()) - pixel(panel.left())) as u32;
        let size = picture::size_for(width, (pixel(panel.bottom()) - pixel(panel.top())) as u32);
        if self.picture.is_none() {
            self.picture = picture::first(self.bottom, size);
        }
        let Some(picture) = self.picture.clone() else { return };
        if picture::size_of(&picture) != size {
            self.load(self.bottom, size, cx);
        }
        let _ = window.paint_image(panel, panel, Corners::default(), picture.field.clone(), 0, false);
        if let Some(old) = self.painted.replace(picture.clone()).filter(|old| old.field.id != picture.field.id) {
            for image in old.tall.into_iter().map(|piece| piece.image).chain([old.field]) {
                let _ = window.drop_image(image);
            }
        }
    }

    fn paint_fuel(&mut self, fuel: Option<Arc<RenderImage>>, pen: Pen, panel: Bounds<Pixels>, window: &mut Window) {
        if let Some(picture) = &fuel {
            let tall = self.painted.iter().flat_map(|picture| &picture.tall);
            let carpet = ContentMask { bounds: pen.within(fuel::carpet(self.bottom)) };
            let area = pen.within(fuel::area(self.bottom));
            window.with_content_mask(Some(carpet), |window| {
                let _ = window.paint_image(area, area, Corners::default(), picture.clone(), 0, false);
                for piece in tall {
                    let at = |p: Point<f32>| panel.origin + point(panel.size.width * p.x, panel.size.height * p.y);
                    let [area, image_area] = [piece.area, piece.image_area]
                        .map(|area| Bounds::from_corners(at(area.origin), at(area.bottom_right())));
                    let _ = window.paint_image(area, image_area, Corners::default(), piece.image.clone(), 0, false);
                }
            });
        }
        if self.painted_fuel != fuel
            && let Some(old) = std::mem::replace(&mut self.painted_fuel, fuel)
        {
            let _ = window.drop_image(old);
        }
    }

    fn follow(&mut self, cx: &mut Context<Self>) {
        self.turn(cx);
        if !self.visible {
            return;
        }
        let data = self.data.read(cx);
        let shown = Shown::of(data, self.bottom, &mut self.eased);
        let live = data.dash.is_live();
        // What a lost link fades has not yet moved when the link is lost.
        if std::mem::replace(&mut self.live, live) != live || shown != self.shown {
            self.shown = shown;
            self.moved = Some(anim::now());
            cx.notify();
        }
    }

    /// The display's frames move the field now, not the robot's values.
    pub fn moving(&self) -> bool {
        self.visible && self.frame_asked && self.restless()
    }

    fn restless(&self) -> bool {
        self.eased.fuel.easing() || self.moved.is_some_and(|at| anim::now() - at <= RESTING_AFTER)
    }

    /// Robot values come at 50 Hz. While something moves, every frame of the display shows where
    /// it is by then.
    fn follow_frames(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.frame_asked || !self.visible || !self.restless() {
            return;
        }
        self.frame_asked = true;
        cx.on_next_frame(window, |this, window, cx| {
            this.frame_asked = false;
            if this.moved.is_none_or(|at| anim::now() - at >= LEAST_FRAME) {
                this.data.update(cx, |d, _| {
                    let now = d.now_us();
                    d.dash.step(now);
                });
                this.follow(cx);
            }
            this.follow_frames(window, cx);
        });
    }
}

impl Render for FieldView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow_frames(window, cx);
        let (shown, view) = (self.shown.clone(), cx.entity());
        let paint = move |panel: Bounds<Pixels>, _, window: &mut Window, cx: &mut App| {
            let pen = Pen { origin: panel.origin, scale: dpx(window, 1.0) };
            view.update(cx, |view, cx| {
                debug_assert_eq!(view.bottom, shown.bottom);
                view.paint_picture(panel, window, cx);
                view.paint_fuel(shown.fuel.clone(), pen, panel, window);
            });
            paint(&shown, pen, panel, window, cx);
        };
        canvas(|_, _, _| {}, paint).size_full()
    }
}

/// Turns a sprite drawn facing down around `middle` to face `heading` around `center`.
fn turn(middle: Point<f32>, center: Point<f32>, heading: f32, scale: f32) -> TransformationMatrix {
    TransformationMatrix::unit()
        .translate(center.map(ScaledPixels::from))
        .rotate(radians(-heading))
        .scale(size(scale, scale))
        .translate(middle.map(|v| ScaledPixels::from(-v)))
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

    fn within(&self, area: Bounds<f32>) -> Bounds<Pixels> {
        Bounds::from_corners(self.at(area.origin), self.at(area.bottom_right()))
    }

    fn turned(&self, shape: &Shape, at: Point<f32>, heading: f32, color: Rgba, window: &mut Window, cx: &App) {
        let device = window.scale_factor();
        let side = 2.0 * shape.reach * f32::from(self.scale) * device;
        let pixels = side.ceil().max(1.0);
        let center = self.at(at).map(|v| f32::from(v) * device);
        let corner = center.map(|v| (v - pixels * 0.5).round());
        let turned = turn(corner.map(|v| v + pixels * 0.5), center, heading, side / pixels);
        let bounds = Bounds::new(corner, size(pixels, pixels)).map(|v| px(v / device));
        let _ = window.paint_svg(bounds, shape.name.clone(), Some(shape.svg.as_bytes()), turned, color.into(), cx);
    }

    /// A smooth line through every point.
    fn stroke(&self, line: &[Point<f32>], color: Background, width: f32, panel: Bounds<Pixels>, window: &mut Window) {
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
        let Ok(path) = path.build() else { return };
        // Paths whose draw orders have anything else between them each redraw the whole window
        // into another texture. A layer over all of the window takes an order of its own.
        let all = Bounds::new(Point::default(), window.viewport_size());
        window.paint_layer(all, |window| {
            window.with_content_mask(Some(ContentMask { bounds: panel }), |window| window.paint_path(path, color));
        });
    }
}

/// A shape in design pixels around its center, drawn facing down. Turning a sprite of it costs
/// far less than a path, which redraws the whole window into another texture.
struct Shape {
    name: SharedString,
    svg: String,
    reach: f32,
}

impl Shape {
    fn new(name: &'static str, reach: f32, inside: &str) -> Self {
        // 64 because the renderer divides by it and multiplies again: a number that is no power of
        // two can fall just short and lose a pixel, which moves and shrinks the sprite.
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" viewBox="{1} {1} {0} {0}">{inside}</svg>"#,
            2.0 * reach,
            -reach,
        );
        Self { name: name.into(), svg, reach }
    }

    fn square(name: &'static str, half: f32, corner: f32) -> Self {
        let inside = format!(r#"<rect x="{0}" y="{0}" width="{1}" height="{1}" rx="{corner}"/>"#, -half, 2.0 * half);
        Self::new(name, half * SQRT_2, &inside)
    }

    fn wedge(name: &'static str, half: f32) -> Self {
        let tip = |turn: f32, reach: f32| {
            let d = direction(turn);
            format!("{},{}", d.x * half * reach, d.y * half * reach)
        };
        let back = PI - FRAC_PI_4;
        let points = [tip(0.0, 0.62), tip(back, 0.5), tip(-back, 0.5)].join(" ");
        Self::new(name, half, &format!(r#"<polygon points="{points}"/>"#))
    }
}

struct RobotShapes {
    bumper: Shape,
    body: Shape,
    wedge: Shape,
}

impl RobotShapes {
    fn new(names: [&'static str; 3], half_m: f32) -> Self {
        let (half, corner) = (half_m * PX_PER_M as f32, CORNER_M * PX_PER_M as f32);
        Self {
            bumper: Shape::square(names[0], half, corner),
            body: Shape::square(names[1], half - BUMPER_PX, corner - 2.0),
            wedge: Shape::wedge(names[2], half),
        }
    }
}

static US: LazyLock<RobotShapes> =
    LazyLock::new(|| RobotShapes::new(["field/us-bumper", "field/us-body", "field/us-wedge"], ROBOT_HALF_M));
static OTHER: LazyLock<RobotShapes> =
    LazyLock::new(|| RobotShapes::new(["field/other-bumper", "field/other-body", "field/other-wedge"], OTHER_HALF_M));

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

fn paint_path(
    path: &[Point<f32>],
    color: Rgba,
    width: f32,
    pen: Pen,
    panel: Bounds<Pixels>,
    window: &mut Window,
) {
    let (near, far) = split_path(path);
    pen.stroke(&near, color.into(), width, panel, window);
    let (Some(a), Some(b)) = (far.first(), far.last()) else {
        return;
    };
    let angle = (b.x - a.x).atan2(a.y - b.y).to_degrees().rem_euclid(360.0);
    let fade = linear_gradient(
        angle,
        linear_color_stop(color, 0.0),
        linear_color_stop(alpha(color, 0.0), 1.0),
    );
    pen.stroke(&far, fade, width, panel, window);
}

fn paint_other(o: &Other, pen: Pen, window: &mut Window, cx: &App) {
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
            pen.turned(&OTHER.bumper, o.at, heading, rim, window, cx);
            pen.turned(&OTHER.body, o.at, heading, body, window, cx);
            pen.turned(&OTHER.wedge, o.at, heading, rim, window, cx);
        }
    }
}

fn paint_us(us: &Us, pen: Pen, window: &mut Window, cx: &App) {
    let (bumper, front) = if us.live {
        (ACCENT, WHITE)
    } else {
        (alpha(GRAY, 0.55), alpha(GRAY, 0.55))
    };
    pen.turned(&US.bumper, us.at, us.heading, bumper, window, cx);
    pen.turned(&US.body, us.at, us.heading, BODY, window, cx);
    pen.turned(&US.wedge, us.at, us.heading, front, window, cx);
}

fn paint(shown: &Shown, pen: Pen, panel: Bounds<Pixels>, window: &mut Window, cx: &App) {
    if shown.path.len() >= 2 {
        paint_path(&shown.path, PATH_CASING, PATH_PX + 5.0, pen, panel, window);
        paint_path(&shown.path, shown.path_color(), PATH_PX, pen, panel, window);
    }
    window.with_content_mask(Some(ContentMask { bounds: panel }), |window| {
        for o in &shown.others {
            paint_other(o, pen, window, cx);
        }
        if let Some(us) = &shown.us {
            paint_us(us, pen, window, cx);
        }
    });
}

/// Checks the colors beside both depots, whose places a mirrored picture would swap for carpet.
#[cfg(test)]
pub fn assert_picture(picture: &FieldPicture, bottom: Alliance) {
    let (width, height) = picture::size_of(picture);
    let pixels = picture.field.as_bytes(0).unwrap();
    let at = |x_m, y_m| {
        let p = on_panel(bottom, x_m, y_m);
        let col = (p.x / PANEL.width * width as f32) as usize;
        let row = (p.y / PANEL.height * height as f32) as usize;
        let bgra = &pixels[(row * width as usize + col) * 4..][..4];
        [bgra[2], bgra[1], bgra[0]].map(i32::from)
    };
    let [r, g, b] = at(0.64, 5.96);
    assert!(b > r + 80 && b > g + 80, "the blue depot is {:?} with {bottom:?} at the bottom", [r, g, b]);
    let [r, g, b] = at(15.90, 2.11);
    assert!(r > g + 80 && r > b + 80, "the red depot is {:?} with {bottom:?} at the bottom", [r, g, b]);
    for carpet in [at(0.64, 2.11), at(15.90, 5.96)] {
        assert!(carpet.iter().all(|v| *v < 60), "{carpet:?} with {bottom:?} at the bottom");
    }
}

#[cfg(test)]
mod tests {
    use dash_core::dash::Sample;
    use dash_core::dash::wire::{DashMotion, DashRobot};

    use std::f32::consts::FRAC_PI_2;

    use super::*;
    use crate::mock::Scenario;

    fn close(a: Point<f32>, x: f32, y: f32) {
        assert!((a.x - x).abs() < 0.3 && (a.y - y).abs() < 0.3, "{a:?}, not {x}, {y}");
    }

    fn seen(id: u8, sigma_5cm: u8, conf_pct: u8) -> DashRobot {
        DashRobot {
            id,
            alliance: Bumper::Red,
            x_cm: 500,
            y_cm: 300,
            vx_dmps: 0,
            vy_dmps: 0,
            heading_2deg: -128,
            sigma_5cm,
            conf_pct,
            age_ds: 0,
        }
    }

    #[std::prelude::v1::test]
    fn our_wall_is_at_the_bottom_and_the_field_is_not_mirrored() {
        let red = |x, y| on_panel(Alliance::Red, x, y);
        close(red(0.0, 0.0), 35.3, 35.4);
        close(red(16.541, 8.069), 604.7, 1202.6);
        close(red(4.2, 2.6), 218.8, 331.7);
        let blue = |x, y| on_panel(Alliance::Blue, x, y);
        close(blue(0.0, 0.0), 604.7, 1202.6);
        close(blue(16.541, 8.069), 35.3, 35.4);
        close(blue(4.2, 2.6), 421.2, 906.3);
        for bottom in Alliance::BOTH {
            let (o, x, y) = (on_panel(bottom, 0.0, 0.0), on_panel(bottom, 1.0, 0.0), on_panel(bottom, 0.0, 1.0));
            assert!((x.x - o.x) * (y.y - o.y) - (x.y - o.y) * (y.x - o.x) < 0.0, "{bottom:?} is seen from above");
        }
    }

    /// Turning left is counterclockwise from above, and stays so on the screen.
    #[std::prelude::v1::test]
    fn headings_turn_the_right_way() {
        let near = |d: Point<f32>, x: f32, y: f32| assert!((d.x - x).hypot(d.y - y) < STEP_RAD, "{d:?}, not {x}, {y}");
        for (bottom, down) in [(Alliance::Red, 1.0), (Alliance::Blue, -1.0)] {
            let drawn = |heading: f32| direction(heading_on_panel(bottom, f64::from(heading)));
            near(drawn(0.0), 0.0, down);
            near(drawn(FRAC_PI_2), down, 0.0);
            near(drawn(PI), 0.0, -down);
            let (us, ahead) = (on_panel(bottom, 3.0, 4.0), on_panel(bottom, 3.0 + 0.6, 4.0 + 0.8));
            let px_per_m = PX_PER_M as f32;
            near(drawn(0.8f32.atan2(0.6)), (ahead.x - us.x) / px_per_m, (ahead.y - us.y) / px_per_m);
        }
    }

    #[std::prelude::v1::test]
    fn everything_drawn_turns_around_together() {
        let mut d = MockData::new(Scenario::Teleop);
        d.put(Sample::Robots(vec![seen(1, 20, 90), DashRobot { x_cm: 1200, heading_2deg: 30, ..seen(2, 4, 90) }]));
        let [red, blue] = Alliance::BOTH.map(|bottom| Shown::of(&d, bottom, &mut Eased::default()));
        let turned = |a: Point<f32>, b: Point<f32>| close(b, PANEL.width - a.x, PANEL.height - a.y);
        let faces_back = |a: f32, b: f32| assert!((b - a - PI).abs() <= STEP_RAD, "{a}, {b}");
        let (us, us_turned) = (red.us.unwrap(), blue.us.unwrap());
        close(us.at, 218.8, 331.7);
        turned(us.at, us_turned.at);
        faces_back(us.heading, us_turned.heading);
        assert_eq!((red.path.len(), blue.path.len()), (16, 16));
        for (a, b) in red.path.iter().zip(&blue.path) {
            turned(*a, *b);
        }
        assert_eq!((red.others.len(), blue.others.len()), (2, 2));
        for (a, b) in red.others.iter().zip(&blue.others) {
            turned(a.at, b.at);
            assert_eq!((a.color, a.halo, a.opacity), (b.color, b.halo, b.opacity));
            assert_eq!(a.heading.is_some(), b.heading.is_some());
            if let (Some(a), Some(b)) = (a.heading, b.heading) {
                faces_back(a, b);
            }
        }
        assert!(red.others[1].heading.is_some());
    }

    #[std::prelude::v1::test]
    fn each_picture_has_the_depots_where_robots_beside_them_are_drawn() {
        for bottom in Alliance::BOTH {
            assert_picture(&picture::load(bottom, (640, 1238)).unwrap(), bottom);
        }
    }

    #[std::prelude::v1::test]
    fn a_robot_is_drawn_facing_its_heading() {
        let (middle, center) = (point(50.0, 50.0), point(300.0, 200.0));
        for heading in [0.0, 0.6, FRAC_PI_2, 2.5, -1.2] {
            let drawn = |x: f32, y: f32| turn(middle, center, heading, 0.5).apply(point(x, y).map(px)).map(f32::from);
            let ahead = direction(heading);
            close(drawn(50.0, 50.0), 300.0, 200.0);
            close(drawn(50.0, 90.0), 300.0 + 20.0 * ahead.x, 200.0 + 20.0 * ahead.y);
        }
    }

    #[std::prelude::v1::test]
    fn the_path_is_blue_only_while_the_robot_drives_itself() {
        for (state, color) in [(DriveState::Fsd, PATH_BLUE), (DriveState::Auto, PATH_BLUE), (DriveState::Human, PATH_GRAY)]
        {
            let mut d = MockData::new(Scenario::Teleop);
            d.put_drive(state);
            let shown = Shown::of(&d, Alliance::Red, &mut Eased::default());
            assert_eq!(shown.path.len(), 16, "{state:?}");
            assert_eq!(shown.path_color(), color, "{state:?}");
        }
    }

    #[std::prelude::v1::test]
    fn our_robot_is_where_it_says_and_ghosted_once_that_is_old() {
        let mut d = MockData::new(Scenario::Teleop);
        d.put(Sample::Motion(DashMotion { x: 2.0, y: 6.0, heading: 1.0, localized: true, ..Default::default() }));
        let shown = |d: &MockData| Shown::of(d, Alliance::Red, &mut Eased::default());
        let us = |d: &MockData| shown(d).us.unwrap();
        close(us(&d).at, 458.7, 176.5);
        assert!(us(&d).live && (us(&d).heading - 1.0).abs() < STEP_RAD);
        d.dash.set_connected(false);
        assert!(!us(&d).live);
        assert!(shown(&d).path.is_empty());
        let nothing = shown(&MockData::new(Scenario::NoData));
        assert!(nothing.us.is_none() && nothing.path.is_empty() && nothing.others.is_empty());
    }

    #[std::prelude::v1::test]
    fn a_vaguer_robot_gets_a_wider_halo() {
        let mut d = MockData::new(Scenario::Teleop);
        d.put(Sample::Robots(vec![seen(1, 2, 90), seen(2, 10, 20)]));
        let others = Shown::of(&d, Alliance::Red, &mut Eased::default()).others;
        assert!(others[1].halo > 3.0 * others[0].halo);
        assert!(others[0].sure && !others[1].sure && others[1].opacity < others[0].opacity);
    }
}
