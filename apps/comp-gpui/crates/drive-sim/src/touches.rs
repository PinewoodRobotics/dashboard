//! Made-up fingers on the heads-up view, timed to the parts of the run.

use protocol::PointerPhase;

/// Logical pixels of the view these fit: 1920x1080 at scale 2.
pub const VIEW: [f32; 2] = [960.0, 540.0];

struct Finger {
    /// `(time, x, y)`, with straight lines between; the first is the touch, the last the lift.
    way: &'static [(f64, f32, f32)],
}

const FINGERS: &[Finger] = &[
    // A long drag while a person drives, into the limit.
    Finger {
        way: &[(4.0, 600.0, 300.0), (4.25, 300.0, 300.0)],
    },
    // The same drag under AI, with the glide, the wait and the return.
    Finger {
        way: &[(9.6, 640.0, 280.0), (9.85, 340.0, 300.0)],
    },
    // A pinch.
    Finger {
        way: &[(12.0, 430.0, 270.0), (12.3, 330.0, 270.0)],
    },
    Finger {
        way: &[(12.0, 530.0, 270.0), (12.3, 630.0, 270.0)],
    },
    // Still dragging when a person takes over, and for two seconds after.
    Finger {
        way: &[
            (14.3, 700.0, 300.0),
            (14.7, 550.0, 300.0),
            (15.0, 480.0, 300.0),
            (17.0, 100.0, 300.0),
        ],
    },
    // While no data arrives.
    Finger {
        way: &[(19.3, 400.0, 300.0), (19.55, 520.0, 330.0)],
    },
    // The first drag again, on the parked robot.
    Finger {
        way: &[(24.9, 600.0, 300.0), (25.15, 300.0, 300.0)],
    },
    // While the field fades in.
    Finger {
        way: &[(27.1, 400.0, 300.0), (27.35, 520.0, 330.0)],
    },
    // While it fades out, held into the next change.
    Finger {
        way: &[
            (31.05, 600.0, 300.0),
            (31.3, 480.0, 300.0),
            (32.0, 480.0, 300.0),
        ],
    },
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Touch {
    pub id: u64,
    pub phase: PointerPhase,
    pub x: f32,
    pub y: f32,
}

impl Finger {
    fn at(&self, t: f64) -> Option<[f32; 2]> {
        self.way.windows(2).find_map(|leg| {
            let [(t0, x0, y0), (t1, x1, y1)] = [leg[0], leg[1]];
            let share = ((t - t0) / (t1 - t0)) as f32;
            (t0..t1)
                .contains(&t)
                .then(|| [x0 + (x1 - x0) * share, y0 + (y1 - y0) * share])
        })
    }

    fn lifted_at(&self) -> [f32; 2] {
        self.way.last().map_or([0.0; 2], |&(_, x, y)| [x, y])
    }
}

/// Where fingers are down at `t`.
pub fn fingers(t: f64) -> Vec<[f32; 2]> {
    FINGERS.iter().filter_map(|finger| finger.at(t)).collect()
}

/// What a touchscreen reports for the time from `since` to `t`.
pub fn touches(since: f64, t: f64) -> Vec<Touch> {
    let mut touches = Vec::new();
    for (index, finger) in FINGERS.iter().enumerate() {
        let mut push = |phase, [x, y]: [f32; 2]| {
            touches.push(Touch {
                id: index as u64 + 1,
                phase,
                x,
                y,
            });
        };
        match (finger.at(since), finger.at(t)) {
            (None, Some(at)) => push(PointerPhase::Down, at),
            (Some(before), Some(at)) if before != at => push(PointerPhase::Move, at),
            (Some(_), None) => {
                push(PointerPhase::Move, finger.lifted_at());
                push(PointerPhase::Up, finger.lifted_at());
            }
            _ => {}
        }
    }
    touches
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_finger_goes_down_once_and_lifts_where_it_ends() {
        let mut seen = Vec::new();
        for n in 0..36 * 60 {
            seen.extend(touches(f64::from(n) / 60.0, f64::from(n + 1) / 60.0));
        }
        for (index, finger) in FINGERS.iter().enumerate() {
            let own: Vec<_> = seen.iter().filter(|t| t.id == index as u64 + 1).collect();
            let count = |phase| own.iter().filter(|touch| touch.phase == phase).count();
            assert_eq!((count(PointerPhase::Down), count(PointerPhase::Up)), (1, 1));
            let last = own.last().unwrap();
            assert_eq!([last.x, last.y], finger.lifted_at());
            assert!(own.iter().all(|t| t.x < VIEW[0] && t.y < VIEW[1]));
        }
        assert!(fingers(0.0).is_empty());
        assert_eq!(fingers(12.1).len(), 2);
    }
}
