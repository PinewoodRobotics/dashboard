//! Cuts the field model up for the heads-up scene: into the structures that can get in the way,
//! each of which fades as a whole, and into pieces of the rest, so that those out of view are not
//! drawn. It goes by position alone, because the merged model has no parts.

use bevy::asset::RenderAssetUsages;
use bevy::camera::primitives::Aabb;
use bevy::mesh::{Indices, MeshVertexAttribute, PrimitiveTopology, VertexAttributeValues};
use bevy::platform::collections::HashMap;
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
/// The end of a bump, from its ridge and above the carpet.
const BUMP_RIDGE_X_M: f32 = 3.645;
const BUMP_END_M: [[f32; 2]; 5] = [
    [-0.5575, 0.0],
    [0.5575, 0.0],
    [0.5575, 0.0165],
    [0.0, 0.1645],
    [-0.5575, 0.0165],
];
/// The frame ends flush with the skin. This is a hair beyond both.
const BUMP_CAPS_M: [f32; 2] = [0.5938, 2.4506];
/// The outermost edge of the skin goes with the hub, so a cap reaches this far in under it.
const BUMP_LIP_M: f32 = 0.01;

/// The wall of the driver stations and all that is fixed to it begins here.
const WALL_FROM_M: f32 = 8.25;
/// The legs of the tower, which reach into the wall, are in here.
const LEGS_FROM_M: Vec3 = Vec3::new(7.2, 0.04, 0.0);
const LEGS_TO_M: Vec3 = Vec3::new(8.33, 1.11, 0.75);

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
    if corners.iter().all(|corner| corner.x.abs() > WALL_FROM_M) {
        return structure(8);
    }
    if x > 6.3 && p.y > 0.035 && z < 1.5 {
        return tower_at(corners);
    }
    let along = if x < 4.2 { 0 } else { 1 };
    STRUCTURES + 4 + 4 * along + 2 * half + side
}

fn tower_at(corners: [Vec3; 3]) -> usize {
    2 + usize::from(corners[0].x < 0.0)
}

/// The solid bodies of a mesh among the legs of the tower. Where the legs meet the wall, position
/// alone does not tell the two apart.
#[derive(Default)]
struct Bodies {
    corners: HashMap<[u32; 3], usize>,
    parents: Vec<usize>,
    /// By root, how near to the middle of the field the body comes.
    nearest: Vec<f32>,
}

impl Bodies {
    fn may_be_leg(corners: [Vec3; 3]) -> bool {
        corners.iter().all(|corner| {
            let corner = Vec3::new(corner.x.abs(), corner.y, corner.z.abs());
            corner.cmpge(LEGS_FROM_M).all() && corner.cmple(LEGS_TO_M).all()
        })
    }

    fn root(&self, mut body: usize) -> usize {
        while self.parents[body] != body {
            body = self.parents[body];
        }
        body
    }

    fn add(&mut self, corners: [Vec3; 3]) {
        let [a, b, c] = corners.map(|corner| {
            let next = self.parents.len();
            let body = *self.corners.entry(corner.to_array().map(f32::to_bits)).or_insert(next);
            if body == next {
                self.parents.push(next);
                self.nearest.push(corner.x.abs());
            }
            let root = self.root(body);
            self.parents[body] = root;
            root
        });
        for other in [b, c] {
            let (into, from) = (self.root(a), self.root(other));
            self.parents[from] = into;
            self.nearest[into] = self.nearest[into].min(self.nearest[from]);
        }
    }

    fn is_leg(&self, corners: [Vec3; 3]) -> bool {
        let body = self.corners.get(&corners[0].to_array().map(f32::to_bits));
        body.is_some_and(|&body| self.nearest[self.root(body)] < WALL_FROM_M)
    }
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

