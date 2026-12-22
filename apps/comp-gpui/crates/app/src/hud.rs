use std::rc::Rc;
use std::time::Instant;

use dash_core::autos::AutosModel;
use dash_core::dash::auto_select::{AutoSelect, same_auto};
use dash_core::dash::{DashModel, DriveState, Link};
use dash_core::playback::{StartPoseCheck, StartPoseLevel};
use gpui_kit::*;

mod clock;
mod fsd;
mod notice;
mod replay_bar;
pub mod scene;
mod tap;

use crate::autos::AutoService;
use crate::hud::fsd::{FsdHud, Shown};
use crate::hud::notice::{Warning, calm_chip, chip};
use crate::hud::scene::Scene;
use crate::hud::tap::{FieldCamera, Lens, Taps};
use crate::icons::{SF_ASCENT, SF_DESCENT, SF_SPACE, lucide, sf_symbol};
use crate::input;
use crate::input::Phase;
use crate::mock::MockData;
use crate::theme::{
    ACCENT, BLACK, ERROR, HUD_DESIGN, INTER, ORANGE, WHITE, ZINC_300, ZINC_400, alpha, hex,
    tabular, u, weight,
};
use crate::windows::ScreenKind;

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
    epoch: Instant,
    camera: FieldCamera,
    taps: Taps<Option<[f64; 2]>>,
    fsd: FsdHud,
}

impl HudScreen {
    pub fn new(data: Entity<MockData>, cx: &mut Context<Self>) -> Self {
        cx.observe(&data, |_, _, cx| cx.notify()).detach();
        let autos = crate::autos::try_service(cx);
        if let Some(a) = &autos {
            cx.observe(a, |_, _, cx| cx.notify()).detach();
        }
        if let Some(fsd) = crate::fsd::try_service(cx) {
            cx.observe(&fsd, |_, _, cx| cx.notify()).detach();
        }
        cx.on_release(|this, cx| this.scene.close(cx)).detach();
        let mut scene = Scene::new(cx);
        let this = cx.entity().downgrade();
        scene.on_finger = Some(Rc::new(move |id, phase, at, cx| {
            let _ = this.update(cx, |this, cx| this.field_finger(id, phase, at, cx));
        }));
        Self {
            data,
            autos,
            scene,
            epoch: Instant::now(),
            camera: FieldCamera::default(),
            taps: Taps::default(),
            fsd: FsdHud::default(),
        }
    }

    fn now_us(&self) -> i64 {
        self.epoch.elapsed().as_micros() as i64
    }

    fn sent_drive(cx: &App) -> protocol::DriveState {
        crate::robot3d::try_get(cx).map_or(protocol::DriveState::UNKNOWN, |robot| {
            robot.read(cx).bridge().read(cx).drive()
        })
    }

    fn lens(&mut self, cx: &App) -> Option<Lens> {
        let view = self.camera.advance(Instant::now(), &Self::sent_drive(cx));
        Lens::of(&view, HUD_DESIGN)
    }

    fn field_finger(&mut self, id: u64, phase: Phase, at: [f32; 2], cx: &mut Context<Self>) {
        let lens = self.lens(cx);
        let now_us = self.now_us();
        let tap = self
            .taps
            .finger(id, phase, at, now_us, || lens.and_then(|l| l.floor_at(at)));
        self.camera.peek(id, phase, at);
        let (Some(field), Some(fsd)) = (tap, crate::fsd::try_service(cx)) else {
            return;
        };
        let result = fsd.update(cx, |s, cx| s.tap(field, cx));
        self.fsd.on_tap(result, now_us);
        cx.notify();
    }
}

