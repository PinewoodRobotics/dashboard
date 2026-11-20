//! Direct touches from touch displays and Sidecar iPads (macOS 27).
//!
//! AppKit delivers them only to gesture recognizers: NSResponder's
//! `touches*WithEvent:` see indirect and Touch Bar touches, never Sidecar's.
//! The window's view carries one [`DirectTouches`] and a recognizer that
//! feeds it; once the recognizer begins it owns the touches, so AppKit stops
//! turning them into clicks and scroll-wheel events for the view.

use gpui::{Pixels, Point, TouchEvent, TouchId, TouchPhase, point, px};
use objc2::{
    msg_send,
    rc::Retained,
    runtime::{AnyObject, Bool},
};
use objc2_foundation::{NSInteger, NSOperatingSystemVersion, NSPoint, NSProcessInfo, NSUInteger};
use smallvec::SmallVec;

pub(crate) const NS_TOUCH_PHASE_BEGAN: NSUInteger = 1 << 0;
pub(crate) const NS_TOUCH_PHASE_MOVED: NSUInteger = 1 << 1;
const NS_TOUCH_PHASE_STATIONARY: NSUInteger = 1 << 2;
pub(crate) const NS_TOUCH_PHASE_ENDED: NSUInteger = 1 << 3;
pub(crate) const NS_TOUCH_PHASE_CANCELLED: NSUInteger = 1 << 4;
const NS_TOUCH_TYPE_DIRECT: NSInteger = 0;
pub(crate) const NS_TOUCH_TYPE_MASK_DIRECT: NSUInteger = 1 << NS_TOUCH_TYPE_DIRECT;

/// Direct touches reach views on earlier releases only as mouse events, and
/// the recognizer's `allowedTouchTypes` defaulted to none before 27.
pub(crate) fn supported() -> bool {
    NSProcessInfo::processInfo().isOperatingSystemAtLeastVersion(NSOperatingSystemVersion {
        majorVersion: 27,
        minorVersion: 0,
        patchVersion: 0,
    })
}

fn touch_phase(phase: NSUInteger) -> Option<TouchPhase> {
    match phase {
        NS_TOUCH_PHASE_BEGAN => Some(TouchPhase::Started),
        NS_TOUCH_PHASE_MOVED => Some(TouchPhase::Moved),
        NS_TOUCH_PHASE_ENDED => Some(TouchPhase::Ended),
        NS_TOUCH_PHASE_CANCELLED => Some(TouchPhase::Cancelled),
        NS_TOUCH_PHASE_STATIONARY => None,
        _ => None,
    }
}

/// The view's bounds height and orientation, read once per AppKit event.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ViewGeometry {
    pub height: f64,
    pub flipped: bool,
}

/// `locationInView:` answers in view points, which are GPUI's logical
/// pixels on macOS, so the backing scale factor never applies here.
pub(crate) fn position_in_view(location: NSPoint, geometry: ViewGeometry) -> Point<Pixels> {
    let y = if geometry.flipped {
        location.y
    } else {
        geometry.height - location.y
    };
    point(px(location.x as f32), px(y as f32))
}

struct ActiveTouch {
    identity: Retained<AnyObject>,
    id: TouchId,
    position: Point<Pixels>,
}

/// Maps AppKit touch identities to GPUI [`TouchId`]s. NSTouch objects do not
/// persist across events and identities may be reused for later touches, so
/// every Began gets a fresh id and the mapping ends with the touch.
#[derive(Default)]
pub(crate) struct DirectTouches {
    active: Vec<ActiveTouch>,
    next_id: u64,
}

impl DirectTouches {
    pub fn is_active(&self) -> bool {
        !self.active.is_empty()
    }

    fn index_of(&self, identity: &AnyObject) -> Option<usize> {
        self.active.iter().position(|touch| {
            let equal: Bool = unsafe { msg_send![&*touch.identity, isEqual: identity] };
            equal.as_bool()
        })
    }

