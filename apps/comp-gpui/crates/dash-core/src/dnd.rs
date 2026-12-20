//! Arranging the apps (useTouchscreenDnd.ts on dnd-kit; Godot `dnd_rules.gd`
//! and `drag_gate.gd`). The tray is the master list (order only); the dock is
//! the user's pinned subset of it, up to a limit.

pub type Pt = (f32, f32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Zone {
    Dock,
    Tray,
}

/// What a drop lands on: a slot of the dock, or an app of the tray.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target<T> {
    Dock(usize),
    Tray(T),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DropResult<T> {
    pub pinned: Vec<T>,
    pub tray: Vec<T>,
    /// The dock already held `max` apps, so nothing moved.
    pub full: bool,
}

/// The lists after dropping `src`. A drag previews the dock with the same
/// call, so the gap it opens is where the app will land.
pub fn apply_drop<T: Clone + PartialEq>(
    pinned: &[T],
    tray: &[T],
    zone: Zone,
    src: &T,
    target: &Target<T>,
    max: usize,
) -> DropResult<T> {
    let mut out = DropResult {
        pinned: pinned.to_vec(),
        tray: tray.to_vec(),
        full: false,
    };
    let at = pinned.iter().position(|x| x == src);
    match (zone, target) {
        (Zone::Dock, Target::Dock(slot)) => {
            if let Some(at) = at {
                let item = out.pinned.remove(at);
                out.pinned.insert((*slot).min(out.pinned.len()), item);
            }
        }
        (Zone::Tray, Target::Dock(slot)) => {
            if at.is_none() {
                if pinned.len() >= max {
                    out.full = true;
                } else {
                    out.pinned.insert((*slot).min(pinned.len()), src.clone());
                }
            }
        }
        (Zone::Dock, Target::Tray(_)) => out.pinned.retain(|x| x != src),
        (Zone::Tray, Target::Tray(over)) => {
            let from = tray.iter().position(|x| x == src);
            let to = tray.iter().position(|x| x == over);
            if let (Some(from), Some(to)) = (from, to) {
                let item = out.tray.remove(from);
                out.tray.insert(to, item);
            }
        }
    }
    out
}

/// The center of slot `i` of `n` slots `pitch` apart, centered as a group on
/// `middle`.
pub fn slot_center(i: usize, n: usize, middle: f32, pitch: f32) -> f32 {
    middle + (i as f32 - (n as f32 - 1.0) * 0.5) * pitch
}

/// The slot of the same row nearest to `x`.
pub fn slot_at(x: f32, n: usize, middle: f32, pitch: f32) -> usize {
    let i = ((x - slot_center(0, n, middle, pitch)) / pitch).round();
    (i.max(0.0) as usize).min(n.saturating_sub(1))
}

/// The key whose center is nearest the point (dnd-kit closestCenter).
pub fn closest<K: Clone>(items: &[(K, Pt)], point: Pt) -> Option<K> {
    let mut best = None;
    let mut best_d = f32::INFINITY;
    for (k, c) in items {
        let d = (c.0 - point.0).powi(2) + (c.1 - point.1).powi(2);
        if d < best_d {
            best_d = d;
            best = Some(k.clone());
        }
    }
    best
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateState {
    Idle,
    Pending,
    Dragging,
    Cancelled,
}

/// What lifting the pointer means for the press.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Release {
    Tap,
    Drop,
    Nothing,
}

/// When a press turns into a drag (useTouchscreenDnd.ts sensors): touch after
/// a 200 ms hold that stays within 25 px, mouse after 8 px of travel. A touch
/// that travels farther before the hold ends is a scroll or swipe, never a
/// drag. A drag that never travels past the tap slop still ends as a tap.
#[derive(Clone, Debug)]
pub struct DragGate {
    pub state: GateState,
    pub is_touch: bool,
    pub start_pos: Pt,
    pub start_ms: u64,
    pub max_travel: f32,
}

impl Default for DragGate {
    fn default() -> Self {
        Self {
            state: GateState::Idle,
            is_touch: false,
            start_pos: (0.0, 0.0),
            start_ms: 0,
            max_travel: 0.0,
        }
    }
}

impl DragGate {
    pub const TOUCH_HOLD_MS: u64 = 200;
    pub const TOUCH_TOLERANCE_PX: f32 = 25.0;
    pub const MOUSE_DISTANCE_PX: f32 = 8.0;

    pub fn begin(&mut self, pos: Pt, t_ms: u64, touch: bool) {
        self.start_pos = pos;
        self.start_ms = t_ms;
        self.is_touch = touch;
        self.max_travel = 0.0;
        self.state = GateState::Pending;
    }

    pub fn travel(&self, pos: Pt) -> f32 {
        ((pos.0 - self.start_pos.0).powi(2) + (pos.1 - self.start_pos.1).powi(2)).sqrt()
    }

    pub fn moved(&mut self, pos: Pt, t_ms: u64) -> GateState {
        self.max_travel = self.max_travel.max(self.travel(pos));
        if self.state != GateState::Pending {
            return self.state;
        }
        if self.is_touch {
            if self.max_travel > Self::TOUCH_TOLERANCE_PX {
                self.state = GateState::Cancelled;
            } else {
                self.tick(t_ms);
            }
        } else if self.max_travel >= Self::MOUSE_DISTANCE_PX {
            self.state = GateState::Dragging;
        }
        self.state
    }

    pub fn tick(&mut self, t_ms: u64) -> GateState {
        if self.state == GateState::Pending
            && self.is_touch
            && t_ms.saturating_sub(self.start_ms) >= Self::TOUCH_HOLD_MS
        {
            self.state = GateState::Dragging;
        }
        self.state
    }

    pub fn cancel(&mut self) {
        if self.state == GateState::Pending {
            self.state = GateState::Cancelled;
        }
    }

    pub fn end(&mut self, pos: Pt, tap_slop: f32) -> Release {
        let travel = self.max_travel.max(self.travel(pos));
        match std::mem::replace(&mut self.state, GateState::Idle) {
            GateState::Pending => Release::Tap,
            GateState::Dragging if travel <= tap_slop => Release::Tap,
            GateState::Dragging => Release::Drop,
            GateState::Idle | GateState::Cancelled => Release::Nothing,
        }
    }

    pub fn is_dragging(&self) -> bool {
        self.state == GateState::Dragging
    }

    /// Pending on a touch: the hold timer needs frames even without moves.
    pub fn awaiting_hold(&self) -> bool {
        self.state == GateState::Pending && self.is_touch
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PINNED: [&str; 3] = ["auto", "settings", "visual"];
    const TRAY: [&str; 6] = ["auto", "settings", "howard", "visual", "x", "y"];

    fn drop(
        zone: Zone,
        id: &'static str,
        target: Target<&'static str>,
    ) -> DropResult<&'static str> {
        apply_drop(&PINNED, &TRAY, zone, &id, &target, 5)
    }

    #[test]
    fn dock_reorders_by_slot() {
        let r = drop(Zone::Dock, "visual", Target::Dock(0));
        assert_eq!(r.pinned, ["visual", "auto", "settings"]);
        assert_eq!(r.tray, TRAY);
        assert_eq!(
            drop(Zone::Dock, "auto", Target::Dock(9)).pinned,
            ["settings", "visual", "auto"]
        );
        assert_eq!(
            drop(Zone::Dock, "auto", Target::Dock(0)).pinned,
            PINNED,
            "onto itself"
        );
    }

    #[test]
    fn tray_reorders_onto_an_app() {
        let r = drop(Zone::Tray, "howard", Target::Tray("auto"));
        assert_eq!(r.tray, ["howard", "auto", "settings", "visual", "x", "y"]);
        assert_eq!(r.pinned, PINNED);
    }

    #[test]
    fn tray_to_dock_inserts_at_the_slot_without_duplicates() {
        let r = drop(Zone::Tray, "howard", Target::Dock(1));
        assert_eq!(r.pinned, ["auto", "howard", "settings", "visual"]);
        assert_eq!(r.tray, TRAY, "still in the tray");
        let dup = drop(Zone::Tray, "visual", Target::Dock(0));
        assert_eq!(dup.pinned, PINNED);
        assert!(!dup.full, "already pinned is not a full dock");
        let empty = apply_drop(&[], &TRAY, Zone::Tray, &"howard", &Target::Dock(0), 5);
        assert_eq!(empty.pinned, ["howard"]);
    }

    #[test]
    fn a_full_dock_takes_no_sixth_app() {
        let five = ["auto", "settings", "howard", "visual", "x"];
        let r = apply_drop(&five, &TRAY, Zone::Tray, &"y", &Target::Dock(2), 5);
        assert!(r.full);
        assert_eq!(r.pinned, five, "no gap opens");
        assert_eq!(r.tray, TRAY);
        let fifth = apply_drop(&five[..4], &TRAY, Zone::Tray, &"x", &Target::Dock(4), 5);
        assert!(!fifth.full);
        assert_eq!(fifth.pinned, five);
        let moved = apply_drop(&five, &TRAY, Zone::Dock, &"x", &Target::Dock(0), 5);
        assert!(!moved.full, "a full dock still reorders");
        assert_eq!(moved.pinned[0], "x");
        let removed = apply_drop(&five, &TRAY, Zone::Dock, &"x", &Target::Tray("y"), 5);
        assert_eq!(removed.pinned, five[..4], "and still lets apps go");
    }

    #[test]
    fn dock_to_tray_removes() {
        let r = drop(Zone::Dock, "settings", Target::Tray("settings"));
        assert_eq!(r.pinned, ["auto", "visual"]);
        assert_eq!(r.tray, TRAY);
    }

    #[test]
    fn dock_slots_are_centered() {
        let centers = |n: usize| {
            (0..n)
                .map(|i| slot_center(i, n, 360.0, 88.0))
                .collect::<Vec<_>>()
        };
        assert_eq!(centers(2), [316.0, 404.0]);
        assert_eq!(centers(5), [184.0, 272.0, 360.0, 448.0, 536.0]);
        assert_eq!(slot_at(0.0, 5, 360.0, 88.0), 0);
        assert_eq!(slot_at(310.0, 5, 360.0, 88.0), 1);
        assert_eq!(slot_at(700.0, 5, 360.0, 88.0), 4);
        assert_eq!(slot_at(700.0, 1, 360.0, 88.0), 0);
    }

    #[test]
    fn closest_by_center() {
        assert_eq!(closest::<&str>(&[], (40.0, 100.0)), None);
        let items = [
            ("auto", (0.0, 0.0)),
            ("settings", (100.0, 0.0)),
            ("visual", (200.0, 0.0)),
        ];
        assert_eq!(closest(&items, (130.0, 30.0)), Some("settings"));
    }

    #[test]
    fn touch_drag_starts_after_hold_within_tolerance() {
        let mut g = DragGate::default();
        g.begin((100.0, 100.0), 1000, true);
        assert_eq!(
            g.moved((110.0, 110.0), 1100),
            GateState::Pending,
            "14 px early: still pending"
        );
        assert!(g.awaiting_hold());
        assert_eq!(g.tick(1199), GateState::Pending, "199 ms");
        assert_eq!(g.tick(1200), GateState::Dragging, "200 ms hold");
        g.begin((100.0, 100.0), 1000, true);
        assert_eq!(
            g.moved((126.0, 100.0), 1050),
            GateState::Cancelled,
            "26 px before the hold ends is not a drag"
        );
        assert_eq!(g.tick(1300), GateState::Cancelled);
        g.begin((100.0, 100.0), 1000, true);
        assert_eq!(
            g.moved((125.0, 100.0), 1250),
            GateState::Dragging,
            "25 px is within tolerance"
        );
    }

    #[test]
    fn mouse_drag_starts_after_8px() {
        let mut g = DragGate::default();
        g.begin((100.0, 100.0), 0, false);
        assert_eq!(
            g.moved((107.0, 100.0), 5000),
            GateState::Pending,
            "time alone never starts a mouse drag"
        );
        assert!(!g.awaiting_hold());
        assert_eq!(g.tick(5000), GateState::Pending);
        assert_eq!(g.moved((108.0, 100.0), 5001), GateState::Dragging);
        assert_eq!(g.end((140.0, 100.0), 16.0), Release::Drop);
        assert_eq!(g.state, GateState::Idle);
    }

    #[test]
    fn a_still_hold_ends_as_a_tap() {
        let held = || {
            let mut g = DragGate::default();
            g.begin((100.0, 100.0), 1000, true);
            assert_eq!(g.tick(1900), GateState::Dragging);
            g
        };
        assert_eq!(held().end((100.0, 100.0), 16.0), Release::Tap);

        let mut g = held();
        g.moved((110.0, 105.0), 1950);
        assert_eq!(g.end((108.0, 100.0), 16.0), Release::Tap, "a finger rolls");

        assert_eq!(held().end((117.0, 100.0), 16.0), Release::Drop);

        let mut g = held();
        g.moved((160.0, 100.0), 1950);
        assert_eq!(
            g.end((100.0, 100.0), 16.0),
            Release::Drop,
            "dragged out and back"
        );

        let mut g = DragGate::default();
        g.begin((100.0, 100.0), 1000, true);
        g.moved((140.0, 100.0), 1050);
        assert_eq!(g.end((100.0, 100.0), 16.0), Release::Nothing, "a swipe");
    }
}
