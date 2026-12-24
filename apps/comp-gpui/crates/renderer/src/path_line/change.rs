//! How the ribbon goes from one plan to a very different one: its far end pulls back to where the
//! two part, and the new plan grows from there.

use super::{Centerline, Point, distance};

const SAMPLE_M: f64 = 0.02;
/// Two plans that are this far apart have parted.
const PARTED_M: f64 = 0.35;
const LEAST_PULL_BACK_S: f64 = 0.03;
const MOST_PULL_BACK_S: f64 = 0.08;
const PULL_BACK_M_PER_S: f64 = 40.0;
const LEAST_GROW_S: f64 = 0.08;
const MOST_GROW_S: f64 = 0.16;
const GROW_M_PER_S: f64 = 25.0;
/// How much faster than from a standstill the end sets off, so that it is seen at once.
const KICK: f64 = 1.5;

pub(super) enum Change {
    PullBack(PullBack),
    Grow(Glide),
}

/// Where the far end of the line is on its way `to`, which it reaches in `left` seconds, whatever
/// its speed is now.
#[derive(Clone, Copy)]
pub(super) struct Glide {
    to: f64,
    off: f64,
    speed: f64,
    left: f64,
}

impl Glide {
    fn new(at: f64, to: f64, left: f64) -> Self {
        let off = at - to;
        Self {
            to,
            off,
            speed: -KICK * off / left,
            left,
        }
    }

    fn pulling_back(at: f64, to: f64) -> Self {
        let left = (at - to) / PULL_BACK_M_PER_S;
        Self::new(at, to, left.clamp(LEAST_PULL_BACK_S, MOST_PULL_BACK_S))
    }

    pub(super) fn growing(at: f64, to: f64) -> Self {
        let left = (to - at).abs() / GROW_M_PER_S;
        Self::new(at, to, left.clamp(LEAST_GROW_S, MOST_GROW_S))
    }

    pub(super) fn at(&self) -> f64 {
        self.to + self.off
    }

    pub(super) fn is_over(&self) -> bool {
        self.left <= 0.0 || self.off.abs() < 1e-3
    }

    pub(super) fn step(&mut self, dt: f64) {
        if dt >= self.left {
            (self.off, self.speed, self.left) = (0.0, 0.0, 0.0);
            return;
        }
        let s = dt / self.left;
        let run = self.speed * self.left;
        let off = self.off * (1.0 + s * s * (2.0 * s - 3.0)) + run * s * (1.0 - s).powi(2);
        self.speed =
            (self.off * 6.0 * s * (s - 1.0) + run * (1.0 - s) * (1.0 - 3.0 * s)) / self.left;
        self.off = off;
        self.left -= dt;
    }

    /// The same end, now `at` this far along a line that goes on `to` there.
    pub(super) fn moved(self, at: f64, to: f64) -> Self {
        Self {
            to,
            off: at - to,
            ..self
        }
    }
}

pub(super) struct PullBack {
    pub(super) next: Centerline,
    pub(super) end: Glide,
    /// How far along the line each point of the next plan lies, as far as both go the same way.
    shared: Vec<f64>,
}

impl PullBack {
    /// From `drawn` between `start` and `end`, going on from `before` if it is already under way.
    pub(super) fn new(
        drawn: &Centerline,
        [start, end]: [f64; 2],
        next: Centerline,
        before: Option<&PullBack>,
    ) -> Self {
        let (mut at, _) = drawn.nearest_from((start - 0.5).max(0.0), next.points[0], 0.01);
        let mut shared = Vec::new();
        for &point in &next.points {
            let off = |at: f64| distance(point, drawn.at(at));
            while at < end && off(at + SAMPLE_M) < off(at) {
                at += SAMPLE_M;
            }
            if at > end || off(at) > PARTED_M {
                break;
            }
            shared.push(at);
        }
        let to = shared.last().map_or(start, |&at| at);
        let to = to.clamp(start.min(end), end);
        let end = match before {
            Some(before) => before.end.moved(end, to),
            None => Glide::pulling_back(end, to),
        };
        Self { next, end, shared }
    }

