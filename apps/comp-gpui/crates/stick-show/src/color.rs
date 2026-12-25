use alloc::vec::Vec;

use crate::math::{fract, mix};
use crate::model::Stop;

/// Linear light, 0..=1 per channel.
pub type Rgb = [f32; 3];

const TABLE: usize = 64;
const WHITE: Rgb = [1.0; 3];

pub fn parse_hex(hex: &str) -> Option<Rgb> {
    let digits = hex.strip_prefix('#')?;
    if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(digits, 16).ok()?;
    let channel = |shift: u32| decode((value >> shift & 255) as f32 / 255.0);
    Some([channel(16), channel(8), channel(0)])
}

pub fn decode(v: f32) -> f32 {
    if v <= 0.04045 { v / 12.92 } else { libm::powf((v + 0.055) / 1.055, 2.4) }
}

pub fn encode(v: f32) -> f32 {
    if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * libm::powf(v, 1.0 / 2.4) - 0.055 }
}

pub fn to_hex(rgb: Rgb) -> alloc::string::String {
    let byte = |v: f32| libm::roundf(encode(v.clamp(0.0, 1.0)) * 255.0) as u8;
    alloc::format!("#{:02x}{:02x}{:02x}", byte(rgb[0]), byte(rgb[1]), byte(rgb[2]))
}

pub fn luminance([r, g, b]: Rgb) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

pub fn mix_rgb(a: Rgb, b: Rgb, t: f32) -> Rgb {
    [mix(a[0], b[0], t), mix(a[1], b[1], t), mix(a[2], b[2], t)]
}

pub fn scale(a: Rgb, by: f32) -> Rgb {
    [a[0] * by, a[1] * by, a[2] * by]
}

pub fn to_oklab([r, g, b]: Rgb) -> Rgb {
    let l = libm::cbrtf(0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b);
    let m = libm::cbrtf(0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b);
    let s = libm::cbrtf(0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b);
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

/// Colours a screen cannot show are pulled in by hue: negative channels go to 0, too bright ones scale down.
pub fn from_oklab([l, a, b]: Rgb) -> Rgb {
    let cube = |v: f32| v * v * v;
    let x = cube(l + 0.396_337_78 * a + 0.215_803_76 * b);
    let y = cube(l - 0.105_561_346 * a - 0.063_854_17 * b);
    let z = cube(l - 0.089_484_18 * a - 1.291_485_5 * b);
    fit([
        (4.076_741_7 * x - 3.307_711_6 * y + 0.230_969_94 * z).max(0.0),
        (-1.268_438 * x + 2.609_757_4 * y - 0.341_319_4 * z).max(0.0),
        (-0.004_196_086 * x - 0.703_418_6 * y + 1.707_614_7 * z).max(0.0),
    ])
}

/// Divides by the largest channel when it is above 1, which keeps the hue.
pub fn fit(rgb: Rgb) -> Rgb {
    let top = rgb[0].max(rgb[1]).max(rgb[2]);
    if top > 1.0 { [rgb[0] / top, rgb[1] / top, rgb[2] / top] } else { rgb }
}

/// Half way between two far hues OKLab turns grey. This keeps most of the colour.
fn blend(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let lab = mix_rgb(a, b, t);
    let chroma = |v: Rgb| libm::sqrtf(v[1] * v[1] + v[2] * v[2]);
    let now = chroma(lab);
    if now < 1e-4 {
        return lab;
    }
    let wanted = mix(now, mix(chroma(a), chroma(b), t), 0.7);
    [lab[0], lab[1] * wanted / now, lab[2] * wanted / now]
}

/// The stops of a look as lookup tables.
pub struct Palette {
    /// First stop at 0, last stop at 1.
    open: Vec<Rgb>,
    /// The same colours with the last leading back into the first.
    round: Vec<Rgb>,
    stops: Vec<Rgb>,
}

impl Palette {
    pub fn new(stops: &[Stop]) -> Palette {
        let mut points: Vec<(f32, Rgb)> =
            stops.iter().map(|s| (s.at as f32, to_oklab(parse_hex(&s.color).unwrap_or(WHITE)))).collect();
        if points.is_empty() {
            points.push((0.0, to_oklab(WHITE)));
        }
        let sample = |points: &[(f32, Rgb)], at: f32| -> Rgb {
            let next = points.iter().position(|p| p.0 > at).unwrap_or(points.len());
            if next == 0 || next == points.len() {
                return points[next.saturating_sub(1)].1;
            }
            let (from, to) = (points[next - 1], points[next]);
            blend(from.1, to.1, (at - from.0) / (to.0 - from.0))
        };
        let table = |points: &[(f32, Rgb)]| {
            (0..=TABLE).map(|i| from_oklab(sample(points, i as f32 / TABLE as f32))).collect::<Vec<_>>()
        };
        let n = points.len() as f32;
        let mut ring: Vec<_> = points.iter().map(|p| (p.0 * (n - 1.0) / n, p.1)).collect();
        ring.push((1.0 + ring[0].0, ring[0].1));
        if ring[0].0 > 0.0 {
            let last = ring[ring.len() - 2];
            ring.insert(0, (last.0 - 1.0, last.1));
        }
        Palette {
            open: table(&points),
            round: table(&ring),
            stops: stops.iter().filter_map(|s| parse_hex(&s.color)).collect(),
        }
    }

    /// 0..1 from the first stop to the last.
    pub fn open(&self, at: f32) -> Rgb {
        lookup(&self.open, at.clamp(0.0, 1.0))
    }

    /// Any number. The colours come round again at whole numbers.
    pub fn round(&self, at: f64) -> Rgb {
        lookup(&self.round, fract(at) as f32)
    }

    /// The colour of stop `index`, counting on from the first after the last.
    pub fn stop(&self, index: i64) -> Rgb {
        match self.stops.len() as i64 {
            0 => WHITE,
            n => self.stops[index.rem_euclid(n) as usize],
        }
    }

    pub fn len(&self) -> usize {
        self.stops.len().max(1)
    }
}

fn lookup(table: &[Rgb], at: f32) -> Rgb {
    let place = at * TABLE as f32;
    let index = (place as usize).min(TABLE - 1);
    mix_rgb(table[index], table[index + 1], place - index as f32)
}
