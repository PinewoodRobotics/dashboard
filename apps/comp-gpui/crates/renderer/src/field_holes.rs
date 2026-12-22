//! Fills bolt holes and drops small hardware on flat panels. At driving distance they only show as
//! rows of dark specks: a hole's walls face away from the light and what lies behind it is in deep
//! shade. A hole, or a bolt head, is a small patch of tiny triangles that meets the rest of its
//! mesh only along rings that lie flat in one panel. Its triangles go, and each ring is closed with
//! a flat cap that faces the way the panel does.

use bevy::math::Vec3;
use bevy::platform::collections::HashMap;

/// No edge of a triangle in a hole is longer, and no hole is wider.
const SMALL_M: f32 = 0.02;
const WIDEST_M: f32 = 0.035;
/// The faces around a ring have to be this close to parallel.
const FLAT_COS: f32 = 0.995;

pub struct Cap {
    pub corners: [Vec3; 3],
    pub normal: Vec3,
}

pub struct Filled {
    pub dropped: Vec<bool>,
    pub caps: Vec<Cap>,
}

type Key = [u32; 3];

fn key(p: Vec3) -> Key {
    p.to_array().map(f32::to_bits)
}

fn edge(a: Key, b: Key) -> (Key, Key) {
    if a < b { (a, b) } else { (b, a) }
}

fn root(parents: &mut [usize], mut i: usize) -> usize {
    while parents[i] != i {
        parents[i] = parents[parents[i]];
        i = parents[i];
    }
    i
}

