import bevy_pbr::render::view_transformations::position_world_to_clip;
import package::renderer::look::{CARPET_Y, bump_height, clay, dithered, fogged, height_under_robot, tone_mapped};

struct Slot {
    // World x and z, yaw, scale.
    place: vec4<f32>,
    // Opacity, fill (0 is an outline on a faint body), roundness, heading wedge.
    look: vec4<f32>,
    // Linear alliance colour, coasting.
    tint: vec4<f32>,
    // Halo reach in meters, contact, a bit for each slot it may stand in.
    extra: vec4<f32>,
}

struct Others {
    slots: array<Slot, 16>,
    // One more than slot * 3 + part, in the order they are painted. 0 is none.
    parts: array<vec4<u32>, 12>,
    time: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> others: Others;

const HALF = 0.45;
const CORNER = 0.1;
const HEIGHT = 0.13;
const RIM_M = 0.06;
// Lit from above, #1c1e21: at least three times darker than the carpet, so that a robot reads as a
// solid thing on it whatever its alliance.
const BODY = vec3<f32>(0.0092, 0.0105, 0.0129);
// An outline has a wider bumper in a brighter color, on a pane tinted with it.
const PANE = 0.5;
const PANE_SHADE = 0.2;
const RIM_WHEN_OUTLINED_M = 0.085;
const RIM_BRIGHTER_WHEN_OUTLINED = 1.5;
// A long arrow and a lighter front bumper: a short wedge seen this flat reads as pointing
// sideways.
const WEDGE_TIP = 0.33;
const WEDGE_BASE = -0.12;
const WEDGE_HALF = 0.12;
// Brighter as a multiple: mixed with white, red turns pink.
const WEDGE_BRIGHTER = 1.6;
const FRONT_BRIGHTER = 1.35;
const DASHES = 20.0;
const DASH_SHARE = 0.55;
const LEAN_REACH = 0.35;

const HALO_LIFT = 0.004;
// The halo is a soft shade on the carpet where the robot may be, so larger ones are wider, not
// darker.
const HALO_ALPHA = 0.3;
const HALO_DIM_FROM_M = 0.25;
const RING_FROM_M = 0.07;
const RING_M = 0.05;
const RING_ROOM_M = 0.15;
const PULSE_HZ = 2.0;
const CONTACT = vec3<f32>(1.0, 0.337, 0.0);

const INNER = 0u;
const TOP = 2u;
const UNSEEN = 0.01;
const YIELD_M = 0.03;

const HIDDEN = vec4<f32>(2.0, 2.0, 2.0, 1.0);
const TAU = 6.2831853;

fn turned(p: vec2<f32>, yaw: f32) -> vec2<f32> {
    let s = sin(yaw);
    let c = cos(yaw);
    return vec2(p.x * c + p.y * s, -p.x * s + p.y * c);
}

// Negative inside the bumper, in meters.
fn bumper_edge(p: vec2<f32>, round: f32) -> f32 {
    let q = abs(p) - vec2(HALF - CORNER);
    let square = length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - CORNER;
    return mix(square, length(p) - HALF, round);
}

fn aa(distance: f32) -> f32 {
    return clamp(distance / max(fwidth(distance), 1e-5) + 0.5, 0.0, 1.0);
}

fn lit(albedo: vec3<f32>, normal: vec3<f32>) -> vec3<f32> {
    return tone_mapped(clay(albedo, normal, 1.0, 1.0));
}

// The alliance color fades to dark instead of to what is behind it: over the blue path, a
// see-through red would be pink.
fn covering(alpha: f32) -> f32 {
    let through = 1.0 - alpha;
    return 1.0 - through * through * through;
}

fn pulse() -> f32 {
    return 0.6 + 0.4 * sin(others.time.x * TAU * PULSE_HZ);
}

struct Body {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) local: vec2<f32>,
    @location(2) normal: vec3<f32>,
    @location(3) @interpolate(flat) slot: u32,
    @location(4) @interpolate(flat) part: u32,
}

@vertex
fn body_vertex(
    @location(0) position: vec3<f32>,
    @location(1) square: vec4<f32>,
    @location(2) part: f32,
) -> Body {
    let place = u32(part);
    let packed = others.parts[place / 4u][place % 4u];
    var out: Body;
    if packed == 0u {
        out.clip = HIDDEN;
        return out;
    }
    let index = (packed - 1u) / 3u;
    let slot = others.slots[index];
    out.slot = index;
    out.part = (packed - 1u) % 3u;
    let is_top = out.part == TOP;
    let round = slot.look.z;
    let scale = slot.place.w;
    let yaw = slot.place.z;
    let is_middle = is_top && position.y > 0.5;
    let local = select(mix(square.xy, position.xz, round), vec2(0.0), is_middle);
    let up = select(position.y, 1.0, is_top);
    let circle_normal = position.xz / HALF;
    let normal = normalize(mix(square.zw, circle_normal, round) + vec2(1e-6, 0.0));
    let center = slot.place.xy;
    let field = center + turned(local * scale, yaw);
    // It leans on a bump as a robot does: on the plane through the ground ahead and behind.
    let across = vec2(LEAN_REACH, 0.0);
    let slope = (height_under_robot(center + across) - height_under_robot(center - across)) / (2.0 * LEAN_REACH);
    let ground = CARPET_Y + height_under_robot(center) + slope * (field.x - center.x);
    let world = vec3(field.x, ground + up * HEIGHT * scale, field.y);
    out.clip = position_world_to_clip(world);
    out.world = world;
    out.local = local;
    let outward = turned(normal, yaw);
    out.normal = select(vec3(outward.x, 0.0, outward.y), vec3(0.0, 1.0, 0.0), is_top);
    return out;
}

