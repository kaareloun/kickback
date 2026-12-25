import bevy_sprite_render::mesh2d::{vertex_output::VertexOutput, view_bindings::{view, globals}};

struct Atmos {
    // kind (0 air, 1 particles), seed, 1 to draw ash
    params: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> material: Atmos;
// gloom, lightning flash, how much it is day and night (0..0.62)
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var<uniform> weather: vec4<f32>;
// wind, world x of the bolt, bolt seed, how much it is dawn
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var<uniform> storm: vec4<f32>;
// The map's biomes, see Biomes in weather.rs: the share of each biome (autumn, winter, steppe, marsh) in the end,
// middle and centre bands, the band edges, then what falls and the fog in each biome now.
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var<uniform> biome: array<vec4<f32>, 6>;
// The boxes under a roof near the camera: min, max. And how many.
@group(constants::MATERIAL_BIND_GROUP) @binding(4) var<uniform> rooms: array<vec4<f32>, 16>;
@group(constants::MATERIAL_BIND_GROUP) @binding(5) var<uniform> room_count: vec4<f32>;

// Sun placement from background.wesl, so the mist glows toward the drawn sun.
const CAM_REF_Y: f32 = 200.0;
const SKY_PARALLAX: f32 = 0.03;
const SUN_Y: f32 = 455.0;

const WIND: vec2<f32> = vec2(34.0, -20.0);
const ASH: vec3<f32> = vec3(0.27, 0.21, 0.18);
const PAPER: vec3<f32> = vec3(0.36, 0.33, 0.28);
const SNOW: vec3<f32> = vec3(0.78, 0.8, 0.86);
// Blown steppe dust. At night only the moon lights it.
fn dust_color() -> vec3<f32> {
    return vec3(0.4, 0.26, 0.14) * mix(vec3(1.0), vec3(0.2, 0.32, 0.62), clamp(weather.w / 0.62, 0.0, 1.0));
}

// Share of each biome at world x. Must match kickback_sim::biome.
fn biomes(x: f32) -> vec4<f32> {
    let e = biome[3];
    let d = min(x, e.w - x);
    let middle = smoothstep(e.x - e.z * 0.5, e.x + e.z * 0.5, d);
    let centre = smoothstep(e.y - e.z * 0.5, e.y + e.z * 0.5, d);
    return mix(mix(biome[0], biome[1], middle), biome[2], centre);
}

// The weather at world x from its biomes: rain, snow, dust, fog.
fn local_weather(x: f32) -> vec4<f32> {
    let w = biomes(x);
    let fall = w * biome[4];
    return vec4(fall.x + fall.w, fall.y, fall.z, dot(w, biome[5]));
}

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

// 0 under a roof, 1 in the open. A few flakes and drops still blow in at the edges.
fn open_sky(p: vec2<f32>) -> f32 {
    var out = 1.0;
    for (var i = 0u; i < u32(room_count.x); i++) {
        let r = rooms[i];
        out = min(out, smoothstep(-26.0, 2.0, max(max(r.x - p.x, p.x - r.z), max(r.y - p.y, p.y - r.w))));
    }
    return out;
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

// Scraps of paper tumbling on the wind, flipping as they turn. Returns their coverage at this pixel.
fn paper(rel: vec2<f32>, cam: vec2<f32>, cell: f32, p: f32, size: f32, density: f32, seed: f32) -> f32 {
    let t = globals.time;
    let f = (rel + cam * p - vec2(WIND.x * 1.6, -6.0) * p * t) / cell;
    let id = floor(f) + seed;
    let h = hash(id);
    if h > density {
        return 0.0;
    }
    let h2 = hash(id + 5.7);
    // Flutter: it rides up and sinks back as the wind catches it.
    let center = vec2(0.3 + 0.4 * h2, 0.3 + 0.4 * hash(id + 2.9)) + vec2(0.1 * sin(t * 0.7 + h * 50.0), 0.18 * sin(t * (1.1 + h2) + h2 * 50.0));
    let d = (fract(f) - center) * cell;
    let spin = t * (0.8 + 1.6 * h2) + h * 30.0;
    let r = vec2(d.x * cos(spin) + d.y * sin(spin), d.y * cos(spin) - d.x * sin(spin));
    // Seen edge-on now and then as the sheet flips.
    let flip = max(abs(cos(t * (1.5 + 2.0 * h) + h2 * 20.0)), 0.12);
    let half = size * vec2(1.0 * flip, 0.72) * (0.7 + 0.6 * h2);
    let q = abs(r) - half;
    return smoothstep(0.8, 0.0, max(q.x, q.y));
}

// Flakes or grains blown along at `vel`, each wobbling a little. Returns their coverage at this pixel.
fn flakes(rel: vec2<f32>, cam: vec2<f32>, cell: f32, p: f32, size: f32, density: f32, seed: f32, vel: vec2<f32>) -> f32 {
    if density <= 0.0 {
        return 0.0;
    }
    let t = globals.time;
    let f = (rel + cam * p - vel * p * t) / cell;
    let id = floor(f) + seed;
    let h = hash(id);
    if h > density {
        return 0.0;
    }
    let h2 = hash(id + 3.7);
    let center = vec2(0.25 + 0.5 * h2, 0.25 + 0.5 * hash(id + 1.3)) + vec2(0.12 * sin(t * (0.7 + h2) + h * 40.0), 0.0);
    let d = (fract(f) - center) * cell;
    let s = size * (0.6 + 0.8 * h2);
    return smoothstep(s, s * 0.3, length(d));
}

fn snow_vel() -> vec2<f32> {
    return vec2(25.0 + 190.0 * storm.x, -70.0);
}

fn dust_vel() -> vec2<f32> {
    return vec2(280.0 + 420.0 * storm.x, -12.0);
}

// Dust carried along in long streaks. Returns how thick it is at this world point.
fn dust_cloud(world: vec2<f32>) -> f32 {
    let t = globals.time;
    let n = fbm(vec2(world.x / 520.0 - t * (0.35 + 0.6 * storm.x), world.y / 90.0), 3);
    let streak = noise(vec2(world.x / 140.0 - t * (1.2 + 2.0 * storm.x), world.y / 9.0));
    return smoothstep(0.32, 0.75, n) * (0.65 + 0.35 * streak);
}

// Rain streaks slanted by the wind. Returns their coverage at this pixel.
fn rain(rel: vec2<f32>, cam: vec2<f32>, cell: f32, p: f32, density: f32, seed: f32) -> f32 {
    if density <= 0.0 {
        return 0.0;
    }
    let dir = normalize(vec2(0.12 + 0.5 * storm.x, -1.0));
    let q = rel + cam * p;
    let across = dot(q, vec2(-dir.y, dir.x));
    let along = dot(q, dir) - 1500.0 * p * globals.time;
    let col = floor(across / cell);
    let len = 22.0 + 26.0 * p;
    let gap = len * 3.0;
    let v = along / gap + hash(vec2(col, seed)) * 17.0;
    let id = floor(v);
    if hash(vec2(col + 0.5, id + seed)) > density {
        return 0.0;
    }
    let x = (fract(across / cell) - 0.2 - 0.6 * hash(vec2(id, col + seed))) * cell;
    let y = fract(v) * gap;
    return smoothstep(0.0, len * 0.3, y) * smoothstep(len, len * 0.5, y) * smoothstep(1.3 * p, 0.0, abs(x));
}

// A lightning bolt from the clouds down to the ground at storm.y.
fn bolt(world: vec2<f32>, above: f32) -> f32 {
    let s = storm.z;
    let wiggle = (fbm(vec2(world.y / 260.0, s), 3) - 0.5) * 320.0 + (noise(vec2(world.y / 28.0, s + 3.0)) - 0.5) * 36.0;
    let d = abs(world.x - storm.y - wiggle);
    return (smoothstep(3.5, 0.0, d) + 0.3 * smoothstep(70.0, 0.0, d)) * smoothstep(-5.0, 60.0, above);
}

// Lays a premultiplied layer of `color` at `alpha` over `under`.
fn over(under: vec4<f32>, color: vec3<f32>, alpha: f32) -> vec4<f32> {
    let a = clamp(alpha, 0.0, 1.0);
    return vec4(color * a + under.rgb * (1.0 - a), a + under.a * (1.0 - a));
}

fn air(in: VertexOutput, cam: vec2<f32>) -> vec4<f32> {
    let t = globals.time;
    let seed = material.params.y;
    let world = in.world_position.xy;
    let rel = world - cam;
    let above = in.uv.y;
    let valley = clamp(in.uv.x / 160.0, 0.0, 1.0);
    let sun = sun_rel(cam.y);

    let roofless = open_sky(world);
    let here = local_weather(world.x) * vec4(roofless, roofless, 1.0, 1.0);
    let b = biomes(world.x);

    // Ground mist: pools in valleys, a thin rolling band on the ridges. The marsh breathes more of it.
    var mist_a = 0.0;
    let fog = here.w + 0.12 * b.w;
    let max_thick = (20.0 + in.uv.x * 0.55) * 1.45 * (1.0 + 4.0 * fog);
    if above < max_thick {
        let n = fbm(vec2(world.x / 300.0 + t * 0.03, world.y / 50.0 - t * 0.01), 4);
        let fine = fbm(vec2(world.x / 80.0 - t * 0.06, world.y / 22.0), 2);
        let thick = max_thick * (0.38 + 0.62 * n);
        let dens = pow(clamp(1.0 - above / thick, 0.0, 1.0), 1.6) * smoothstep(-24.0, 2.0, above);
        mist_a = min(dens * (0.1 + 0.2 * valley + 0.25 * fog) * (0.55 + 0.7 * fine), 0.85);
    }
    let toward_sun = exp(-abs(rel.x - sun.x) / 900.0);
    // Warm dusk mist, cold and pale over snow, ochre over the steppe, grey green over the marsh.
    let mist_base = mat4x3<f32>(vec3(0.13, 0.08, 0.055), vec3(0.2, 0.19, 0.22), vec3(0.2, 0.12, 0.06), vec3(0.1, 0.105, 0.075)) * b;
    // By day the mist is pale and blue grey, with no warm glow toward the sun.
    let grey = dot(mist_base, vec3(0.2126, 0.7152, 0.0722));
    var mist = mix(mist_base + vec3(0.22, 0.1, 0.04) * toward_sun, grey * vec3(1.5, 1.75, 2.1) + 0.12, weather.z);
    mist = mix(mist, grey * vec3(1.9, 1.45, 1.7) + vec3(0.2, 0.1, 0.08) * toward_sun, storm.w);
    // At night the moon makes the mist glow a cold blue.
    mist = mix(mist, grey * vec3(0.5, 0.75, 1.15) + vec3(0.025, 0.04, 0.07) * toward_sun, clamp(weather.w / 0.62, 0.0, 1.0));

    // Far ash and paper, behind the soldiers.
    let a = ash(rel, cam, 85.0, 0.75, 1.5, 0.45, seed) * 0.45;
    let pp = paper(rel, cam, 320.0, 0.8, 2.4, 0.06, seed + 50.0) * 0.6;

    let alpha = clamp(mist_a + a * (1.0 - mist_a) + pp, 0.0, 1.0);
    let c = mist * mist_a + ASH * 0.6 * a + PAPER * 0.6 * pp;
    var out = vec4(c, alpha);
    // Blown dust hugs the ground and thins out higher up.
    if here.z > 0.0 {
        let low = 1.0 - smoothstep(0.0, 380.0, above);
        out = over(out, dust_color() * (0.7 + 0.8 * toward_sun), here.z * (0.05 + 0.3 * low * dust_cloud(world)));
    }
    // Far rain and snow, thinner and slower than in front.
    out = over(out, vec3(0.42, 0.44, 0.48), rain(rel, cam, 11.0, 0.7, 0.22 * here.x, seed + 5.0) * 0.3);
    out = over(out, SNOW, flakes(rel, cam, 26.0, 0.7, 1.6, 0.55 * here.y, seed + 9.0, snow_vel()) * 0.55);
    out = over(out, vec3(0.9, 0.93, 1.0), bolt(world, above) * weather.y);
    return out;
}

fn particles(in: VertexOutput, cam: vec2<f32>) -> vec4<f32> {
    let rel = in.world_position.xy - cam;
    var out = vec4(0.0);
    if material.params.z > 0.5 {
        let near = ash(rel, cam, 120.0, 1.0, 3.0, 0.5, 11.0) * 0.8;
        let blur = ash(rel, cam, 230.0, 1.3, 6.5, 0.3, 23.0) * 0.4;
        let a = clamp(near + blur, 0.0, 1.0);
        let pp = paper(rel, cam, 260.0, 1.05, 4.0, 0.05, 37.0);
        out = vec4(ASH * a * (1.0 - pp) + PAPER * pp, clamp(a + pp, 0.0, 1.0));
    }
    // Fog, near rain, snow and dust close in from the edges of the view: the middle stays clear for the fight.
    let world = in.world_position.xy;
    let roofless = open_sky(world);
    let here = local_weather(world.x) * vec4(roofless, roofless, 1.0, 1.0);
    let b = biomes(world.x);
    let far = smoothstep(150.0, 1100.0, length(rel * vec2(1.0, 1.7)));
    let wet = rain(rel, cam, 8.0, 1.0, 0.2 * here.x, 71.0) * 0.25 + rain(rel, cam, 15.0, 1.35, 0.12 * here.x, 91.0) * 0.15;
    out = over(out, vec3(0.55, 0.58, 0.63), wet * (0.4 + 0.6 * far));
    let flake = flakes(rel, cam, 34.0, 1.0, 2.2, 0.45 * here.y, 61.0, snow_vel()) * 0.8 + flakes(rel, cam, 70.0, 1.4, 4.2, 0.3 * here.y, 83.0, snow_vel()) * 0.5;
    out = over(out, SNOW, flake * (0.6 + 0.4 * far));
    if here.z > 0.0 {
        let grains = flakes(rel, cam, 22.0, 1.1, 1.1, 0.5 * here.z, 47.0, dust_vel());
        out = over(out, dust_color() * 1.3, grains * 0.4 + here.z * dust_cloud(world) * (0.04 + 0.22 * far));
    }
    let fog_color = mat4x3<f32>(vec3(0.3, 0.29, 0.28), vec3(0.42, 0.42, 0.45), vec3(0.4, 0.29, 0.18), vec3(0.24, 0.27, 0.22)) * b;
    out = over(out, fog_color * (1.0 - 0.5 * weather.x) * mix(vec3(1.0), vec3(0.28, 0.36, 0.5), clamp(weather.w / 0.62, 0.0, 1.0)), here.w * (0.15 + 0.6 * far));
    out = over(out, vec3(0.02, 0.025, 0.035), weather.x * 0.4);
    return over(out, vec3(0.8, 0.86, 1.0), weather.y * 0.18);
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let cam = view.world_position.xy;
    let kind = material.params.x;
    if kind > 0.5 {
        return particles(in, cam);
    }
    return air(in, cam);
}