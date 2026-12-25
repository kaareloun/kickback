import bevy_sprite_render::mesh2d::{functions as mesh, view_bindings::{view, globals}};

@if(TONEMAP_IN_SHADER)
import bevy_core_pipeline::tonemapping;
@if(SRGB_OUTPUT)
import bevy_render::color_operations::linear_to_srgb;
@if(OKLAB_OUTPUT)
import bevy_render::color_operations::linear_rgb_to_oklab;

struct Plant {
    // The colour of the sun or moon with how dark the night is.
    sun: vec4<f32>,
    // The colour of the open sky, then how hard the wind blows.
    sky: vec4<f32>,
    // Its height, how far a push bends it now, how much its leaves shake, 1 once the trunk broke.
    shape: vec4<f32>,
    // Where the fire started, how far it has burnt, the share of leaves that is gone.
    fire: vec4<f32>,
    // Bare spots: x, y, radius.
    holes: array<vec4<f32>, 8>,
    // The nearest light in the plant's own space: (x, y, radius, 0) and its colour.
    light: array<vec4<f32>, 2>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> plant: Plant;

const SUN_DIR: vec2<f32> = vec2<f32>(0.62, 0.78);

// What a piece is, in tag.y. Must match nature.rs.
const WOOD: f32 = 0.0;
const LEAF: f32 = 1.0;
const BUTT: f32 = 2.0;
const SPLINTER: f32 = 3.0;
const SNOW: f32 = 4.0;
// The last of a branch, which goes with its leaves.
const TWIG: f32 = 5.0;

struct Vertex {
    @builtin(instance_index) instance: u32,
    // The point a piece turns about, and the corner from there.
    @location(0) pivot: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) offset: vec2<f32>,
    // How well it holds on, 0..1, and what it is.
    @location(3) tag: vec2<f32>,
    @location(4) color: vec4<f32>,
}

struct Varying {
    @builtin(position) position: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) color: vec4<f32>,
    // Where it is in the plant, then how much it glows.
    @location(2) at: vec3<f32>,
}

fn turn(v: vec2<f32>, a: f32) -> vec2<f32> {
    return vec2<f32>(v.x * cos(a) - v.y * sin(a), v.x * sin(a) + v.y * cos(a));
}

// The same gusts as weather.rs.
fn gust(x: f32, t: f32) -> f32 {
    let roll = sin(t * 0.9 - x * 0.0021) * 0.5 + sin(t * 2.3 - x * 0.0047 + 1.3) * 0.3 + sin(t * 0.31 - x * 0.0008 + 4.0) * 0.4;
    return 0.12 + (0.15 + plant.sky.w) * (0.75 + 0.45 * roll);
}