/// `triangles` index `positions`; corners that are at the same place count as one.
pub fn fill(positions: &[Vec3], triangles: &[[usize; 3]]) -> Filled {
    let corners = |t: &[usize; 3]| t.map(|i| positions[i]);
    let small: Vec<usize> = (0..triangles.len())
        .filter(|&t| {
            let [a, b, c] = corners(&triangles[t]);
            a.distance(b).max(b.distance(c)).max(c.distance(a)) < SMALL_M
        })
        .collect();
    let mut dropped = vec![false; triangles.len()];
    let mut caps = Vec::new();
    if small.is_empty() {
        return Filled { dropped, caps };
    }

    let mut edges: HashMap<(Key, Key), Vec<usize>> = HashMap::default();
    for (n, &t) in small.iter().enumerate() {
        let k = corners(&triangles[t]).map(key);
        for (a, b) in [(k[0], k[1]), (k[1], k[2]), (k[2], k[0])] {
            edges.entry(edge(a, b)).or_default().push(n);
        }
    }
    let mut parents: Vec<usize> = (0..small.len()).collect();
    for sharing in edges.values() {
        for &other in &sharing[1..] {
            let (a, b) = (root(&mut parents, sharing[0]), root(&mut parents, other));
            parents[b] = a;
        }
    }
    let mut outside: HashMap<(Key, Key), Vec<Vec3>> = HashMap::default();
    for triangle in triangles {
        let [a, b, c] = corners(triangle);
        if a.distance(b).max(b.distance(c)).max(c.distance(a)) < SMALL_M {
            continue;
        }
        let normal = (b - a).cross(c - a).normalize_or_zero();
        let k = [a, b, c].map(key);
        for (a, b) in [(k[0], k[1]), (k[1], k[2]), (k[2], k[0])] {
            let edge = edge(a, b);
            if edges.contains_key(&edge) {
                outside.entry(edge).or_default().push(normal);
            }
        }
    }

    let mut patches: HashMap<usize, Vec<usize>> = HashMap::default();
    for n in 0..small.len() {
        let r = root(&mut parents, n);
        patches.entry(r).or_default().push(n);
    }
    let mut places: HashMap<Key, Vec3> = HashMap::default();
    for &t in &small {
        for p in corners(&triangles[t]) {
            places.insert(key(p), p);
        }
    }
    'patch: for patch in patches.values() {
        let points = patch.iter().flat_map(|&n| corners(&triangles[small[n]]));
        let (low, high) = points.fold(
            (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
            |(low, high), p| (low.min(p), high.max(p)),
        );
        if (high - low).max_element() > WIDEST_M || patch.len() < 4 {
            continue;
        }
        let mut rim: Vec<((Key, Key), Vec3)> = Vec::new();
        for &n in patch {
            let k = corners(&triangles[small[n]]).map(key);
            for (a, b) in [(k[0], k[1]), (k[1], k[2]), (k[2], k[0])] {
                let edge = edge(a, b);
                let inside = edges[&edge].len();
                match outside.get(&edge) {
                    Some(normals) if inside == 1 && normals.len() == 1 => {
                        rim.push((edge, normals[0]));
                    }
                    None if inside == 2 => {}
                    _ => continue 'patch,
                }
            }
        }
        if rim.len() < 3 {
            continue;
        }
        let mut loops: Vec<Vec<usize>> = Vec::new();
        let mut taken = vec![false; rim.len()];
        for start in 0..rim.len() {
            if taken[start] {
                continue;
            }
            let mut ring = vec![start];
            taken[start] = true;
            let mut grew = true;
            while grew {
                grew = false;
                for other in 0..rim.len() {
                    if taken[other] {
                        continue;
                    }
                    let (a, b) = rim[other].0;
                    let joins = ring.iter().any(|&r| {
                        let (c, d) = rim[r].0;
                        a == c || a == d || b == c || b == d
                    });
                    if joins {
                        taken[other] = true;
                        ring.push(other);
                        grew = true;
                    }
                }
            }
            loops.push(ring);
        }
        let mut patch_caps = Vec::new();
        for ring in &loops {
            if ring.len() < 3 {
                continue 'patch;
            }
            let normal = ring
                .iter()
                .map(|&r| rim[r].1)
                .sum::<Vec3>()
                .normalize_or_zero();
            if ring.iter().any(|&r| rim[r].1.dot(normal) < FLAT_COS) {
                continue 'patch;
            }
            let ends: Vec<(Vec3, Vec3)> = ring
                .iter()
                .map(|&r| (places[&rim[r].0.0], places[&rim[r].0.1]))
                .collect();
            let middle = ends.iter().map(|(a, b)| *a + *b).sum::<Vec3>() / (2 * ends.len()) as f32;
            for (a, b) in ends {
                let (a, b) = if (a - middle).cross(b - middle).dot(normal) >= 0.0 {
                    (a, b)
                } else {
                    (b, a)
                };
                patch_caps.push(Cap {
                    corners: [middle, a, b],
                    normal,
                });
            }
        }
        for &n in patch {
            dropped[small[n]] = true;
        }
        caps.extend(patch_caps);
    }
    Filled { dropped, caps }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plate_with_hole(radius: f32, sides: usize) -> (Vec<Vec3>, Vec<[usize; 3]>) {
        let mut positions = Vec::new();
        let mut triangles = Vec::new();
        let ring = |y: f32, positions: &mut Vec<Vec3>| {
            let first = positions.len();
            for i in 0..sides {
                let angle = std::f32::consts::TAU * i as f32 / sides as f32;
                positions.push(Vec3::new(radius * angle.cos(), y, radius * angle.sin()));
            }
            first
        };
        for (y, up) in [(0.005, true), (0.0, false)] {
            let hole = ring(y, &mut positions);
            let corner = positions.len();
            for (x, z) in [(0.1, 0.1), (-0.1, 0.1), (-0.1, -0.1), (0.1, -0.1)] {
                positions.push(Vec3::new(x, y, z));
            }
            for i in 0..sides {
                let j = (i + 1) % sides;
                let nearest = corner + (i * 4 / sides);
                let (a, b) = (hole + i, hole + j);
                triangles.push(if up { [a, b, nearest] } else { [a, nearest, b] });
            }
            for k in 0..4 {
                let at = hole + (k + 1) * sides / 4 % sides;
                let (a, b) = (corner + k, corner + (k + 1) % 4);
                triangles.push(if up { [at, a, b] } else { [at, b, a] });
            }
        }
        for i in 0..sides {
            let j = (i + 1) % sides;
            triangles.push([i, j, sides + 4 + i]);
            triangles.push([j, sides + 4 + j, sides + 4 + i]);
        }
        (positions, triangles)
    }

    #[test]
    fn a_bolt_hole_is_capped_on_both_sides_of_its_plate() {
        let (positions, triangles) = plate_with_hole(0.004, 12);
        let filled = fill(&positions, &triangles);
        let walls = triangles.len() - 24 - 8;
        assert_eq!(walls, 24);
        assert_eq!(filled.dropped.iter().filter(|&&d| d).count(), walls);
        assert_eq!(filled.caps.len(), 24);
        for cap in &filled.caps {
            let [m, a, b] = cap.corners;
            let facing = (a - m).cross(b - m).dot(cap.normal);
            assert!(facing > 0.0 && cap.normal.y.abs() > 0.99);
            assert_eq!(cap.normal.y > 0.0, m.y > 0.001);
        }
    }

    #[test]
    fn a_hole_too_wide_to_be_a_bolt_hole_stays() {
        let (positions, triangles) = plate_with_hole(0.03, 64);
        let filled = fill(&positions, &triangles);
        assert!(filled.dropped.iter().all(|&d| !d) && filled.caps.is_empty());
    }
}
