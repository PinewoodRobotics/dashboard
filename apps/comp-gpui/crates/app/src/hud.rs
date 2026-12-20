use std::rc::Rc;

use dash_core::autos::AutosModel;
use dash_core::match_model::{Aim, Banner, LaneToast, TOAST_DURATION_S};
use dash_core::playback::{StartPoseCheck, StartPoseLevel};
use gpui_kit::*;

mod clock;
mod notice;
pub mod scene;

use crate::autos::AutoService;
use crate::icons::{SF_ASCENT, SF_DESCENT, SF_SPACE, lucide, sf, sf_symbol};
use crate::input;
use crate::hud::notice::{Warning, calm_chip, chip};
use crate::hud::scene::Scene;
use crate::mock::{AutoAlign, MockData};
use crate::theme::{
    ACCENT, BLACK, BLUE, ERROR, HUD_DESIGN, INTER, ORANGE, WHITE, ZINC_300, ZINC_400,
    ZINC_500, alpha, hex, tabular, u, weight,
};
use crate::windows::ScreenKind;

const TOAST_LIFT: f32 = 50.0;
const TOAST_ANIM_S: f64 = 0.4;
/// From the edges of the window.
const MARGIN: f32 = 28.0;
const START_AMBER: Rgba = hex(0xfbbf24);

/// hhea ascender and descender per em, which set CSS `line-height: normal`
/// and where a baseline sits in its line box.
#[derive(Clone, Copy)]
struct Metrics {
    ascent: f32,
    descent: f32,
}

const MONO_M: Metrics = Metrics {
    ascent: 2146.0 / 2048.0,
    descent: 555.0 / 2048.0,
};
const INTER_M: Metrics = Metrics {
    ascent: 1984.0 / 2048.0,
    descent: 494.0 / 2048.0,
};
const SF_M: Metrics = Metrics {
    ascent: SF_ASCENT,
    descent: SF_DESCENT,
};

enum Ink {
    Text(SharedString, &'static str),
    Symbol(u32),
    Space,
}

struct Run {
    ink: Ink,
    metrics: Metrics,
    size: f32,
    color: Rgba,
}

fn run(
    text: impl Into<SharedString>,
    family: &'static str,
    metrics: Metrics,
    size: f32,
    color: Rgba,
) -> Run {
    Run {
        ink: Ink::Text(text.into(), family),
        metrics,
        size,
        color,
    }
}

/// An SF Symbol and the SF Pro space after it, inline in a text row.
fn symbol_runs(code: u32, size: f32, color: Rgba) -> [Run; 2] {
    [Ink::Symbol(code), Ink::Space].map(|ink| Run {
        ink,
        metrics: SF_M,
        size,
        color,
    })
}

/// Inline runs of mixed fonts on one baseline, the way the web's inline spans
/// share a line: each run's line box is `normal` for its font, offset so the
/// baselines meet. Returns the row and the distance from its top to the
/// baseline.
fn baseline_row(runs: Vec<Run>) -> (Div, f32) {
    let max_ascent = runs
        .iter()
        .map(|r| r.metrics.ascent * r.size)
        .fold(0.0, f32::max);
    let row = div()
        .flex()
        .flex_row()
        .items_start()
        .children(runs.into_iter().map(move |r| {
            let line = (r.metrics.ascent + r.metrics.descent) * r.size;
            let mt = u(max_ascent - r.metrics.ascent * r.size);
            match r.ink {
                Ink::Text(text, family) => div()
                    .flex_none()
                    .mt(mt)
                    .font_family(family)
                    .font_weight(weight(400))
                    .text_size(u(r.size))
                    .line_height(u(line))
                    .text_color(r.color)
                    .whitespace_nowrap()
                    .child(text)
                    .into_any_element(),
                Ink::Symbol(code) => div()
                    .flex_none()
                    .mt(mt)
                    .child(sf_symbol(code, r.size, r.color).line_height(line))
                    .into_any_element(),
                Ink::Space => div().flex_none().w(u(SF_SPACE * r.size)).into_any_element(),
            }
        }));
    (row, max_ascent)
}

/// The main display: the robot on the field in 3D, and around its edges what MatchHUD.tsx showed.
pub struct HudScreen {
    data: Entity<MockData>,
    autos: Option<Entity<AutoService>>,
    scene: Scene,
}

impl HudScreen {
    pub fn new(data: Entity<MockData>, cx: &mut Context<Self>) -> Self {
        cx.observe(&data, |_, _, cx| cx.notify()).detach();
        let autos = crate::autos::try_service(cx);
        if let Some(a) = &autos {
            cx.observe(a, |_, _, cx| cx.notify()).detach();
        }
        cx.on_release(|this, cx| this.scene.close(cx)).detach();
        Self {
            data,
            autos,
            scene: Scene::new(cx),
        }
    }
}

fn aim_icon(aim: Aim) -> (u32, Rgba) {
    match aim {
        Aim::ShooterDisabled => (sf::AIM_DISABLED, ZINC_500),
        Aim::GpsAuto => (sf::AIM_GPS, BLUE),
        Aim::ManualAiming => (sf::AIM_MANUAL, ORANGE),
    }
}

impl Render for HudScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::screen::fit(window, HUD_DESIGN);
        let data = self.data.read(cx);
        let feed = &data.match_feed;
        let m = &feed.model;
        let now_us = feed.now_us();
        if !feed.clock.is_frozen() {
            window.request_animation_frame();
        }
        let state = data.drive.state;
        let banner = m.banner();
        let scene = self.scene.render(state, banner == Banner::None, window, cx);