    /// How the next plan goes on from the end of `drawn`, or nothing if they part before `start`.
    pub(super) fn turn_around(
        &self,
        drawn: &Centerline,
        [start, travelled]: [f64; 2],
    ) -> Option<Turn> {
        let last = self.shared.len().checked_sub(1)?;
        if self.shared[last] <= start {
            return None;
        }
        let (parted, aside) = (drawn.at(self.shared[last]), self.next.points[last]);
        let origins = (self.next.points.iter().enumerate())
            .map(|(i, point)| match self.shared.get(i) {
                Some(&at) => drawn.at(at),
                None => [0, 1].map(|axis| point[axis] + parted[axis] - aside[axis]),
            })
            .collect();
        let along_next = |at: f64| {
            let i = self.shared.partition_point(|&shared| shared < at);
            self.next.along[i.min(self.next.along.len() - 1)]
        };
        Some(Turn {
            origins,
            end: self.next.along[last],
            start: along_next(start),
            travelled: along_next(travelled),
        })
    }
}

pub(super) struct Turn {
    /// Where each point of the next plan is drawn at first.
    pub(super) origins: Vec<Point>,
    pub(super) end: f64,
    pub(super) start: f64,
    pub(super) travelled: f64,
}

#[cfg(test)]
mod tests {
    use super::super::{APPEAR_S, PathState, Pose, ROBOT_HALF_M, SETTLED_S};
    use super::*;

    const DT: f64 = 1.0 / 60.0;
    const ROBOT: Point = [4.6, 2.6];
    const HUB: Point = [4.625, 4.035];
    const HUB_HALF_M: f64 = 0.597;
    const AROUND_A_HUB: [&[[f32; 2]]; 2] = [
        &[[4.6, 2.6], [5.8, 2.8], [6.0, 4.0], [6.0, 5.5]],
        &[[4.6, 2.6], [3.4, 2.8], [3.2, 4.0], [3.2, 5.5]],
    ];
    /// No two leave the robot the same way, and one parts from the first only at its far end.
    const PLANS: [&[[f32; 2]]; 4] = [
        AROUND_A_HUB[0],
        AROUND_A_HUB[1],
        &[[4.6, 2.6], [4.6, 1.5], [4.6, 0.3]],
        &[[4.6, 2.6], [5.8, 2.8], [7.0, 2.0], [7.6, 0.8]],
    ];
    const ELSEWHERE: &[[f32; 2]] = &[[10.0, 6.5], [12.0, 6.5], [13.5, 6.0]];
    /// Fewer than one plan takes to give way to the next: 5 to pull back and 10 to grow.
    const CHANGE_FRAMES: usize = 14;

    fn step(state: &mut PathState, dt: f64, [x, y]: Point) {
        state.step(dt, Some(Pose { x, y, heading: 0.0 }));
    }

    fn run(state: &mut PathState, seconds: f64, robot: Point) {
        for _ in 0..(seconds / DT).round() as usize {
            step(state, DT, robot);
        }
    }

    fn showing(plan: &[[f32; 2]]) -> PathState {
        let mut state = PathState::default();
        state.set_points(plan, true);
        run(&mut state, 1.0, ROBOT);
        state
    }

    /// One that went from the first plan to the second `frames` ago.
    fn changing(frames: usize) -> PathState {
        let mut state = showing(PLANS[0]);
        state.set_points(PLANS[1], true);
        run(&mut state, frames as f64 * DT, ROBOT);
        assert!(state.ribbon.change.is_some());
        state
    }

