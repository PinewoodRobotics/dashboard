//! The 3D view that fills the HUD window, and what covers it while it has nothing current to
//! show: until the first frame a still of the parked robot, seen by the same camera, unless the
//! models are missing, and after a crash a shade over the last frame. A frame of the renderer
//! cannot be drawn translucent, so covers fade away from over it.

use std::rc::Rc;
use std::sync::{Arc, LazyLock};
use std::time::Instant;

use dash_core::dash::DriveState;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use host::view3d::View3d;
use protocol::PointerPhase;

use crate::input::{self, Finger, Phase};
use crate::robot3d::{self, Robot3d};
use crate::theme::{BLACK, HUD_DESIGN, alpha, u};

const HEIGHT: f32 = HUD_DESIGN.height;
const COVER_S: f32 = 0.35;
const SHADE_S: f32 = 0.25;
const SHADE_RESTARTING: f32 = 0.6;

/// Drawn by `examples/parked_still.rs` of the renderer, and wider than any window is.
static STILL: LazyLock<Option<Arc<RenderImage>>> = LazyLock::new(|| {
    let png = include_bytes!("../../assets/field/parked.png");
    let mut picture = image::load_from_memory(png).ok()?.into_rgba8();
    for pixel in picture.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    let frame = image::Frame::new(picture);
    Some(Arc::new(RenderImage::new(vec![frame])))
});

pub fn prepare() {
    std::thread::spawn(|| STILL.is_some());
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Fade(f32);

impl Fade {
    /// Moves towards `target`, all the way across in `seconds`. Returns whether there is more to
    /// come.
    fn step(&mut self, target: f32, dt: f32, seconds: f32) -> bool {
        let step = dt / seconds;
        self.0 += (target - self.0).clamp(-step, step);
        self.0 != target
    }

    fn eased(self) -> f32 {
        self.0 * self.0 * (3.0 - 2.0 * self.0)
    }
}

/// Also told of every finger on the view: its id, phase and design pixels from the top left.
pub type FingerHook = Rc<dyn Fn(u64, Phase, [f32; 2], &mut App)>;

pub struct Scene {
    pub on_finger: Option<FingerHook>,
    robot: Option<Entity<Robot3d>>,
    view: Option<Entity<View3d>>,
    has_still: bool,
    cover: Fade,
    picture: Fade,
    shade: Fade,
    stepped: Option<Instant>,
}

impl Scene {
    pub fn new(cx: &mut App) -> Self {
        let robot = robot3d::try_get(cx);
        Self {
            on_finger: None,
            view: robot.clone().map(|robot| robot3d::open_view(&robot, cx)),
            has_still: robot
                .as_ref()
                .is_none_or(|robot| robot.read(cx).has_models()),
            robot,
            cover: Fade(1.0),
            picture: Fade(1.0),
            shade: Fade(0.0),
            stepped: None,
        }
    }

    pub fn close(&mut self, cx: &mut App) {
        if let (Some(robot), Some(view)) = (&self.robot, self.view.take()) {
            let bridge = robot.read(cx).bridge().clone();
            bridge.update(cx, |bridge, cx| bridge.close_view(&view, cx));
        }
    }

    pub fn trouble(&self, cx: &App) -> Option<&'static str> {
        let (Some(robot), Some(view)) = (&self.robot, &self.view) else {
            return Some("3D view unavailable");
        };
        robot.read(cx).trouble(view.read(cx), cx)
    }

    pub fn render(
        &mut self,
        state: Option<DriveState>,
        window: &mut Window,
        cx: &App,
    ) -> impl IntoElement + use<> {
        let now = Instant::now();
        let dt = self.stepped.map_or(0.0, |last| (now - last).as_secs_f32());
        let (has_frame, is_live) = self.view.as_ref().map_or((false, false), |view| {
            let view = view.read(cx);
            (view.has_frame(), view.is_live())
        });
        let is_parked = matches!(state, None | Some(DriveState::Parked));
        let picture = if is_parked { 1.0 } else { 0.0 };
        if self.stepped.replace(now).is_none() {
            self.picture = Fade(picture);
        }
        let shade = if has_frame && !is_live {
            SHADE_RESTARTING
        } else {
            0.0
        };
        let cover = if has_frame { 0.0 } else { 1.0 };
        let covered = self.cover.0 > 0.0;
        let moving = [
            self.cover.step(cover, dt, COVER_S),
            self.picture.step(picture, dt, COVER_S),
            self.shade.step(shade, dt, SHADE_S),
        ];
        if moving.contains(&true) {
            window.request_animation_frame();
        }

        if covered
            && self.cover.0 == 0.0
            && self.has_still
            && let Some(still) = STILL.clone()
        {
            let _ = window.drop_image(still);
        }

        let layer = || div().absolute().inset_0();
        div()
            .absolute()
            .inset_0()
            .overflow_hidden()
            .bg(BLACK)
            .children(self.view.clone().map(|view| layer().child(view)))
            .when(self.cover.0 > 0.0, |d| {
                let picture = STILL.clone().filter(|_| self.has_still).map(|still| {
                    let size = still.size(0);
                    let aspect = size.width.0 as f32 / size.height.0 as f32;
                    layer()
                        .flex()
                        .justify_center()
                        .opacity(self.cover.eased() * self.picture.eased())
                        .child(img(still).flex_none().h(u(HEIGHT)).w(u(HEIGHT * aspect)))
                });
                // Black and the picture must not both be translucent: the view would show
                // through them darker than either.
                d.when(self.picture.0 < 1.0 || picture.is_none(), |d| {
                    d.child(layer().bg(alpha(BLACK, self.cover.eased())))
                })
                .children(picture)
            })
            .when(self.shade.0 > 0.0, |d| {
                d.child(layer().bg(alpha(BLACK, self.shade.0)))
            })
            .children(self.view.clone().map(|view| {
                let hook = self.on_finger.clone();
                input::finger_area("hud-3d", move |finger: &Finger, window, cx| {
                    let at = finger.pos / f32::from(window.rem_size()).max(0.0001);
                    view.read(cx)
                        .touch(finger.id, pointer_phase(finger.phase), at);
                    if let Some(hook) = &hook {
                        hook(
                            finger.id,
                            finger.phase,
                            [f32::from(at.x), f32::from(at.y)],
                            cx,
                        );
                    }
                })
            }))
    }
}

fn pointer_phase(phase: Phase) -> PointerPhase {
    match phase {
        Phase::Down => PointerPhase::Down,
        Phase::Move => PointerPhase::Move,
        Phase::Up => PointerPhase::Up,
        Phase::Cancel => PointerPhase::Cancel,
    }
}

#[cfg(test)]
mod tests {
    use super::{Fade, STILL};

    #[test]
    fn a_fade_takes_its_time_and_ends() {
        let mut fade = Fade(1.0);
        let mut steps = 0;
        while fade.step(0.0, 0.01, 0.35) {
            steps += 1;
            assert!((0.0..1.0).contains(&fade.0));
        }
        assert_eq!(fade.0, 0.0);
        assert!((33..=36).contains(&steps), "{steps} steps");
        assert!(!fade.step(0.0, 5.0, 0.35));
    }

    #[test]
    fn the_still_decodes() {
        assert!(STILL.is_some());
    }
}
