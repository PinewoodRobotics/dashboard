//! Where each part of the 2026 field belongs, by position alone: to one of the structures that
//! can get in the way, or to a piece of the rest. Shared with `examples/bake_field_light.rs`.

use bevy::math::Vec3;

pub const STRUCTURES: usize = 10;
pub const REST: usize = 12;
pub const PLACES: usize = STRUCTURES + REST;

/// Where the hub meets the bumps beside it, which its side panels and pins reach into.
const BUMP_STARTS_M: f32 = 0.594;
const HUB_SIDE_M: f32 = 0.5975;
const BUMP_TOP_M: f32 = 0.17;
/// Where the skin of the bump ends at the trench. The frame under it reaches on into the trench.
pub const BUMP_ENDS_M: f32 = 2.4505;
/// No triangle of that frame has its center nearer to the hub than this.
const NEAR_TRENCH_M: f32 = 2.0;
/// The wall of the driver stations and all that is fixed to it begins here.
pub const WALL_FROM_M: f32 = 8.25;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Hub,
    Tower,
    Trench,
    Wall,
}

/// Where a point of the field belongs: below `STRUCTURES`, one of them.
pub fn place_of(corners: [Vec3; 3]) -> usize {
    let p = (corners[0] + corners[1] + corners[2]) / 3.0;
    let (x, z) = (p.x.abs(), p.z.abs());
    let half = usize::from(p.x < 0.0);
    let side = usize::from(p.z < 0.0);
    let structure = |first: usize| first + half;
    if x > 2.5 && x < 4.9 {
        let corners = corners.map(|corner| corner.z.abs());
        let reaches_in = corners.iter().any(|&z| z < BUMP_STARTS_M);
        let is_side = corners.iter().all(|&z| z < HUB_SIDE_M);
        if z < 0.8 && (reaches_in || is_side || p.y > BUMP_TOP_M) {
            return structure(0);
        }
        let reaches_out = corners.iter().any(|&z| z > BUMP_ENDS_M);
        if z > NEAR_TRENCH_M && reaches_out && (z < 4.0 || p.y > 0.55) {
            return 4 + 2 * half + side;
        }
        if z < 4.0 {
            return STRUCTURES + 2 * half + side;
        }
    }
    if corners.iter().all(|corner| corner.x.abs() > WALL_FROM_M) {
        return structure(8);
    }
    if x > 6.3 && p.y > 0.035 && z < 1.5 {
        return tower_at(corners);
    }
    let along = if x < 4.2 { 0 } else { 1 };
    STRUCTURES + 4 + 4 * along + 2 * half + side
}

pub fn tower_at(corners: [Vec3; 3]) -> usize {
    2 + usize::from(corners[0].x < 0.0)
}

pub fn kind_of(structure: usize) -> Kind {
    match structure {
        0..2 => Kind::Hub,
        2..4 => Kind::Tower,
        4..8 => Kind::Trench,
        _ => Kind::Wall,
    }
}
