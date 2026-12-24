//! Cuts the field model up for the heads-up scene: into the structures that can get in the way,
//! each of which fades as a whole, and into pieces of the rest, so that those out of view are not
//! drawn. It goes by position alone, because the merged model has no parts.

use bevy::asset::RenderAssetUsages;
use bevy::camera::primitives::Aabb;
use bevy::mesh::{Indices, MeshVertexAttribute, PrimitiveTopology, VertexAttributeValues};
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::render::render_resource::VertexFormat;

use crate::field_holes;
use crate::field_places::{
    BUMP_ENDS_M, Kind, PLACES, STRUCTURES, WALL_FROM_M, kind_of, place_of, tower_at,
};
use crate::look;

pub const ATTRIBUTE_NORMAL: MeshVertexAttribute =
    MeshVertexAttribute::new("PackedNormal", 0x5d1c_0b1a_77e0, VertexFormat::Snorm8x4);
pub const ATTRIBUTE_TINT: MeshVertexAttribute =
    MeshVertexAttribute::new("Tint", 0x5d1c_0b1a_77e1, VertexFormat::Unorm8x4);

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
const RAIL_FROM_M: f32 = 4.0;

/// Where in |x| the sections of the guardrails end, and where each is drawn on to. The CAD leaves
/// 8 mm between them, and 7 cm of the top rail at one side of each gate.
const RAIL_ENDS_M: [(f32, f32); 13] = [
    (0.9144, 0.91835),
    (0.9223, 0.91835),
    (2.7511, 2.7551),
    (2.7591, 2.7551),
    (4.5879, 4.59185),
    (4.5958, 4.59185),
    (4.9926, 4.9895),
    (5.0626, 4.9895),
    (5.9578, 6.0309),
    (6.0278, 6.0309),
    (6.4246, 6.42855),
    (6.4325, 6.42855),
    (8.2613, 8.2753),
];
/// The same for the clear panels in them.
const PANEL_ENDS_M: [(f32, f32); 12] = [
    (0.0040, 0.0),
    (1.8328, 1.83675),
    (1.8407, 1.83675),
    (3.6695, 3.67345),
    (3.6774, 3.67345),
    (4.9220, 4.93035),
    (4.9387, 4.93035),
    (6.0817, 6.09005),
    (6.0984, 6.09005),
    (7.3430, 7.34695),
    (7.3509, 7.34695),
    (8.2653, 8.2753),
];
const END_WITHIN_M: f32 = 3e-4;
/// The top rail: its y and |z|, and how far the feet reach around it, a few millimeters beyond its
/// own radius. That collar would show as a dark ring at every joint.
const TOP_RAIL_M: Vec2 = Vec2::new(0.4894, 4.0747);
const COLLAR_RADIUS_M: f32 = 0.0275;

fn is_in_collar(p: Vec3) -> bool {
    TOP_RAIL_M.distance(Vec2::new(p.y, p.z.abs())) < COLLAR_RADIUS_M
}

fn joined(p: Vec3, ends: &[(f32, f32)]) -> Vec3 {
    if p.z.abs() < RAIL_FROM_M {
        return p;
    }
    let end = ends
        .iter()
        .find(|(end, _)| (p.x.abs() - end).abs() < END_WITHIN_M);
    end.map_or(p, |&(_, to)| p.with_x(to.copysign(p.x)))
}

/// Of the hub without its poles, and of a trench its foot and its beam, without the sign on it: the
/// least and the greatest |x|, y and |z|.
const HUB_BODY_M: [[f32; 2]; 3] = [[3.04, 4.25], [0.0, 1.83], [0.0, 0.6]];
const TRENCH_FOOT_M: [[f32; 2]; 3] = [[3.05, 4.24], [0.0, 0.4], [2.45, 2.76]];
const TRENCH_BEAM_M: [[f32; 2]; 3] = [[3.44, 3.85], [0.46, 0.74], [2.45, 4.12]];
/// The solid middle of the wall at positive x; the other wall is this one turned half around. It
/// really ends at 8.33 and 1.99. The rest makes up for how deep `sight.rs` wants a line of sight
/// inside, and for the front of a robot being hidden before its middle.
const WALL_PANEL_M: [[f32; 2]; 3] = [[8.25, 8.65], [0.0, 2.25], [-0.92, 0.34]];

