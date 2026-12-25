// The look of the heads-up view while driving, shared by everything in it: matte clay under one
// strong, high key light, a dimmer sky and a faint light from the far side. Light is added up
// linear and then tone mapped for the screen.

import bevy_pbr::render::mesh_view_bindings::view;

const KEY_DIRECTION = vec3<f32>(0.250059, 0.800190, 0.545129);
const KEY = vec3<f32>(1.0, 0.97, 0.92);
const KEY_WRAP = 0.12;
const SKY = vec3<f32>(0.32, 0.34, 0.38);
const GROUND = vec3<f32>(0.05, 0.05, 0.05);
const FAR_SIDE_DIRECTION = vec3<f32>(-0.399004, 0.349128, -0.847883);
const FAR_SIDE = vec3<f32>(0.17, 0.175, 0.18);
const EXPOSURE = 1.0;

// The flat light of the others' markers, which are not clay.
const FILL_DIRECTION = vec3<f32>(-0.683763, 0.569803, -0.455842);
const FILL = 0.18;
const KEY_FLAT = 0.55;

const HORIZON = vec3<f32>(0.0);
const ZENITH = vec3<f32>(0.0);
// Across the carpet, from the camera.
const FOG_FROM_M = 8.0;
const FOG_REACH_M = 11.0;
// A structure that has faded away keeps only this much of its own color, the rest is what lies
// behind it far away, so that it never shows lighter than the background.
const GHOST_OWN = 0.25;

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
        + KEY_FLAT * max(dot(normal, KEY_DIRECTION), 0.0)
        + FILL * max(dot(normal, FILL_DIRECTION), 0.0);
}

// `open` is how much of the sky a surface sees, `key` how much of the key light reaches it.
fn clay(albedo: vec3<f32>, normal: vec3<f32>, open: f32, key: f32) -> vec3<f32> {
    let sky = mix(GROUND, SKY, 0.5 + 0.5 * normal.y);
    let far_side = FAR_SIDE * max(dot(normal, FAR_SIDE_DIRECTION), 0.0);
    let facing = max((dot(normal, KEY_DIRECTION) + KEY_WRAP) / (1.0 + KEY_WRAP), 0.0);
    return albedo * ((sky + far_side) * open + KEY * facing * key);
}

// The shoulder of Khronos PBR Neutral, without its toe: colors stay true up to bright highlights,
// which roll off to white instead of clipping, and dark colors are not pushed down.
fn tone_mapped(color: vec3<f32>) -> vec3<f32> {
    let start = 0.76;
    let desaturation = 0.15;
    var c = color * EXPOSURE;
    let peak = max(c.r, max(c.g, c.b));
    if peak < start {
        return c;
    }
    let d = 1.0 - start;
    let new_peak = 1.0 - d * d / (peak + d - start);
    c *= new_peak / peak;
    let g = 1.0 - 1.0 / (desaturation * (peak - new_peak) + 1.0);
    return mix(c, vec3<f32>(new_peak), g);
}

fn background(direction: vec3<f32>) -> vec3<f32> {
    return mix(HORIZON, ZENITH, smoothstep(0.0, 0.85, direction.y));
}

fn fog(position: vec3<f32>) -> f32 {
    let across = max(distance(position.xz, view.world_position.xz) - FOG_FROM_M, 0.0) / FOG_REACH_M;
    return 1.0 - exp(-across * across);
}

fn fogged(color: vec3<f32>, position: vec3<f32>) -> vec3<f32> {
    let direction = normalize(position - view.world_position);
    return mix(color, background(direction), fog(position));
}

fn ghosted(color: vec3<f32>, position: vec3<f32>) -> vec3<f32> {
    return mix(background(normalize(position - view.world_position)), color, GHOST_OWN);
}

// Breaks up the bands of a dark gradient. Less than half a step of 8-bit sRGB, so a color that
// is exactly representable stays exact. GPUs may still round that up from black, so there the
// noise is no more than the color itself.
fn dithered(color: vec3<f32>, pixel: vec2<f32>) -> vec3<f32> {
    let noise = fract(52.9829189 * fract(dot(floor(pixel), vec2(0.06711056, 0.00583715)))) - 0.5;
    let srgb_step = max(1.8 * sqrt(color), vec3<f32>(1.0 / 12.92)) / 255.0;
    return color + min(0.9 * noise * srgb_step, color);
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
