import bevy_pbr::render::view_transformations::position_world_to_clip;
import package::renderer::look::{CARPET_Y, bump_height, dithered, fogged, from_srgb};

struct FuelMap {
    opacity: f32,
    // How far it has gone from the older estimate, in red, to the newer one, in green.
    share: f32,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> map: FuelMap;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var balls: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var balls_sampler: sampler;

const LIFT_M = 0.004;
const HALF_FIELD_M = vec2<f32>(8.2705, 4.0345);
const CELL_M = 0.25;
// A texel holds twentieths of a ball.
const MOST_BALLS = 12.75;

const YELLOW = vec3<f32>(1.0, 0.87, 0.06);
const MOST_ALPHA = 0.8;
// Balls in a cell that bring it 63% of the way there. The power keeps a few in sight without
// making every heap look the same.
const DENSE_BALLS = 2.0;
const FEW_POWER = 0.85;

struct Fragment {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
}

@vertex
fn vertex(@location(0) position: vec3<f32>) -> Fragment {
    let field = position.xz;
    let world = vec3(field.x, CARPET_Y + LIFT_M + bump_height(field), field.y);
    var out: Fragment;
    out.clip = position_world_to_clip(world);
    out.world = world;
    return out;
}

// A cubic B-spline through the cells, in four samples of two by two. Linear alone shows the grid.
fn balls_at(field: vec2<f32>) -> f32 {
    let size = vec2<f32>(textureDimensions(balls));
    let cell = vec2(HALF_FIELD_M.x - field.x, field.y + HALF_FIELD_M.y) / CELL_M - 0.5;
    let whole = floor(cell);
    let f = cell - whole;
    let g = 1.0 - f;
    let w0 = g * g * g / 6.0;
    let w1 = 2.0 / 3.0 - 0.5 * f * f * (2.0 - f);
    let w3 = f * f * f / 6.0;
    let near = w0 + w1;
    let far = 1.0 - near;
    let a = (whole - 0.5 + w1 / near) / size;
    let b = (whole + 1.5 + w3 / far) / size;
    let both = near.y * (near.x * textureSampleLevel(balls, balls_sampler, a, 0.0)
        + far.x * textureSampleLevel(balls, balls_sampler, vec2(b.x, a.y), 0.0))
        + far.y * (near.x * textureSampleLevel(balls, balls_sampler, vec2(a.x, b.y), 0.0)
        + far.x * textureSampleLevel(balls, balls_sampler, b, 0.0));
    return mix(both.r, both.g, map.share) * MOST_BALLS;
}

@fragment
fn fragment(in: Fragment) -> @location(0) vec4<f32> {
    let dense = 1.0 - exp(-pow(max(balls_at(in.world.xz), 0.0) / DENSE_BALLS, FEW_POWER));
    let glow = MOST_ALPHA * dense;
    // What is below gives way faster than the yellow comes in: mixed evenly, a little yellow turns
    // the blue bump pink and the carpet khaki.
    let covered = 1.0 - (1.0 - glow) * (1.0 - glow);
    let color = from_srgb(YELLOW) * glow / max(covered, 1e-5);
    return vec4(dithered(fogged(color, in.world), in.clip.xy), covered * map.opacity);
}
