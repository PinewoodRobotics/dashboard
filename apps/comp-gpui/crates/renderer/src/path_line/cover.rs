//! What of the field a mesh of the ribbon covers, for tests.

use std::f64::consts::PI;

use bevy::mesh::VertexAttributeValues;
use dash_core::field::Vec3;

use super::*;

/// What a mesh of the ribbon covers, as the strips on either side of its middle.
pub(super) struct Cover(Vec<[Point; 4]>);

impl Cover {
    const STEP_M: f64 = 0.01;

    pub(super) fn new(positions: &[Point], shown: impl Fn(usize) -> bool) -> Self {
        let rows: Vec<&[Point]> = positions.chunks(SPANS_ACROSS + 1).collect();
        let strips = (1..rows.len())
            .filter(|&r| shown(r - 1) && shown(r))
            .flat_map(|r| {
                [0, SPANS_ACROSS].map(|edge| {
                    let middle = SPANS_ACROSS / 2;
                    [
                        rows[r - 1][middle],
                        rows[r - 1][edge],
                        rows[r][edge],
                        rows[r][middle],
                    ]
                })
            })
            .collect();
        Self(strips)
    }

    pub(super) fn contains(&self, p: Point) -> bool {
        const NEAR_M: f64 = 1e-4;
        let within = |[a, b, c]: [Point; 3]| {
            let sides = [(a, b), (b, c), (c, a)].map(|(from, to)| {
                let length = gap(from, to).max(1e-9);
                ((to[0] - from[0]) * (p[1] - from[1]) - (to[1] - from[1]) * (p[0] - from[0]))
                    / length
            });
            let bounded = (0..2).all(|axis| {
                let all = [a[axis], b[axis], c[axis]];
                let low = all.into_iter().fold(f64::INFINITY, f64::min);
                let high = all.into_iter().fold(f64::NEG_INFINITY, f64::max);
                (low - NEAR_M..=high + NEAR_M).contains(&p[axis])
            });
            bounded && (sides.iter().all(|&d| d > -NEAR_M) || sides.iter().all(|&d| d < NEAR_M))
        };
        self.0
            .iter()
            .any(|&[a, b, c, d]| within([a, b, c]) || within([a, c, d]))
    }

    /// The shortest way across through `middle`, as far as twice the width of the ribbon.
    pub(super) fn width_at(&self, middle: Point) -> f64 {
        let near = Self(
            self.0
                .iter()
                .filter(|strip| {
                    strip
                        .iter()
                        .any(|&corner| gap(corner, middle) < 2.0 * WIDTH_M)
                })
                .copied()
                .collect(),
        );
        let most = (WIDTH_M / Self::STEP_M).round() as usize;
        (0..12)
            .map(|k| {
                let (sin, cos) = (f64::from(k) * PI / 12.0).sin_cos();
                let reach = [-1.0, 1.0].map(|way| {
                    (1..=most)
                        .take_while(|&n| {
                            let out = way * n as f64 * Self::STEP_M;
                            near.contains([middle[0] + cos * out, middle[1] + sin * out])
                        })
                        .count()
                });
                (reach[0] + reach[1]) as f64 * Self::STEP_M
            })
            .fold(f64::INFINITY, f64::min)
    }
}

fn gap(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// The vertices of the mesh on the field, a row across the ribbon after another.
pub(super) fn field_points(mesh: &Mesh) -> Vec<Point> {
    let Some(VertexAttributeValues::Float32x3(positions)) =
        mesh.attribute(Mesh::ATTRIBUTE_POSITION)
    else {
        panic!("positions");
    };
    positions
        .iter()
        .map(|p| {
            let (x, y) = frame::from_world(Vec3::new(f64::from(p[0]), 0.0, f64::from(p[2])));
            [x, y]
        })
        .collect()
}
