//! What a piece of the field hides: its triangles as they are drawn, in a tree of boxes, so that a
//! line of sight finds in a few steps whether it meets one.

use bevy::math::Vec3;

const LEAF: usize = 4;

#[derive(Clone, Copy, Debug)]
struct Bounds {
    low: Vec3,
    high: Vec3,
}

impl Bounds {
    const NONE: Self = Self {
        low: Vec3::INFINITY,
        high: Vec3::NEG_INFINITY,
    };

    fn with(self, point: Vec3) -> Self {
        Self {
            low: self.low.min(point),
            high: self.high.max(point),
        }
    }

    fn is_met(&self, from: Vec3, inverse: Vec3) -> bool {
        let a = (self.low - from) * inverse;
        let b = (self.high - from) * inverse;
        let enter = a.min(b).max_element().max(0.0);
        let leave = a.max(b).min_element().min(1.0);
        enter <= leave
    }
}

/// Of the triangles from `first`, or with a `count` of 0 of the two nodes there.
struct Node {
    bounds: Bounds,
    first: u32,
    count: u32,
}

pub struct Cover {
    nodes: Vec<Node>,
    triangles: Vec<[Vec3; 3]>,
}

impl Cover {
    pub fn new(mut triangles: Vec<[Vec3; 3]>) -> Self {
        let mut nodes = vec![Node {
            bounds: Bounds::NONE,
            first: 0,
            count: triangles.len() as u32,
        }];
        let mut at = 0;
        while at < nodes.len() {
            let first = nodes[at].first as usize;
            let part = &mut triangles[first..first + nodes[at].count as usize];
            nodes[at].bounds = part
                .iter()
                .flatten()
                .copied()
                .fold(Bounds::NONE, Bounds::with);
            if part.len() > LEAF {
                let middle = |t: &[Vec3; 3]| t[0] + t[1] + t[2];
                let spread = part.iter().map(middle).fold(Bounds::NONE, Bounds::with);
                let axis = (spread.high - spread.low).max_position();
                let half = part.len() / 2;
                part.select_nth_unstable_by(half, |a, b| {
                    middle(a)[axis].total_cmp(&middle(b)[axis])
                });
                let count = part.len();
                nodes[at].first = nodes.len() as u32;
                nodes[at].count = 0;
                for (first, count) in [(first, half), (first + half, count - half)] {
                    nodes.push(Node {
                        bounds: Bounds::NONE,
                        first: first as u32,
                        count: count as u32,
                    });
                }
            }
            at += 1;
        }
        Self { nodes, triangles }
    }

    pub fn distance(&self, point: Vec3) -> f32 {
        let Bounds { low, high } = self.nodes[0].bounds;
        if self.triangles.is_empty() {
            return f32::INFINITY;
        }
        point.distance(point.clamp(low, high))
    }

    /// Whether the line might, going by the box around everything.
    pub fn may_block(&self, from: Vec3, to: Vec3) -> bool {
        !self.triangles.is_empty() && self.nodes[0].bounds.is_met(from, inverse(to - from))
    }

    pub fn blocks(&self, from: Vec3, to: Vec3) -> bool {
        if self.triangles.is_empty() {
            return false;
        }
        let way = to - from;
        let inverse = inverse(way);
        let mut pending = [0u32; 64];
        let mut count = 1;
        while count > 0 {
            count -= 1;
            let node = &self.nodes[pending[count] as usize];
            if !node.bounds.is_met(from, inverse) {
                continue;
            }
            let first = node.first as usize;
            if node.count == 0 {
                pending[count] = node.first;
                pending[count + 1] = node.first + 1;
                count += 2;
            } else if self.triangles[first..first + node.count as usize]
                .iter()
                .any(|triangle| meets(triangle, from, way))
            {
                return true;
            }
        }
        false
    }
}

fn inverse(way: Vec3) -> Vec3 {
    way.map(|c| if c.abs() < 1e-9 { 1e-9 } else { c }).recip()
}

