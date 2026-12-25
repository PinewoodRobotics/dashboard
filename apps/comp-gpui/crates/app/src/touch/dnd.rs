//! Dragging apps between the tray and the dock (useTouchscreenDnd.ts on
//! dnd-kit; Godot `touch_dnd.gd` and `drag_ghost.gd`). A press on an icon
//! becomes a tap or, through the drag gate, a drag. The ghost is the icon
//! moved by the pointer's travel since the press. Over the dock it aims at
//! the nearest slot, anywhere above at the nearest tray app; the other icons
//! already stand where that drop would put them. The lists change on release
//! and the ghost glides onto its app's new place. Positions are icon centers
//! in design pixels of the touch window.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use dash_core::dnd::{self as rules, DragGate, Release, Target, Zone};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use super::{TabId, TouchScreen, chrome, fade};
use crate::anim::Tween;
use crate::input::{self, Phase, Pointer, TAP_SLOP};
use crate::theme::{DOCK_TOP, ICON, alpha, u};

const SORT_S: f32 = 0.2;
const DROP_S: f32 = 0.25;
const NOTICE: Duration = Duration::from_secs(3);

type Key = (Zone, TabId);

struct Ghost {
    tab: TabId,
    at: Point<f32>,
    landing: Option<(Key, Point<f32>, Tween)>,
}

impl Ghost {
    fn center(&self) -> Point<f32> {
        match &self.landing {
            Some((_, to, t)) => {
                let k = t.value();
                point(
                    self.at.x + (to.x - self.at.x) * k,
                    self.at.y + (to.y - self.at.y) * k,
                )
            }
            None => self.at,
        }
    }
}

#[derive(Default)]
pub struct Dnd {
    gate: DragGate,
    source: Option<Key>,
    /// While the tray is closed the dock only takes taps; a moving press is
    /// cancelled.
    tap_only: bool,
    source_center: Point<f32>,
    target: Option<Target<TabId>>,
    shifts: HashMap<Key, (Tween, Tween)>,
    ghost: Option<Ghost>,
}

impl Dnd {
    fn offset(&self, key: Key) -> Point<f32> {
        self.shifts
            .get(&key)
            .map(|(x, y)| point(x.value(), y.value()))
            .unwrap_or_default()
    }

    fn opacity(&self, key: Key) -> f32 {
        let landing = self.ghost.as_ref().and_then(|g| g.landing.as_ref());
        if landing.is_some_and(|(to, _, _)| *to == key) {
            return 0.0;
        }
        if self.source != Some(key) || !self.gate.is_dragging() {
            return 1.0;
        }
        match (key.0, &self.target) {
            (Zone::Dock, Some(Target::Tray(_))) => 0.0,
            _ => 0.3,
        }
    }

    pub fn is_idle(&self) -> bool {
        self.source.is_none() && self.ghost.is_none()
    }

    pub fn is_dragging(&self) -> bool {
        self.source.is_some() && self.gate.is_dragging()
    }

    fn running(&self) -> bool {
        self.ghost
            .as_ref()
            .and_then(|g| g.landing.as_ref())
            .is_some_and(|(_, _, t)| t.running())
            || self
                .shifts
                .values()
                .any(|(x, y)| x.running() || y.running())
            || (self.source.is_some() && !self.tap_only && self.gate.awaiting_hold())
    }
}

fn ms(at: Instant) -> u64 {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    let epoch = *EPOCH.get_or_init(Instant::now);
    at.saturating_duration_since(epoch).as_millis() as u64
}

fn pt(p: Point<f32>) -> rules::Pt {
    (p.x, p.y)
}

impl TouchScreen {
    fn centers(&self, zone: Zone, list: &[TabId]) -> Vec<(Key, Point<f32>)> {
        let top = self.tray_top();
        list.iter()
            .enumerate()
            .map(|(i, t)| ((zone, *t), chrome::icon_center(zone, i, list.len(), top)))
            .collect()
    }

    /// Every icon's resting place.
    fn places(&self) -> Vec<(Key, Point<f32>)> {
        let mut out = self.centers(Zone::Dock, &self.state.pinned);
        out.extend(self.centers(Zone::Tray, &self.state.tray));
        out
    }

    fn place(&self, key: Key) -> Option<Point<f32>> {
        self.places()
            .into_iter()
            .find(|(k, _)| *k == key)
            .map(|(_, c)| c)
    }

    fn dnd_press(&mut self, key: Key, p: &Pointer) {
        self.dnd.source = Some(key);
        self.dnd.tap_only = !self.state.can_drag();
        self.dnd.gate.begin(pt(p.pos), ms(p.at), p.is_touch());
    }

