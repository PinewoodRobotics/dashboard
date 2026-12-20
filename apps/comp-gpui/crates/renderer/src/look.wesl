// The look of the heads-up view while driving, shared by everything in it. Colors go to the
// screen exactly as computed: nothing here is tone mapped.

import bevy_pbr::render::mesh_view_bindings::view;

const KEY_DIRECTION = vec3<f32>(0.336861, 0.842152, 0.421076);
const KEY = 0.55;
const FILL_DIRECTION = vec3<f32>(-0.683763, 0.569803, -0.455842);
const FILL = 0.18;

const BACKGROUND = vec3<f32>(0.0);
const FOG_START_M = 5.5;
const FOG_END_M = 17.0;

const CARPET_Y = -0.053;

fn from_srgb(color: vec3<f32>) -> vec3<f32> {
    return select(
        pow((color + 0.055) / 1.055, vec3<f32>(2.4)),
        color / 12.92,
        color <= vec3<f32>(0.04045),
    );
}

fn light(normal: vec3<f32>, ambient: f32) -> f32 {
    return ambient
        + KEY * max(dot(normal, KEY_DIRECTION), 0.0)
        + FILL * max(dot(normal, FILL_DIRECTION), 0.0);
}

fn fogged(color: vec3<f32>, position: vec3<f32>) -> vec3<f32> {
    return mix(color, BACKGROUND, smoothstep(FOG_START_M, FOG_END_M, distance(position, view.world_position)));
}

// Breaks up the bands of a dark gradient. Less than half a step of 8-bit sRGB, so a color that
// is exactly representable stays exact.
fn dithered(color: vec3<f32>, pixel: vec2<f32>) -> vec3<f32> {
    let noise = fract(52.9829189 * fract(dot(floor(pixel), vec2(0.06711056, 0.00583715)))) - 0.5;
    let srgb_step = max(1.8 * sqrt(color), vec3<f32>(1.0 / 12.92)) / 255.0;
    return color + 0.9 * noise * srgb_step;
}

// The bumps that robots drive over, as in ground.rs.
const RIDGE_X_M = 3.645;
const FOOT_M = 0.605;
const EDGE_M = 0.565;
const EDGE_HEIGHT_M = 0.0165;
const SLOPE = 0.265;
const LEVEL_FROM_M = 2.5;
const LEVEL_AT_M = 2.95;

fn ramp_height(x: f32) -> f32 {
    let from_ridge = abs(abs(x) - RIDGE_X_M);
    if from_ridge > FOOT_M {
        return 0.0;
    }
    if from_ridge > EDGE_M {
        return EDGE_HEIGHT_M * (FOOT_M - from_ridge) / (FOOT_M - EDGE_M);
    }
    return EDGE_HEIGHT_M + SLOPE * (EDGE_M - from_ridge);
}

// Height above the carpet of the bump, 0 beside it.
fn bump_height(field: vec2<f32>) -> f32 {
    let across = abs(field.y);
    if across < 0.55 || across > 2.47 {
        return 0.0;
    }
    return ramp_height(field.x);
}

// The same for what does not lie on the bump but stands on it, without its sheer ends.
fn height_under_robot(field: vec2<f32>) -> f32 {
    return ramp_height(field.x) * (1.0 - smoothstep(LEVEL_FROM_M, LEVEL_AT_M, abs(field.y)));
}
