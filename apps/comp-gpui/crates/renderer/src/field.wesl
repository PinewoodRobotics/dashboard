import bevy_pbr::render::{
    mesh_functions::{get_tag, get_world_from_local, mesh_position_local_to_world},
    mesh_view_bindings::view,
    view_transformations::position_world_to_clip,
};
import package::renderer::look::{
    CARPET_Y, background, bump_height, clay, dithered, fogged, from_srgb, ghosted, tone_mapped,
};

// Baked by `examples/bake_field_light.rs`: how open each cell of the field is toward +x, -x, +y
// and -y, then toward +z and -z and how much key light reaches it; and for the carpet alone how
// open it is to the sky and its key light, both again without the structure that shades it most,
// and that structure.
@group(constants::MATERIAL_BIND_GROUP) @binding(0) var light_open: texture_3d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var light_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var light_rest: texture_3d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var light_floor: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(4) var light_caster: texture_2d<f32>;

struct FieldState {
    // World x and z of the robot, and how much its light shows.
    robot: vec4<f32>,
    // How much of each structure shows, in the order of the bake.
    shown: array<vec4<f32>, 3>,
    // The middle of the robot's box and its yaw, then half its size.
    robot_box: array<vec4<f32>, 2>,
    // The middle of the robot's outline and how much it shows, the rotation from its frame to the
    // world, and half its size.
    outline: array<vec4<f32>, 3>,
}
@group(constants::MATERIAL_BIND_GROUP) @binding(5) var<uniform> state: FieldState;

const LIGHT_LOW = vec3<f32>(-9.28, 0.0, -4.44);
const LIGHT_HIGH = vec3<f32>(9.28, 3.12, 4.44);
// About a cell, so that a surface does not shade itself.
const LIGHT_LIFT_M = 0.07;
// Deepens the baked shade, which counts far hits as only a little shade.
const OPEN_POWER = 1.6;
// The carpet stays this light at least. The robot keeps the same, in `field.rs`.
const FLOOR_OPEN_POWER = 1.6;
const FLOOR_OPEN_LEAST = 0.35;
const FLOOR_KEY_LEAST = 0.2;
const STRUCTURES = 10u;

// Clear panels take the carpet's color, so that against the dark beyond the field they do not
// show as pale sheets.
const GLASS_ALPHA = 0.1;
// While the field fades, the camera may pass right through it.
const GONE_AT_M = 0.5;
const WHOLE_AT_M = 1.5;
// A structure that does not fade gives way only right before the camera.
const DISSOLVED_AT_M = 0.1;
// As in `sight.rs`.
const DISSOLVED_BEFORE_M = 0.25;
// As in `sight.rs`.
const EDGE_M = 0.15;
const CLEAR_FROM_M = 0.1;
const CLEAR_OVER_M = 0.5;
const CLOSEST_STEPS = 10;
// What is left of a surface where it has cleared for the robot.
const CLEARED_OPACITY = 0.15;
// As in `sight.rs`.
const OUTLINE_CORNER_M = 0.06;
const OUTLINE_BEFORE_M = 0.1;
const OUTLINE_OVER_M = 0.3;
const OUTLINE_WALL_M = 0.3;
const OUTLINE_LINE = 0.9;
const OUTLINE_FILL = 0.06;
const OUTLINE_LINE_PX = 0.8;
const OUTLINE_HIDDEN = vec2<f32>(0.3, 0.65);
// The bumper green of `look.rs`.
const GREEN = vec3<f32>(112.0, 205.0, 53.0) / 255.0;

const CARPET = vec3<f32>(88.0, 92.0, 98.0) / 255.0;
const HALF_FIELD = vec2<f32>(8.27, 4.035);
// Under the middle of the driver station walls and the guardrails. Beyond it the floor is black.
const CARPET_END = vec2<f32>(8.295, 4.085);
// The arena's lamps hang over the field, so the carpet is lightest in its middle.
const LAMPS_FALL_OFF = 0.16;
// Around the robot the carpet is a little lighter, as if it drove under its own light.
const ROBOT_LIGHT = 0.1;
const ROBOT_LIGHT_M = vec2<f32>(2.5, 8.0);

const FOOTPRINT = vec3<f32>(100.0, 104.0, 110.0) / 255.0;

