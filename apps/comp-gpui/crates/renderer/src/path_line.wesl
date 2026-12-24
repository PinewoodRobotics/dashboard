import bevy_pbr::render::{
    mesh_functions::{get_world_from_local, mesh_position_local_to_world},
    view_transformations::position_world_to_clip,
};
import package::renderer::look::bump_height;

struct PathLine {
    color: vec4<f32>,
    // Meters along the path between which it is drawn.
    start: f32,
    end: f32,
    // Meters after `start` over which it fades in, if that end lies open.
    start_fade: f32,
    // Meters before `end` over which it fades out.
    fade: f32,
    // Shares of the width missing on either side at `start`, and the meters in which they come in.
    cut_off: vec2<f32>,
    widen: f32,
    // The share of the width lost where it has faded out.
    taper: f32,
    // Meters above the carpet, or above the bump it crosses.
    lift: f32,
    // Meters along by which all of it counts as below the path that replaces it.
    behind: f32,
}

// Earlier parts of a path count as above later ones where it crosses itself, in this many meters
// ahead of the robot.
const ORDERED_M = 15.0;
const NEARER_PER_M = 2.0e-5;

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> line: PathLine;

struct Fragment {
    @builtin(position) clip: vec4<f32>,
    // Meters along the path, then 0 at one edge to 1 at the other.
    @location(0) uv: vec2<f32>,
}

@vertex
fn vertex(
    @builtin(instance_index) instance: u32,
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
) -> Fragment {
    let field = position.xz;
    let local = vec4(field.x, line.lift + bump_height(field), field.y, 1.0);
    let world = mesh_position_local_to_world(get_world_from_local(instance), local);
    var out: Fragment;
    out.clip = position_world_to_clip(world.xyz);
    let above = clamp(ORDERED_M + line.start - uv.x, 0.0, ORDERED_M) - line.behind;
    out.clip.z *= 1.0 + above * NEARER_PER_M;
    out.uv = uv;
    return out;
}

fn coverage(in: Fragment) -> f32 {
    let along = clamp((in.uv.x - line.start) / fwidth(in.uv.x) + 0.5, 0.0, 1.0);
    let left = clamp((line.end - in.uv.x) / line.fade, 0.0, 1.0);
    let narrow = 0.5 * line.taper * (1.0 - left);
    let cut_off = line.cut_off * (1.0 - smoothstep(0.0, 1.0, (in.uv.x - line.start) / line.widen)) + narrow;
    let edge = min(in.uv.y - cut_off.x, 1.0 - cut_off.y - in.uv.y);
    let across = clamp(edge / fwidth(in.uv.y) + 0.5, 0.0, 1.0);
    let open = smoothstep(0.0, 1.0, (in.uv.x - line.start) / max(line.start_fade, 1e-4));
    let ahead = smoothstep(0.0, 1.0, left);
    return along * across * open * ahead;
}

// A strong color loses some chroma and value, so that it sits on the lit carpet instead of on top
// of it. Grays stay as they are.
const CALMER_CHROMA = 0.85;
const CALMER_VALUE = 0.85;

fn calmer(color: vec3<f32>) -> vec3<f32> {
    let gray = vec3(dot(color, vec3(0.2126, 0.7152, 0.0722)));
    let chroma = max(color.r, max(color.g, color.b)) - min(color.r, min(color.g, color.b));
    return mix(gray, color, CALMER_CHROMA) * mix(1.0, CALMER_VALUE, saturate(2.0 * chroma));
}

@fragment
fn fragment(in: Fragment) -> @location(0) vec4<f32> {
    return vec4(calmer(line.color.rgb), line.color.a * coverage(in));
}

@fragment
fn depth_only(in: Fragment) -> @location(0) vec4<f32> {
    if coverage(in) < 0.999 {
        discard;
    }
    return vec4<f32>(0.0);
}
