import bevy_sprite_render::mesh2d::vertex_output::VertexOutput;

struct LightData {
    lights: array<vec4<f32>, 128>,
    ground: array<vec4<f32>, 32>,
    info: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> data: LightData;

// How deep light reaches into the ground below its surface.
const SKIN: f32 = 30.0;

fn ground_sample(i: u32) -> f32 {
    return data.ground[i / 4u][i % 4u];
}

fn ground_at(x: f32) -> f32 {
    let f = clamp((x - data.info.y) / data.info.z, 0.0, 126.999);
    let i = u32(f);
    return mix(ground_sample(i), ground_sample(i + 1u), fract(f));
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let p = in.world_position.xy;
    let depth = ground_at(p.x) - p.y;
    let count = u32(data.info.x);
    var sum = vec3(0.0);
    for (var i = 0u; i < count; i++) {
        let l = data.lights[i * 2u];
        let d = distance(p, l.xy) / l.z;
        if d >= 1.0 {
            continue;
        }
        let window = (1.0 - d * d) * (1.0 - d * d);
        let fall = window / (1.0 + 6.0 * d * d);
        let light_depth = max(ground_at(l.x) - l.y, 0.0);
        let shade = exp(-max(depth - light_depth, 0.0) / SKIN);
        sum += data.lights[i * 2u + 1u].rgb * fall * shade;
    }
    return vec4(sum, 1.0);
}