@vertex
fn vertex(v: Vertex) -> Varying {
    let world = mesh::get_world_from_local(v.instance);
    let t = globals.time;
    let tall = plant.shape.x;
    let pivot = v.pivot.xy;
    let wind = gust(world[3].x + pivot.x * 2.0, t);
    let leafy = v.tag.y == LEAF || v.tag.y == SNOW;

    var keep = 1.0;
    if v.tag.y == BUTT && plant.shape.w > 0.5 {
        keep = 0.0;
    }
    if v.tag.y == SPLINTER && plant.shape.w < 0.5 {
        keep = 0.0;
    }
    if leafy && v.tag.x < plant.fire.w {
        keep = 0.0;
    }
    if leafy || v.tag.y == TWIG {
        for (var i = 0u; i < 8u; i++) {
            let h = plant.holes[i];
            if distance(pivot, h.xy) < h.z * (0.72 + 0.4 * fract(v.tag.x * 37.0)) {
                keep = 0.0;
            }
        }
    }

    // The fire eats from where it began. Leaves glow, curl up and are gone. Wood stays, black.
    var color = v.color;
    var glow = 0.0;
    let burnt = plant.fire.z + 26.0 * (fract(v.tag.x * 53.0) - 0.5) - distance(pivot, plant.fire.xy);
    if plant.fire.z > 0.0 && burnt > 0.0 {
        let edge = exp(-burnt * 0.09);
        color = vec4<f32>(mix(color.rgb * 0.06 + vec3<f32>(0.004), color.rgb, edge * 0.35), 0.0);
        glow = edge * (0.55 + 0.45 * sin(t * 9.0 + v.tag.x * 60.0));
        if leafy {
            keep *= clamp(1.0 - burnt / 30.0, 0.0, 1.0);
        }
    } else if plant.fire.z > 0.0 && burnt > -30.0 {
        // The heat dries what is next.
        color = vec4<f32>(mix(color.rgb, vec3<f32>(0.22, 0.1, 0.03), (1.0 + burnt / 30.0) * 0.8), color.a);
    }

    // The shade inside a clump goes with its leaves.
    if leafy && length(v.offset) > 12.0 {
        keep *= max(1.0 - 1.5 * plant.fire.w, 0.0);
        for (var i = 0u; i < 8u; i++) {
            let h = plant.holes[i];
            if h.z > 0.0 {
                keep *= smoothstep(0.9, 2.2, distance(pivot, h.xy) / h.z);
            }
        }
    }
    var corner = v.offset * keep;
    if leafy {
        let shake = (0.16 + 0.3 * wind + plant.shape.z) * sin(t * (4.0 + 5.0 * v.tag.x) + v.tag.x * 90.0);
        corner = turn(corner, shake - 0.25 * wind);
    }
    var at = pivot + corner;
    let h = clamp(at.y / tall, 0.0, 1.3);
    let bend = h * h;
    let reach = at.x * 0.045 + at.y * 0.031;
    at.x += bend * tall * (0.045 * wind + 0.012 * wind * sin(t * 1.9 + world[3].x * 0.05) + plant.shape.y);
    at.y -= bend * tall * abs(plant.shape.y) * 0.35;
    at += vec2<f32>(sin(t * 2.3 + reach * 2.0), 0.7 * cos(t * 1.8 + reach * 2.6)) * wind * bend * min(abs(at.x) * 0.05, 2.4);

    // On the ground, the lower half of the crown is pressed flat.
    if at.x * world[0].y < 0.0 {
        at.x *= mix(1.0, 0.3, smoothstep(0.8, 1.0, abs(world[0].y)));
    }

    var out: Varying;
    out.position = mesh::mesh2d_position_local_to_clip(world, vec4<f32>(at, 0.0, 1.0));
    out.normal = vec3<f32>(mesh::mesh2d_normal_local_to_world(v.normal, v.instance));
    out.color = color;
    out.at = vec3<f32>(at, glow);
    return out;
}

@fragment
fn fragment(in: Varying) -> @location(0) vec4<f32> {
    let n = normalize(in.normal + vec3<f32>(0.0, 0.0, 1e-3));
    let night = plant.sun.w;
    // Leaves (alpha 1) let the light through, wood (alpha 0) does not.
    let facing = dot(n, normalize(vec3<f32>(SUN_DIR, 0.35)));
    let direct = max(facing, 0.0);
    let through = in.color.a * max(facing + 0.55, 0.0) * 0.45;
    let above = 0.5 + 0.5 * n.y;
    var light = vec3<f32>(0.2) + plant.sky.rgb * 0.62 * above + plant.sun.rgb * (0.46 * direct + 0.5 * through * vec3<f32>(1.1, 1.0, 0.55));
    let l = plant.light[0];
    if l.z > 0.0 {
        let to = l.xy - in.at.xy;
        let d = length(to);
        let near = clamp(1.0 - d / l.z, 0.0, 1.0);
        light += plant.light[1].rgb * near * near * max(dot(n.xy, to / max(d, 1.0)) + 0.35 * in.color.a + 0.15, 0.0) * 0.55;
    }
    let ember = in.at.z * vec3<f32>(4.6, 1.1, 0.12);
    var color = vec4<f32>(in.color.rgb * light * (1.0 + 0.2 * night) + ember, 1.0);

@if(TONEMAP_IN_SHADER)
    color = tonemapping::tone_mapping(color, view.color_grading);
@if(SRGB_OUTPUT)
    color = vec4(linear_to_srgb(color.rgb), color.a);
@if(OKLAB_OUTPUT)
    color = vec4(linear_rgb_to_oklab(color.rgb), color.a);
    return color;
}
