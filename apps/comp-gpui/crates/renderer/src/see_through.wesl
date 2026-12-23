import bevy_pbr::render::{
    mesh_functions::{get_tag, get_world_from_local, mesh_position_local_to_world},
    view_transformations::position_world_to_clip,
};
import package::renderer::look::from_srgb;

// The bumper green of `look.rs`.
const GREEN = vec3<f32>(112.0, 205.0, 53.0) / 255.0;
const FILL = 0.14;
const LINE = 0.8;
const LINE_PX = 1.25;

struct Vertex {
    @builtin(instance_index) instance: u32,
    @location(0) position: vec3<f32>,
}

struct Fragment {
    @builtin(position) clip: vec4<f32>,
    @location(0) local: vec3<f32>,
    @location(1) @interpolate(flat) opacity: f32,
}

@vertex
fn vertex(in: Vertex) -> Fragment {
    let world = mesh_position_local_to_world(get_world_from_local(in.instance), vec4(in.position, 1.0));
    var out: Fragment;
    out.clip = position_world_to_clip(world.xyz);
    out.local = in.position;
    out.opacity = f32(get_tag(in.instance)) / 255.0;
    return out;
}

// The box is a unit cube: on each face one coordinate is at 0.5, and the other two say how far
// the edges are, in pixels through their screen rate of change.
@fragment
fn fragment(in: Fragment) -> @location(0) vec4<f32> {
    let from_edge = (0.5 - abs(in.local)) / max(fwidth(in.local), vec3(1e-6));
    let a = abs(in.local);
    let on_face = a >= vec3(max(a.x, max(a.y, a.z)));
    let edge = select(from_edge, vec3(1e6), on_face);
    let line = 1.0 - smoothstep(LINE_PX - 0.5, LINE_PX + 0.5, min(edge.x, min(edge.y, edge.z)));
    return vec4(from_srgb(GREEN), mix(FILL, LINE, line) * in.opacity);
}
