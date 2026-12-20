//! Cuts the field model up for the heads-up scene: into the structures that can get in the way,
//! each of which fades as a whole, and into pieces of the rest, so that those out of view are not
//! drawn. It goes by position alone, because the merged model has no parts.

use bevy::asset::RenderAssetUsages;
use bevy::camera::primitives::Aabb;
use bevy::mesh::{Indices, MeshVertexAttribute, PrimitiveTopology, VertexAttributeValues};
use bevy::prelude::*;
use bevy::render::render_resource::VertexFormat;

use crate::look;

pub const ATTRIBUTE_NORMAL: MeshVertexAttribute =
    MeshVertexAttribute::new("PackedNormal", 0x5d1c_0b1a_77e0, VertexFormat::Snorm8x4);
pub const ATTRIBUTE_TINT: MeshVertexAttribute =
    MeshVertexAttribute::new("Tint", 0x5d1c_0b1a_77e1, VertexFormat::Unorm8x4);

pub const STRUCTURES: usize = 10;
const REST: usize = 12;
const PLACES: usize = STRUCTURES + REST;

/// Where the hub meets the bumps beside it, which its side panels and pins reach into.
const BUMP_STARTS_M: f32 = 0.594;
const HUB_SIDE_M: f32 = 0.5975;
const BUMP_TOP_M: f32 = 0.17;
/// Where the skin of the bump ends at the trench. The frame under it reaches on into the trench.
const BUMP_ENDS_M: f32 = 2.4505;
/// No triangle of that frame has its center nearer to the hub than this.
const NEAR_TRENCH_M: f32 = 2.0;

/// The carpet, the tape on it and the base plates of the structures reach this high.
const CARPET_LAYER_M: f32 = 0.0066;
/// The plates lie on hook tape this thick.
const HOOK_TAPE_M: f32 = 0.0035;
const TAPE_M: f32 = 0.0005;
/// Tape that crosses other tape would otherwise flicker in and out of it.
const TAPE_STEP_M: f32 = 0.0004;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Hub,
    Tower,
    Trench,
    Wall,
}

/// Where a point of the field belongs: below `STRUCTURES`, one of them.
fn place_of(corners: [Vec3; 3]) -> usize {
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
    if x > 6.3 && p.y > 0.035 && z < 1.5 && x < 8.3 {
        return structure(2);
    }
    if x > 8.2 || (x > 7.2 && p.y > 0.035 && z < 3.95) {
        return structure(8);
    }
    let along = if x < 4.2 { 0 } else { 1 };
    STRUCTURES + 4 + 4 * along + 2 * half + side
}

fn kind_of(structure: usize) -> Kind {
    match structure {
        0..2 => Kind::Hub,
        2..4 => Kind::Tower,
        4..8 => Kind::Trench,
        _ => Kind::Wall,
    }
}

#[derive(Default)]
struct Surface {
    positions: Vec<[f32; 3]>,
    normals: Vec<[i8; 4]>,
    tints: Vec<[u8; 4]>,
    indices: Vec<u32>,
}

impl Surface {
    fn push(&mut self, position: Vec3, normal: Vec3, [r, g, b]: [u8; 3], lit: bool) -> u32 {
        let index = self.positions.len() as u32;
        let [x, y, z] = (normal.normalize_or_zero() * 127.0).round().to_array();
        self.positions.push(position.to_array());
        self.normals.push([x as i8, y as i8, z as i8, 0]);
        self.tints.push([r, g, b, if lit { 255 } else { 0 }]);
        index
    }

    fn bounds(&self) -> Option<(Vec3, Vec3)> {
        let mut points = self.positions.iter().copied().map(Vec3::from);
        let first = points.next()?;
        Some(points.fold((first, first), |(low, high), p| (low.min(p), high.max(p))))
    }

    fn finish(self) -> Option<Piece> {
        let (low, high) = self.bounds()?;
        let mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::RENDER_WORLD,
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.positions)
        .with_inserted_attribute(
            ATTRIBUTE_NORMAL,
            VertexAttributeValues::Snorm8x4(self.normals),
        )
        .with_inserted_attribute(ATTRIBUTE_TINT, VertexAttributeValues::Unorm8x4(self.tints))
        .with_inserted_indices(Indices::U32(self.indices));
        Some(Piece {
            mesh,
            aabb: Aabb::from_min_max(low, high),
        })
    }
}

pub struct Piece {
    pub mesh: Mesh,
    pub aabb: Aabb,
}

pub struct Part {
    pub solid: Option<Piece>,
    pub glass: Option<Piece>,
}

pub struct Structure {
    pub kind: Kind,
    pub low: Vec3,
    pub high: Vec3,
    pub part: Part,
}

pub struct FieldParts {
    pub structures: Vec<Structure>,
    pub rest: Vec<Part>,
}

#[derive(Default)]
pub struct Cutter {
    solid: [Surface; PLACES],
    glass: [Surface; PLACES],
}