    /// A convex polygon that is seen from the side `toward` points to.
    fn push_flat(&mut self, polygon: &[Vec3], toward: Vec3, color: [u8; 3]) {
        let normal = (polygon[1] - polygon[0]).cross(polygon[2] - polygon[0]);
        let is_front = normal.dot(toward) > 0.0;
        let normal = if is_front { normal } else { -normal };
        let first = self.positions.len() as u32;
        for &corner in polygon {
            self.push(corner, normal, color, true);
        }
        for i in 1..polygon.len() as u32 - 1 {
            let (a, b) = if is_front { (i, i + 1) } else { (i + 1, i) };
            self.indices.extend([first, first + a, first + b]);
        }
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

        let mut bodies = Bodies::default();
        let mut corners = indices.iter();
        while let (Some(a), Some(b), Some(c)) = (corners.next(), corners.next(), corners.next()) {
            let corners = [a, b, c].map(|i| positions[i]);
            if Bodies::may_be_leg(corners) {
                bodies.add(corners);
            }
        }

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
            let place = if Bodies::may_be_leg(corners_at) && bodies.is_leg(corners_at) {
                tower_at(corners_at)
            } else {
                place_of(corners_at)
            };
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

    /// The bumps are hollow, and open where the hub and the trench stand. Once one of those fades,
    /// the frame inside would show.
    fn close_bumps(&mut self) {
        let colors = [Color::srgb(0.0, 0.0, 1.0), Color::srgb(1.0, 0.0, 0.0)].map(look::field_color);
        for (half, color) in [1.0, -1.0].into_iter().zip(colors) {
            for side in [1.0, -1.0] {
                let ridge = Vec3::new(half * BUMP_RIDGE_X_M, 0.1, side * 1.5);
                let surface = &mut self.solid[place_of([ridge; 3])];
                if surface.indices.is_empty() {
                    continue;
                }
                for (z, inward) in BUMP_CAPS_M.into_iter().zip([side, -side]) {
                    let end = BUMP_END_M.map(|[x, y]| Vec3::new(ridge.x + x, y, z * side));
                    surface.push_flat(&end, Vec3::NEG_Z * inward, color);
                    for edge in end[2..].windows(2) {
                        let under = Vec3::Z * inward * BUMP_LIP_M;
                        let lip = [edge[0], edge[1], edge[1] + under, edge[0] + under];
                        surface.push_flat(&lip, Vec3::Y, color);
                    }
                }
            }
        }
    }

    pub fn finish(mut self) -> FieldParts {
        self.close_bumps();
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
    fn the_wall_keeps_what_is_fixed_to_it_and_the_tower_its_legs() {
        let at = |x: f32, y: f32, z: f32| Vec3::new(x, y, z);
        let rail = [at(8.26, 1.96, 0.35), at(8.31, 1.96, 0.4), at(8.26, 1.96, 2.1)];
        assert_eq!(kind_of(place_of(rail)), Kind::Wall);
        let rung = [at(7.2, 1.0, 0.2), at(7.2, 1.0, -0.2), at(7.25, 1.0, 0.2)];
        assert_eq!(kind_of(place_of(rung)), Kind::Tower);

        let leg = [at(7.5, 0.9, 0.3), at(8.3, 0.5, 0.3), at(8.3, 0.45, 0.3)];
        let foot = [leg[2], leg[1], at(8.31, 0.1, 0.3)];
        let plate = foot.map(|corner| corner + 0.005 * Vec3::X);
        let mut bodies = Bodies::default();
        for triangle in [foot, plate, leg] {
            assert!(Bodies::may_be_leg(triangle));
            bodies.add(triangle);
        }
        assert!(bodies.is_leg(leg) && bodies.is_leg(foot));
        assert!(!bodies.is_leg(plate));
    }

    #[test]
    fn the_ends_of_a_bump_are_closed_and_face_out() {
        let mut cutter = Cutter::default();
        for (x, z) in [(3.6, 1.5), (3.6, -1.5), (-3.6, 1.5), (-3.6, -1.5)] {
            let corners = [0.0, 0.1, 0.2].map(|aside| Vec3::new(x, 0.1, z + aside));
            cutter.solid[place_of(corners)].push_flat(&corners, Vec3::Y, [0; 3]);
        }
        cutter.close_bumps();
        for bump in &cutter.solid[STRUCTURES..STRUCTURES + 4] {
            let mut ends = 0;
            for triangle in bump.indices.as_chunks::<3>().0 {
                let [a, b, c] = triangle.map(|i| Vec3::from(bump.positions[i as usize]));
                let normal = (b - a).cross(c - a).normalize_or_zero();
                if normal.z.abs() > 0.9 {
                    let middle = 1.5 * a.z.signum();
                    assert!(normal.z * (a.z - middle) > 0.0);
                    ends += 1;
                }
            }
            assert_eq!(ends, 6);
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