// How much of a point on the side of a robot is inside those it touches. Where two sides are about
// as far out, that of the robot on top wins and the other takes over softly: a hard limit would
// flicker between them.
fn inside_others(index: u32, field: vec2<f32>) -> f32 {
    let soft = max(length(fwidth(field)), YIELD_M);
    var touching = u32(others.slots[index].extra.z);
    var most = 0.0;
    while touching != 0u {
        let at = firstTrailingBit(touching);
        touching &= touching - 1u;
        let other = others.slots[at];
        let local = turned(field - other.place.xy, -other.place.z) / other.place.w;
        let depth = -bumper_edge(local, other.look.z) * other.place.w;
        most = max(most, clamp(depth / soft + select(0.0, 1.0, at > index), 0.0, 1.0));
    }
    return most;
}

@fragment
fn body_fragment(in: Body) -> @location(0) vec4<f32> {
    let slot = others.slots[in.slot];
    let opacity = slot.look.x;
    let fill = slot.look.y;
    let round = slot.look.z;
    let coasting = slot.tint.w;
    let contact = slot.extra.y * pulse();
    let tint = slot.tint.rgb;
    let rim_color = mix(tint * mix(RIM_BRIGHTER_WHEN_OUTLINED, 1.0, fill), CONTACT, contact);

    let p = in.local;
    let inside = -bumper_edge(p, round);
    var rim = 1.0 - aa(inside - mix(RIM_WHEN_OUTLINED_M, RIM_M, fill));
    let around = fract(atan2(p.x, p.y) / TAU * DASHES);
    let dash = aa(min(around, DASH_SHARE - around) * HALF * TAU / DASHES);
    rim *= mix(1.0, dash, coasting);
    let tip = WEDGE_TIP - p.y - abs(p.x) * (WEDGE_TIP - WEDGE_BASE) / WEDGE_HALF;
    let wedge = aa(min(tip, p.y - WEDGE_BASE)) * slot.look.w;
    let body = mix(tint * PANE_SHADE, BODY, fill);
    let top = lit(mix(body, tint * WEDGE_BRIGHTER, wedge), in.normal);
    let front = aa(p.y - (HALF - CORNER)) * aa(HALF - CORNER - abs(p.x)) * slot.look.w;
    let band = rim_color * mix(1.0, FRONT_BRIGHTER, front * fill);

    let is_side = in.part != TOP;
    let inside_other = inside_others(in.slot, in.world.xz);
    let color = select(mix(top, lit(band, vec3(0.0, 1.0, 0.0)), rim), lit(band, in.normal), is_side);
    let pane = mix(PANE, 1.0, fill);
    var alpha = select(max(pane, max(rim, wedge)), pane, is_side);
    alpha *= opacity;
    if alpha < UNSEEN {
        discard;
    }
    let colored = select(max(rim, wedge), 1.0, is_side);
    let covered = mix(alpha, covering(alpha), colored);
    let shown = fogged(color, in.world) * alpha / covered;
    var share = select(1.0, 1.0 - inside_other, is_side);
    if in.part == INNER {
        // Together with the rest of the side over it, this covers as much as the side of a robot
        // that touches none.
        share = inside_other / max(1.0 - covered * (1.0 - inside_other), 1e-5);
    }
    return vec4(dithered(shown, in.clip.xy), covered * share);
}

@fragment
fn depth_fragment() -> @location(0) vec4<f32> {
    return vec4(0.0);
}

struct Halo {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) local: vec2<f32>,
    @location(2) @interpolate(flat) slot: u32,
}

@vertex
fn halo_vertex(@location(0) position: vec3<f32>, @location(2) slot_index: f32) -> Halo {
    let index = u32(slot_index);
    let slot = others.slots[index];
    var out: Halo;
    out.slot = index;
    if slot.look.x <= 0.0 {
        out.clip = HIDDEN;
        return out;
    }
    let scale = slot.place.w;
    let reach = (HALF + slot.extra.x + RING_ROOM_M) * scale;
    let local = position.xz * reach;
    let field = slot.place.xy + turned(local, slot.place.z);
    let world = vec3(field.x, CARPET_Y + HALO_LIFT + bump_height(field), field.y);
    out.clip = position_world_to_clip(world);
    out.world = world;
    out.local = local / scale;
    return out;
}

@fragment
fn halo_fragment(in: Halo) -> @location(0) vec4<f32> {
    let slot = others.slots[in.slot];
    let reach = slot.extra.x;
    let beyond = max(bumper_edge(in.local, slot.look.z), 0.0);
    let fall = 1.0 - smoothstep(0.0, reach, beyond);
    let shade = fall * fall * HALO_ALPHA * min(1.0, HALO_DIM_FROM_M / reach);
    let from_ring = abs(beyond - RING_FROM_M - 0.5 * RING_M) - 0.5 * RING_M;
    let ring = (1.0 - aa(from_ring)) * slot.extra.y * pulse();
    let color = CONTACT * ring;
    let alpha = max(shade, ring) * slot.look.x;
    if alpha < 0.004 {
        discard;
    }
    return vec4(fogged(color, in.world), alpha);
}