    fn dnd_pointer(&mut self, p: &Pointer, cx: &mut Context<Self>) {
        match p.phase {
            Phase::Down => {}
            Phase::Move => self.dnd_move(p),
            Phase::Up => self.dnd_release(p, cx),
            Phase::Cancel => self.dnd_cancel(),
        }
        cx.notify();
    }

    fn dnd_move(&mut self, p: &Pointer) {
        if self.dnd.source.is_none() {
            return;
        }
        if self.dnd.tap_only {
            if self.dnd.gate.travel(pt(p.pos)) > TAP_SLOP {
                self.dnd.gate.cancel();
            }
            return;
        }
        let was = self.dnd.gate.is_dragging();
        self.dnd.gate.moved(pt(p.pos), ms(p.at));
        if self.dnd.gate.is_dragging() {
            if !was {
                self.start_drag();
            }
            self.track(p.pos);
        }
    }

    fn dnd_release(&mut self, p: &Pointer, cx: &mut Context<Self>) {
        let Some(key) = self.dnd.source else {
            return;
        };
        if self.dnd.gate.is_dragging() {
            self.track(p.pos);
        }
        match self.dnd.gate.end(pt(p.pos), TAP_SLOP) {
            Release::Drop => {
                self.dnd.source = None;
                let target = self.dnd.target.take();
                self.drop_on(key, target, cx);
            }
            Release::Tap => {
                self.dnd = Dnd::default();
                self.state.tap_app(key.1);
                self.sync();
            }
            Release::Nothing => self.dnd.source = None,
        }
    }

    pub(super) fn dnd_cancel(&mut self) {
        self.dnd = Dnd::default();
    }

    /// The touch hold has no moves to drive it, so frames do.
    pub(super) fn dnd_step(&mut self) -> bool {
        if self.dnd.source.is_some() && !self.dnd.tap_only && self.dnd.gate.awaiting_hold() {
            self.dnd.gate.tick(ms(Instant::now()));
            if self.dnd.gate.is_dragging() {
                self.start_drag();
            }
        }
        let landed = self
            .dnd
            .ghost
            .as_ref()
            .and_then(|g| g.landing.as_ref())
            .is_some_and(|(_, _, t)| !t.running());
        if landed {
            self.dnd.ghost = None;
        }
        self.dnd
            .shifts
            .retain(|_, (x, y)| x.running() || y.running() || x.value() != 0.0 || y.value() != 0.0);
        self.dnd.running()
    }

    fn start_drag(&mut self) {
        let Some(key) = self.dnd.source else {
            return;
        };
        self.dock_full_notice = false;
        self.dnd.source_center = self.place(key).unwrap_or_default();
        self.dnd.ghost = Some(Ghost {
            tab: key.1,
            at: self.dnd.source_center,
            landing: None,
        });
    }

    fn track(&mut self, pos: Point<f32>) {
        let Some(key) = self.dnd.source else {
            return;
        };
        let (sx, sy) = self.dnd.gate.start_pos;
        let c = self.dnd.source_center;
        let at = point(c.x + pos.x - sx, c.y + pos.y - sy);
        if let Some(g) = self.dnd.ghost.as_mut() {
            g.at = at;
        }
        let Some(target) = self.target_at(key, at) else {
            return;
        };
        let after = self.state.after_drop(key.0, key.1, &target);
        let mut goals: HashMap<Key, Point<f32>> = HashMap::new();
        goals.extend(self.centers(Zone::Dock, &after.pinned));
        goals.extend(self.centers(Zone::Tray, &after.tray));
        for (k, own) in self.places() {
            let goal = goals.get(&k).copied().unwrap_or(own);
            let e = self
                .dnd
                .shifts
                .entry(k)
                .or_insert_with(|| (Tween::new(0.0), Tween::new(0.0)));
            e.0.retarget(goal.x - own.x, SORT_S);
            e.1.retarget(goal.y - own.y, SORT_S);
        }
        self.dnd.target = Some(target);
    }

    fn target_at(&self, (_, tab): Key, at: Point<f32>) -> Option<Target<TabId>> {
        if at.y >= DOCK_TOP {
            let pinned = &self.state.pinned;
            let n = pinned.len() + usize::from(!pinned.contains(&tab));
            return Some(Target::Dock(rules::slot_at(
                at.x,
                n,
                chrome::DOCK_MIDDLE,
                chrome::DOCK_PITCH,
            )));
        }
        let items: Vec<(TabId, rules::Pt)> = self
            .centers(Zone::Tray, &self.state.tray)
            .into_iter()
            .map(|((_, t), c)| (t, pt(c)))
            .collect();
        rules::closest(&items, pt(at)).map(Target::Tray)
    }

