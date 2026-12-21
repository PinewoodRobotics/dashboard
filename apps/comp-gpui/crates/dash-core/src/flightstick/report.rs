use crate::stick_led::LED_COUNT;

pub const OUTPUT_LEN: usize = 41;
pub const OUTPUT_ID: u8 = 0x03;
pub const OPCODE: u8 = 0x5A;
pub const LED_SET: u8 = 0x10;
pub const LED_RELEASE: u8 = 0x11;
pub const DATA_SYMBOLS: usize = 34;
pub const LEDS_PER_REPORT: usize = 11;
pub const LEVEL_MAX: u8 = 99;

/// OUT byte that the stock firmware writes over byte 0 of an armed input report: its EP2 OUT
/// buffer overlaps the IN buffer by 32 bytes, so a 01 here becomes a valid joystick report whose
/// axes are LED bytes, and the Driver Station drives on them.
pub const ALIASED_BYTE: usize = 32;
const INPUT_REPORT_ID: u8 = 0x01;
const ALIASED_SYMBOL: usize = ALIASED_BYTE - 4;

const APPLY: u8 = 0x20;
const CRC_POLY: u16 = 0x202D;
const CRC_INIT: u16 = 0x3FFF;
const CRC_MASK: u16 = 0x3FFF;

pub type OutReport = [u8; OUTPUT_LEN];

pub fn aliases_input_report(report: &OutReport) -> bool {
    report[ALIASED_BYTE] == INPUT_REPORT_ID
}
pub type Levels = [[u8; 3]; LED_COUNT];

/// The TTL codes of LED_SET: an applied frame keeps the stick's lights for this long.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ttl {
    Ms2000 = 0,
    Ms250 = 1,
    Ms500 = 2,
    Ms1000 = 3,
    Ms4000 = 4,
    Ms8000 = 5,
    Ms15000 = 6,
    Ms30000 = 7,
}

/// CRC-14 over 7-bit symbols, MSB first.
pub fn crc14(symbols: &[u8]) -> u16 {
    let mut crc = CRC_INIT;
    for &s in symbols {
        for bit in (0..7).rev() {
            let top = (crc >> 13) & 1;
            let input = u16::from((s >> bit) & 1);
            crc = (crc << 1) & CRC_MASK;
            if top ^ input != 0 {
                crc ^= CRC_POLY;
            }
        }
    }
    crc
}

/// Every output report is built here. Symbols above 0x7F would be masked by the stick's ARM and
/// could turn into another opcode's bytes, so callers only pass values they have range-checked.
fn build(command: u8, argument: u8, data: &[u8]) -> OutReport {
    debug_assert!(data.len() <= DATA_SYMBOLS);
    let mut r = [0u8; OUTPUT_LEN];
    r[0] = OUTPUT_ID;
    r[1] = OPCODE;
    r[2] = command & 0x7F;
    r[3] = argument & 0x7F;
    for (dst, &d) in r[4..4 + DATA_SYMBOLS].iter_mut().zip(data) {
        *dst = d & 0x7F;
    }
    let crc = crc14(&r[2..38]);
    r[38] = (crc >> 7) as u8;
    r[39] = (crc & 0x7F) as u8;
    r
}

/// One LED_SET: `colors` from LED `start`, stored, and shown only when `apply` is set. Never sets
/// `hold`, so the stock lights come back after the TTL if this process dies. Byte 32 is the red
/// level of LED `start + 9`; a 1 there is sent as 0.
pub fn led_set(start: usize, colors: &[[u8; 3]], apply: bool, ttl: Ttl) -> OutReport {
    let count = colors
        .len()
        .min(LEDS_PER_REPORT)
        .min(LED_COUNT.saturating_sub(start));
    let start = start.min(LED_COUNT - 1);
    let mut data = [0u8; DATA_SYMBOLS];
    data[0] = count as u8 | (ttl as u8) << 4;
    for (i, rgb) in colors[..count].iter().enumerate() {
        for (c, &level) in rgb.iter().enumerate() {
            data[1 + 3 * i + c] = level.min(LEVEL_MAX);
        }
    }
    if data[ALIASED_SYMBOL] == INPUT_REPORT_ID {
        data[ALIASED_SYMBOL] = 0;
    }
    let argument = start as u8 | if apply { APPLY } else { 0 };
    build(LED_SET, argument, &data)
}