impl Render for HudScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let layout = crate::screen::letterbox(window, HUD_DESIGN);
        let replay = self.data.read(cx).replay.clone();
        let bar = replay
            .as_ref()
            .map(|r| replay_bar::render(&self.data, r, window, cx));
        let data = self.data.read(cx);
        if !data.clock.is_frozen() || replay.is_some() {
            window.request_animation_frame();
        }
        let state = data.drive.state;
        let link = data.dash.link();
        let now_us = self.now_us();
        let fsd_svc = crate::fsd::try_service(cx).map(|s| s.read(cx));
        let commands = fsd_svc.map(|s| &s.commands);
        self.fsd.update(&data.dash, commands, now_us);
        if self.fsd.animating(now_us) {
            window.request_animation_frame();
        }
        let shown = Shown {
            drive: state,
            available: commands.is_some_and(|c| c.available(&data.dash)),
            fsd: data.dash.fsd(),
        };
        let lens = self.lens(cx);
        let floor = self.fsd.floor(shown, lens, now_us);
        let warning = Warning::of(state, link);
        let fsd_top = self.fsd.top(shown, now_us).filter(|_| warning.is_none());
        let scene = self.scene.render(state, link == Link::Live, window, cx);

        let label = self.autos.as_ref().and_then(|autos| {
            let autos = autos.read(cx);
            autos.read(cx, |sel, m, _| AutoLabel::of(&autos.model, sel, m))
        });
        let waiting = (state.is_none() && link != Link::Live)
            .then(|| calm_chip("unplug", notice::waiting(link)));
        let trouble = self.scene.trouble(cx).map(|text| calm_chip("box", text));
        let bottom = div()
            .absolute()
            .left_0()
            .bottom(u(MARGIN + bar.as_ref().map_or(0.0, |b| b.lift)))
            .w(u(HUD_DESIGN.width))
            .flex()
            .flex_col()
            .items_center()
            .gap(u(10.))
            .children(label.map(AutoLabel::render))
            .children(waiting)
            .children(trouble);

        let notices = data
            .dash
            .notices()
            .into_iter()
            .map(|n| chip("triangle-alert", n.text(), START_AMBER));
        let corner = div()
            .absolute()
            .right(u(MARGIN))
            .top(u(MARGIN))
            .flex()
            .flex_col()
            .items_end()
            .gap(u(12.))
            .children(replay.as_ref().map(|r| {
                chip("history", replay_chip_text(r), ACCENT)
                    .font_weight(weight(700))
                    .border_color(ACCENT)
            }))
            .children((state == Some(DriveState::Test)).then(|| {
                chip("gamepad-2", "TEST ENABLED", ORANGE)
                    .font_weight(weight(700))
                    .border_color(ORANGE)
            }))
            .children(notices);

        let root = div()
            .relative()
            .w(u(HUD_DESIGN.width))
            .h(u(HUD_DESIGN.height))
            .overflow_hidden()
            .font_family(INTER)
            .text_color(WHITE)
            .children(floor)
            .child(clock::render(data.dash.clock_view(), link == Link::Live))
            .child(corner)
            .child(bottom)
            .children(fsd_top)
            .children(warning.map(Warning::render))
            .children(bar.map(|b| b.element));

        let data = self.data.clone();
        let root = root
            .child(crate::touch_test::layer(
                ScreenKind::Hud,
                HUD_DESIGN,
                window,
                cx,
            ))
            .child(crate::debug_overlay::layer(&data, window, cx));

        let observer: input::Observer = Rc::new(|_, _, _| {});
        div().relative().size_full().bg(BLACK).child(
            div()
                .absolute()
                .left(layout.origin.x)
                .top(layout.origin.y)
                .w(layout.size.width)
                .h(layout.size.height)
                .overflow_hidden()
                .child(scene)
                .child(input::install_root(root, observer)),
        )
    }
}

fn replay_chip_text(r: &crate::replay::ReplayState) -> String {
    if !r.playing {
        "REPLAY  PAUSED".into()
    } else if r.speed != 1.0 {
        format!("REPLAY  {}", crate::replay::speed_text(r.speed))
    } else {
        "REPLAY".into()
    }
}

/// Godot's HUD AutoLabel and StartChip: the pre-match auto (or "Preview" with the playback time while the HUD mirrors
/// the touchscreen preview), and below it whether the robot lacks the chosen auto, and the start
/// pose check.
#[derive(Clone, Debug, PartialEq)]
struct AutoLabel {
    shown: Option<ShownAuto>,
    missing: Option<String>,
    start: Option<StartPoseCheck>,
}

#[derive(Clone, Debug, PartialEq)]
struct ShownAuto {
    mirror: bool,
    title: String,
    time: Option<String>,
}

impl ShownAuto {
    fn of(m: &AutosModel) -> Option<ShownAuto> {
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
        Some(ShownAuto {
            mirror: hud.mirror,
            title: m.library.display_name(&hud.auto).to_owned(),
            time,
        })
    }
}