    /// Every icon keeps the place it was drawn at and eases to its new one.
    fn drop_on(&mut self, key: Key, target: Option<Target<TabId>>, cx: &mut Context<Self>) {
        let drawn: HashMap<Key, Point<f32>> = self
            .places()
            .into_iter()
            .map(|(k, c)| {
                let o = self.dnd.offset(k);
                (k, point(c.x + o.x, c.y + o.y))
            })
            .collect();
        let mut landing = (Zone::Tray, key.1);
        if let Some(target) = target {
            let after = self.state.after_drop(key.0, key.1, &target);
            if after.full {
                self.show_dock_full(cx);
            }
            if matches!(target, Target::Dock(_)) && after.pinned.contains(&key.1) {
                landing.0 = Zone::Dock;
            }
            if after.pinned != self.state.pinned || after.tray != self.state.tray {
                self.state.pinned = after.pinned;
                self.state.tray = after.tray;
                crate::settings::set_layout(&self.state.layout(), cx);
            }
        }
        self.dnd.shifts.clear();
        for (k, c) in self.places() {
            if let Some(from) = drawn.get(&k).filter(|from| **from != c) {
                let mut shift = (Tween::new(0.0), Tween::new(0.0));
                shift.0.play(from.x - c.x, 0.0, SORT_S);
                shift.1.play(from.y - c.y, 0.0, SORT_S);
                self.dnd.shifts.insert(k, shift);
            }
        }
        match (self.place(landing), self.dnd.ghost.as_mut()) {
            (Some(to), Some(g)) => {
                let mut t = Tween::new(0.0);
                t.play(0.0, 1.0, DROP_S);
                g.landing = Some((landing, to, t));
            }
            _ => self.dnd.ghost = None,
        }
    }

    fn show_dock_full(&mut self, cx: &mut Context<Self>) {
        self.dock_full_notice = true;
        self.notice_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(NOTICE).await;
            let _ = this.update(cx, |this, cx| {
                this.dock_full_notice = false;
                cx.notify();
            });
        }));
    }
}

/// An app's icon centered on `center`, colored and filled by how open the app is.
fn app_symbol(ts: &TouchScreen, tab: TabId, center: Point<f32>) -> Div {
    let icon = tab.info().icon;
    let fade = fade::icon_fade(fade::app_open(&ts.app_tops, tab));
    let layers = [
        ("", fade.outline),
        ("-shared", fade.shared),
        ("-active", fade.filled),
    ];
    div()
        .absolute()
        .left(u(center.x - ICON * 0.5))
        .top(u(center.y - ICON * 0.5))
        .size(u(ICON))
        .children(layers.into_iter().filter(|(_, a)| *a > 0.0).map(|(v, a)| {
            svg()
                .path(format!("dock/{icon}{v}.svg"))
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .text_color(alpha(fade.color, a))
        }))
}

/// An app in the dock or the tray. `hit` is its tap target in the parent, with
/// the icon centered across it `icon_y` below its top.
pub(super) fn app_icon(
    ts: &TouchScreen,
    zone: Zone,
    tab: TabId,
    hit: Bounds<f32>,
    icon_y: f32,
    cx: &mut Context<TouchScreen>,
) -> Stateful<Div> {
    let key = (zone, tab);
    let shift = ts.dnd.offset(key);
    let entity = cx.entity();
    let id = match zone {
        Zone::Dock => format!("dock-{}", tab.key()),
        Zone::Tray => format!("tray-{}", tab.key()),
    };
    div()
        .id(SharedString::from(id))
        .absolute()
        .left(u(hit.origin.x + shift.x))
        .top(u(hit.origin.y + shift.y))
        .w(u(hit.size.width))
        .h(u(hit.size.height))
        .opacity(ts.dnd.opacity(key) * ts.icons.value())
        .child(app_symbol(ts, tab, point(hit.size.width * 0.5, icon_y)))
        .when(zone == Zone::Tray, |d| d.child(chrome::tray_label(tab)))
        .on_mouse_down(MouseButton::Left, move |e, window, cx| {
            let p = input::pointer(Phase::Down, e.position, window);
            entity.update(cx, |this, _| this.dnd_press(key, &p));
            let e = entity.clone();
            input::capture(window, move |p, _, cx| {
                e.update(cx, |this, cx| this.dnd_pointer(p, cx))
            });
        })
}

/// TouchscreenDragGhost.tsx: the bare icon at 80% opacity.
pub(super) fn ghost(ts: &TouchScreen) -> Option<Div> {
    let g = ts.dnd.ghost.as_ref()?;
    Some(app_symbol(ts, g.tab, g.center()).opacity(0.8))
}
