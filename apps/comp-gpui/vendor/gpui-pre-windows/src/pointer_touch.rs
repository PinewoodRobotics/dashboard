//! Tracks touchscreen contacts and turns them into [`TouchEvent`]s. Uses no
//! Win32 types, so `tools/touch-inject` can run its tests on any platform.

use gpui::{Pixels, Point, TouchEvent, TouchId, TouchPhase, point, px};

#[derive(Clone, Copy, Debug)]
pub(crate) enum PointerMessage {
    Down,
    Update,
    Up,
}

pub(crate) fn touch_phase(message: PointerMessage, in_contact: bool, canceled: bool) -> TouchPhase {
    match message {
        _ if canceled => TouchPhase::Cancelled,
        PointerMessage::Down => TouchPhase::Started,
        PointerMessage::Update if in_contact => TouchPhase::Moved,
        // The finger lifted without its WM_POINTERUP reaching this window.
        PointerMessage::Update => TouchPhase::Cancelled,
        PointerMessage::Up => TouchPhase::Ended,
    }
}

/// Converts physical screen pixels, which are negative on displays left of or
/// above the primary one, to a position in the window.
pub(crate) fn position_in_client(
    screen: (i32, i32),
    client_origin: (i32, i32),
    scale_factor: f32,
) -> Point<Pixels> {
    point(
        px((screen.0 - client_origin.0) as f32 / scale_factor),
        px((screen.1 - client_origin.1) as f32 / scale_factor),
    )
}

struct ActiveTouch {
    pointer_id: u32,
    id: TouchId,
    position: Point<Pixels>,
}

impl ActiveTouch {
    fn event(&self, phase: TouchPhase) -> TouchEvent {
        TouchEvent {
            id: self.id,
            phase,
            position: self.position,
            predicted_position: None,
            force: None,
        }
    }
}

/// Maps Windows pointer ids, which are reused, to [`TouchId`]s, which are not.
#[derive(Default)]
pub(crate) struct PointerTouches {
    active: Vec<ActiveTouch>,
    next_id: u64,
}

impl PointerTouches {
    pub fn is_active(&self) -> bool {
        !self.active.is_empty()
    }

    pub fn contains(&self, pointer_id: u32) -> bool {
        self.active
            .iter()
            .any(|touch| touch.pointer_id == pointer_id)
    }

    /// Translates one pointer message. `samples` holds the positions coalesced
    /// into it, oldest first and ending with the current one.
    pub fn translate(
        &mut self,
        pointer_id: u32,
        phase: TouchPhase,
        samples: &[Point<Pixels>],
    ) -> Vec<TouchEvent> {
        let Some(&position) = samples.last() else {
            return Vec::new();
        };
        if phase == TouchPhase::Started {
            let mut events = self.cancel_where(|id| id == pointer_id);
            self.next_id += 1;
            let touch = ActiveTouch {
                pointer_id,
                id: TouchId(self.next_id),
                position,
            };
            events.push(touch.event(phase));
            self.active.push(touch);
            return events;
        }
        if phase == TouchPhase::Cancelled {
            return self.cancel_where(|id| id == pointer_id);
        }

        let Some(index) = self
            .active
            .iter()
            .position(|touch| touch.pointer_id == pointer_id)
        else {
            return Vec::new();
        };
        if phase == TouchPhase::Ended {
            let mut touch = self.active.remove(index);
            touch.position = position;
            return vec![touch.event(phase)];
        }
        let touch = &mut self.active[index];
        let mut events = Vec::new();
        for &sample in samples {
            // Windows repeats a resting finger's position while another moves.
            if sample != touch.position {
                touch.position = sample;
                events.push(touch.event(phase));
            }
        }
        events
    }

