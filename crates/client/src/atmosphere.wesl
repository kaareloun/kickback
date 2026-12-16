import bevy_sprite_render::mesh2d::{vertex_output::VertexOutput, view_bindings::{view, globals}};

struct Atmos {
    // kind (0 air, 1 particles, 2 foreground), seed, foreground blur
    params: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> material: Atmos;

// Sun placement from background.wesl, so the mist glows toward the drawn sun.
const CAM_REF_Y: f32 = 200.0;
const SKY_PARALLAX: f32 = 0.03;
const SUN_Y: f32 = 455.0;

const WIND: vec2<f32> = vec2(-34.0, -20.0);
const ASH: vec3<f32> = vec3(0.27, 0.21, 0.18);
const EMBER: vec3<f32> = vec3(6.0, 1.9, 0.4);

fn hash(p: vec2<f32>) -> f32 {
    var q = fract(p * vec2(0.1031, 0.1030));
    q += dot(q, q.yx + 33.33);
    return fract((q.x + q.y) * q.x);
}

fn noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = hash(i);
    let b = hash(i + vec2(1.0, 0.0));
    let c = hash(i + vec2(0.0, 1.0));
    let d = hash(i + vec2(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

fn fbm(p: vec2<f32>, octaves: i32) -> f32 {
    var v = 0.0;
    var a = 0.5;
    var q = p;
    for (var i = 0; i < octaves; i++) {
        v += a * noise(q);
        q = q * 2.03 + vec2(17.1, 9.2);
        a *= 0.5;
    }
    return v;
}

fn sun_rel(cam_y: f32) -> vec2<f32> {
    let half_width = 1.0 / view.clip_from_view[0][0];
    return vec2(0.3 * half_width, SUN_Y - CAM_REF_Y - SKY_PARALLAX * (cam_y - CAM_REF_Y));
}

// One ash flake per grid cell at most. Returns its coverage at this pixel.
fn ash(rel: vec2<f32>, cam: vec2<f32>, cell: f32, p: f32, size: f32, density: f32, seed: f32) -> f32 {
    let t = globals.time;
    let f = (rel + cam * p - WIND * p * t) / cell;
    let id = floor(f) + seed;
    let h = hash(id);
    if h > density {
        return 0.0;
    }
    let h2 = hash(id + 7.3);
    let center = vec2(0.25 + 0.5 * h2, 0.25 + 0.5 * hash(id + 3.1)) + 0.12 * vec2(sin(t * 0.9 + h * 40.0), sin(t * 1.3 + h2 * 40.0));
    let d = (fract(f) - center) * cell;
    let spin = t * (1.0 + 2.0 * h2) + h * 30.0;
    let r = vec2(d.x * cos(spin) + d.y * sin(spin), (d.y * cos(spin) - d.x * sin(spin)) * 2.2);
    let s = size * (0.6 + 0.8 * h2);
    return smoothstep(s, s * 0.2, length(r));
}

// Embers rise and fade in and out. Returns their glow at this pixel.
fn embers(rel: vec2<f32>, cam: vec2<f32>, cell: f32, p: f32, size: f32, density: f32, seed: f32) -> f32 {
    let t = globals.time;
    let f = (rel + cam * p - vec2(WIND.x * 1.3, 38.0) * p * t) / cell;
    let id = floor(f) + seed;
    let h = hash(id);
    if h > density {
        return 0.0;
    }
    let h2 = hash(id + 5.7);
    let center = vec2(0.3 + 0.4 * h2, 0.3 + 0.4 * hash(id + 2.9)) + 0.15 * vec2(sin(t * 1.7 + h * 50.0), cos(t * 1.1 + h2 * 50.0));
    let d = length((fract(f) - center) * cell);
    let life = sin(fract(t * (0.12 + 0.1 * h2) + h * 13.0) * 3.14159);
    let flicker = 0.6 + 0.4 * noise(vec2(t * 9.0, h * 100.0));
    let s = size * (0.7 + 0.6 * h2);
    return (smoothstep(s, 0.0, d) + 0.25 * exp(-d / (s * 2.5))) * life * flicker;
}

fn air(in: VertexOutput, cam: vec2<f32>) -> vec4<f32> {
    let t = globals.time;
    let seed = material.params.y;
    let world = in.world_position.xy;
    let rel = world - cam;
    let above = in.uv.y;
    let valley = clamp(in.uv.x / 160.0, 0.0, 1.0);
    let sun = sun_rel(cam.y);

    // Ground mist: pools in valleys, a thin rolling band on the ridges.
    var mist_a = 0.0;
    let max_thick = (20.0 + in.uv.x * 0.55) * 1.45;
    if above < max_thick {
        let n = fbm(vec2(world.x / 300.0 + t * 0.03, world.y / 50.0 - t * 0.01), 4);
        let fine = fbm(vec2(world.x / 80.0 - t * 0.06, world.y / 22.0), 2);
        let thick = max_thick * (0.38 + 0.62 * n);
        let dens = pow(clamp(1.0 - above / thick, 0.0, 1.0), 1.6) * smoothstep(-24.0, 2.0, above);
        mist_a = dens * (0.1 + 0.2 * valley) * (0.55 + 0.7 * fine);
    }
    let toward_sun = exp(-abs(rel.x - sun.x) / 900.0);
    let mist = vec3(0.13, 0.08, 0.055) + vec3(0.22, 0.1, 0.04) * toward_sun;

    // Far ash and embers, behind the soldiers.
    let a = ash(rel, cam, 85.0, 0.75, 1.5, 0.45, seed) * 0.45;
    let e = embers(rel, cam, 240.0, 0.8, 1.3, 0.1, seed + 50.0);

    let alpha = clamp(mist_a + a * (1.0 - mist_a), 0.0, 1.0);
    let c = mist * mist_a + ASH * 0.6 * a + EMBER * 0.6 * e;
    return vec4(c, alpha);
}

fn particles(in: VertexOutput, cam: vec2<f32>) -> vec4<f32> {
    let rel = in.world_position.xy - cam;
    let near = ash(rel, cam, 120.0, 1.0, 3.0, 0.5, 11.0) * 0.8;
    let blur = ash(rel, cam, 230.0, 1.3, 6.5, 0.3, 23.0) * 0.4;
    let a = clamp(near + blur, 0.0, 1.0);
    let e = embers(rel, cam, 170.0, 1.05, 2.2, 0.13, 37.0);
    return vec4(ASH * a + EMBER * e, a);
}

fn foreground(in: VertexOutput) -> vec4<f32> {
    let blur = material.params.z;
    let size = in.color.y;
    var d: f32;
    var lit: f32;
    if in.color.x < 0.5 {
        d = size - abs(in.uv.x);
        lit = in.color.z;
    } else {
        let l = length(in.uv);
        d = (1.0 - l) * size;
        lit = clamp(dot(in.uv / max(l, 0.001), vec2(0.5, 0.866)), 0.0, 1.0);
    }
    let a = smoothstep(-blur, blur, d) * 0.97;
    let rim = lit * (1.0 - smoothstep(-blur * 0.3, blur, d)) * smoothstep(4.0, 14.0, size);
    let c = vec3(0.0016, 0.0012, 0.0011) + vec3(0.4, 0.15, 0.05) * 0.12 * rim;
    return vec4(c * a, a);
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let cam = view.world_position.xy;
    let kind = material.params.x;
    if kind > 1.5 {
        return foreground(in);
    }
    if kind > 0.5 {
        return particles(in, cam);
    }
    return air(in, cam);
}
