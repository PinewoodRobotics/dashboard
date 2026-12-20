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
    // How much of each vertex's `drift` is left.
    drift: f32,
    // Meters above the carpet, or above the bump it crosses.
    lift: f32,
}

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
    @location(2) drift: vec2<f32>,
) -> Fragment {
    let field = position.xz + drift * line.drift;
    let local = vec4(field.x, line.lift + bump_height(field), field.y, 1.0);
    let world = mesh_position_local_to_world(get_world_from_local(instance), local);
    var out: Fragment;
    out.clip = position_world_to_clip(world.xyz);
    out.uv = uv;
    return out;
}

@fragment
fn fragment(in: Fragment) -> @location(0) vec4<f32> {
    let along = clamp((in.uv.x - line.start) / fwidth(in.uv.x) + 0.5, 0.0, 1.0);
    let edge = min(in.uv.y, 1.0 - in.uv.y);
    let across = clamp(edge / fwidth(in.uv.y) + 0.5, 0.0, 1.0);
    let open = smoothstep(0.0, 1.0, (in.uv.x - line.start) / max(line.start_fade, 1e-4));
    let ahead = smoothstep(0.0, 1.0, (line.end - in.uv.x) / line.fade);
    return vec4(line.color.rgb, line.color.a * along * across * open * ahead);
}
