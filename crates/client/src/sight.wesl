import bevy_sprite_render::mesh2d::vertex_output::VertexOutput;

// The boxes of the houses, bases and tunnels near the camera: min, max.
@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> rooms: array<vec4<f32>, 16>;
// The height of the eye, how many boxes there are.
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var<uniform> info: vec4<f32>;

// What you cannot see is dark inside a house. In the open the shade is light and thins out toward the sky, so the
// picture has no dark wedges over the hills.
@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let p = in.world_position.xy;
    var inside = 0.0;
    for (var i = 0u; i < u32(info.y); i++) {
        let r = rooms[i];
        let d = max(max(r.x - p.x, p.x - r.z), max(r.y - p.y, p.y - r.w));
        inside = max(inside, 1.0 - smoothstep(-2.0, 10.0, d));
    }
    let open = 0.42 * (1.0 - smoothstep(20.0, 330.0, p.y - info.x));
    return vec4(in.color.rgb, in.color.a * max(inside, open));
}
