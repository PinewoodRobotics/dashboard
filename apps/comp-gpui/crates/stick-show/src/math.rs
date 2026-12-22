/// Smooth step of `v`, limited to 0..1.
pub fn smooth(v: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    v * v * (3.0 - 2.0 * v)
}

pub fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

pub fn sq(v: f32) -> f32 {
    v * v
}

pub fn floor(v: f64) -> f64 {
    libm::floor(v)
}

/// Fraction of `v`, 0..1 for negative values too.
pub fn fract(v: f64) -> f64 {
    let f = v - floor(v);
    if f >= 1.0 { 0.0 } else { f }
}

/// `v` wrapped into 0..span.
pub fn wrap(v: f32, span: f32) -> f32 {
    let w = v - libm::floorf(v / span) * span;
    if w >= span { 0.0 } else { w }
}

/// Raised cosine: 0 at whole numbers, 1 half way.
pub fn swell(v: f64) -> f32 {
    ((1.0 - libm::cos(fract(v) * core::f64::consts::TAU)) * 0.5) as f32
}

pub fn round_to(v: f64, step: f64) -> f64 {
    let per = libm::round(1.0 / step);
    libm::round(v * per) / per
}

pub fn hash(seed: u32, a: i64, b: u32) -> u32 {
    let mut h = seed ^ 0x9e37_79b9;
    for word in [a as u32, (a >> 32) as u32, b] {
        h ^= word.wrapping_mul(0xcc9e_2d51).rotate_left(15).wrapping_mul(0x1b87_3593);
        h = h.rotate_left(13).wrapping_mul(5).wrapping_add(0xe654_6b64);
    }
    h ^= h >> 16;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 13;
    h = h.wrapping_mul(0xc2b2_ae35);
    h ^ (h >> 16)
}

/// Even in 0..1.
pub fn random(seed: u32, a: i64, b: u32) -> f32 {
    (hash(seed, a, b) >> 8) as f32 / 16_777_216.0
}

fn gradient(seed: u32, x: i64, y: i64, z: i64, dx: f32, dy: f32, dz: f32) -> f32 {
    let h = hash(seed, x.wrapping_mul(0x1_0000_0001).wrapping_add(y.wrapping_mul(7919)), z as u32) & 15;
    let u = if h < 8 { dx } else { dy };
    let v = if h < 4 {
        dy
    } else if h == 12 || h == 14 {
        dx
    } else {
        dz
    };
    (if h & 1 == 0 { u } else { -u }) + (if h & 2 == 0 { v } else { -v })
}

/// Gradient noise, about -1..1, zero mean, with a feature size of 1.
pub fn noise(seed: u32, x: f64, y: f64, z: f64) -> f32 {
    let (ix, iy, iz) = (floor(x), floor(y), floor(z));
    let (fx, fy, fz) = ((x - ix) as f32, (y - iy) as f32, (z - iz) as f32);
    let ease = |v: f32| v * v * v * (v * (v * 6.0 - 15.0) + 10.0);
    let (u, v, w) = (ease(fx), ease(fy), ease(fz));
    let corner = |cx: i64, cy: i64, cz: i64| {
        let (dx, dy, dz) = (fx - cx as f32, fy - cy as f32, fz - cz as f32);
        gradient(seed, ix as i64 + cx, iy as i64 + cy, iz as i64 + cz, dx, dy, dz)
    };
    let edge = |cy: i64, cz: i64| mix(corner(0, cy, cz), corner(1, cy, cz), u);
    mix(mix(edge(0, 0), edge(1, 0), v), mix(edge(0, 1), edge(1, 1), v), w)
}
