pub const LED_COUNT: usize = 24;

pub const RING: [usize; 8] = [12, 13, 14, 15, 16, 17, 18, 19];
pub const GRIP_STRIP: [usize; 6] = [4, 3, 2, 1, 0, 7];
pub const LEFT_BUTTONS: [usize; 4] = [8, 9, 10, 11];
pub const RIGHT_BUTTONS: [usize; 4] = [20, 21, 22, 23];

/// Where each LED sits, in mm: x to the seated driver's right, y away from the driver (the way
/// the stick leans when pushed forward; the Xbox button is at about -84), z up from the top of the
/// base, origin at the centre of the base ring. Approximate, from `.specs/flightstick/led-map.json`
/// (about 10 mm on the base, 25 mm on grip heights). Replace with measured values when there are
/// some. `None`: the LED lights nothing visible and stays off.
pub const LED_POSITIONS_MM: [Option<[f32; 3]>; LED_COUNT] = [
    Some([37.0, 0.0, 146.0]),
    Some([26.0, 0.0, 115.0]),
    Some([-13.0, 0.0, 111.0]),
    Some([-26.0, 0.0, 142.0]),
    Some([-30.0, 0.0, 175.0]),
    None,
    None,
    Some([40.0, 0.0, 175.0]),
    Some([-79.0, -4.0, 0.0]),
    Some([-79.0, -22.0, 0.0]),
    Some([-79.0, -42.0, 0.0]),
    Some([-80.0, -61.0, 0.0]),
    Some([-24.0, 27.0, 0.0]),
    Some([24.0, 24.0, 0.0]),
    Some([28.0, 14.0, 0.0]),
    Some([28.0, -10.0, 0.0]),
    Some([13.0, -30.0, 0.0]),
    Some([-11.0, -30.0, 0.0]),
    Some([-28.0, -10.0, 0.0]),
    Some([-29.0, 15.0, 0.0]),
    Some([78.0, -1.0, 0.0]),
    Some([78.0, -18.0, 0.0]),
    Some([80.0, -36.0, 0.0]),
    Some([82.0, -55.0, 0.0]),
];

/// Compass bearing of each `RING` LED seen from above, from the LED map: 0 away from the driver,
/// 90 to their right, clockwise.
pub const RING_BEARING_DEG: [f32; 8] = [318.0, 45.0, 63.0, 110.0, 157.0, 200.0, 250.0, 297.0];

/// The grip strip as a closed loop, clockwise as the driver sees it: across the top from 4 to 7,
/// down the right edge, along the bottom and up the left edge.
pub const GRIP_LOOP: [usize; 6] = [4, 7, 0, 1, 2, 3];

pub fn visible(led: usize) -> bool {
    LED_POSITIONS_MM[led].is_some()
}

pub fn distance_from_base_mm(led: usize) -> f32 {
    LED_POSITIONS_MM[led].map_or(0.0, |[x, y, z]| (x * x + y * y + z * z).sqrt())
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
        None => LED_POSITIONS_MM[led].map_or(0.0, |[x, y, _]| y.atan2(x)),
    }
}

pub fn x_mm(led: usize) -> f32 {
    LED_POSITIONS_MM[led].map_or(0.0, |[x, _, _]| x)
}

pub fn x_range_mm() -> (f32, f32) {
    (0..LED_COUNT)
        .filter(|&i| visible(i))
        .map(x_mm)
        .fold((f32::MAX, f32::MIN), |(lo, hi), x| (lo.min(x), hi.max(x)))
}

/// How far along `leds` each one sits, in mm from the first, and the path's length (back to the
/// first when `closed`).
pub fn path_mm<const N: usize>(leds: [usize; N], closed: bool) -> ([f32; N], f32) {
    let at = |i: usize| LED_POSITIONS_MM[leds[i]].unwrap_or_default();
    let gap = |a: [f32; 3], b: [f32; 3]| {
        let [dx, dy, dz] = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        (dx * dx + dy * dy + dz * dz).sqrt()
    };
    let mut along = [0.0; N];
    for i in 1..N {
        along[i] = along[i - 1] + gap(at(i - 1), at(i));
    }
    let length = along[N - 1] + if closed { gap(at(N - 1), at(0)) } else { 0.0 };
    (along, length)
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
        19 => &[(4, 1.0), (3, 0.5)],
        20 => &[(16, 1.0), (17, 1.0)],
        21 => &[(17, 1.0)],
        22 => &[(16, 1.0)],
        23 => &[(16, 0.7), (17, 0.7)],
        _ => &[],
    }
}

pub const TWIST_RIGHT: [(usize, f32); 3] = [(1, 0.45), (0, 0.8), (7, 1.0)];
pub const TWIST_LEFT: [(usize, f32); 3] = [(2, 0.45), (3, 0.8), (4, 1.0)];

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
        assert!(max(&buttons) < min(&GRIP_STRIP));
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
            let [x, y, _] = LED_POSITIONS_MM[i].unwrap();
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
        let y = |i: usize| LED_POSITIONS_MM[i].unwrap()[1];
        assert!(y(12) > 0.0 && y(13) > 0.0, "12 and 13 are on the far side");
        assert!(y(16) < 0.0 && y(17) < 0.0, "16 and 17 face the driver");
        assert!(
            y(11) < y(8) && y(23) < y(20),
            "B4 and B8 are nearest the driver"
        );
    }

    #[test]
    fn grip_loop_is_the_strip_closed_across_the_top() {
        let (along, length) = path_mm(GRIP_LOOP, true);
        assert!(along.windows(2).all(|w| w[1] > w[0]));
        assert!(along[1] > 60.0, "the top, 4 to 7, has no LEDs between");
        assert!(length > along[5]);
        let mut strip = GRIP_STRIP;
        strip.sort();
        let mut looped = GRIP_LOOP;
        looped.sort();
        assert_eq!(strip, looped);
    }

    #[test]
    fn hidden_leds_are_5_and_6() {
        let hidden: Vec<usize> = (0..LED_COUNT).filter(|&i| !visible(i)).collect();
        assert_eq!(hidden, [5, 6]);
    }
}
