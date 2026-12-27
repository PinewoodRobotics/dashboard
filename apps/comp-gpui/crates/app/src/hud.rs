use std::rc::Rc;

use gpui_kit::*;

pub mod scene;

use crate::hud::scene::Scene;
use crate::input;
use crate::mock::MockData;
use crate::theme::{BLACK, HUD_DESIGN, INTER, WHITE, u};
use crate::windows::ScreenKind;

/// The main display: the robot on the field in 3D, and nothing over it.
pub struct HudScreen {
    data: Entity<MockData>,
    scene: Scene,
}

impl HudScreen {
    pub fn new(data: Entity<MockData>, cx: &mut Context<Self>) -> Self {
        cx.observe(&data, |_, _, cx| cx.notify()).detach();
        cx.on_release(|this, cx| this.scene.close(cx)).detach();
        let scene = Scene::new(cx);
        Self { data, scene }
    }
}

impl Render for HudScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let layout = crate::screen::letterbox(window, HUD_DESIGN);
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