        let label = self
            .autos
            .as_ref()
            .filter(|_| !data.demo)
            .and_then(|autos| AutoLabel::of(&autos.read(cx).model));
        let waiting = (state.is_none() && banner != Banner::None)
            .then(|| calm_chip("unplug", notice::waiting(banner)));
        let trouble = self.scene.trouble(cx).map(|text| calm_chip("box", text));
        let bottom = div()
            .absolute()
            .left_0()
            .bottom(u(MARGIN))
            .w(u(HUD_DESIGN.width))
            .flex()
            .flex_col()
            .items_center()
            .gap(u(10.))
            .children(label.map(AutoLabel::render))
            .children(waiting)
            .children(trouble);

        let toast =
            toast_motion(&m.toast, now_us).map(|motion| lane_toast(m.toast.visible_on, motion));
        let corner = div()
            .absolute()
            .right(u(MARGIN))
            .top(u(MARGIN))
            .flex()
            .flex_col()
            .items_end()
            .gap(u(12.))
            .children(data.demo.then(|| {
                chip("play", "DEMO", START_AMBER)
                    .font_weight(weight(700))
                    .border_color(START_AMBER)
            }))
            .children(align_chip(&data.align))
            .children(toast);

        let root = div()
            .relative()
            .w(u(HUD_DESIGN.width))
            .h(u(HUD_DESIGN.height))
            .overflow_hidden()
            .font_family(INTER)
            .text_color(WHITE)
            .child(clock::render(m, now_us))
            .child(corner)
            .child(bottom)
            .children(Warning::of(state, banner).map(Warning::render));

        let data = self.data.clone();
        let root = root
            .child(crate::touch_test::layer(ScreenKind::Hud, HUD_DESIGN, window, cx))
            .child(crate::debug_overlay::layer(&data, window, cx));

        let observer: input::Observer = Rc::new(|_, _, _| {});
        div()
            .relative()
            .size_full()
            .bg(BLACK)
            .child(scene)
            .child(input::install_root(root, observer))
    }
}

/// CameraOverlay.tsx's status line. Its camera picture has never been ported.
fn align_chip(align: &AutoAlign) -> Option<Div> {
    if !align.active {
        return None;
    }
    Some(if align.ready {
        chip("crosshair", "Ready to auto align", ACCENT)
    } else {
        let text = format!("{:.1} m from the target", align.distance_m);
        chip("crosshair", text, WHITE).font_features(tabular())
    })
}

/// Godot's HUD AutoLabel and StartChip: the pre-match auto (or "Preview" with the playback time while the HUD mirrors
/// the touchscreen preview), and below it the start pose check.
#[derive(Clone, Debug, PartialEq)]
struct AutoLabel {
    mirror: bool,
    title: String,
    time: Option<String>,
    start: Option<StartPoseCheck>,
}

impl AutoLabel {
    fn of(m: &AutosModel) -> Option<AutoLabel> {
        let hud = m.hud();
        if hud.auto.is_empty() {
            return None;
        }
        let time = if hud.mirror {
            Some(format!("{:05.2} s", m.clock.t))
        } else if m.library.get_auto(&hud.auto).is_none() {
            Some("no preview".to_owned())
        } else {
            None
        };
        Some(AutoLabel {
            mirror: hud.mirror,
            title: m.library.display_name(&hud.auto).to_owned(),
            time,
            start: hud.start,
        })
    }

