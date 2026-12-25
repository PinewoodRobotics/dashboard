use std::rc::Rc;
use std::time::Instant;

use gpui_kit::*;

pub mod scene;
mod tap;

use crate::hud::scene::Scene;
use crate::hud::tap::{FieldCamera, Lens, Taps};
use crate::input;
use crate::input::Phase;
use crate::mock::MockData;
use crate::theme::{BLACK, HUD_DESIGN, INTER, WHITE, u};
use crate::windows::ScreenKind;

/// The main display: the robot on the field in 3D, and nothing over it.
pub struct HudScreen {
    data: Entity<MockData>,
    scene: Scene,
    epoch: Instant,
    camera: FieldCamera,
    taps: Taps<Option<[f64; 2]>>,
}

impl HudScreen {
    pub fn new(data: Entity<MockData>, cx: &mut Context<Self>) -> Self {
        cx.observe(&data, |_, _, cx| cx.notify()).detach();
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
        }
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
        let now_us = self.epoch.elapsed().as_micros() as i64;
        let tap = self
            .taps
            .finger(id, phase, at, now_us, || lens.and_then(|l| l.floor_at(at)));
        self.camera.peek(id, phase, at);
        let (Some(field), Some(fsd)) = (tap, crate::fsd::try_service(cx)) else {
            return;
        };
        fsd.update(cx, |s, cx| s.tap(field, cx));
    }
}

impl Render for HudScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let layout = crate::screen::letterbox(window, HUD_DESIGN);
        self.camera.advance(Instant::now(), &Self::sent_drive(cx));
        let state = self.data.read(cx).drive.state;
        let scene = self.scene.render(state, window, cx);
        let root = div()
            .relative()
            .w(u(HUD_DESIGN.width))
            .h(u(HUD_DESIGN.height))
            .overflow_hidden()
            .font_family(INTER)
            .text_color(WHITE)
            .child(crate::touch_test::layer(
                ScreenKind::Hud,
                HUD_DESIGN,
                window,
                cx,
            ));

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
