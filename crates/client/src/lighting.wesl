import bevy_sprite_render::mesh2d::vertex_output::VertexOutput;

struct LightData {
    lights: array<vec4<f32>, 128>,
    ground: array<vec4<f32>, 32>,
    info: vec4<f32>,
    solid: vec4<f32>,
    sun: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> data: LightData;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var solid_tex: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var solid_smp: sampler;

// How deep light reaches into the ground below its surface.
const SKIN: f32 = 42.0;

fn ground_sample(i: u32) -> f32 {
    return data.ground[i / 4u][i % 4u];
}

fn ground_at(x: f32) -> f32 {
    let f = clamp((x - data.info.y) / data.info.z, 0.0, 126.999);
    let i = u32(f);
    return mix(ground_sample(i), ground_sample(i + 1u), fract(f));
}

fn solid(p: vec2<f32>) -> f32 {
    let uv = (p - data.solid.xy) / data.solid.zw;
    return textureSampleLevel(solid_tex, solid_smp, uv, 0.0).r;
}

fn l_power(i: u32) -> f32 {
    let c = data.lights[i * 2u + 1u].rgb;
    return max(c.r, max(c.g, c.b));
}

// Share of light that gets from p to l. The first steps are skipped, so the lit face of a wall stays lit.
fn reach(p: vec2<f32>, l: vec2<f32>) -> f32 {
    let d = l - p;
    let len = length(d);
    let steps = clamp(u32(len / 14.0), 3u, 24u);
    let skip = min(22.0 / max(len, 1.0), 0.5);
    var through = 1.0;
    for (var i = 0u; i < steps; i++) {
        let t = mix(skip, 0.94, (f32(i) + 0.5) / f32(steps));
        through *= 1.0 - 0.85 * solid(p + d * t);
        if through < 0.02 {
            break;
        }
    }
    return through;
}

// How much the sun is blocked at p, 0..1.
fn sun_shade(p: vec2<f32>, depth: f32) -> f32 {
    // Under the ground line, start where the sun ray leaves the ground, so the ground does not shade itself.
    let start = 20.0 + max(depth, 0.0) / data.sun.y;
    var through = 1.0;
    for (var i = 0u; i < 14u; i++) {
        let t = start + f32(i) * f32(i) * 4.0;
        through *= 1.0 - 0.7 * solid(p + data.sun.xy * t);
    }
    return 1.0 - through;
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
        var shade = exp(-max(depth - light_depth, 0.0) / SKIN);
        // A beam: full in the middle, soft at its edge. Close to the lamp it spills all round.
        let half_width = data.lights[i * 2u + 1u].w;
        if half_width > 0.0 {
            let to = (p - l.xy) / max(d * l.z, 1.0);
            let off = acos(clamp(dot(to, vec2(cos(l.w), sin(l.w))), -1.0, 1.0));
            shade *= max(1.0 - smoothstep(half_width * 0.65, half_width * 1.2, off), 0.25 * exp(-d * l.z / 30.0));
            if shade < 0.004 {
                continue;
            }
        }
@if(!AIR)
        // Tracing is the costly part; skip it where the light is too weak to show its shadows.
        if f32(i) < data.info.w && fall * shade * l_power(i) > 0.02 {
            shade *= reach(p, l.xy);
        }
@if(AIR)
        // Only haze scatters here: a gunshot barely shows in the open air, a big blast lights up the sky round it.
        shade *= mix(0.07, 0.5, smoothstep(300.0, 1600.0, l.z));
        sum += data.lights[i * 2u + 1u].rgb * fall * shade;
    }
    // Many lights at one spot do not add up without end, or a soldier by a fire would burn out white.
    sum /= 1.0 + 0.16 * max(sum.r, max(sum.g, sum.b));
    // Sun shadows lie on the ground and what stands on it, not on the sky and far hills.
    var dark = 0.0;
@if(!AIR)
    if data.sun.z > 0.0 {
        // It ends just under the ground line, or every hump would throw stripes down into the earth.
        let near_ground = exp(-max(-depth / 160.0, depth / 14.0));
        dark = data.sun.z * near_ground * sun_shade(p, depth);
    }
    // Night darkens and cools everything the lights do not reach. The sky has its own night colours.
@if(!AIR)
    let night = data.sun.w;
@if(AIR)
    let night = data.sun.w * 0.2;
    sum += night * vec3(-0.05, 0.0, 0.08);
    return vec4(sum, 1.0 - (1.0 - dark) * (1.0 - night));
}