    /// Ends the touches whose pointer id matches as cancelled, where they were
    /// last seen.
    pub fn cancel_where(&mut self, matches: impl Fn(u32) -> bool) -> Vec<TouchEvent> {
        self.active
            .extract_if(.., |touch| matches(touch.pointer_id))
            .map(|touch| touch.event(TouchPhase::Cancelled))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use TouchPhase::{Cancelled, Ended, Moved, Started};

    fn at(x: f32, y: f32) -> Point<Pixels> {
        point(px(x), px(y))
    }

    fn summary(events: Vec<TouchEvent>) -> Vec<(u64, TouchPhase, Point<Pixels>)> {
        events
            .into_iter()
            .map(|event| (event.id.0, event.phase, event.position))
            .collect()
    }

    #[test]
    fn a_tap_starts_and_ends_one_touch() {
        let mut touches = PointerTouches::default();
        let down = touches.translate(7, Started, &[at(10., 20.)]);
        assert_eq!(summary(down), [(1, Started, at(10., 20.))]);
        assert!(touches.is_active());
        let up = touches.translate(7, Ended, &[at(11., 20.)]);
        assert_eq!(summary(up), [(1, Ended, at(11., 20.))]);
        assert!(!touches.is_active());
    }

    #[test]
    fn fingers_are_independent_and_reused_pointer_ids_get_new_touch_ids() {
        let mut touches = PointerTouches::default();
        touches.translate(1, Started, &[at(0., 0.)]);
        touches.translate(2, Started, &[at(50., 0.)]);
        let moved = touches.translate(2, Moved, &[at(60., 0.)]);
        assert_eq!(summary(moved), [(2, Moved, at(60., 0.))]);
        touches.translate(1, Ended, &[at(0., 0.)]);
        assert!(touches.contains(2));
        let again = touches.translate(1, Started, &[at(5., 5.)]);
        assert_eq!(summary(again), [(3, Started, at(5., 5.))]);
    }

    #[test]
    fn coalesced_samples_become_moves_and_repeats_are_dropped() {
        let mut touches = PointerTouches::default();
        touches.translate(1, Started, &[at(0., 0.)]);
        let moved = touches.translate(1, Moved, &[at(0., 0.), at(1., 0.), at(1., 0.), at(3., 0.)]);
        assert_eq!(
            summary(moved),
            [(1, Moved, at(1., 0.)), (1, Moved, at(3., 0.))]
        );
        assert!(touches.translate(1, Moved, &[at(3., 0.)]).is_empty());
    }

    #[test]
    fn a_cancelled_touch_ends_where_it_was_and_stays_silent() {
        let mut touches = PointerTouches::default();
        touches.translate(1, Started, &[at(0., 0.)]);
        touches.translate(1, Moved, &[at(4., 4.)]);
        let cancelled = touches.translate(1, Cancelled, &[at(-999., 0.)]);
        assert_eq!(summary(cancelled), [(1, Cancelled, at(4., 4.))]);
        assert!(touches.translate(1, Moved, &[at(9., 9.)]).is_empty());
        assert!(touches.translate(1, Ended, &[at(9., 9.)]).is_empty());
        assert!(touches.cancel_where(|_| true).is_empty());
    }

    #[test]
    fn a_second_down_cancels_the_touch_whose_up_was_lost() {
        let mut touches = PointerTouches::default();
        touches.translate(1, Started, &[at(1., 1.)]);
        let down = touches.translate(1, Started, &[at(2., 2.)]);
        assert_eq!(
            summary(down),
            [(1, Cancelled, at(1., 1.)), (2, Started, at(2., 2.))]
        );
    }

    #[test]
    fn cancel_where_only_takes_matching_pointers() {
        let mut touches = PointerTouches::default();
        touches.translate(1, Started, &[at(1., 0.)]);
        touches.translate(2, Started, &[at(2., 0.)]);
        touches.translate(3, Started, &[at(3., 0.)]);
        let cancelled = touches.cancel_where(|id| id != 2);
        assert_eq!(
            summary(cancelled),
            [(1, Cancelled, at(1., 0.)), (3, Cancelled, at(3., 0.))]
        );
        assert!(touches.contains(2));
    }

    #[test]
    fn phases_follow_the_message_unless_the_contact_is_gone() {
        use PointerMessage::{Down, Up, Update};
        assert_eq!(touch_phase(Down, true, false), Started);
        assert_eq!(touch_phase(Update, true, false), Moved);
        assert_eq!(touch_phase(Update, false, false), Cancelled);
        assert_eq!(touch_phase(Up, false, false), Ended);
        for message in [Down, Update, Up] {
            assert_eq!(touch_phase(message, true, true), Cancelled);
        }
    }

    #[test]
    fn positions_are_relative_to_the_window_and_unscaled() {
        assert_eq!(position_in_client((300, 150), (0, 0), 1.5), at(200., 100.));
        assert_eq!(position_in_client((2980, 40), (2880, 0), 1.), at(100., 40.));
        assert_eq!(
            position_in_client((-1900, -1000), (-1920, -1080), 1.25),
            at(16., 64.)
        );
        assert_eq!(position_in_client((-1, 5), (0, 0), 2.), at(-0.5, 2.5));
    }
}