    /// Godot's PwIcon centers the icon in the row's height, and the smaller
    /// labels share the title's baseline.
    fn render(self) -> impl IntoElement {
        let line = |size: f32| (INTER_M.ascent + INTER_M.descent) * size;
        let text = |s: String, size: f32, w: u16, color: Rgba| {
            div()
                .flex_none()
                .font_weight(weight(w))
                .text_size(u(size))
                .line_height(u(line(size)))
                .text_color(color)
                .whitespace_nowrap()
                .child(s)
        };
        let icon = |name: &str, size: f32, row: f32, color: Rgba| {
            div()
                .flex_none()
                .h(u(line(row)))
                .flex()
                .items_center()
                .child(lucide(name, size, color))
        };
        let below_title = u((30. - 26.) * INTER_M.ascent);
        let label = div()
            .flex()
            .flex_row()
            .items_start()
            .gap(u(12.))
            .pl(u(18.))
            .pr(u(20.))
            .py(u(6.))
            .rounded(u(12.))
            .bg(alpha(BLACK, 0.72))
            .child(icon("route", 30., 30., ACCENT))
            .child(
                text(
                    (if self.mirror { "PREVIEW" } else { "AUTO" }).into(),
                    26.,
                    600,
                    ACCENT,
                )
                .mt(below_title),
            )
            .child(text(self.title, 30., 600, WHITE))
            .children(self.time.map(|t| {
                text(t, 26., 500, ZINC_300)
                    .mt(below_title)
                    .font_features(tabular())
            }));
        let chip = self.start.map(|c| {
            let col = start_color(c.level);
            let icon_name = if c.level == StartPoseLevel::Ok {
                "circle-check"
            } else {
                "crosshair"
            };
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap(u(10.))
                .pl(u(14.))
                .pr(u(16.))
                .py(u(4.))
                .rounded(u(10.))
                .border(u(2.))
                .border_color(alpha(col, 0.7))
                .bg(alpha(BLACK, 0.72))
                .child(icon(icon_name, 24., 24., col))
                .child(text(c.text(), 24., 600, col).font_features(tabular()))
        });
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(u(8.))
            .child(label)
            .children(chip)
    }
}

fn start_color(level: StartPoseLevel) -> Rgba {
    match level {
        StartPoseLevel::Ok => ACCENT,
        StartPoseLevel::Off => START_AMBER,
        StartPoseLevel::Invalid => ZINC_400,
    }
}

/// Sonner's enter and exit around the model's toast lifetime, as (opacity,
/// lift): it slides in from when the visible span began, and a replacement
/// while it is up only changes its content and restarts the lifetime.
fn toast_motion(t: &LaneToast, now_us: i64) -> Option<(f32, f32)> {
    if t.fire_count == 0 {
        return None;
    }
    let since_fire = (now_us - t.fired_us) as f64 / 1e6;
    let p = if since_fire < TOAST_DURATION_S {
        let entered = (now_us - t.entered_us) as f64 / 1e6;
        crate::theme::ease_css((entered / TOAST_ANIM_S).min(1.0) as f32)
    } else if since_fire < TOAST_DURATION_S + TOAST_ANIM_S {
        let out = (since_fire - TOAST_DURATION_S) / TOAST_ANIM_S;
        1.0 - crate::theme::ease_css(out as f32)
    } else {
        return None;
    };
    Some((p, 1.0 - p))
}

fn lane_toast(on: bool, (shown, lift): (f32, f32)) -> impl IntoElement {
    let (icon, text, color) = if on {
        ("circle-check", "Lane Alignment ON", ACCENT)
    } else {
        ("x", "Lane Alignment OFF", ERROR)
    };
    chip(icon, text, color)
        .relative()
        .top(u(-lift * TOAST_LIFT))
        .opacity(shown)
}

#[cfg(test)]
mod tests {
    use dash_core::match_model::{Header, LaneToast};
    use dash_core::request_state::Value;

    use super::clock::header_colors;
    use super::toast_motion;

    #[test]
    fn header_colors_and_visibility() {
        let want = [
            (0, None),
            (1, Some(0x70cd35)),
            (2, Some(0xffd900)),
            (3, Some(0xa600ff)),
            (7, None),
        ];
        for (v, rgb) in want {
            let got = header_colors(Header::from_value(&Value::Int(v))).map(|(fill, _)| fill);
            assert_eq!(got, rgb.map(crate::theme::hex), "header_color {v}");
        }
    }

    #[test]
    fn toast_enters_once_and_exits_after_its_lifetime() {
        const S: i64 = 1_000_000;
        let mut t = LaneToast::default();
        assert_eq!(toast_motion(&t, 0), None);
        t.observe(false, 0);
        t.observe(true, 10 * S);
        assert_eq!(toast_motion(&t, 10 * S), Some((0.0, 1.0)), "starts hidden");
        assert_eq!(
            toast_motion(&t, 10 * S + 600_000),
            Some((1.0, 0.0)),
            "entered by 0.4 s"
        );
        t.observe(false, 11 * S);
        assert_eq!(
            toast_motion(&t, 11 * S),
            Some((1.0, 0.0)),
            "a replacement while up does not re-enter"
        );
        assert_eq!(toast_motion(&t, 12 * S + 790_000), Some((1.0, 0.0)));
        let (shown, _) = toast_motion(&t, 13 * S).unwrap();
        assert!(shown > 0.0 && shown < 1.0, "exiting after 1.8 s: {shown}");
        assert_eq!(
            toast_motion(&t, 13 * S + 200_001),
            None,
            "gone after the exit"
        );
    }
}
