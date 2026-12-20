//! The planned path the heads-up view draws: the next few seconds of driving, from the robot on.
//! A robot's planner sends it as a rolling path (`/dash/path`); for a timed route the robot
//! follows, such as the selected auto, [`RouteAhead`] cuts the same out of the route.

pub const HORIZON_S: f64 = 3.0;
/// The points of a rolling path are this far apart in time, the first one where the robot is.
pub const POINT_EVERY_S: f64 = 0.2;
pub const POINTS: usize = 16;
pub const UPDATE_HZ: f64 = 10.0;

/// Farther than this from its route, the robot is not following it.
const ON_ROUTE_M: f64 = 0.75;
/// How far past where the robot was it is looked for, so that a route that crosses itself is not
/// cut short at the crossing.
const SEARCH_AHEAD_S: f64 = 1.0;
/// Samples this much farther away than the nearest are as near, so that the clock decides where
/// a robot is that stands still on its route.
const TIE_M: f64 = 0.05;

#[derive(Clone, Debug, Default)]
pub struct RouteAhead {
    reached: Option<usize>,
}

impl RouteAhead {
    /// The part of `route`, one sample every `dt` seconds, that the robot at `robot` drives in the
    /// next [`HORIZON_S`], `elapsed_s` after the route began. It starts at most one update behind
    /// the robot and moves on only [`UPDATE_HZ`] times a second. Empty while the robot is off the
    /// route.
    pub fn window<'a>(
        &mut self,
        route: &'a [[f32; 2]],
        dt: f64,
        robot: [f64; 2],
        elapsed_s: f64,
    ) -> &'a [[f32; 2]] {
        if route.len() < 2 || dt.is_nan() || dt <= 0.0 {
            return &[];
        }
        let last = route.len() - 1;
        let from = self.reached.unwrap_or(0).min(last);
        let distance = |i: usize| {
            let [x, y] = route[i].map(f64::from);
            (x - robot[0]).hypot(y - robot[1])
        };
        let nearest_up_to = |to: usize| {
            let nearest = (from..=to).map(distance).fold(f64::INFINITY, f64::min);
            (nearest <= ON_ROUTE_M).then_some((to, nearest))
        };
        let found = match self.reached {
            Some(_) => nearest_up_to((from + (SEARCH_AHEAD_S / dt).ceil() as usize).min(last)),
            None => None,
        };
        let Some((to, nearest)) = found.or_else(|| nearest_up_to(last)) else {
            return &[];
        };
        let by_clock = (elapsed_s.max(0.0) / dt).round() as usize;
        let reached = (from..=to)
            .filter(|&i| distance(i) <= nearest + TIE_M)
            .min_by_key(|&i| i.abs_diff(by_clock))
            .unwrap_or(from);
        self.reached = Some(reached);
        let step = (1.0 / UPDATE_HZ / dt).round().max(1.0) as usize;
        let start = reached / step * step;
        let end = (start + (HORIZON_S / dt).round() as usize + 1).min(route.len());
        if end - start < 2 {
            &[]
        } else {
            &route[start..end]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f64 = 0.02;

    fn route(through: &[[f64; 2]], speed: f64, wait_s: f64) -> Vec<[f32; 2]> {
        let mut samples = Vec::new();
        for pair in through.windows(2) {
            let [a, b] = [pair[0], pair[1]];
            for _ in 0..(wait_s / DT).round() as usize {
                samples.push(a.map(|c| c as f32));
            }
            let steps = ((b[0] - a[0]).hypot(b[1] - a[1]) / speed / DT).round() as usize;
            for k in 0..steps {
                let t = k as f64 / steps as f64;
                samples.push([0, 1].map(|i| (a[i] + (b[i] - a[i]) * t) as f32));
            }
        }
        samples.push(through[through.len() - 1].map(|c| c as f32));
        samples
    }

    fn x_range(window: &[[f32; 2]]) -> [f32; 2] {
        [window[0][0], window[window.len() - 1][0]]
    }

    #[test]
    fn the_window_is_the_next_three_seconds_from_the_robot() {
        let route = route(&[[0.0, 0.0], [20.0, 0.0]], 2.0, 0.0);
        let mut ahead = RouteAhead::default();
        let [first, last] = x_range(ahead.window(&route, DT, [5.0, 0.1], 2.5));
        assert!((4.8..=5.0).contains(&first), "{first}");
        assert!((last - (first + 6.0)).abs() < 0.05, "{last}");
    }

    #[test]
    fn it_moves_on_ten_times_a_second_and_only_forward() {
        let route = route(&[[0.0, 0.0], [20.0, 0.0]], 2.0, 0.0);
        let mut ahead = RouteAhead::default();
        let mut starts = Vec::new();
        for i in 0..=200 {
            let x = f64::from(i) * 0.01;
            let window = ahead.window(&route, DT, [x, 0.0], x / 2.0);
            if starts.last() != Some(&window[0][0]) {
                starts.push(window[0][0]);
            }
        }
        assert_eq!(starts.len(), 11, "{starts:?}");
        for pair in starts.windows(2) {
            assert!((pair[1] - pair[0] - 0.2).abs() < 1e-4, "{starts:?}");
        }
        let back = ahead.window(&route, DT, [1.8, 0.0], 0.0);
        assert!((back[0][0] - 2.0).abs() < 1e-4, "{}", back[0][0]);
    }

    #[test]
    fn a_robot_off_its_route_has_no_window_until_it_is_back() {
        let route = route(&[[0.0, 0.0], [20.0, 0.0]], 2.0, 0.0);
        let mut ahead = RouteAhead::default();
        assert!(!ahead.window(&route, DT, [3.0, 0.0], 1.5).is_empty());
        assert!(ahead.window(&route, DT, [3.4, 1.0], 1.7).is_empty());
        let [first, _] = x_range(ahead.window(&route, DT, [3.6, 0.2], 1.8));
        assert!((3.4..=3.6).contains(&first), "{first}");
        assert!(
            RouteAhead::default()
                .window(&route, DT, [f64::NAN, 0.0], 0.0)
                .is_empty()
        );
    }

    #[test]
    fn a_robot_that_got_far_along_unseen_is_found_again() {
        let route = route(&[[0.0, 0.0], [20.0, 0.0]], 2.0, 0.0);
        let mut ahead = RouteAhead::default();
        for k in 0..=15 {
            let t = f64::from(k) * 0.1;
            ahead.window(&route, DT, [t * 2.0, 0.0], t);
        }
        let [first, _] = x_range(ahead.window(&route, DT, [6.0, 0.0], 3.0));
        assert!((5.8..=6.0).contains(&first), "{first}");
    }

    #[test]
    fn a_crossing_ahead_is_not_taken_for_where_the_robot_is() {
        let route = route(
            &[[0.0, 0.0], [4.0, 0.0], [4.0, 2.0], [2.0, 2.0], [2.0, -2.0]],
            2.0,
            0.0,
        );
        let mut ahead = RouteAhead::default();
        ahead.window(&route, DT, [1.5, 0.0], 0.75);
        let window = ahead.window(&route, DT, [2.0, 0.0], 1.0);
        assert!((window[0][0] - 2.0).abs() < 0.25 && window[1][1] == 0.0);
        for k in 11..50 {
            let t = f64::from(k) * 0.1;
            let [x, y] = route[(t / DT).round() as usize].map(f64::from);
            ahead.window(&route, DT, [x, y], t);
        }
        let window = ahead.window(&route, DT, [2.0, 0.0], 5.0);
        assert!(window[1][1] < 0.0, "{:?}", window[1]);
    }

    #[test]
    fn a_robot_that_stands_still_on_its_route_is_placed_by_the_clock() {
        let route = route(&[[0.0, 0.0], [4.0, 0.0], [8.0, 0.0]], 2.0, 2.0);
        let mut ahead = RouteAhead::default();
        let at = |ahead: &mut RouteAhead, x: f64, t: f64| ahead.window(&route, DT, [x, 0.0], t);
        assert_eq!(x_range(at(&mut ahead, 0.0, 0.0)), [0.0, 2.0]);
        let mut window = &[][..];
        for (i, point) in route.iter().enumerate().take(231).skip(1) {
            window = at(&mut ahead, f64::from(point[0]), i as f64 * DT);
        }
        let [first, last] = x_range(window);
        assert_eq!(first, 4.0);
        assert!((last - 7.2).abs() < 0.05, "{last}");
    }

    #[test]
    fn the_window_shrinks_to_the_end_of_the_route_and_then_goes() {
        let route = route(&[[0.0, 0.0], [4.0, 0.0]], 2.0, 0.0);
        let mut ahead = RouteAhead::default();
        let [_, last] = x_range(ahead.window(&route, DT, [3.0, 0.0], 1.5));
        assert_eq!(last, 4.0);
        assert!(ahead.window(&route, DT, [4.0, 0.0], 2.0).is_empty());
    }
}