/// The blocks that stand for a structure with these bounds where it may hide a robot.
pub fn bodies_of(kind: Kind, low: Vec3, high: Vec3) -> Vec<(Vec3, Vec3)> {
    let middle = low.midpoint(high);
    let half = middle.x.signum();
    let side = if kind == Kind::Wall {
        half
    } else {
        middle.z.signum()
    };
    let place = |[x, y, z]: [[f32; 2]; 3]| {
        let [near, far] = [0, 1].map(|end| Vec3::new(x[end], y[end], z[end]));
        let sides = Vec3::new(half, 1.0, side);
        let (a, b) = (near * sides, far * sides);
        (a.min(b), a.max(b))
    };
    match kind {
        Kind::Hub => {
            let (low, high) = place(HUB_BODY_M);
            vec![(low.with_z(-HUB_BODY_M[2][1]), high.with_z(HUB_BODY_M[2][1]))]
        }
        Kind::Trench => vec![place(TRENCH_FOOT_M), place(TRENCH_BEAM_M)],
        Kind::Tower => vec![(low, high)],
        Kind::Wall => vec![(low, high), place(WALL_PANEL_M)],
    }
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
    /// Below `STRUCTURES`, as the light bake numbers the structures.
    pub place: usize,
    pub kind: Kind,
    pub low: Vec3,
    pub high: Vec3,
    /// The parts of it that can hide a robot.
    pub bodies: Vec<(Vec3, Vec3)>,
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
        let rail = look::rail_color(material.base_color);
        let tape = look::tape_color(material.base_color);
        let is_plate = !look::is_hook_tape(material.base_color);
        let is_glass = material.alpha_mode == AlphaMode::Blend;
        let surfaces = if is_glass {
            &mut self.glass
        } else {
            &mut self.solid
        };
        let normal_to_field = Mat3::from_mat4(to_field).inverse().transpose();
        let is_foot = look::is_rail_foot(material.base_color);
        let ends: &[(f32, f32)] = if is_glass {
            &PANEL_ENDS_M
        } else if rail.is_some() && !is_foot {
            &RAIL_ENDS_M
        } else {
            &[]
        };
        let positions: Vec<Vec3> = positions
            .iter()
            .map(|&p| joined(to_field.transform_point3(p.into()), ends))
            .collect();

        let mut bodies = Bodies::default();
        let mut corners = indices.iter();
        while let (Some(a), Some(b), Some(c)) = (corners.next(), corners.next(), corners.next()) {
            let corners = [a, b, c].map(|i| positions[i]);
            if Bodies::may_be_leg(corners) {
                bodies.add(corners);
            }
        }

        let triangles: Vec<[usize; 3]> = indices
            .iter()
            .collect::<Vec<_>>()
            .as_chunks::<3>()
            .0
            .to_vec();
        let filled = if is_glass {
            field_holes::Filled {
                dropped: vec![false; triangles.len()],
                caps: Vec::new(),
            }
        } else {
            field_holes::fill(&positions, &triangles)
        };

        // Nearly every vertex is used in one place only, so remembering the last one is enough.
        let mut copies = vec![(usize::MAX, 0u32); positions.len()];
        for (&corners, _) in triangles.iter().zip(&filled.dropped).filter(|(_, d)| !**d) {
            let [a, b, c] = corners.map(|i| positions[i]);
            let highest = a.y.max(b.y).max(c.y);
            let corners_at = [a, b, c];
            if is_foot && corners_at.into_iter().all(is_in_collar) {
                continue;
            }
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
            let on_rail = rail.is_some() && (a.z + b.z + c.z).abs() / 3.0 > RAIL_FROM_M;
            let (key, color) = match rail {
                Some(rail) if on_rail => (2 * place + 1, rail),
                _ => (2 * place, color),
            };
            let surface = &mut surfaces[place];
            for i in corners {
                if copies[i].0 != key {
                    let normal = normal_to_field * Vec3::from(normals[i]);
                    copies[i] = (key, surface.push(positions[i], normal, color, true));
                }
                surface.indices.push(copies[i].1);
            }
        }
        for cap in filled.caps {
            if cap.corners.iter().all(|corner| corner.y < CARPET_LAYER_M) {
                continue;
            }
            let place = place_of(cap.corners);
            let on_rail = rail.is_some() && cap.corners[0].z.abs() > RAIL_FROM_M;
            let color = rail.filter(|_| on_rail).unwrap_or(color);
            let surface = &mut surfaces[place];
            for corner in cap.corners {
                let index = surface.push(corner, cap.normal, color, true);
                surface.indices.push(index);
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
                    place,
                    kind: kind_of(place),
                    low,
                    high,
                    bodies: bodies_of(kind_of(place), low, high),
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
    fn the_sections_of_a_guardrail_meet() {
        for ends in [&RAIL_ENDS_M[..], &PANEL_ENDS_M[..]] {
            for &(end, to) in ends {
                for side in [1.0, -1.0] {
                    let at = |x: f32, z: f32| Vec3::new(side * x, 0.4, z);
                    assert_eq!(joined(at(end + 1e-4, 4.06), ends), at(to, 4.06));
                    assert_eq!(joined(at(end, 3.9), ends), at(end, 3.9));
                    assert_eq!(joined(at(end + 0.001, 4.06), ends), at(end + 0.001, 4.06));
                }
            }
        }
    }

    #[test]
    fn a_foot_ends_below_the_top_rail() {
        for side in [1.0, -1.0] {
            let at = |y: f32, z: f32| Vec3::new(0.916, y, side * z);
            assert!(is_in_collar(at(0.5145, 4.0747)) && is_in_collar(at(0.4894, 4.0485)));
            assert!(!is_in_collar(at(0.46, 4.0747)) && !is_in_collar(at(0.4894, 4.104)));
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