/// All 24 LEDs: 11, 11 and 2, applied only by the last.
pub fn led_frame(levels: &Levels, ttl: Ttl) -> [OutReport; 3] {
    [0, 11, 22].map(|start| {
        let end = (start + LEDS_PER_REPORT).min(LED_COUNT);
        led_set(start, &levels[start..end], end == LED_COUNT, ttl)
    })
}

/// Gives the LEDs back to the stock lights and clears the stored colours. `token` is 1 to 63 and
/// must differ from the stick's last acknowledged token.
pub fn led_release(token: u8) -> OutReport {
    build(LED_RELEASE, token.clamp(1, 63), &[])
}

/// A token for the next token command: 1 to 63, never `last_ack`.
pub fn next_token(last_ack: Option<u8>) -> u8 {
    match last_ack {
        Some(t) if (1..63).contains(&t) => t + 1,
        _ => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn crc_by_polynomial_division(symbols: &[u8]) -> u16 {
        let mut bits: Vec<u8> = symbols
            .iter()
            .flat_map(|&s| (0..7).rev().map(move |b| (s >> b) & 1))
            .collect();
        for (i, b) in bits.iter_mut().take(14).enumerate() {
            *b ^= ((CRC_INIT >> (13 - i)) & 1) as u8;
        }
        bits.extend([0u8; 14]);
        let poly: Vec<u8> = (0..15)
            .rev()
            .map(|b| ((0x4000 | CRC_POLY) >> b) as u8 & 1)
            .collect();
        for i in 0..bits.len() - 14 {
            if bits[i] == 1 {
                for (j, p) in poly.iter().enumerate() {
                    bits[i + j] ^= p;
                }
            }
        }
        bits[bits.len() - 14..]
            .iter()
            .fold(0u16, |acc, &b| (acc << 1) | u16::from(b))
    }

    #[test]
    fn crc14_matches_long_division_by_0x202d() {
        let cases: [&[u8]; 4] = [
            &[0; 36],
            &[0x7F; 36],
            &[0x10, 0x20, 0x0B, 99, 0, 0],
            &(0..36).map(|i| (i * 37 % 128) as u8).collect::<Vec<_>>(),
        ];
        for symbols in cases {
            assert_eq!(
                crc14(symbols),
                crc_by_polynomial_division(symbols),
                "{symbols:?}"
            );
        }
        assert_eq!(crc14(&[]), CRC_INIT);
        assert!(crc14(&[0x7F; 36]) <= CRC_MASK);
    }

    #[test]
    fn crc14_catches_any_single_bit_flip() {
        let mut r = led_set(0, &[[99, 50, 0]; 11], true, Ttl::Ms2000);
        let good = crc14(&r[2..38]);
        for byte in 2..38 {
            for bit in 0..7 {
                r[byte] ^= 1 << bit;
                assert_ne!(crc14(&r[2..38]), good);
                r[byte] ^= 1 << bit;
            }
        }
    }

    #[test]
    fn led_set_lays_out_the_documented_bytes() {
        let r = led_set(11, &[[1, 2, 3], [99, 98, 97]], true, Ttl::Ms8000);
        assert_eq!(r.len(), 41);
        assert_eq!(
            &r[..10],
            &[0x03, 0x5A, 0x10, 11 | 0x20, 2 | 5 << 4, 1, 2, 3, 99, 98]
        );
        assert_eq!(r[10], 97);
        assert!(r[11..38].iter().all(|&b| b == 0));
        let crc = crc14(&r[2..38]);
        assert_eq!(
            (r[38], r[39], r[40]),
            ((crc >> 7) as u8, (crc & 0x7F) as u8, 0)
        );
        assert!(r[2..40].iter().all(|&b| b <= 0x7F));
    }

    #[test]
    fn levels_are_clamped_to_99_and_never_hold() {
        let r = led_set(0, &[[255, 128, 100]], false, Ttl::Ms2000);
        assert_eq!(&r[5..8], &[99, 99, 99]);
        assert_eq!(r[3] & 0x40, 0, "hold");
        assert_eq!(r[3] & 0x20, 0, "apply");
    }

    #[test]
    fn a_frame_is_11_11_2_and_only_the_last_applies() {
        let mut levels: Levels = [[0; 3]; LED_COUNT];
        for (i, l) in levels.iter_mut().enumerate() {
            *l = [i as u8, 50 + i as u8, 99 - i as u8];
        }
        let reports = led_frame(&levels, Ttl::Ms2000);
        let shape: Vec<(u8, bool, u8, u8)> = reports
            .iter()
            .map(|r| (r[3] & 0x1F, r[3] & 0x20 != 0, r[4] & 0x0F, r[4] >> 4))
            .collect();
        assert_eq!(
            shape,
            [(0, false, 11, 0), (11, false, 11, 0), (22, true, 2, 0)]
        );
        for (r, start) in reports.iter().zip([0usize, 11, 22]) {
            let count = usize::from(r[4] & 0x0F);
            for i in 0..count {
                assert_eq!(&r[5 + 3 * i..8 + 3 * i], &levels[start + i]);
            }
            assert!(r[5 + 3 * count..38].iter().all(|&b| b == 0));
            assert!(r[3] & 0x40 == 0);
        }
    }

    #[test]
    fn release_is_a_token_command_with_no_data() {
        let r = led_release(7);
        assert_eq!(&r[..4], &[0x03, 0x5A, 0x11, 7]);
        assert!(r[4..38].iter().all(|&b| b == 0));
        assert_eq!(led_release(0)[3], 1);
        assert_eq!(led_release(200)[3], 63);
    }

    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self) -> u8 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (self.0 >> 33) as u8
        }
    }

    const TTLS: [Ttl; 8] = [
        Ttl::Ms2000,
        Ttl::Ms250,
        Ttl::Ms500,
        Ttl::Ms1000,
        Ttl::Ms4000,
        Ttl::Ms8000,
        Ttl::Ms15000,
        Ttl::Ms30000,
    ];

    #[test]
    fn byte_32_is_the_red_level_of_the_tenth_led() {
        let mut colors = [[0u8; 3]; 11];
        colors[9] = [42, 43, 44];
        assert_eq!(led_set(0, &colors, true, Ttl::Ms2000)[ALIASED_BYTE], 42);
        assert_eq!(led_set(11, &colors, false, Ttl::Ms2000)[ALIASED_BYTE], 42);
        colors[9][0] = 1;
        let r = led_set(0, &colors, true, Ttl::Ms2000);
        assert_eq!(&r[ALIASED_BYTE..ALIASED_BYTE + 3], &[0, 43, 44]);
        assert_eq!(crc14(&r[2..38]), u16::from(r[38]) << 7 | u16::from(r[39]));
    }

    #[test]
    fn no_led_set_puts_01_in_byte_32_for_any_level_anywhere() {
        let mut rng = Lcg(1);
        for start in 0..LED_COUNT {
            for count in 1..=LEDS_PER_REPORT.min(LED_COUNT - start) {
                for symbol in 0..3 * count {
                    for level in 0..=255u8 {
                        let mut colors = [[0u8; 3]; LEDS_PER_REPORT];
                        for c in colors.iter_mut().flatten() {
                            *c = rng.next();
                        }
                        colors[symbol / 3][symbol % 3] = level;
                        let apply = rng.next() & 1 == 1;
                        let ttl = TTLS[usize::from(rng.next() & 7)];
                        let r = led_set(start, &colors[..count], apply, ttl);
                        assert!(
                            !aliases_input_report(&r),
                            "start {start} count {count} symbol {symbol} level {level}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn no_frame_or_release_puts_01_in_byte_32() {
        for level in 0..=255u8 {
            for mask in 1..8u8 {
                let rgb = [0, 1, 2].map(|c| if mask >> c & 1 == 1 { level } else { 0 });
                for ttl in TTLS {
                    for r in led_frame(&[rgb; LED_COUNT], ttl) {
                        assert!(!aliases_input_report(&r), "level {level} mask {mask}");
                    }
                }
            }
        }
        let mut rng = Lcg(7);
        for _ in 0..100_000 {
            let mut levels: Levels = [[0; 3]; LED_COUNT];
            for c in levels.iter_mut().flatten() {
                *c = if rng.next() & 1 == 1 { 1 } else { rng.next() };
            }
            for r in led_frame(&levels, TTLS[usize::from(rng.next() & 7)]) {
                assert!(!aliases_input_report(&r), "{levels:?}");
            }
        }
        for token in 0..=255u8 {
            assert!(!aliases_input_report(&led_release(token)), "token {token}");
        }
    }

    #[test]
    fn tokens_avoid_the_last_ack() {
        assert_eq!(next_token(None), 1);
        assert_eq!(next_token(Some(0)), 1);
        assert_eq!(next_token(Some(1)), 2);
        assert_eq!(next_token(Some(63)), 1);
    }
}