impl AutoLabel {
    fn of(m: &AutosModel, sel: &AutoSelect, dash: &DashModel) -> Option<AutoLabel> {
        let hud = m.hud();
        let shown = ShownAuto::of(m);
        let missing = sel
            .missing_on_robot(dash)
            .filter(|_| m.inputs.pre_match && dash.connected());
        let missing = missing.map(|choice| {
            if shown.is_some() && same_auto(&hud.auto, &choice) {
                "Not on the robot".to_owned()
            } else {
                format!("{} is not on the robot", m.library.display_name(&choice))
            }
        });
        (shown.is_some() || missing.is_some()).then(|| AutoLabel {
            shown,
            missing,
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
        let label = self.shown.map(|shown| {
            div()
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
                        (if shown.mirror { "PREVIEW" } else { "AUTO" }).into(),
                        26.,
                        600,
                        ACCENT,
                    )
                    .mt(below_title),
                )
                .child(text(shown.title, 30., 600, WHITE))
                .children(shown.time.map(|t| {
                    text(t, 26., 500, ZINC_300)
                        .mt(below_title)
                        .font_features(tabular())
                }))
        });
        let chip = |icon_name: &str, says: String, col: Rgba| {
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
                .child(text(says, 24., 600, col).font_features(tabular()))
        };
        let missing = self.missing.map(|says| chip("triangle-alert", says, ERROR));
        let start = self.start.map(|c| {
            let icon_name = if c.level == StartPoseLevel::Ok {
                "circle-check"
            } else {
                "crosshair"
            };
            chip(icon_name, c.text(), start_color(c.level))
        });
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(u(8.))
            .children(label)
            .children(missing)
            .children(start)
    }
}

fn start_color(level: StartPoseLevel) -> Rgba {
    match level {
        StartPoseLevel::Ok => ACCENT,
        StartPoseLevel::Off => START_AMBER,
        StartPoseLevel::Invalid => ZINC_400,
    }
}

#[cfg(test)]
mod tests {
    use dash_core::autos::AutosModel;
    use dash_core::dash::auto_select::AutoSelect;
    use dash_core::dash::command::{CmdSink, Commander};
    use dash_core::dash::wire::{self, DashMotion, DashState, Drive, Hello};
    use dash_core::dash::{DashModel, DriveState, Sample};

    use super::AutoLabel;

    struct Sink;

    impl CmdSink for Sink {
        fn send_cmd(&mut self, _: Vec<String>) -> bool {
            true
        }
    }

    fn robot(options: &[&str]) -> DashModel {
        let mut m = DashModel::new();
        m.step(1_000_000);
        m.set_connected(true);
        let at = 1_000_000;
        m.apply(
            Sample::Hello(Hello {
                core_major: wire::CORE_MAJOR,
                core_minor: 0,
                season: 2027,
                game_rev: 0,
                boot_id: 7,
                caps: 0,
            }),
            at,
        );
        m.apply(
            Sample::State(DashState {
                drive: Drive::Known(DriveState::Parked),
                is_red: Some(false),
            }),
            at,
        );
        m.apply(Sample::Motion(DashMotion::default()), at);
        m.apply(
            Sample::AutoOptions(options.iter().map(|s| s.to_string()).collect()),
            at,
        );
        m.apply(Sample::AutoSelected(String::new()), at);
        m
    }

    #[test]
    fn the_label_says_when_the_robot_lacks_the_auto_asked_for() {
        let mut model = AutosModel::with_event_dir(None);
        model.inputs.pre_match = true;
        let mut dash = robot(&["Stay And Shoot"]);
        let mut sel = AutoSelect::new(Commander::new(1));
        sel.set_library(
            model
                .library
                .names()
                .into_iter()
                .map(String::from)
                .collect(),
        );
        let mut says = |shown: &str, sel: &AutoSelect, dash: &DashModel| {
            model.inputs.confirmed_auto = shown.into();
            model.refresh();
            let label = AutoLabel::of(&model, sel, dash)?;
            Some((label.shown.map(|shown| shown.title), label.missing))
        };
        assert_eq!(says("", &sel, &dash), None, "nothing asked for yet");

        assert!(sel.select(&mut Sink, &dash, "Climber Right Right", 1_000_000));
        let title = || Some("Climber Right to Right".to_owned());
        let other = || Some("Stay And Shoot".to_owned());
        let short = || Some("Not on the robot".to_owned());
        let named = || Some("Climber Right to Right is not on the robot".to_owned());
        assert_eq!(
            says("Climber Right Right", &sel, &dash),
            Some((title(), short()))
        );
        assert_eq!(
            says("Stay And Shoot", &sel, &dash),
            Some((other(), named()))
        );
        assert_eq!(says("", &sel, &dash), Some((None, named())));

        dash.apply(
            Sample::AutoOptions(vec!["Climber Right Right".into()]),
            1_000_000,
        );
        assert_eq!(
            says("Climber Right Right", &sel, &dash),
            Some((title(), None))
        );
        dash.apply(Sample::AutoOptions(Vec::new()), 1_000_000);
        dash.set_connected(false);
        assert_eq!(says("", &sel, &dash), None, "no robot to say so");
    }
}