fn meets([a, b, c]: &[Vec3; 3], from: Vec3, way: Vec3) -> bool {
    let (ab, ac) = (b - a, c - a);
    let p = way.cross(ac);
    let determinant = ab.dot(p);
    if determinant.abs() < 1e-12 {
        return false;
    }
    let s = (from - a) / determinant;
    let u = s.dot(p);
    let q = s.cross(ab);
    let v = way.dot(q);
    let at = ac.dot(q);
    u >= 0.0 && v >= 0.0 && u + v <= 1.0 && (0.0..=1.0).contains(&at)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn quad(corners: [Vec3; 4]) -> [[Vec3; 3]; 2] {
        let [a, b, c, d] = corners;
        [[a, b, c], [a, c, d]]
    }

    /// The sides of a box, without its top and bottom.
    pub fn sides(low: Vec3, high: Vec3) -> Vec<[Vec3; 3]> {
        let ring = [
            Vec3::new(low.x, low.y, low.z),
            Vec3::new(high.x, low.y, low.z),
            Vec3::new(high.x, low.y, high.z),
            Vec3::new(low.x, low.y, high.z),
        ];
        let up = Vec3::Y * (high.y - low.y);
        (0..4)
            .flat_map(|i| {
                let (a, b) = (ring[i], ring[(i + 1) % 4]);
                quad([a, b, b + up, a + up])
            })
            .collect()
    }

    pub fn solid(low: Vec3, high: Vec3) -> Vec<[Vec3; 3]> {
        let mut triangles = sides(low, high);
        for y in [low.y, high.y] {
            triangles.extend(quad([
                Vec3::new(low.x, y, low.z),
                Vec3::new(high.x, y, low.z),
                Vec3::new(high.x, y, high.z),
                Vec3::new(low.x, y, high.z),
            ]));
        }
        triangles
    }

    #[test]
    fn a_line_is_blocked_by_exactly_the_triangles_it_meets() {
        let mut triangles = Vec::new();
        for i in 0..400 {
            let at = |seed: u32| {
                let bits = (i * 7 + seed).wrapping_mul(2_654_435_761);
                (bits >> 16) as f32 / 65536.0 * 4.0 - 2.0
            };
            let corner = Vec3::new(at(0), at(1), at(2));
            let aside = Vec3::new(at(3), at(4), at(5)) * 0.2;
            let up = Vec3::new(at(6), at(1), at(3)) * 0.2;
            triangles.push([corner, corner + aside, corner + up]);
        }
        let cover = Cover::new(triangles.clone());
        let mut blocked = 0;
        for i in 0..60 {
            for j in 0..60 {
                let from = Vec3::new(-3.0, i as f32 / 15.0 - 2.0, j as f32 / 15.0 - 2.0);
                let to = Vec3::new(1.0, j as f32 / 20.0 - 1.5, i as f32 / 20.0 - 1.5);
                let expected = triangles.iter().any(|t| meets(t, from, to - from));
                assert_eq!(cover.blocks(from, to), expected, "{from} {to}");
                blocked += usize::from(expected);
            }
        }
        assert!((50..3500).contains(&blocked), "{blocked}");
    }

    #[test]
    fn a_line_passes_through_an_opening_and_ends_before_what_is_beyond() {
        let hollow = Cover::new(sides(Vec3::splat(-1.0), Vec3::ONE));
        let above = Vec3::new(0.1, 3.0, 0.1);
        assert!(!hollow.blocks(above, Vec3::new(0.2, 0.0, 0.2)));
        assert!(hollow.blocks(above, Vec3::new(1.5, -1.0, 0.0)));
        assert!(hollow.blocks(Vec3::X * 3.0, Vec3::ZERO));
        assert!(!hollow.blocks(Vec3::X * 3.0, Vec3::X * 1.1));
        assert!(!Cover::new(Vec::new()).blocks(Vec3::X, Vec3::ZERO));
    }
}
