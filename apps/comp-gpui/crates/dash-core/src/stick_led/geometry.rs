pub const LED_COUNT: usize = 24;

pub const RING: [usize; 8] = [12, 13, 14, 15, 16, 17, 18, 19];
pub const LEFT_BUTTONS: [usize; 4] = [8, 9, 10, 11];
pub const RIGHT_BUTTONS: [usize; 4] = [20, 21, 22, 23];

/// Where each LED sits, in mm: x to the seated driver's right, y away from the driver (the way
/// the stick leans when pushed forward; the Xbox button is at about -84), z up from the top of the
/// base, origin at the centre of the base ring. Approximate, from `.specs/flightstick/led-map.json`
/// (about 10 mm on the base, 25 mm on grip heights). Replace with measured values when there are
/// some.
pub const LED_POSITIONS_MM: [[f32; 3]; LED_COUNT] = [
    [37.0, 0.0, 146.0],
    [26.0, 0.0, 115.0],
    [-13.0, 0.0, 111.0],
    [-26.0, 0.0, 142.0],
    [-30.0, 0.0, 175.0],
    // 5 and 6 showed nothing in the mapping photos; these are estimates that close the grip loop
    // across the top, evenly spaced between 7 and 4.
    [-7.0, 0.0, 180.0],
    [17.0, 0.0, 180.0],
    [40.0, 0.0, 175.0],
    [-79.0, -4.0, 0.0],
    [-79.0, -22.0, 0.0],
    [-79.0, -42.0, 0.0],
    [-80.0, -61.0, 0.0],
    [-24.0, 27.0, 0.0],
    [24.0, 24.0, 0.0],
    [28.0, 14.0, 0.0],
    [28.0, -10.0, 0.0],
    [13.0, -30.0, 0.0],
    [-11.0, -30.0, 0.0],
    [-28.0, -10.0, 0.0],
    [-29.0, 15.0, 0.0],
    [78.0, -1.0, 0.0],
    [78.0, -18.0, 0.0],
    [80.0, -36.0, 0.0],
    [82.0, -55.0, 0.0],
];

/// Compass bearing of each `RING` LED seen from above, from the LED map: 0 away from the driver,
/// 90 to their right, clockwise.
pub const RING_BEARING_DEG: [f32; 8] = [318.0, 45.0, 63.0, 110.0, 157.0, 200.0, 250.0, 297.0];

/// The grip edge light, one closed loop round the stick head as the driver sees it: down the left
/// edge, along the bottom, up the right edge and back across the top.
pub const GRIP_LOOP: [usize; 8] = [4, 3, 2, 1, 0, 7, 6, 5];

pub fn distance_from_base_mm(led: usize) -> f32 {
    let [x, y, z] = LED_POSITIONS_MM[led];
    (x * x + y * y + z * z).sqrt()
}

pub fn farthest_mm() -> f32 {
    (0..LED_COUNT)
        .map(distance_from_base_mm)
        .fold(0.0, f32::max)
}

/// Seen from above, counter-clockwise from the driver's right: 90 degrees points away from the
/// driver, which is where pushing the stick forward points.
pub fn ring_angle(led: usize) -> f32 {
    match RING.iter().position(|&r| r == led) {
        Some(slot) => (90.0 - RING_BEARING_DEG[slot]).to_radians(),
        None => {
            let [x, y, _] = LED_POSITIONS_MM[led];
            y.atan2(x)
        }
    }
}

pub fn x_mm(led: usize) -> f32 {
    LED_POSITIONS_MM[led][0]
}

pub fn x_range_mm() -> (f32, f32) {
    (0..LED_COUNT)
        .map(x_mm)
        .fold((f32::MAX, f32::MIN), |(lo, hi), x| (lo.min(x), hi.max(x)))
}

fn gap_mm(a: [f32; 3], b: [f32; 3]) -> f32 {
    let [dx, dy, dz] = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    (dx * dx + dy * dy + dz * dz).sqrt()
}