    fn visible(state: &PathState) -> Vec<Point> {
        let ribbon = &state.ribbon;
        let Some(line) = ribbon.drawn.as_ref().filter(|_| ribbon.share() > 0.0) else {
            return Vec::new();
        };
        let (start, end) = (ribbon.start.unwrap_or(0.0), ribbon.end());
        let steps = ((end - start) / 0.05).ceil() as usize;
        (0..=steps)
            .map(|i| line.at((start + i as f64 * 0.05).min(end)))
            .collect()
    }

    fn length(state: &PathState) -> f64 {
        let points = visible(state);
        points.windows(2).map(|w| distance(w[0], w[1])).sum()
    }

    fn curved(plan: &[[f32; 2]]) -> Centerline {
        Centerline::new_curved(plan).unwrap()
    }

    fn off(line: &Centerline, point: Point) -> f64 {
        (line.points.iter())
            .map(|&other| distance(other, point))
            .fold(f64::INFINITY, f64::min)
    }

    #[track_caller]
    fn assert_shows(state: &PathState, plan: &[[f32; 2]], what: &str) {
        assert_eq!(state.ribbon.share(), 1.0, "{what}");
        assert!(state.ribbon.change.is_none() && state.waiting.is_none());
        let points = visible(state);
        let end = plan[plan.len() - 1].map(f64::from);
        assert!(distance(points[points.len() - 1], end) < 0.02, "{what}");
        let line = curved(plan);
        assert!(points.iter().all(|&p| off(&line, p) < 0.02), "{what}");
    }

    #[test]
    fn a_very_different_plan_grows_from_where_it_parts_at_any_frame_rate() {
        for (from, to) in [(0, 1), (1, 0), (0, 2), (2, 1), (0, 3), (3, 0)] {
            let (old, new) = (PLANS[from], PLANS[to]);
            let lines = [old, new].map(curved);
            for fps in [45.0, 60.0, 120.0] {
                let what = format!("{from} to {to} at {fps}");
                let mut state = showing(old);
                state.set_points(new, true);
                let (mut frames, mut turned) = (0, false);
                let mut before = length(&state);
                loop {
                    step(&mut state, 1.0 / fps, ROBOT);
                    assert_eq!(state.ribbon.share(), 1.0, "{what}");
                    for point in visible(&state) {
                        let off = off(&lines[0], point).min(off(&lines[1], point));
                        assert!(off < 0.36, "{what}: {off}");
                        let in_hub = |axis: usize| (point[axis] - HUB[axis]).abs() < HUB_HALF_M;
                        assert!(!(in_hub(0) && in_hub(1)), "{what}: {point:?}");
                    }
                    let now = length(&state);
                    if turned {
                        assert!(now > before, "{what}: {before} {now}");
                    } else {
                        assert!(now < before + 0.2, "{what}: {before} {now}");
                    }
                    turned |= !matches!(state.ribbon.change, Some(Change::PullBack(_)));
                    frames += 1;
                    if state.ribbon.change.is_none() {
                        break;
                    }
                    before = now;
                }
                let seconds = f64::from(frames) / fps;
                let most = MOST_PULL_BACK_S + MOST_GROW_S + 2.0 / fps;
                assert!((0.1..most).contains(&seconds), "{what}: {seconds}");
                run(&mut state, SETTLED_S, ROBOT);
                assert_shows(&state, new, &what);
            }
        }
    }

    /// Pulls back from `old` and grows into `new` without lying anywhere else.
    #[track_caller]
    fn assert_pulls_back(old: &[[f32; 2]], new: &[[f32; 2]], robot: Point, what: &str) {
        let lines = [old, new].map(curved);
        for fps in [45.0, 60.0, 120.0] {
            let what = format!("{what} at {fps}");
            let mut state = PathState::default();
            state.set_points(old, true);
            run(&mut state, 1.0, robot);
            state.set_points(new, true);
            let mut shortest = f64::INFINITY;
            for frame in 0..(0.5 * fps) as usize {
                step(&mut state, 1.0 / fps, robot);
                if frame == 0 {
                    assert!(
                        matches!(state.ribbon.change, Some(Change::PullBack(_))),
                        "{what}"
                    );
                }
                assert_eq!(state.ribbon.share(), 1.0, "{what}");
                shortest = shortest.min(length(&state));
                for point in visible(&state) {
                    let off = off(&lines[0], point).min(off(&lines[1], point));
                    assert!(off < 0.36, "{what}: {off}");
                }
            }
            assert!(shortest < 0.3, "{what}: {shortest}");
            run(&mut state, SETTLED_S, robot);
            assert_shows(&state, new, &what);
        }
    }

