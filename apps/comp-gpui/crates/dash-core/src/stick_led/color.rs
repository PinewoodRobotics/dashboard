use std::ops::{Add, Mul};

/// Linear light, 1.0 being the brightest the stick is asked for (device level 99).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rgb {
    pub r: f32,
    pub g: f32,
    pub b: f32,
}

pub const PERCEPTUAL_GAMMA: f32 = 2.2;

/// The stick's top level: the kernel clamps to 99, about 39% PWM duty.
pub const DEVICE_LEVEL_MAX: u8 = 99;

impl Rgb {
    pub const BLACK: Rgb = Rgb::new(0.0, 0.0, 0.0);
    pub const WHITE: Rgb = Rgb::new(1.0, 1.0, 1.0);

    pub const fn new(r: f32, g: f32, b: f32) -> Self {
        Self { r, g, b }
    }

    pub fn from_srgb_hex(hex: u32) -> Self {
        let [r, g, b] =
            [16, 8, 0].map(|shift| srgb_to_linear(((hex >> shift) & 0xff) as f32 / 255.0));
        Self { r, g, b }
    }

    /// The colour at `level` of its brightness, `level` being perceptual (0.5 looks half as bright).
    pub fn at_level(self, level: f32) -> Self {
        self * perceptual_to_linear(level)
    }

    /// Blends in perceptual space, so a fade to or from black looks even rather than sudden at the end.
    pub fn mix(self, to: Rgb, t: f32) -> Rgb {
        let t = t.clamp(0.0, 1.0);
        let lerp = |a: f32, b: f32| {
            let (a, b) = (linear_to_perceptual(a), linear_to_perceptual(b));
            perceptual_to_linear(a + (b - a) * t)
        };
        Rgb::new(lerp(self.r, to.r), lerp(self.g, to.g), lerp(self.b, to.b))
    }

    pub fn max_channel(self) -> f32 {
        self.r.max(self.g).max(self.b)
    }

    pub fn clamped(self) -> Rgb {
        let c = |v: f32| if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) };
        Rgb::new(c(self.r), c(self.g), c(self.b))
    }

    pub fn distance(self, o: Rgb) -> f32 {
        (self.r - o.r)
            .abs()
            .max((self.g - o.g).abs())
            .max((self.b - o.b).abs())
    }
}

impl Add for Rgb {
    type Output = Rgb;

    fn add(self, o: Rgb) -> Rgb {
        Rgb::new(self.r + o.r, self.g + o.g, self.b + o.b)
    }
}

impl Mul<f32> for Rgb {
    type Output = Rgb;

    fn mul(self, k: f32) -> Rgb {
        Rgb::new(self.r * k, self.g * k, self.b * k)
    }
}

pub fn srgb_to_linear(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

pub fn linear_to_srgb(c: f32) -> f32 {
    let c = if c.is_nan() { 0.0 } else { c.clamp(0.0, 1.0) };
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

pub fn perceptual_to_linear(p: f32) -> f32 {
    if p.is_nan() {
        return 0.0;
    }
    p.clamp(0.0, 1.0).powf(PERCEPTUAL_GAMMA)
}

pub fn linear_to_perceptual(l: f32) -> f32 {
    if l.is_nan() {
        return 0.0;
    }
    l.clamp(0.0, 1.0).powf(1.0 / PERCEPTUAL_GAMMA)
}

/// Linear light to the stick's level by the host tool's rule, the sRGB byte scaled to 0..=99, so a
/// picked colour gets the levels the host tool gives it.
pub fn device_level(linear: f32) -> u8 {
    if linear.is_nan() {
        return 0;
    }
    stick_show::light_to_level(linear)
}

pub fn device_rgb(c: Rgb) -> [u8; 3] {
    [device_level(c.r), device_level(c.g), device_level(c.b)]
}

/// What the stick shows for `c` once quantized to its levels, back in linear light.
pub fn device_shown(c: Rgb) -> Rgb {
    let [r, g, b] =
        device_rgb(c).map(|l| srgb_to_linear(f32::from(l) / f32::from(DEVICE_LEVEL_MAX)));
    Rgb::new(r, g, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_levels_follow_the_host_rule_up_to_99() {
        assert_eq!(device_level(0.0), 0);
        assert_eq!(device_level(1.0), 99);
        assert_eq!(device_level(0.5), 73);
        assert_eq!(device_level(2.0), 99);
        assert_eq!(device_level(-0.3), 0);
        assert_eq!(device_level(f32::NAN), 0);
        assert_eq!(device_level(0.0001), 0);
        assert_eq!(device_level(0.004), 5);
        let mut last = 0;
        for i in 0..=1000 {
            let l = device_level(i as f32 / 1000.0);
            assert!(l >= last);
            last = l;
        }
    }

    #[test]
    fn hex_colours_get_the_host_tools_levels() {
        assert_eq!(device_rgb(Rgb::from_srgb_hex(0x55E600)), [33, 89, 0]);
        #[derive(serde::Deserialize)]
        struct HostLevels {
            greys: Vec<u8>,
            colors: std::collections::BTreeMap<String, [u8; 3]>,
        }
        let host: HostLevels =
            serde_json::from_str(include_str!("../../../stick-show/conformance/levels.json"))
                .unwrap();
        assert_eq!(host.greys.len(), 256);
        for (byte, &level) in host.greys.iter().enumerate() {
            let grey = Rgb::from_srgb_hex(byte as u32 * 0x010101);
            assert_eq!(device_rgb(grey), [level; 3], "grey {byte}");
            assert_eq!(
                device_rgb(device_shown(grey)),
                [level; 3],
                "grey {byte} shown"
            );
        }
        for (hex, levels) in host.colors {
            let hex = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap();
            assert_eq!(device_rgb(Rgb::from_srgb_hex(hex)), levels, "{hex:06x}");
        }
    }

    #[test]
    fn device_rgb_keeps_channel_order() {
        assert_eq!(device_rgb(Rgb::new(1.0, 0.5, 0.0)), [99, 73, 0]);
    }

    #[test]
    fn perceptual_half_is_about_a_fifth_of_the_light() {
        assert!((perceptual_to_linear(0.5) - 0.2176).abs() < 1e-3);
        assert!((linear_to_perceptual(perceptual_to_linear(0.37)) - 0.37).abs() < 1e-5);
        assert_eq!(perceptual_to_linear(0.0), 0.0);
        assert_eq!(perceptual_to_linear(1.0), 1.0);
    }

    #[test]
    fn hex_colours_decode_through_srgb() {
        let green = Rgb::from_srgb_hex(0x55E600);
        assert!((green.r - 0.0908).abs() < 1e-3);
        assert!((green.g - 0.7913).abs() < 1e-3);
        assert_eq!(green.b, 0.0);
        assert_eq!(Rgb::from_srgb_hex(0xFFFFFF), Rgb::WHITE);
        assert!((linear_to_srgb(srgb_to_linear(0.42)) - 0.42).abs() < 1e-5);
    }

    #[test]
    fn mix_is_even_in_perceptual_space() {
        let half = Rgb::WHITE.mix(Rgb::BLACK, 0.5);
        assert!((half.r - perceptual_to_linear(0.5)).abs() < 1e-5);
        assert_eq!(Rgb::WHITE.mix(Rgb::BLACK, 0.0), Rgb::WHITE);
        assert_eq!(Rgb::WHITE.mix(Rgb::BLACK, 1.0), Rgb::BLACK);
    }
}