const ROBOT_HALF = 0.444;
const ROBOT_CORNER = 0.06;
const ROBOT_SHADOW_ALPHA = 0.7;
const ROBOT_SHADOW_LIFT = 0.006;
const PARKED_GROUND = vec3<f32>(43.0, 46.0, 51.0) / 255.0;
const PARKED_GROUND_M = vec2<f32>(0.3, 1.8);

fn field_light(world: vec3<f32>, normal: vec3<f32>) -> vec2<f32> {
    let at = world - vec3(0.0, CARPET_Y, 0.0) + normal * LIGHT_LIFT_M;
    let cell = (at - LIGHT_LOW) / (LIGHT_HIGH - LIGHT_LOW);
    let uvw = cell.xzy;
    let a = textureSampleLevel(light_open, light_sampler, uvw, 0.0);
    let b = textureSampleLevel(light_rest, light_sampler, uvw, 0.0);
    let n2 = normal * normal;
    let open = n2.x * select(a.g, a.r, normal.x > 0.0)
        + n2.y * select(a.a, a.b, normal.y > 0.0)
        + n2.z * select(b.g, b.r, normal.z > 0.0);
    return vec2(pow(open, OPEN_POWER), b.b);
}

fn shown(structure: u32) -> f32 {
    if structure >= STRUCTURES {
        return 1.0;
    }
    return state.shown[structure / 4u][structure % 4u];
}

fn floor_light(field: vec2<f32>) -> vec2<f32> {
    let uv = (field - LIGHT_LOW.xz) / (LIGHT_HIGH.xz - LIGHT_LOW.xz);
    let baked = textureSampleLevel(light_floor, light_sampler, uv, 0.0);
    let size = vec2<f32>(textureDimensions(light_caster));
    let texel = vec2<i32>(clamp(uv * size, vec2(0.0), size - 1.0));
    let caster = u32(round(textureLoad(light_caster, texel, 0).r * 255.0));
    let light = mix(baked.ba, baked.rg, shown(caster));
    let beyond = max(max(-uv.x, uv.x - 1.0), max(-uv.y, uv.y - 1.0));
    let inside = 1.0 - smoothstep(-0.004, 0.0, beyond);
    let open = mix(FLOOR_OPEN_LEAST, 1.0, pow(light.x, FLOOR_OPEN_POWER));
    let key = mix(FLOOR_KEY_LEAST, 1.0, light.y);
    return mix(vec2(1.0), vec2(open, key), inside);
}

fn on_carpet(field: vec2<f32>) -> f32 {
    let beyond = abs(field) - CARPET_END;
    let edge = max(beyond.x, beyond.y);
    return clamp(0.5 - edge / max(fwidth(edge), 1e-5), 0.0, 1.0);
}

fn robot_light(field: vec2<f32>) -> f32 {
    let near = 1.0 - smoothstep(ROBOT_LIGHT_M.x, ROBOT_LIGHT_M.y, distance(field, state.robot.xy));
    return 1.0 + ROBOT_LIGHT * state.robot.z * near * near;
}

fn to_screen(color: vec3<f32>, world: vec3<f32>, pixel: vec2<f32>) -> vec3<f32> {
    return dithered(fogged(tone_mapped(color), world), pixel);
}

// Whole parts fade through their mesh tag, which holds an opacity in its low 16 bits and how much
// a structure clears where it covers the robot in its high 16 bits.
fn opacity_of(instance: u32) -> f32 {
    return f32(get_tag(instance) & 0xffffu) / 65535.0;
}

fn clear_of(instance: u32) -> f32 {
    return f32(get_tag(instance) >> 16u) / 65535.0;
}

// How far the robot's shadow follows the bumps up, in place of how much a structure clears.
fn raised_of(instance: u32) -> f32 {
    return clear_of(instance);
}

fn distance_to_box(p: vec3<f32>, half: vec3<f32>) -> f32 {
    let q = abs(p) - half;
    return length(max(q, vec3(0.0))) + min(max(q.x, max(q.y, q.z)), 0.0);
}

fn robot_local(v: vec3<f32>) -> vec3<f32> {
    let yaw = state.robot_box[0].w;
    let c = cos(yaw);
    let s = sin(yaw);
    return vec3(c * v.x - s * v.z, v.y, s * v.x + c * v.z);
}