    #[test]
    fn a_plan_of_any_length_that_turns_back_pulls_back() {
        for was in [0.8, 1.0, 1.5, 2.3, 4.0] {
            for will_be in [0.8, 1.0, 1.5, 2.3, 4.8] {
                for turn in [100.0f32, 140.0, 180.0] {
                    let (sin, cos) = turn.to_radians().sin_cos();
                    let toward = |length: f32, [x, y]: [f32; 2]| {
                        [0.0, 0.5, 1.0]
                            .map(|share| [4.6 + share * length * x, 2.6 + share * length * y])
                    };
                    assert_pulls_back(
                        &toward(was, [1.0, 0.0]),
                        &toward(will_be, [cos, sin]),
                        ROBOT,
                        &format!("{was} to {will_be} by {turn}"),
                    );
                }
            }
        }
    }

    #[test]
    fn a_recorded_plan_that_turns_back_and_leads_farther_pulls_back() {
        let old = [
            [14.88, 3.35],
            [15.16, 3.08],
            [15.47, 2.89],
            [15.54, 2.67],
            [15.33, 2.37],
            [14.76, 2.09],
            [14.3, 1.87],
        ];
        let new = [
            [14.95, 3.24],
            [15.05, 3.06],
            [14.99, 2.9],
            [14.81, 2.84],
            [14.65, 2.92],
            [14.58, 3.17],
            [14.55, 4.09],
            [14.71, 5.06],
            [14.97, 6.08],
            [15.33, 6.92],
        ];
        assert_pulls_back(&old, &new, [14.92, 3.29], "recorded");
    }

    #[test]
    fn a_stub_that_turns_back_under_the_robot_does_not_pull_back() {
        for fps in [45.0, 60.0, 120.0] {
            let mut state = showing(&[[4.6, 2.6], [5.3, 2.6]]);
            state.set_points(&[[4.6, 2.6], [3.9, 2.6]], true);
            for _ in 0..(0.25 * fps) as usize {
                step(&mut state, 1.0 / fps, ROBOT);
                assert!(state.ribbon.change.is_none(), "{fps}");
            }
        }
    }

    #[test]
    fn a_plan_that_differs_a_little_bends() {
        let mut state = showing(PLANS[0]);
        let nearby = &[[4.6, 2.6], [5.8, 2.9], [6.2, 4.0], [6.3, 5.4]];
        state.set_points(nearby, true);
        let before = length(&state);
        for _ in 0..CHANGE_FRAMES {
            step(&mut state, DT, ROBOT);
            assert!(state.ribbon.change.is_none());
            assert!((length(&state) - before).abs() < 0.3);
        }
        run(&mut state, SETTLED_S, ROBOT);
        assert_shows(&state, nearby, "nearby");
    }