    /// Translates one NSTouch. `coalesced` holds the touch's coalesced
    /// samples for a move, oldest first and ending with the touch itself;
    /// each becomes its own Moved event so velocity sees every sample.
    ///
    /// # Safety
    /// `touch` and every element of `coalesced` must be NSTouch-like objects
    /// answering `type`, `phase`, `identity` and `locationInView:`, and
    /// `view` must be null or a view they can be located in.
    pub unsafe fn translate(
        &mut self,
        touch: &AnyObject,
        coalesced: &[Retained<AnyObject>],
        view: *mut AnyObject,
        geometry: ViewGeometry,
    ) -> SmallVec<[TouchEvent; 1]> {
        let mut events = SmallVec::new();
        let touch_type: NSInteger = unsafe { msg_send![touch, type] };
        if touch_type != NS_TOUCH_TYPE_DIRECT {
            return events;
        }
        let ns_phase: NSUInteger = unsafe { msg_send![touch, phase] };
        let Some(phase) = touch_phase(ns_phase) else {
            return events;
        };
        let identity: Retained<AnyObject> = unsafe { msg_send![touch, identity] };
        let locate = |touch: &AnyObject| {
            let location: NSPoint = unsafe { msg_send![touch, locationInView: view] };
            position_in_view(location, geometry)
        };
        let position = locate(touch);
        let event = |id, phase, position| TouchEvent {
            id,
            phase,
            position,
            predicted_position: None,
            force: None,
        };

        if phase == TouchPhase::Started {
            if let Some(stale) = self.index_of(&identity) {
                let stale = self.active.remove(stale);
                events.push(event(stale.id, TouchPhase::Cancelled, stale.position));
            }
            self.next_id += 1;
            let id = TouchId(self.next_id);
            self.active.push(ActiveTouch {
                identity,
                id,
                position,
            });
            events.push(event(id, TouchPhase::Started, position));
            return events;
        }

        let Some(index) = self.index_of(&identity) else {
            return events;
        };
        let id = self.active[index].id;
        match phase {
            TouchPhase::Moved => {
                for sample in coalesced.iter().map(|sample| locate(sample)) {
                    if sample != position {
                        events.push(event(id, TouchPhase::Moved, sample));
                    }
                }
                self.active[index].position = position;
                events.push(event(id, TouchPhase::Moved, position));
            }
            TouchPhase::Ended | TouchPhase::Cancelled => {
                self.active.remove(index);
                events.push(event(id, phase, position));
            }
            TouchPhase::Started => unreachable!(),
        }
        events
    }

