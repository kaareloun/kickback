import bevy_sprite_render::mesh2d::{vertex_output::VertexOutput, view_bindings::view};

@if(TONEMAP_IN_SHADER)
import bevy_core_pipeline::tonemapping;
@if(SRGB_OUTPUT)
import bevy_render::color_operations::linear_to_srgb;
@if(OKLAB_OUTPUT)
import bevy_render::color_operations::linear_rgb_to_oklab;

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> tint: vec4<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var<uniform> wet: vec4<f32>;

// The low sun behind the city, and the sky above.
const SUN: vec3<f32> = vec3<f32>(1.25, 0.62, 0.30);
const SUN_DIR: vec2<f32> = vec2<f32>(0.62, 0.78);
const SKY: vec3<f32> = vec3<f32>(0.20, 0.22, 0.30);
const SKY_DIR: vec2<f32> = vec2<f32>(-0.45, 0.89);

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    // Mesh edges carry an outward normal, inner points face the camera, so the edge weight
    // fades in from each outline. Rotated and mirrored parts get it in world space.
    let n = in.world_normal.xy;
    let edge = smoothstep(0.8, 1.0, length(n));
    let dir = n / max(length(n), 1e-4);
    let rim = SUN * pow(max(dot(dir, SUN_DIR), 0.0), 3.0) * 0.22 + SKY * max(dot(dir, SKY_DIR), 0.0) * 0.1;
    let sheen = SKY * max(dot(dir, SKY_DIR), 0.0) * 0.35 * wet.x;
    var color = vec4<f32>(in.color.rgb * tint.rgb * (1.0 - 0.25 * wet.x) + (rim + sheen) * edge * tint.a, 1.0);

@if(TONEMAP_IN_SHADER)
    color = tonemapping::tone_mapping(color, view.color_grading);
@if(SRGB_OUTPUT)
    color = vec4(linear_to_srgb(color.rgb), color.a);
@if(OKLAB_OUTPUT)
    color = vec4(linear_rgb_to_oklab(color.rgb), color.a);
    return color;
}