    #[test]
    fn plans_that_flip_quickly_do_not_keep_the_line_short() {
        for frames_apart in [1, 2, 3, 6, 9, 12, 18] {
            let mut state = showing(PLANS[0]);
            let (mut long, mut short, mut most_short) = (0, 0, 0);
            for update in 1..60 {
                state.set_points(PLANS[update % 2], true);
                for _ in 0..frames_apart {
                    step(&mut state, DT, ROBOT);
                    assert_eq!(state.ribbon.share(), 1.0);
                    let is_long = length(&state) > 2.0;
                    long += usize::from(is_long);
                    short = if is_long { 0 } else { short + 1 };
                    most_short = most_short.max(short);
                }
            }
            let share = long as f64 / (59 * frames_apart) as f64;
            assert!(share > 0.4, "{frames_apart}: {share}");
            assert!(most_short < CHANGE_FRAMES, "{frames_apart}: {most_short}");
            run(&mut state, 2.0 * CHANGE_FRAMES as f64 * DT, ROBOT);
            assert!(state.ribbon.change.is_none() && state.waiting.is_none());
            run(&mut state, SETTLED_S, ROBOT);
            assert_shows(&state, PLANS[1], "after the flips");
        }
    }

    #[test]
    fn a_robot_that_jumps_away_mid_change_takes_the_ribbon_along_without_a_detour() {
        let there = ELSEWHERE[0].map(f64::from);
        let elsewhere = curved(ELSEWHERE);
        let plans = AROUND_A_HUB.map(curved);
        for frames in 0..CHANGE_FRAMES {
            for frames_until_the_plan in [0, 1, 6] {
                let what = format!("{frames}, {frames_until_the_plan}");
                let mut state = changing(frames.max(1));
                run(&mut state, f64::from(frames_until_the_plan) * DT, there);
                let was_long = length(&state);
                state.set_points(ELSEWHERE, true);
                let mut faded_out = false;
                for _ in 0..(2.0 * APPEAR_S / DT).round() as usize + 2 {
                    let before = state.ribbon.share();
                    step(&mut state, DT, there);
                    let points = visible(&state);
                    let is_new = points.iter().all(|&p| off(&elsewhere, p) < 0.02);
                    faded_out |= state.ribbon.share() == 0.0 || is_new;
                    if faded_out {
                        assert!(is_new, "{what}");
                    } else {
                        assert!(state.ribbon.share() < before, "{what}");
                        assert!(
                            points
                                .iter()
                                .all(|&p| plans.iter().any(|q| off(q, p) < 0.36)),
                            "{what}"
                        );
                        if matches!(state.ribbon.change, Some(Change::PullBack(_))) {
                            assert!(length(&state) <= was_long + ROBOT_HALF_M, "{what}");
                        }
                    }
                }
                run(&mut state, SETTLED_S, there);
                assert_shows(&state, ELSEWHERE, &what);
            }
        }
    }

    #[test]
    fn a_path_that_ends_mid_change_fades_out_and_one_that_comes_back_grows_or_fades_in() {
        for frames in 1..CHANGE_FRAMES {
            for (gone_for, back) in [(1, 1), (1, 0), (4, 1), (4, 0), (12, 1), (12, 0)] {
                let what = format!("{frames}, {gone_for}, {back}");
                let mut state = changing(frames);
                let was_pulled_back = matches!(state.ribbon.change, Some(Change::PullBack(_)));
                let was_long = length(&state);
                state.set_points(&[], true);
                for _ in 0..gone_for {
                    let before = state.ribbon.share();
                    step(&mut state, DT, ROBOT);
                    let now = state.ribbon.share();
                    assert!(now < before || now == 0.0, "{what}");
                    assert!(
                        !was_pulled_back || length(&state) <= was_long + 1e-6,
                        "{what}"
                    );
                }
                if f64::from(gone_for) * DT > APPEAR_S {
                    assert_eq!(state.ribbon.share(), 0.0, "{what}");
                }
                state.set_points(PLANS[back], true);
                run(&mut state, 0.5, ROBOT);
                assert!(state.ribbon.change.is_none(), "{what}");
                run(&mut state, SETTLED_S, ROBOT);
                assert_shows(&state, PLANS[back], &what);
            }
        }
    }