    /// Ends every tracked touch as cancelled, for when AppKit stops reporting
    /// them without an end: the recognizer was reset or the view went away.
    pub fn cancel_all(&mut self) -> Vec<TouchEvent> {
        self.active
            .drain(..)
            .map(|touch| TouchEvent {
                id: touch.id,
                phase: TouchPhase::Cancelled,
                position: touch.position,
                predicted_position: None,
                force: None,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2::{
        class,
        rc::autoreleasepool,
        runtime::{AnyClass, ClassBuilder, Sel},
        sel,
    };
    use objc2_foundation::NSNumber;
    use std::{ffi::CStr, ptr, sync::OnceLock};

    const IDENTITY: &CStr = c"identity";
    const PHASE: &CStr = c"phase";
    const TYPE: &CStr = c"touchType";
    const X: &CStr = c"x";
    const Y: &CStr = c"y";

    fn mock_touch_class() -> &'static AnyClass {
        struct Class(&'static AnyClass);
        unsafe impl Send for Class {}
        unsafe impl Sync for Class {}
        static CLASS: OnceLock<Class> = OnceLock::new();
        CLASS
            .get_or_init(|| unsafe {
                let mut builder = ClassBuilder::new(c"GPUIMockDirectTouch", class!(NSObject))
                    .expect("mock touch class");
                builder.add_ivar::<*mut AnyObject>(IDENTITY);
                builder.add_ivar::<NSUInteger>(PHASE);
                builder.add_ivar::<NSInteger>(TYPE);
                builder.add_ivar::<f64>(X);
                builder.add_ivar::<f64>(Y);
                builder.add_method(
                    sel!(identity),
                    mock_identity as extern "C" fn(_, Sel) -> *mut AnyObject,
                );
                builder.add_method(sel!(phase), mock_phase as extern "C" fn(_, Sel) -> NSUInteger);
                builder.add_method(sel!(type), mock_type as extern "C" fn(_, Sel) -> NSInteger);
                builder.add_method(
                    sel!(locationInView:),
                    mock_location as extern "C" fn(_, Sel, *mut AnyObject) -> NSPoint,
                );
                Class(builder.register())
            })
            .0
    }

    fn ivar<T: objc2::Encode + Copy>(object: &AnyObject, name: &CStr) -> T {
        unsafe {
            *object
                .class()
                .instance_variable(name)
                .expect("mock touch ivar")
                .load::<T>(object)
        }
    }

    extern "C" fn mock_identity(this: &AnyObject, _: Sel) -> *mut AnyObject {
        ivar(this, IDENTITY)
    }
    extern "C" fn mock_phase(this: &AnyObject, _: Sel) -> NSUInteger {
        ivar(this, PHASE)
    }
    extern "C" fn mock_type(this: &AnyObject, _: Sel) -> NSInteger {
        ivar(this, TYPE)
    }
    extern "C" fn mock_location(this: &AnyObject, _: Sel, _view: *mut AnyObject) -> NSPoint {
        NSPoint::new(ivar(this, X), ivar(this, Y))
    }

    /// Identities are fresh NSNumbers on every call, so the mapping must rely
    /// on `isEqual:` rather than pointer identity, as AppKit's do.
    fn touch(finger: u32, phase: NSUInteger, x: f64, y: f64) -> Retained<AnyObject> {
        touch_of_type(finger, phase, x, y, NS_TOUCH_TYPE_DIRECT)
    }

    fn touch_of_type(
        finger: u32,
        phase: NSUInteger,
        x: f64,
        y: f64,
        touch_type: NSInteger,
    ) -> Retained<AnyObject> {
        unsafe {
            let object: Retained<AnyObject> = msg_send![mock_touch_class(), new];
            let identity = Retained::into_raw(NSNumber::new_u32(finger)).cast::<AnyObject>();
            let class = object.class();
            let set = |name: &CStr| class.instance_variable(name).expect("mock touch ivar");
            set(IDENTITY).load_ptr::<*mut AnyObject>(&object).write(identity);
            set(PHASE).load_ptr::<NSUInteger>(&object).write(phase);
            set(TYPE).load_ptr::<NSInteger>(&object).write(touch_type);
            set(X).load_ptr::<f64>(&object).write(x);
            set(Y).load_ptr::<f64>(&object).write(y);
            object
        }
    }

    const GEOMETRY: ViewGeometry = ViewGeometry {
        height: 600.0,
        flipped: false,
    };

    fn run(
        touches: &mut DirectTouches,
        touch: &AnyObject,
        coalesced: &[Retained<AnyObject>],
    ) -> Vec<(u64, TouchPhase, f32, f32)> {
        unsafe { touches.translate(touch, coalesced, ptr::null_mut(), GEOMETRY) }
            .into_iter()
            .map(|e| {
                assert!(e.predicted_position.is_none() && e.force.is_none());
                (e.id.0, e.phase, f32::from(e.position.x), f32::from(e.position.y))
            })
            .collect()
    }

    #[test]
    fn positions_flip_from_bottom_left_view_points() {
        assert_eq!(
            position_in_view(NSPoint::new(10.0, 50.0), GEOMETRY),
            point(px(10.0), px(550.0))
        );
        let flipped = ViewGeometry {
            height: 600.0,
            flipped: true,
        };
        assert_eq!(
            position_in_view(NSPoint::new(10.0, 50.0), flipped),
            point(px(10.0), px(50.0))
        );
    }

    #[test]
    fn a_finger_keeps_one_id_from_began_to_ended() {
        autoreleasepool(|_| {
            let mut touches = DirectTouches::default();
            let began = run(&mut touches, &touch(7, NS_TOUCH_PHASE_BEGAN, 10.0, 590.0), &[]);
            assert_eq!(began, vec![(1, TouchPhase::Started, 10.0, 10.0)]);
            assert!(touches.is_active());

            let moved = run(&mut touches, &touch(7, NS_TOUCH_PHASE_MOVED, 30.0, 580.0), &[]);
            assert_eq!(moved, vec![(1, TouchPhase::Moved, 30.0, 20.0)]);

            let still = run(
                &mut touches,
                &touch(7, NS_TOUCH_PHASE_STATIONARY, 30.0, 580.0),
                &[],
            );
            assert!(still.is_empty());

            let ended = run(&mut touches, &touch(7, NS_TOUCH_PHASE_ENDED, 31.0, 579.0), &[]);
            assert_eq!(ended, vec![(1, TouchPhase::Ended, 31.0, 21.0)]);
            assert!(!touches.is_active());

            let late = run(&mut touches, &touch(7, NS_TOUCH_PHASE_MOVED, 40.0, 500.0), &[]);
            assert!(late.is_empty(), "a move after the end is not a touch");
        });
    }

    #[test]
    fn two_fingers_get_distinct_ids_and_a_reused_identity_a_new_one() {
        autoreleasepool(|_| {
            let mut touches = DirectTouches::default();
            run(&mut touches, &touch(1, NS_TOUCH_PHASE_BEGAN, 100.0, 300.0), &[]);
            run(&mut touches, &touch(2, NS_TOUCH_PHASE_BEGAN, 200.0, 300.0), &[]);
            assert_eq!(
                run(&mut touches, &touch(2, NS_TOUCH_PHASE_MOVED, 210.0, 300.0), &[]),
                vec![(2, TouchPhase::Moved, 210.0, 300.0)]
            );
            assert_eq!(
                run(&mut touches, &touch(1, NS_TOUCH_PHASE_MOVED, 90.0, 300.0), &[]),
                vec![(1, TouchPhase::Moved, 90.0, 300.0)]
            );
            run(&mut touches, &touch(1, NS_TOUCH_PHASE_ENDED, 90.0, 300.0), &[]);
            assert_eq!(
                run(&mut touches, &touch(1, NS_TOUCH_PHASE_BEGAN, 50.0, 300.0), &[]),
                vec![(3, TouchPhase::Started, 50.0, 300.0)]
            );
        });
    }

    #[test]
    fn a_began_for_a_tracked_identity_cancels_the_stale_touch_first() {
        autoreleasepool(|_| {
            let mut touches = DirectTouches::default();
            run(&mut touches, &touch(4, NS_TOUCH_PHASE_BEGAN, 10.0, 10.0), &[]);
            assert_eq!(
                run(&mut touches, &touch(4, NS_TOUCH_PHASE_BEGAN, 20.0, 20.0), &[]),
                vec![
                    (1, TouchPhase::Cancelled, 10.0, 590.0),
                    (2, TouchPhase::Started, 20.0, 580.0)
                ]
            );
        });
    }

    #[test]
    fn coalesced_samples_become_moves_in_order() {
        autoreleasepool(|_| {
            let mut touches = DirectTouches::default();
            run(&mut touches, &touch(1, NS_TOUCH_PHASE_BEGAN, 0.0, 600.0), &[]);
            let main = touch(1, NS_TOUCH_PHASE_MOVED, 30.0, 600.0);
            let coalesced = [
                touch(1, NS_TOUCH_PHASE_MOVED, 10.0, 600.0),
                touch(1, NS_TOUCH_PHASE_MOVED, 20.0, 600.0),
                touch(1, NS_TOUCH_PHASE_MOVED, 30.0, 600.0),
            ];
            assert_eq!(
                run(&mut touches, &main, &coalesced),
                vec![
                    (1, TouchPhase::Moved, 10.0, 0.0),
                    (1, TouchPhase::Moved, 20.0, 0.0),
                    (1, TouchPhase::Moved, 30.0, 0.0)
                ]
            );
        });
    }

    #[test]
    fn indirect_touches_are_ignored() {
        autoreleasepool(|_| {
            let mut touches = DirectTouches::default();
            let indirect = touch_of_type(1, NS_TOUCH_PHASE_BEGAN, 0.0, 0.0, 1);
            assert!(run(&mut touches, &indirect, &[]).is_empty());
            assert!(!touches.is_active());
        });
    }

    #[test]
    fn cancel_all_ends_every_tracked_touch_at_its_last_position() {
        autoreleasepool(|_| {
            let mut touches = DirectTouches::default();
            run(&mut touches, &touch(1, NS_TOUCH_PHASE_BEGAN, 1.0, 599.0), &[]);
            run(&mut touches, &touch(2, NS_TOUCH_PHASE_BEGAN, 2.0, 598.0), &[]);
            run(&mut touches, &touch(2, NS_TOUCH_PHASE_MOVED, 5.0, 590.0), &[]);
            let cancelled: Vec<_> = touches
                .cancel_all()
                .into_iter()
                .map(|e| (e.id.0, e.phase, f32::from(e.position.y)))
                .collect();
            assert_eq!(
                cancelled,
                vec![(1, TouchPhase::Cancelled, 1.0), (2, TouchPhase::Cancelled, 10.0)]
            );
            assert!(!touches.is_active());
        });
    }
}
