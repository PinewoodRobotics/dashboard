mod auto_tab;
mod chrome;
mod connection_tab;
mod dnd;
mod fade;
mod howard_tab;
mod layers;
#[cfg(test)]
mod redraw_tests;
mod settings_tab;
mod shown;
mod state;
mod tabs;
mod updates_tab;
mod visual_tab;

use std::rc::Rc;
use std::time::Duration;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use dash_core::settings::LayoutSettings;
pub use howard_tab::asset as howard_asset;
pub use state::{LayoutState, SettingsPage, TabId};

use self::layers::{CLOSED, Layer};
use self::shown::Shown;
use crate::anim::Tween;
use crate::input::{self, Phase, Pointer, SwipeOutcome, SwipeRecognizer};
use crate::mock::MockData;
use crate::theme::{self, BLACK, DOCK_TOP, MOTION_APP_S, MOTION_TRAY_S, TOUCH_DESIGN, u};

const W: f32 = TOUCH_DESIGN.width;
const H: f32 = TOUCH_DESIGN.height;
const LAYOUT_FADE_S: f32 = 0.15;
/// How often an app that says how old something is draws again.
const AGES_EVERY: Duration = Duration::from_secs(30);

/// Auto Select says so itself when the robot is gone, and its list needs the
/// room the pill would cover.
fn shows_pill(active: Option<TabId>, connected: bool) -> bool {
    !connected && active != Some(TabId::Auto)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TrayPhase {
    Hidden,
    Open,
    Closing,
}

/// Initial state for screenshots and fixtures (`--tab`, `--tray`), applied with
/// every transition finished.
#[derive(Clone, Debug, Default)]
pub struct TouchStart {
    pub tab: Option<TabId>,
    pub tray: bool,
    pub settings_page: SettingsPage,
}

/// TouchscreenDashboard.tsx, laid out for a portrait screen: the home screen
/// or an app above a dock that never leaves.
pub struct TouchScreen {
    pub data: Entity<MockData>,
    shown: Shown,
    pub state: LayoutState,
    overlays: Vec<Layer>,
    /// Where this frame draws each overlay's top, bottom layer first.
    app_tops: Vec<(TabId, f32)>,
    next_key: u64,
    shown_active: Option<TabId>,
    entry_done: bool,
    overlay_commit: bool,
    tray_t: Tween,
    tray_phase: TrayPhase,
    swipe: Option<SwipeRecognizer>,
    /// Where the open app was when the swipe took hold of it.
    swipe_from: f32,
    dnd: dnd::Dnd,
    dock_full_notice: bool,
    notice_timer: Option<Task<()>>,
    /// A layout read after the first frame: the icons fade out, change and
    /// fade back in.
    late_layout: Option<LayoutSettings>,
    icons: Tween,
    drawn: bool,
    #[cfg(test)]
    pub draws: usize,
}

impl TouchScreen {
    pub fn new(data: Entity<MockData>, start: TouchStart, cx: &mut Context<Self>) -> Self {
        cx.observe(&data, Self::follow_robot).detach();
        crate::settings::observe(cx, Self::follow_layout).detach();
        crate::updates::observe(cx, |_, cx| cx.notify()).detach();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(AGES_EVERY).await;
                let drawn = this.update(cx, |this, cx| {
                    if this.has_open(TabId::Settings) || this.has_open(TabId::Auto) {
                        cx.notify();
                    }
                });
                if drawn.is_err() {
                    break;
                }
            }
        })
        .detach();
        let mut this = Self {
            shown: Shown::of(data.read(cx)),
            data,
            state: LayoutState::default(),
            overlays: Vec::new(),
            app_tops: Vec::new(),
            next_key: 0,
            shown_active: None,
            entry_done: false,
            overlay_commit: false,
            tray_t: Tween::new(0.0),
            tray_phase: TrayPhase::Hidden,
            swipe: None,
            swipe_from: 0.0,
            dnd: dnd::Dnd::default(),
            dock_full_notice: false,
            notice_timer: None,
            late_layout: None,
            icons: Tween::new(1.0),
            drawn: false,
            #[cfg(test)]
            draws: 0,
        };
        this.state.set_layout(&crate::settings::layout(cx));
        this.state.settings_page = start.settings_page;
        if let Some(tab) = start.tab {
            this.state.switch_tab(tab);
        }
        if start.tray {
            this.state.toggle_tray();
        }
        this.sync();
        this.settle();
        this
    }

    pub fn update_state(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut LayoutState)) {
        f(&mut self.state);
        self.sync();
        cx.notify();
    }

    fn has_open(&self, tab: TabId) -> bool {
        self.overlays.iter().any(|o| o.id == tab)
    }

    fn follow_robot(&mut self, data: Entity<MockData>, cx: &mut Context<Self>) {
        let shown = Shown::of(data.read(cx));
        if shown == self.shown {
            return;
        }
        if shown.connected != self.shown.connected || self.has_open(TabId::Settings) {
            cx.notify();
        }
        self.shown = shown;
    }

    fn follow_layout(&mut self, cx: &mut Context<Self>) {
        let saved = crate::settings::layout(cx);
        if !self.drawn {
            self.state.set_layout(&saved);
            return;
        }
        self.late_layout = (saved != self.state.layout()).then_some(saved);
        cx.notify();
    }

    /// Never changes the icons under a finger.
    fn step_layout(&mut self) -> bool {
        let change = self.late_layout.is_some() && self.dnd.is_idle();
        let to = if change { 0.0 } else { 1.0 };
        if self.icons.target() != to {
            self.icons.retarget(to, LAYOUT_FADE_S);
        }
        if change
            && !self.icons.running()
            && let Some(layout) = self.late_layout.take()
        {
            self.dnd_cancel();
            self.state.set_layout(&layout);
            self.icons.play(0.0, 1.0, LAYOUT_FADE_S);
        }
        self.icons.running()
    }

    fn settle(&mut self) {
        for o in &mut self.overlays {
            let to = o.y.target();
            o.y.jump(to);
        }
        let t = self.tray_t.target();
        self.tray_t.jump(t);
        self.step();
    }

    fn sync(&mut self) {
        if self.state.active_tab != self.shown_active {
            if self.state.take_skip_exit_anim() {
                self.overlays.clear();
            }
            layers::show(
                &mut self.overlays,
                self.state.active_tab,
                &mut self.next_key,
            );
            self.swipe = None;
            self.entry_done = false;
            self.overlay_commit = false;
            self.shown_active = self.state.active_tab;
        }

        if self.state.tray_open && !self.state.tray_closing && self.tray_phase != TrayPhase::Open {
            self.tray_phase = TrayPhase::Open;
            self.tray_t.play(0.0, 1.0, MOTION_TRAY_S);
        } else if self.state.tray_closing && self.tray_phase == TrayPhase::Open {
            self.tray_phase = TrayPhase::Closing;
            let from = self.tray_t.value();
            self.tray_t.play(from, 0.0, MOTION_TRAY_S);
        } else if !self.state.tray_open {
            self.tray_phase = TrayPhase::Hidden;
        }
        if !self.state.can_drag() && self.dnd.is_dragging() {
            self.dnd_cancel();
        }
    }

    /// Finishes what ended since the last frame; true while anything moves.
    fn step(&mut self) -> bool {
        let mut changed = false;
        let mut dismiss = false;
        self.overlays.retain(|o| o.y.running() || !o.exit);
        for o in &self.overlays {
            if o.exit || o.y.running() {
                continue;
            }
            if self.overlay_commit {
                dismiss = true;
            } else if o.y.value() <= 0.0 {
                self.entry_done = true;
            }
        }
        if dismiss {
            self.overlay_commit = false;
            self.state.go_home_immediate();
            changed = true;
        }
        if self.tray_phase == TrayPhase::Closing && !self.tray_t.running() {
            self.state.finish_tray_close();
            self.tray_phase = TrayPhase::Hidden;
            self.dock_full_notice = false;
            changed = true;
        }
        if changed {
            self.sync();
        }
        self.tray_t.running() || self.overlays.iter().any(|o| o.exit || o.y.running())
    }

    fn tray_visible(&self) -> bool {
        self.tray_phase != TrayPhase::Hidden
    }

    fn tray_top(&self) -> f32 {
        DOCK_TOP - chrome::tray_height(self.state.tray.len()) * self.tray_t.value()
    }

    fn catcher_visible(&self) -> bool {
        self.state.tray_open && !self.state.tray_closing
    }

    /// Touch only, like the web's touch listeners: swiping down on the open
    /// app dismisses it.
    fn on_pointer(&mut self, p: &Pointer, window: &mut Window, cx: &mut Context<Self>) {
        match p.phase {
            Phase::Down => {
                if self.swipe.take().is_some_and(|r| r.is_tracking()) {
                    self.release_app(false);
                    cx.notify();
                }
                if p.is_touch() && self.entry_done && !self.catcher_visible() && p.pos.y < DOCK_TOP
                {
                    let mut rec = SwipeRecognizer::new(H);
                    rec.begin(p.pos);
                    self.swipe = Some(rec);
                }
            }
            Phase::Move => {
                let Some(rec) = self.swipe.as_mut() else {
                    return;
                };
                let started = rec.update(p.pos, p.at, input::press_context(window));
                if !rec.is_tracking() {
                    return;
                }
                let delta = rec.delta;
                if started {
                    input::cancel_capture(p.pos, window, cx);
                    self.swipe_from = self.active_overlay_mut().map_or(0.0, |o| o.y.value());
                }
                let top = (self.swipe_from + delta).min(CLOSED);
                if let Some(o) = self.active_overlay_mut() {
                    o.y.jump(top);
                }
                cx.notify();
            }
            Phase::Up | Phase::Cancel => {
                let Some(mut rec) = self.swipe.take() else {
                    return;
                };
                let outcome = rec.end(p.at);
                if outcome == SwipeOutcome::None {
                    return;
                }
                let commit = outcome == SwipeOutcome::Commit && p.phase == Phase::Up;
                self.release_app(commit);
                cx.notify();
            }
        }
    }

    /// Slides the open app home or back up. A closing app cannot be swiped again.
    fn release_app(&mut self, close: bool) {
        self.overlay_commit = close;
        self.entry_done = !close;
        if let Some(o) = self.active_overlay_mut() {
            let from = o.y.value();
            o.y.play(from, if close { CLOSED } else { 0.0 }, MOTION_APP_S);
        }
    }

    fn active_overlay_mut(&mut self) -> Option<&mut Layer> {
        self.overlays.iter_mut().find(|o| !o.exit)
    }
}

