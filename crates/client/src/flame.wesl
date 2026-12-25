import bevy_sprite_render::mesh2d::{vertex_output::VertexOutput, view_bindings::globals};

// The light of the sky on smoke.
@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> ambient: vec4<f32>;

fn hash(p: vec2<f32>) -> f32 {
    var q = fract(p * vec2(0.1031, 0.1030));
    q += dot(q, q.yx + 33.33);
    return fract((q.x + q.y) * q.x);
}

fn noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash(i), hash(i + vec2(1.0, 0.0)), u.x), mix(hash(i + vec2(0.0, 1.0)), hash(i + vec2(1.0, 1.0)), u.x), u.y);
}

// Tongues that tear off and rise, in three flat tones with crisp edges like the rest of the picture.
// `x` runs from -1 to 1 across, `y` from the fuel up to 1.
fn flame(x: f32, y: f32, seed: f32, power: f32) -> vec4<f32> {
    let t = globals.time + seed * 7.0;
    let sway = (noise(vec2(y * 2.2 - t * 2.1, seed)) - 0.5) * 1.1 * y;
    let q = x + sway;
    // Each tongue is a column of the noise that rushes up, faster and thinner toward its tip.
    let big = noise(vec2(q * 2.1 + seed, y * 1.5 - t * 2.3));
    let small = noise(vec2(q * 5.2 - seed, y * 3.4 - t * 3.9));
    let width = mix(0.95, 0.3, smoothstep(0.0, 0.9, y));
    let body = 1.0 - pow(abs(q) / width, 1.6);
    let heat = body * 0.95 + (big - 0.5) * 1.25 + (small - 0.5) * 0.55 - y * (1.75 - 0.75 * power) + 0.28;
    let aa = max(fwidth(heat), 0.02);
    let outer = smoothstep(0.0, aa * 1.5, heat);
    let mid = smoothstep(0.3, 0.3 + aa * 2.0, heat);
    let core = smoothstep(0.66, 0.66 + aa * 2.5, heat);
    var c = mix(vec3(1.5, 0.27, 0.04), vec3(3.2, 1.05, 0.16), mid);
    c = mix(c, vec3(5.4, 3.3, 1.15), core);
    let a = outer * smoothstep(0.0, 0.1, y - 0.14 * x * x + 0.05 * small) * (1.0 - smoothstep(0.85, 1.0, y));
    // Fire adds its light and hides little.
    return vec4(c * a * 0.9, a * 0.55);
}

// A thin column that climbs, tears open and thins out. The fire lights its foot.
fn smoke(x: f32, y: f32, seed: f32, power: f32) -> vec4<f32> {
    let t = globals.time + seed * 13.0;
    let curl = (noise(vec2(y * 5.0 - t * 0.55, seed)) - 0.5) * 0.7 * smoothstep(0.0, 0.25, y);
    let q = x + curl;
    let n = noise(vec2(q * 1.5 + seed, y * 6.5 - t * 0.7)) * 0.6 + noise(vec2(q * 3.4 - seed, y * 15.0 - t * 1.25)) * 0.4;
    let body = 1.0 - smoothstep(0.25, 0.95, abs(q));
    let a = body * smoothstep(0.22, 0.72, n + 0.25 * (1.0 - y)) * smoothstep(0.0, 0.07, y) * pow(1.0 - y, 1.2) * 0.62 * power;
    let shade = mix(0.035, 0.085, n) * (1.0 + 0.6 * q);
    let c = vec3(shade * 1.05, shade, shade) * ambient.rgb + vec3(0.62, 0.17, 0.035) * exp(-y * 13.0) * (0.5 + n);
    return vec4(c * a, a);
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    // Colour carries seed, power and kind.
    let x = in.uv.x * 2.0 - 1.0;
    if in.color.b > 0.5 {
        return smoke(x, in.uv.y, in.color.r, in.color.g);
    }
    return flame(x, in.uv.y, in.color.r, in.color.g);
}
