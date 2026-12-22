use std::rc::Rc;
use std::time::Instant;

use dash_core::dash::Link;
use gpui_kit::*;

mod clock;
mod fsd;
mod notice;
mod replay_bar;
pub mod scene;
mod tap;

use crate::hud::fsd::{FsdHud, Shown};
use crate::hud::notice::Warning;
use crate::hud::scene::Scene;
use crate::hud::tap::{FieldCamera, Lens, Taps};
use crate::icons::lucide;
use crate::input;
use crate::input::Phase;
use crate::mock::MockData;
use crate::theme::{BLACK, BRAND_GREEN, HUD_DESIGN, INTER, WHITE, alpha, hex, u, weight};
use crate::windows::ScreenKind;

const MARGIN: f32 = 40.0;
const RADIUS: f32 = 6.0;
const UNIT_H: f32 = 64.0;
const PAD_X: f32 = 24.0;
const AI_BLUE: Rgba = hex(0x1a73ff);
const GRAY: Rgba = hex(0xa1a1aa);
const DIM: Rgba = alpha(WHITE, 0.42);
const BAR_RED: Rgba = hex(0xe5484d);
const BAR_AMBER: Rgba = hex(0xffb224);
const INK: Rgba = hex(0x0a0a0a);
const PANEL: Rgba = alpha(BLACK, 0.86);
const HAIRLINE: Rgba = alpha(WHITE, 0.2);

/// hhea ascender and descender per em, which set CSS `line-height: normal`
/// and where a baseline sits in its line box.
#[derive(Clone, Copy)]
struct Metrics {
    ascent: f32,
    descent: f32,
}

const INTER_M: Metrics = Metrics {
    ascent: 1984.0 / 2048.0,
    descent: 494.0 / 2048.0,
};

/// A black drop shadow, in design pixels; `rem` is the window's pixels per design pixel.
fn soft_shadow(rem: f32, y: f32, blur: f32, opacity: f32) -> BoxShadow {
    BoxShadow {
        color: alpha(BLACK, opacity).into(),
        offset: point(px(0.), px(y * rem)),
        blur_radius: px(blur * rem),
        spread_radius: px(0.),
        inset: false,
    }
}

/// The main display: the robot on the field in 3D, the match timer, and a bar when the robot
/// cannot be driven.
pub struct HudScreen {
    data: Entity<MockData>,
    scene: Scene,
    epoch: Instant,
    camera: FieldCamera,
    taps: Taps<Option<[f64; 2]>>,
    fsd: FsdHud,
}

impl HudScreen {
    pub fn new(data: Entity<MockData>, cx: &mut Context<Self>) -> Self {
        cx.observe(&data, |_, _, cx| cx.notify()).detach();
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
        let rem = f32::from(window.rem_size());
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
        let commands = crate::fsd::try_service(cx).map(|s| &s.read(cx).commands);
        self.fsd.update(&data.dash, commands, now_us);
        if self.fsd.animating(now_us) {
            window.request_animation_frame();
        }
        let shown = Shown {
            fsd: data.dash.fsd(),
        };
        let lens = self.lens(cx);
        let floor = self.fsd.floor(shown, lens, now_us);
        let warning = Warning::of(state, link);
        let fsd_top = self.fsd.top(shown, now_us).filter(|_| warning.is_none());
        let scene = self.scene.render(state, link == Link::Live, window, cx);

        let replay_chip = replay.as_ref().map(|r| {
            div()
                .absolute()
                .right(u(MARGIN))
                .top(u(MARGIN))
                .h(u(48.))
                .pl(u(16.))
                .pr(u(24.))
                .flex()
                .items_center()
                .gap(u(16.))
                .rounded(u(RADIUS))
                .bg(PANEL)
                .border(u(1.))
                .border_color(alpha(BRAND_GREEN, 0.7))
                .font_weight(weight(600))
                .text_size(u(24.))
                .text_color(BRAND_GREEN)
                .whitespace_nowrap()
                .child(lucide("history", 24., BRAND_GREEN))
                .child(replay_chip_text(r))
        });

        let root = div()
            .relative()
            .w(u(HUD_DESIGN.width))
            .h(u(HUD_DESIGN.height))
            .overflow_hidden()
            .font_family(INTER)
            .text_color(WHITE)
            .children(floor)
            .children(clock::render(
                data.dash.clock_view(),
                link == Link::Live,
                rem,
            ))
            .children(replay_chip)
            .children(fsd_top)
            .children(warning.map(|w| w.render(rem)))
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
        "Replay paused".into()
    } else if r.speed != 1.0 {
        format!("Replay {}", crate::replay::speed_text(r.speed))
    } else {
        "Replay".into()
    }
}