impl Render for TouchScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::screen::fit(window, TOUCH_DESIGN);
        self.drawn = true;
        #[cfg(test)]
        {
            self.draws += 1;
        }
        let moving = self.step();
        let dragging = self.dnd_step();
        if self.step_layout() || dragging || moving {
            window.request_animation_frame();
        }

        self.app_tops = layers::tops(&self.overlays);

        let mut layers = div().absolute().top_0().left_0().size_full();
        for (o, (_, top)) in self.overlays.iter().zip(&self.app_tops) {
            let content = tabs::render_tab(self, o.id, o.key, window, cx);
            let y = u(*top);
            layers = layers
                .child(
                    div()
                        .id(("overlay", o.key))
                        .absolute()
                        .left_0()
                        .top(y)
                        .w(u(W))
                        .h(u(H))
                        .bg(BLACK)
                        .occlude(),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .w(u(W))
                        .h(u(DOCK_TOP))
                        .overflow_hidden()
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .top(y)
                                .size_full()
                                .overflow_hidden()
                                .child(content)
                                .when(o.exit || self.overlay_commit, |d| {
                                    d.child(div().absolute().top_0().left_0().size_full().occlude())
                                }),
                        ),
                );
        }

        let weak = cx.entity().downgrade();
        let observer: input::Observer = Rc::new(move |p, window, cx| {
            if let Some(this) = weak.upgrade() {
                this.update(cx, |this, cx| this.on_pointer(p, window, cx));
            }
        });

        let connected = self.shown.connected;
        let root = div()
            .relative()
            .w(u(W))
            .h(u(H))
            .overflow_hidden()
            .bg(BLACK)
            .font_family(theme::INTER)
            .text_size(u(16.))
            .line_height(u(24.))
            .text_color(theme::WHITE)
            .child(layers)
            .when(self.catcher_visible(), |d| {
                d.child(
                    div()
                        .id("tray-catcher")
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .occlude()
                        .on_click(
                            cx.listener(|this, _, _, cx| this.update_state(cx, |s| s.close_tray())),
                        ),
                )
            })
            .when(self.tray_visible(), |d| d.child(chrome::tray(self, cx)))
            .child(chrome::dock(self, window, cx))
            .children(dnd::ghost(self))
            .when(shows_pill(self.state.active_tab, connected), |d| {
                d.child(crate::widgets::status_pill(
                    size(W, self.tray_top()),
                    "NT Disconnected",
                ))
            })
            .child(crate::touch_test::layer(
                crate::windows::ScreenKind::Touch,
                TOUCH_DESIGN,
                window,
                cx,
            ))
            .child(crate::debug_overlay::layer(&self.data, window, cx));

        div()
            .size_full()
            .bg(BLACK)
            .child(input::install_root(root, observer))
    }
}

#[cfg(test)]
mod tests {
    use super::{TabId, shows_pill};

    #[test]
    fn auto_select_hides_the_disconnected_pill() {
        assert!(shows_pill(None, false));
        assert!(shows_pill(Some(TabId::Settings), false));
        assert!(!shows_pill(Some(TabId::Auto), false));
        assert!(!shows_pill(None, true));
    }
}