// How much of a surface at `world` clears away to show the robot behind it: where the robot's
// box, a little grown, is behind it along the view, and by more than `CLEAR_FROM_M`.
fn clearing(world: vec3<f32>) -> f32 {
    let middle = state.robot_box[0].xyz;
    let half = state.robot_box[1].xyz;
    let to_point = world - view.world_position;
    let point_at = length(to_point);
    var way = robot_local(to_point / point_at);
    way = select(way, vec3(1e-6), abs(way) < vec3(1e-6));
    let origin = robot_local(view.world_position - middle);
    let grown = half + EDGE_M;
    let a = (-grown - origin) / way;
    let b = (grown - origin) / way;
    let near = min(a, b);
    let far = max(a, b);
    let enter = max(max(near.x, max(near.y, near.z)), 0.0);
    let leave = min(far.x, min(far.y, far.z));
    if enter > leave {
        return 0.0;
    }
    var span = vec2(enter, leave);
    for (var i = 0; i < CLOSEST_STEPS; i++) {
        let third = (span.y - span.x) / 3.0;
        let low = distance_to_box(origin + way * (span.x + third), half);
        let high = distance_to_box(origin + way * (span.y - third), half);
        if low < high {
            span.y -= third;
        } else {
            span.x += third;
        }
    }
    let closest = distance_to_box(origin + way * (0.5 * (span.x + span.y)), half);
    let beside = 1.0 - smoothstep(0.0, EDGE_M, closest);
    let in_front = smoothstep(CLEAR_FROM_M, CLEAR_FROM_M + CLEAR_OVER_M, enter - point_at);
    return beside * in_front;
}