/// How far round `GRIP_LOOP` each LED sits, in mm from the first, and the loop's length.
pub fn grip_loop_mm() -> ([f32; GRIP_LOOP.len()], f32) {
    let at = |n: usize| LED_POSITIONS_MM[GRIP_LOOP[n % GRIP_LOOP.len()]];
    let mut along = [0.0; GRIP_LOOP.len()];
    for n in 1..GRIP_LOOP.len() {
        along[n] = along[n - 1] + gap_mm(at(n - 1), at(n));
    }
    let last = GRIP_LOOP.len() - 1;
    (along, along[last] + gap_mm(at(last), at(0)))
}

/// From a point `head` mm round the grip loop to the LED `along` mm round it, the short way,
/// positive in loop order.
pub fn grip_loop_offset(along: f32, head: f32, length: f32) -> f32 {
    (along - head + length / 2.0).rem_euclid(length) - length / 2.0
}

pub fn grip_loop_point(head: f32) -> [f32; 3] {
    let (along, length) = grip_loop_mm();
    let head = head.rem_euclid(length);
    let n = along.iter().rposition(|&a| a <= head).unwrap_or(0);
    let (a, b) = (
        LED_POSITIONS_MM[GRIP_LOOP[n]],
        LED_POSITIONS_MM[GRIP_LOOP[(n + 1) % GRIP_LOOP.len()]],
    );
    let span = along.get(n + 1).copied().unwrap_or(length) - along[n];
    let t = (head - along[n]) / span;
    [0, 1, 2].map(|c| a[c] + (b[c] - a[c]) * t)
}

/// The LEDs nearest a 1-based HID button, with how strongly each shows its press.
pub fn button_leds(button: u8) -> &'static [(usize, f32)] {
    match button {
        1 => &[(8, 1.0)],
        2 => &[(9, 1.0)],
        3 => &[(10, 1.0)],
        4 => &[(11, 1.0)],
        5 => &[(20, 1.0)],
        6 => &[(21, 1.0)],
        7 => &[(22, 1.0)],
        8 => &[(23, 1.0)],
        9 | 10 => &[(8, 1.0), (9, 0.4)],
        11 | 12 => &[(20, 1.0), (21, 0.4)],
        13 => &[(17, 1.0), (18, 0.5)],
        14 => &[(16, 1.0), (15, 0.5)],
        15 => &[(2, 0.8), (1, 0.8)],
        16 => &[(3, 1.0), (2, 0.5)],
        17 => &[(0, 1.0), (1, 0.5)],
        18 => &[(2, 1.0), (1, 1.0), (3, 0.45), (0, 0.45)],
        19 => &[(4, 1.0), (3, 0.5), (5, 0.5)],
        20 => &[(16, 1.0), (17, 1.0)],
        21 => &[(17, 1.0)],
        22 => &[(16, 1.0)],
        23 => &[(16, 0.7), (17, 0.7)],
        _ => &[],
    }
}