impl Cutter {
    pub fn add(&mut self, mesh: &Mesh, material: &StandardMaterial, to_field: Mat4) {
        let (Some(positions), Some(VertexAttributeValues::Float32x3(normals)), Some(indices)) = (
            mesh.attribute(Mesh::ATTRIBUTE_POSITION)
                .and_then(VertexAttributeValues::as_float3),
            mesh.attribute(Mesh::ATTRIBUTE_NORMAL),
            mesh.indices(),
        ) else {
            return;
        };
        let color = look::field_color(material.base_color);
        let tape = look::tape_color(material.base_color);
        let is_plate = !look::is_hook_tape(material.base_color);
        let is_glass = material.alpha_mode == AlphaMode::Blend;
        let surfaces = if is_glass {
            &mut self.glass
        } else {
            &mut self.solid
        };
        let normal_to_field = Mat3::from_mat4(to_field).inverse().transpose();
        let positions: Vec<Vec3> = positions
            .iter()
            .map(|&p| to_field.transform_point3(p.into()))
            .collect();

        // Nearly every vertex is used in one place only, so remembering the last one is enough.
        let mut copies = vec![(usize::MAX, 0u32); positions.len()];
        let mut corners = indices.iter();
        while let (Some(a), Some(b), Some(c)) = (corners.next(), corners.next(), corners.next()) {
            let corners = [a, b, c];
            let [a, b, c] = corners.map(|i| positions[i]);
            let highest = a.y.max(b.y).max(c.y);
            let corners_at = [a, b, c];
            if highest < CARPET_LAYER_M && !(is_plate && highest > HOOK_TAPE_M) {
                let faces_up = (b - a).cross(c - a).normalize_or_zero().y.abs() > 0.5;
                if let Some((color, order)) = tape
                    && highest < TAPE_M
                    && highest > -TAPE_M
                    && faces_up
                    && !is_glass
                {
                    let height = TAPE_STEP_M * f32::from(order + 1);
                    let surface = &mut surfaces[place_of(corners_at).max(STRUCTURES)];
                    for p in corners_at {
                        let index = surface.push(p.with_y(height), Vec3::Y, color, false);
                        surface.indices.push(index);
                    }
                }
                continue;
            }
            let place = place_of(corners_at);
            let surface = &mut surfaces[place];
            for i in corners {
                if copies[i].0 != place {
                    let normal = normal_to_field * Vec3::from(normals[i]);
                    copies[i] = (place, surface.push(positions[i], normal, color, true));
                }
                surface.indices.push(copies[i].1);
            }
        }
    }

    pub fn finish(self) -> FieldParts {
        let mut structures = Vec::new();
        let mut rest = Vec::new();
        for (place, (solid, glass)) in self.solid.into_iter().zip(self.glass).enumerate() {
            let bounds = match (solid.bounds(), glass.bounds()) {
                (Some(a), Some(b)) => Some((a.0.min(b.0), a.1.max(b.1))),
                (a, b) => a.or(b),
            };
            let Some((mut low, mut high)) = bounds else {
                continue;
            };
            if place < STRUCTURES && kind_of(place) == Kind::Trench {
                // Without what it takes along from inside the bump, which blocks no view.
                if low.z > 0.0 {
                    low.z = low.z.max(BUMP_ENDS_M);
                } else {
                    high.z = high.z.min(-BUMP_ENDS_M);
                }
            }
            let part = Part {
                solid: solid.finish(),
                glass: glass.finish(),
            };
            if place < STRUCTURES {
                structures.push(Structure {
                    kind: kind_of(place),
                    low,
                    high,
                    part,
                });
            } else {
                rest.push(part);
            }
        }
        FieldParts { structures, rest }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_halves_of_the_field_are_cut_alike_and_apart() {
        for (point, kind) in [
            (Vec3::new(3.6, 1.0, 0.3), Some(Kind::Hub)),
            (Vec3::new(7.6, 1.5, 0.2), Some(Kind::Tower)),
            (Vec3::new(3.6, 0.8, 3.3), Some(Kind::Trench)),
            (Vec3::new(8.6, 1.5, 2.0), Some(Kind::Wall)),
            (Vec3::new(3.6, 0.1, 1.5), None),
            (Vec3::new(2.0, 0.4, 4.1), None),
        ] {
            let places = [1.0, -1.0].map(|half| place_of([point * Vec3::new(half, 1.0, 1.0); 3]));
            assert_ne!(places[0], places[1]);
            for place in places {
                assert!(place < PLACES);
                let found = (place < STRUCTURES).then(|| kind_of(place));
                assert_eq!(found, kind, "{point}");
            }
        }
    }

    #[test]
    fn the_frame_of_a_bump_goes_with_the_structure_it_reaches_into() {
        let triangle = |from: f32, to: f32| [from, from, to].map(|z| Vec3::new(3.6, 0.1, z));
        let is_bump = |from, to| place_of(triangle(from, to)) >= STRUCTURES;
        let kind = |from, to| kind_of(place_of(triangle(from, to)));
        for (from, to) in [(1.68, 2.743), (2.743, 1.68), (2.44, 2.46), (2.451, 2.75)] {
            assert_eq!(kind(from, to), Kind::Trench, "{from} {to}");
        }
        assert_eq!(kind(0.518, 0.95), Kind::Hub);
        for (from, to) in [(0.594, 2.45), (2.41, 2.45), (1.6, 2.44)] {
            assert!(is_bump(from, to), "{from} {to}");
        }
    }
}