    #[test]
    fn a_route_never_pulls_back_and_fades_in_only_once_a_change_has_faded_out() {
        let fades_in = |state: &mut PathState, route: &[[f32; 2]]| {
            state.set_points(route, false);
            let route = Centerline::new(route).unwrap();
            let mut faded_out = false;
            for _ in 0..(2.0 * APPEAR_S / DT).round() as usize + 2 {
                let before = state.ribbon.share();
                step(state, DT, ROBOT);
                faded_out |= before == 0.0;
                let is_shown = visible(state).iter().all(|&p| off(&route, p) < 0.02);
                assert_eq!(is_shown, faded_out || state.ribbon.share() == 0.0);
                assert!(!faded_out || state.ribbon.change.is_none());
            }
            assert_eq!(state.ribbon.share(), 1.0);
        };
        for frames in 1..CHANGE_FRAMES {
            let mut state = changing(frames);
            fades_in(&mut state, PLANS[2]);
            fades_in(&mut state, PLANS[1]);
        }
    }

    #[test]
    fn a_change_moves_in_every_frame_and_then_all_of_it_rests() {
        let print = |state: &PathState| {
            let ribbon = &state.ribbon;
            (ribbon.start, ribbon.end(), ribbon.share())
        };
        let mut state = changing(1);
        while state.ribbon.change.is_some() {
            let before = print(&state);
            step(&mut state, DT, ROBOT);
            assert_ne!(print(&state), before);
        }
        run(&mut state, SETTLED_S, ROBOT);
        state.ribbon.mesh = None;
        let settled = print(&state);
        for _ in 0..240 {
            step(&mut state, DT, ROBOT);
            assert_eq!(print(&state), settled);
            assert!(state.ribbon.mesh.is_none());
        }
    }

    #[test]
    fn a_long_pause_in_the_frames_ends_a_change() {
        for frames in 1..CHANGE_FRAMES {
            let mut state = changing(frames);
            for _ in 0..3 {
                step(&mut state, 1.0, ROBOT);
            }
            assert_shows(&state, PLANS[1], &format!("{frames}"));
        }
    }

    #[test]
    fn whatever_comes_mid_change_the_last_plan_is_shown_in_the_end() {
        let mut seed = 7u32;
        let mut next = move |below: u32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) % below
        };
        for round in 0..300 {
            let mut state = showing(PLANS[0]);
            let mut robot = ROBOT;
            for _ in 0..12 {
                let plan = PLANS[next(4) as usize];
                let (place, points, rolling) = match next(8) {
                    0 => (robot, &[][..], true),
                    1 => (ROBOT, plan, false),
                    2 => (ELSEWHERE[0].map(f64::from), ELSEWHERE, true),
                    _ => (ROBOT, plan, true),
                };
                robot = place;
                state.set_points(points, rolling);
                let dt = 1.0 / [45.0, 60.0, 120.0][next(3) as usize];
                for _ in 0..next(12) {
                    step(&mut state, dt, robot);
                    assert!(state.ribbon.end() >= state.ribbon.start.unwrap_or(0.0));
                }
            }
            state.set_points(PLANS[round % 4], true);
            run(&mut state, 0.5, ROBOT);
            assert!(state.ribbon.change.is_none() && state.waiting.is_none());
            run(&mut state, SETTLED_S, ROBOT);
            assert_shows(&state, PLANS[round % 4], &format!("{round}"));
        }
    }

    #[test]
    fn a_robot_at_the_end_of_a_plan_that_the_line_covers_whole_can_turn_around_there() {
        let drawn = Centerline::new(&[[0.0, 0.0], [5.0, 0.0]]).unwrap();
        let next = Centerline::new(&[[1.5, 0.0], [2.0, 0.0]]).unwrap();
        let to = next.length();
        let pull_back = PullBack::new(&drawn, [1.9, 5.0], next, None);
        let turn = pull_back.turn_around(&drawn, [1.9, 2.1]).unwrap();
        assert!((turn.end - to).abs() < 1e-6 && turn.travelled <= to);
    }
}