pub const TWIST_RIGHT: [(usize, f32); 4] = [(1, 0.45), (0, 0.8), (7, 1.0), (6, 0.45)];
pub const TWIST_LEFT: [(usize, f32); 4] = [(2, 0.45), (3, 0.8), (4, 1.0), (5, 0.45)];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spread_reaches_ring_then_buttons_then_grip() {
        let max = |leds: &[usize]| {
            leds.iter()
                .map(|&i| distance_from_base_mm(i))
                .fold(0.0, f32::max)
        };
        let min = |leds: &[usize]| {
            leds.iter()
                .map(|&i| distance_from_base_mm(i))
                .fold(f32::MAX, f32::min)
        };
        let buttons: Vec<usize> = LEFT_BUTTONS.iter().chain(&RIGHT_BUTTONS).copied().collect();
        assert!(max(&RING) < min(&buttons));
        assert!(max(&buttons) < min(&GRIP_LOOP));
    }

    #[test]
    fn ring_runs_clockwise_from_far_left() {
        let deg = |i: usize| ring_angle(i).to_degrees().rem_euclid(360.0);
        assert!((90.0..180.0).contains(&deg(12)));
        assert!((0.0..90.0).contains(&deg(13)));
        assert!((180.0..270.0).contains(&deg(17)));
        for pair in RING.windows(2) {
            let step = (deg(pair[0]) - deg(pair[1])).rem_euclid(360.0);
            assert!(step > 0.0 && step < 90.0, "{pair:?} steps {step}");
        }
    }

    #[test]
    fn ring_bearings_match_the_positions() {
        for (slot, &i) in RING.iter().enumerate() {
            let [x, y, _] = LED_POSITIONS_MM[i];
            let from_xy = x.atan2(y).to_degrees().rem_euclid(360.0);
            let off = (from_xy - RING_BEARING_DEG[slot] + 180.0).rem_euclid(360.0) - 180.0;
            assert!(
                off.abs() < 6.0,
                "LED {i}: {from_xy} vs {}",
                RING_BEARING_DEG[slot]
            );
        }
    }

    #[test]
    fn far_side_is_positive_y() {
        let y = |i: usize| LED_POSITIONS_MM[i][1];
        assert!(y(12) > 0.0 && y(13) > 0.0, "12 and 13 are on the far side");
        assert!(y(16) < 0.0 && y(17) < 0.0, "16 and 17 face the driver");
        assert!(
            y(11) < y(8) && y(23) < y(20),
            "B4 and B8 are nearest the driver"
        );
    }

    #[test]
    fn grip_loop_holds_every_grip_led_once() {
        let mut looped = GRIP_LOOP;
        looped.sort();
        assert_eq!(looped, [0, 1, 2, 3, 4, 5, 6, 7]);
    }

    #[test]
    fn leds_5_and_6_close_the_loop_across_the_top() {
        let at = |i: usize| LED_POSITIONS_MM[i];
        let (x, z) = (|i: usize| at(i)[0], |i: usize| at(i)[2]);
        assert!(
            x(4) < x(5) && x(5) < x(6) && x(6) < x(7),
            "6 nearer 7, 5 nearer 4"
        );
        for i in [5, 6] {
            assert!(z(i) >= z(4).max(z(7)), "LED {i} sits on the top");
            assert_eq!(at(i)[1], at(4)[1]);
        }
        let (along, length) = grip_loop_mm();
        assert!(along.windows(2).all(|w| w[1] > w[0]));
        let top = [along[6] - along[5], along[7] - along[6], length - along[7]];
        let (lo, hi) = top
            .iter()
            .fold((f32::MAX, 0.0f32), |(lo, hi), &g| (lo.min(g), hi.max(g)));
        assert!(hi < 1.1 * lo, "evenly spaced across the top: {top:?}");
        let gaps: Vec<f32> = (0..GRIP_LOOP.len())
            .map(|n| along.get(n + 1).copied().unwrap_or(length) - along[n])
            .collect();
        assert!(
            gaps.iter().all(|&g| (15.0..45.0).contains(&g)),
            "no jump round the loop: {gaps:?}"
        );
    }

    #[test]
    fn grip_loop_point_runs_through_each_led() {
        let (along, length) = grip_loop_mm();
        for (n, &i) in GRIP_LOOP.iter().enumerate() {
            let p = grip_loop_point(along[n]);
            assert!(gap_mm(p, LED_POSITIONS_MM[i]) < 1e-3, "LED {i}");
        }
        let wrapped = grip_loop_point(length + along[3]);
        assert!(gap_mm(wrapped, LED_POSITIONS_MM[GRIP_LOOP[3]]) < 1e-3);
        assert!((grip_loop_offset(along[7], along[0], length) + (length - along[7])).abs() < 1e-3);
    }
}