fn to_srgb(color: vec3<f32>) -> vec3<f32> {
    let c = max(color, vec3(0.0));
    return select(1.055 * pow(c, vec3(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3(0.0031308));
}

fn outline_local(v: vec3<f32>) -> vec3<f32> {
    let u = -state.outline[1].xyz;
    let t = 2.0 * cross(u, v);
    return v + state.outline[1].w * t + cross(u, t);
}

fn rounded_rect(p: vec2<f32>, half: vec2<f32>) -> f32 {
    let q = abs(p) - half + OUTLINE_CORNER_M;
    return length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - OUTLINE_CORNER_M;
}

fn joined(span: vec2<f32>, other: vec2<f32>) -> vec2<f32> {
    if other.x > other.y {
        return span;
    }
    return vec2(min(span.x, other.x), max(span.y, other.y));
}

fn box_span(origin: vec2<f32>, way: vec2<f32>, half: vec2<f32>) -> vec2<f32> {
    let w = select(way, vec2(1e-6), abs(way) < vec2(1e-6));
    let a = (-half - origin) / w;
    let b = (half - origin) / w;
    let near = min(a, b);
    let far = max(a, b);
    return vec2(max(near.x, near.y), min(far.x, far.y));
}

fn circle_span(origin: vec2<f32>, way: vec2<f32>, middle: vec2<f32>) -> vec2<f32> {
    let f = origin - middle;
    let a = max(dot(way, way), 1e-12);
    let b = dot(f, way);
    let d = b * b - a * (dot(f, f) - OUTLINE_CORNER_M * OUTLINE_CORNER_M);
    if d < 0.0 {
        return vec2(1e9, -1e9);
    }
    return vec2(-b - sqrt(d), -b + sqrt(d)) / a;
}

// Where `origin + way * t` is inside the rounded rectangle, which is convex, so the union of its
// boxes and corner circles along the line is one span.
fn rounded_span(origin: vec2<f32>, way: vec2<f32>, half: vec2<f32>) -> vec2<f32> {
    let inner = half - OUTLINE_CORNER_M;
    var span = vec2(1e9, -1e9);
    span = joined(span, box_span(origin, way, vec2(half.x, inner.y)));
    span = joined(span, box_span(origin, way, vec2(inner.x, half.y)));
    span = joined(span, circle_span(origin, way, inner * vec2(-1.0, -1.0)));
    span = joined(span, circle_span(origin, way, inner * vec2(1.0, -1.0)));
    span = joined(span, circle_span(origin, way, inner * vec2(-1.0, 1.0)));
    span = joined(span, circle_span(origin, way, inner));
    return span;
}

fn in_front(at: f32, reach: f32) -> f32 {
    return smoothstep(OUTLINE_BEFORE_M, OUTLINE_BEFORE_M + OUTLINE_OVER_M, (at - 1.0) * reach);
}

// How much of the robot's outline a surface at `world` shows: where it stands in front of the
// outline, or of the faint walls up from it, along the view. `hides` is how much the surface
// hides what is behind it.
fn outline(world: vec3<f32>, hides: f32) -> f32 {
    let half = state.outline[2].xy;
    let origin = outline_local(view.world_position - state.outline[0].xyz);
    let way = outline_local(world - view.world_position);
    let on_plane_at = -origin.y / select(way.y, 1e-6, abs(way.y) < 1e-6);
    let edge = rounded_rect(origin.xz + way.xz * on_plane_at, half);
    // Before any branch, which would leave the rate of change undefined.
    // Toward the horizon it grows without bound, and would draw a line there.
    let pixel = clamp(fwidth(edge), 1e-5, 0.05);
    if hides <= 0.0 || state.outline[0].w <= 0.0 {
        return 0.0;
    }
    let reach = length(way);
    let on_plane = in_front(on_plane_at, reach);
    let line = on_plane * (1.0 - smoothstep(OUTLINE_LINE_PX - 0.5, OUTLINE_LINE_PX + 0.5, abs(edge) / pixel));
    var fill = on_plane * (1.0 - smoothstep(-pixel, pixel, edge));
    let w = select(way, vec3(1e-6), abs(way) < vec3(1e-6));
    let a = (vec3(-half.x, 0.0, -half.y) - origin) / w;
    let b = (vec3(half.x, OUTLINE_WALL_M, half.y) - origin) / w;
    let near = min(a, b);
    let far = max(a, b);
    let walls_from = max(near.x, max(near.y, near.z));
    let walls_to = min(far.x, min(far.y, far.z));
    if walls_from <= walls_to && walls_to > 1.0 {
        let span = rounded_span(origin.xz, way.xz, half);
        if span.x <= span.y {
            for (var i = 0; i < 2; i++) {
                let at = span[i];
                let up = (origin.y + way.y * at) / OUTLINE_WALL_M;
                if up >= 0.0 && up <= 1.0 {
                    fill = max(fill, in_front(at, reach) * (1.0 - up) * (1.0 - up));
                }
            }
        }
    }
    return max(OUTLINE_LINE * line, OUTLINE_FILL * fill) * state.outline[0].w * hides;
}

struct StructureVertex {
    @builtin(instance_index) instance: u32,
    @location(0) position: vec3<f32>,
    @location(1) normal: vec4<f32>,
    // sRGB; alpha is 0 for paint that is drawn as it is, without light.
    @location(2) tint: vec4<f32>,
}

struct StructureFragment {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) tint: vec4<f32>,
    @location(3) @interpolate(flat) opacity: f32,
    @location(4) @interpolate(flat) clear: f32,
}

@vertex
fn structure_vertex(in: StructureVertex) -> StructureFragment {
    let world = mesh_position_local_to_world(get_world_from_local(in.instance), vec4(in.position, 1.0));
    var out: StructureFragment;
    out.clip = position_world_to_clip(world.xyz);
    out.world = world.xyz;
    out.normal = in.normal.xyz;
    out.tint = vec4(from_srgb(in.tint.rgb), in.tint.a);
    out.opacity = opacity_of(in.instance);
    out.clear = clear_of(in.instance);
    return out;
}

@fragment
fn structure_fragment(in: StructureFragment, @builtin(front_facing) is_front: bool) -> @location(0) vec4<f32> {
    var color: vec3<f32>;
    // Before any branch, which would leave the rate of change undefined.
    let carpeted = on_carpet(in.world.xz);
    if in.tint.a > 0.5 {
        let normal = normalize(in.normal) * select(-1.0, 1.0, is_front);
        let light = field_light(in.world, normal);
        var albedo = in.tint.rgb;
        @if(GLASS)
        albedo = from_srgb(CARPET);
        color = clay(albedo, normal, light.x, light.y);
    } else {
        let light = floor_light(in.world.xz) * robot_light(in.world.xz);
        color = clay(in.tint.rgb * carpeted, vec3(0.0, 1.0, 0.0), light.x, light.y);
    }
    var opacity = in.opacity;
    @if(GLASS)
    opacity *= GLASS_ALPHA;
    @if(GHOST)
    opacity *= smoothstep(DISSOLVED_AT_M, DISSOLVED_BEFORE_M, distance(in.world, view.world_position));
    @if(FADING && !GHOST)
    opacity *= smoothstep(GONE_AT_M, WHOLE_AT_M, distance(in.world, view.world_position));
    var shown = to_screen(color, in.world, in.clip.xy);
    @if(GHOST)
    {
        var cleared = 0.0;
        if in.clear > 0.0 {
            cleared = in.clear * clearing(in.world);
        }
        opacity *= mix(1.0, CLEARED_OPACITY, cleared);
        shown = mix(shown, ghosted(shown, in.world), max(cleared, 1.0 - in.opacity));
    }
    @if(!GLASS)
    {
        // Mixed as the screen shows it, so that the faint fill is as faint on dark parts as on
        // light ones.
        let shows = outline(in.world, smoothstep(OUTLINE_HIDDEN.x, OUTLINE_HIDDEN.y, opacity));
        if shows > 0.0 {
            shown = from_srgb(mix(to_srgb(shown), GREEN, shows));
        }
    }
    return vec4(shown, opacity);
}

struct FlatFragment {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) local: vec2<f32>,
    @location(2) @interpolate(flat) opacity: f32,
    @location(3) @interpolate(flat) color: vec3<f32>,
}

@vertex
fn flat_vertex(@builtin(instance_index) instance: u32, @location(0) position: vec3<f32>) -> FlatFragment {
    let world_from_local = get_world_from_local(instance);
    var world = mesh_position_local_to_world(world_from_local, vec4(position, 1.0));
    @if(ROBOT_SHADOW)
    world.y = CARPET_Y + ROBOT_SHADOW_LIFT + raised_of(instance) * bump_height(world.xz);

    var out: FlatFragment;
    out.clip = position_world_to_clip(world.xyz);
    out.world = world.xyz;
    out.local = position.xz;
    out.opacity = opacity_of(instance);
    out.color = from_srgb(CARPET);
    @if(FOOTPRINT)
    out.color = from_srgb(FOOTPRINT);
    return out;
}

@fragment
fn floor_fragment(in: FlatFragment) -> @location(0) vec4<f32> {
    let field = in.world.xz;
    let lamps = 1.0 - LAMPS_FALL_OFF * smoothstep(0.35, 1.4, length(field / HALF_FIELD));
    let light = floor_light(field) * lamps * robot_light(field);
    let color = clay(in.color * on_carpet(field), vec3(0.0, 1.0, 0.0), light.x, light.y);
    return vec4(to_screen(color, in.world, in.clip.xy), in.opacity);
}

@fragment
fn sky_fragment(in: FlatFragment) -> @location(0) vec4<f32> {
    let color = background(normalize(in.world - view.world_position));
    return vec4(dithered(color, in.clip.xy), 1.0);
}

@fragment
fn footprint_fragment(in: FlatFragment) -> @location(0) vec4<f32> {
    let color = clay(in.color, vec3(0.0, 1.0, 0.0), 1.0, 1.0);
    return vec4(fogged(tone_mapped(color), in.world), in.opacity);
}

@fragment
fn robot_shadow_fragment(in: FlatFragment) -> @location(0) vec4<f32> {
    let corner = abs(in.local) - (ROBOT_HALF - ROBOT_CORNER);
    let from_edge = length(max(corner, vec2<f32>(0.0))) + min(max(corner.x, corner.y), 0.0) - ROBOT_CORNER;
    let shade = 1.0 - smoothstep(-0.14, 0.42, from_edge);
    return vec4(vec3<f32>(0.0), shade * shade * ROBOT_SHADOW_ALPHA * in.opacity);
}

@fragment
fn parked_ground_fragment(in: FlatFragment) -> @location(0) vec4<f32> {
    let near = 1.0 - smoothstep(PARKED_GROUND_M.x, PARKED_GROUND_M.y, length(in.local));
    let opacity = near * near * in.opacity;
    let shown = dithered(from_srgb(PARKED_GROUND) * opacity, in.clip.xy);
    return vec4(shown / max(opacity, 1e-5), opacity);
}

@fragment
fn depth_only(@location(0) world: vec3<f32>) -> @location(0) vec4<f32> {
    @if(GHOST)
    let gone_at = DISSOLVED_AT_M;
    @if(!GHOST)
    let gone_at = GONE_AT_M;
    if distance(world, view.world_position) < gone_at {
        discard;
    }
    return vec4<f32>(0.0);
}
