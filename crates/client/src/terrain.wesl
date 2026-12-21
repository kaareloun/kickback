import bevy_sprite_render::mesh2d::{vertex_output::VertexOutput, view_bindings::view};

@if(TONEMAP_IN_SHADER)
import bevy_core_pipeline::tonemapping;
@if(SRGB_OUTPUT)
import bevy_render::color_operations::linear_to_srgb;
@if(OKLAB_OUTPUT)
import bevy_render::color_operations::linear_rgb_to_oklab;

// Must match GRASS_OVERHANG in terrain.rs.
const GRASS: f32 = 7.0;
// Cool sky seen in wet surfaces.
const SHEEN: vec3<f32> = vec3<f32>(0.30, 0.36, 0.46);

// How wet the outside surfaces are in each biome, then seconds for running water.
@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> wet: array<vec4<f32>, 2>;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var<uniform> feet: array<vec4<f32>, 8>;
// The map's biomes, see Biomes in weather.rs: the share of each biome (autumn, winter, steppe, marsh) in the end,
// middle and centre bands, the band edges, then what falls and the fog in each biome now.
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var<uniform> biome: array<vec4<f32>, 6>;
// The brightest lights near the camera, two each: (x, y, radius, 0) and the colour. Last the colour of the sun or moon.
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var<uniform> lights: array<vec4<f32>, 9>;
const SNOW: vec3<f32> = vec3<f32>(0.42, 0.44, 0.5);

// The sun or the moon on edges that face it.
fn rim_light() -> vec3<f32> {
    return lights[8].rgb * 0.76;
}

// Light from flashes and lamps on the bumps of a surface. `slope` points out of the bumps, across the wall.
fn relief(p: vec2<f32>, slope: vec2<f32>) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    for (var i = 0u; i < 4u; i++) {
        let l = lights[i * 2u];
        let to = l.xy - p;
        let d = length(to);
        let near = clamp(1.0 - d / max(l.z, 1.0), 0.0, 1.0);
        sum += lights[i * 2u + 1u].rgb * near * near * clamp(dot(slope, to / max(d, 1.0)), -0.6, 1.2);
    }
    return sum;
}

// Share of each biome at world x. Must match kickback_sim::biome.
fn biomes(x: f32) -> vec4<f32> {
    let e = biome[3];
    let d = min(x, e.w - x);
    let middle = smoothstep(e.x - e.z * 0.5, e.x + e.z * 0.5, d);
    let centre = smoothstep(e.y - e.z * 0.5, e.y + e.z * 0.5, d);
    return mix(mix(biome[0], biome[1], middle), biome[2], centre);
}

// How wet the outside surfaces are at x. The marsh is never quite dry.
fn wetness(b: vec4<f32>) -> f32 {
    return min(dot(b, wet[0]) + 0.3 * b.w, 1.0);
}

// Mixes the look of each biome by its share: autumn is `c`.
fn by_biome(b: vec4<f32>, c: vec3<f32>, winter: vec3<f32>, steppe: vec3<f32>, marsh: vec3<f32>) -> vec3<f32> {
    return c + b.y * (winter - c) + b.z * (steppe - c) + b.w * (marsh - c);
}

fn hash12(p: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p.x, p.y, p.x) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
}

fn hash22(p: vec2<f32>) -> vec2<f32> {
    var p3 = fract(vec3<f32>(p.x, p.y, p.x) * vec3<f32>(0.1031, 0.1030, 0.0973));
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.xx + p3.yz) * p3.zy);
}

fn noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = hash12(i);
    let b = hash12(i + vec2<f32>(1.0, 0.0));
    let c = hash12(i + vec2<f32>(0.0, 1.0));
    let d = hash12(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

fn fbm(p: vec2<f32>) -> f32 {
    var q = p;
    var sum = 0.0;
    var amp = 0.5;
    for (var i = 0; i < 4; i++) {
        sum += amp * noise(q);
        q = mat2x2<f32>(1.6, 1.2, -1.2, 1.6) * q + vec2<f32>(17.3, 9.1);
        amp *= 0.5;
    }
    return sum / 0.9375;
}

// Nearest feature point: (distance, cell hash, offset from the point).
fn voronoi(p: vec2<f32>) -> vec4<f32> {
    let i = floor(p);
    let f = fract(p);
    var best = vec4<f32>(8.0, 0.0, 0.0, 0.0);
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let cell = vec2<f32>(f32(x), f32(y));
            let o = cell + hash22(i + cell) * 0.8 + 0.1 - f;
            let dist = length(o);
            if dist < best.x {
                best = vec4<f32>(dist, hash12(i + cell + 31.7), -o);
            }
        }
    }
    return best;
}

fn ground_color(p: vec2<f32>, d: f32, b: vec4<f32>) -> vec3<f32> {
    // Fake relief from a height field, lit by the sky from above.
    let hp = p * 0.06;
    let h0 = fbm(hp);
    let hx = fbm(hp + vec2<f32>(0.35, 0.0));
    let hy = fbm(hp + vec2<f32>(0.0, 0.35));
    let n = normalize(vec3<f32>(h0 - hx, h0 - hy, 0.3));
    let light = clamp(dot(n, normalize(vec3<f32>(-0.35, 0.8, 0.5))), 0.0, 1.0);

    // Strata: tilted, wavy bands, each band with its own shade.
    let warp = fbm(p * vec2<f32>(0.004, 0.012)) * 70.0;
    let s = p.y + warp + p.x * 0.035;
    let band = floor(s / 19.0);
    let band_shade = hash12(vec2<f32>(band, 3.0));
    let streaks = noise(p * vec2<f32>(0.02, 0.45));
    var rock = mix(vec3<f32>(0.022, 0.018, 0.016), vec3<f32>(0.090, 0.060, 0.038), band_shade * band_shade);
    rock *= 0.75 + 0.5 * streaks;
    let band_edge = smoothstep(0.0, 1.6, fract(s / 19.0) * 19.0);
    rock *= 0.45 + 0.55 * band_edge;

    // Soil near the top: granular and warmer.
    let grain = noise(p * 0.9);
    var soil = mix(vec3<f32>(0.034, 0.022, 0.014), vec3<f32>(0.070, 0.045, 0.026), h0) * (0.8 + 0.4 * grain);
    // Frozen soil is cold and grey, the steppe dry and pale, the marsh dark peat.
    soil = by_biome(b, soil, soil * vec3<f32>(0.9, 1.0, 1.25), soil * vec3<f32>(2.3, 1.8, 1.2), soil * vec3<f32>(0.7, 0.75, 0.65));
    rock = by_biome(b, rock, rock * vec3<f32>(0.95, 1.0, 1.2), rock * vec3<f32>(1.5, 1.3, 1.05), rock);
    let soil_to_rock = smoothstep(25.0, 110.0, d + (h0 - 0.5) * 90.0);
    var col = mix(soil, rock, soil_to_rock);

    // Pebbles and stones, denser and larger in the soil.
    let v = voronoi(p / mix(5.0, 9.0, soil_to_rock));
    let radius = 0.22 + 0.22 * fract(v.y * 7.13);
    if v.y < mix(0.3, 0.12, soil_to_rock) && v.x < radius {
        let stone = mix(vec3<f32>(0.040, 0.036, 0.033), vec3<f32>(0.085, 0.072, 0.060), fract(v.y * 13.7));
        let shade = 0.7 + 0.6 * clamp(v.w / radius, -1.0, 1.0);
        col = stone * shade * (1.0 - 0.5 * smoothstep(radius * 0.7, radius, v.x));
    } else if v.x < radius + 0.12 && v.y < mix(0.3, 0.12, soil_to_rock) {
        col *= 0.55;
    }

    // Cracks in patches, mostly in the rock.
    let crack = abs(noise(p * 0.045 + h0 * 2.5) - 0.5);
    let crack_mask = smoothstep(0.45, 0.7, noise(p * 0.012 + 5.0)) * (0.3 + 0.7 * soil_to_rock);
    col *= 1.0 - 0.75 * crack_mask * (1.0 - smoothstep(0.0, 0.03, crack));

    col *= 0.6 + 0.7 * light;

    // Deeper is darker and cooler.
    let deep = smoothstep(0.0, 380.0, d);
    col = mix(col, col.bbb * vec3<f32>(0.7, 0.85, 1.15), deep * 0.6) * mix(1.0, 0.3, deep);

    // Grass and moss lip with a ragged lower edge and root streaks.
    let lip = 7.0 + 3.0 * noise(vec2<f32>(p.x * 0.07, 3.1)) + 2.0 * (noise(p * 0.5) - 0.5)
        + 5.0 * smoothstep(0.7, 0.95, noise(vec2<f32>(p.x * 0.6, p.y * 0.04)));
    let moss_mix = noise(p * vec2<f32>(0.08, 0.3));
    var turf = mix(vec3<f32>(0.022, 0.034, 0.010), vec3<f32>(0.090, 0.068, 0.026), smoothstep(0.3, 0.75, moss_mix));
    let dry = mix(vec3<f32>(0.12, 0.085, 0.035), vec3<f32>(0.24, 0.17, 0.075), smoothstep(0.3, 0.75, moss_mix));
    let moss = mix(vec3<f32>(0.016, 0.036, 0.012), vec3<f32>(0.05, 0.075, 0.022), smoothstep(0.3, 0.75, moss_mix));
    turf = by_biome(b, turf, turf, dry, moss);
    turf *= 0.7 + 0.6 * noise(p * vec2<f32>(1.4, 0.35));
    turf *= mix(1.0, 0.55, smoothstep(0.0, lip, d));
    let under_lip = smoothstep(lip, lip + 1.0, d);
    col = mix(turf, col * mix(0.45, 1.0, smoothstep(lip, lip + 10.0, d)), under_lip);

    // A blanket of snow over the top, thinning out where winter gives way.
    let snow_depth = b.y * (9.0 + 5.0 * noise(vec2<f32>(p.x * 0.02, 5.0)) + 2.0 * noise(p * 0.3));
    if d < snow_depth {
        let sparkle = step(0.97, hash12(floor(p * 0.8)));
        col = SNOW * (0.75 + 0.2 * noise(p * vec2<f32>(0.05, 0.4)) + 0.25 * (1.0 - d / max(snow_depth, 0.001))) + vec3<f32>(0.2) * sparkle;
        col *= mix(1.0, 0.7, smoothstep(snow_depth - 2.5, snow_depth, d));
    }

    // Rim light where the surface meets the sky.
    col += rim_light() * 0.06 * (1.0 - smoothstep(0.0, 2.5, d));

    // Rain soaks the top soil: darker mud with a glossy skin and wet stones that catch the sky.
    let w = wetness(b) * (1.0 - smoothstep(10.0, 90.0, d));
    col *= 1.0 - 0.4 * w;
    let gloss = pow(noise(p * vec2<f32>(0.08, 0.5) + vec2<f32>(0.0, wet[1].x * 0.05)), 4.0);
    col += SHEEN * w * (0.08 * (1.0 - smoothstep(0.0, 3.0, d)) + 0.06 * gloss);
    if v.y < mix(0.3, 0.12, soil_to_rock) && v.x < radius * 0.5 && v.w > 0.0 {
        col += SHEEN * w * 0.05;
    }
    return col;
}

fn grass(p: vec2<f32>, d: f32, b: vec4<f32>) -> vec3<f32> {
    // Above the ground line: blades in tufts, or nothing.
    var lean = (noise(vec2<f32>(p.x * 0.05, 1.0)) - 0.5) * 0.9;
    // Blades lie away from a soldier's feet and sweep along with a running soldier.
    for (var i = 0u; i < 8u; i++) {
        let f = feet[i];
        let dx = p.x - f.x;
        let near = (1.0 - smoothstep(6.0, 34.0, abs(dx))) * (1.0 - smoothstep(10.0, 30.0, abs(p.y - f.y)));
        lean += near * (sign(dx) * 1.4 + clamp(f.z / 300.0, -1.0, 1.0) * 0.8);
    }
    let x = p.x + d * lean;
    let col_id = floor(x / 1.2);
    let tuft = smoothstep(0.3, 0.8, noise(vec2<f32>(x * 0.06, 7.0)));
    // Snow buries most blades. The steppe grass grows in thin clumps, the marsh grass thick.
    let sparse = mix(0.25, 0.05, b.w) + 0.35 * b.z;
    let blade = GRASS * pow(hash12(vec2<f32>(col_id, 1.0)), 1.6) * (sparse + (1.0 - sparse) * tuft) * (1.0 - 0.65 * b.y) * step(0.3 * b.z, hash12(vec2<f32>(col_id, 5.0)));
    let up = -d;
    // Snow drifts a little above the ground line, in soft humps.
    let drift = b.y * (1.5 + 2.0 * noise(vec2<f32>(p.x * 0.04, 2.0)));
    if up < drift {
        return SNOW * (0.95 + 0.25 * up / max(drift, 0.001)) + rim_light() * 0.1 * (1.0 - smoothstep(0.0, 1.0, drift - up));
    }
    if up > blade {
        discard;
    }
    let dry = hash12(vec2<f32>(col_id, 2.0));
    var c = mix(vec3<f32>(0.030, 0.040, 0.015), vec3<f32>(0.11, 0.085, 0.035), dry);
    c = by_biome(b, c, mix(c, SNOW * 0.5, 0.5), mix(vec3<f32>(0.12, 0.085, 0.035), vec3<f32>(0.2, 0.15, 0.07), dry), mix(vec3<f32>(0.02, 0.045, 0.014), vec3<f32>(0.06, 0.07, 0.025), dry));
    c *= 0.6 + 0.6 * (up / GRASS);
    c += rim_light() * 0.12 * (1.0 - smoothstep(0.0, 1.5, blade - up));
    let w = wetness(b);
    c = mix(c, c * vec3<f32>(0.7, 0.85, 0.7), w) + SHEEN * 0.05 * w * (1.0 - smoothstep(0.0, 1.5, blade - up));
    return c;
}

fn platform_color(p: vec2<f32>, d: f32, e: f32) -> vec3<f32> {
    let panel = vec2<f32>(floor(p.x / 52.0), floor((d - 4.0) / 26.0));
    let local = vec2<f32>(fract(p.x / 52.0) * 52.0, fract((d - 4.0) / 26.0) * 26.0);
    let kind = hash12(panel + 0.5);
    let grime = fbm(p * 0.045);
    let speck = noise(p * 0.9);

    // Concrete slab, some panels swapped for rusted steel plates.
    var col = vec3<f32>(0.072, 0.068, 0.062) * (0.8 + 0.25 * kind);
    if kind > 0.72 {
        let rust = mix(vec3<f32>(0.045, 0.030, 0.022), vec3<f32>(0.11, 0.050, 0.022), smoothstep(0.35, 0.75, grime));
        col = rust * (0.85 + 0.3 * noise(p * vec2<f32>(0.08, 0.6)));
        let rivet = length(vec2<f32>(fract(local.x / 13.0) - 0.5, (local.y - 3.0) / 13.0)) * 13.0;
        if local.y < 6.0 && rivet < 1.1 {
            col = vec3<f32>(0.10, 0.08, 0.065) * (1.0 + 0.4 * ((p.y - floor(p.y)) - 0.5));
        }
    } else {
        col *= 0.75 + 0.35 * grime + 0.15 * (speck - 0.5);
        let pit = voronoi(p * 0.4);
        if pit.y < 0.25 && pit.x < 0.18 {
            col *= 0.45;
        }
    }

    // Rust and water streaks running down from each seam.
    let drip = smoothstep(0.55, 0.85, noise(vec2<f32>(p.x * 0.4, d * 0.025)));
    col = mix(col, vec3<f32>(0.075, 0.035, 0.016), drip * (1.0 - smoothstep(0.0, 22.0, local.y)) * 0.7);

    // Seams: dark groove with a lit lip below it.
    let seam = min(min(local.x, 52.0 - local.x), local.y);
    col *= mix(0.35, 1.0, smoothstep(0.4, 1.4, seam));
    col *= 1.0 + 0.25 * (1.0 - smoothstep(1.2, 2.6, local.y)) * step(1.2, local.y);

    // Grime gathers lower down.
    col *= mix(1.0, 0.55, smoothstep(10.0, 120.0, d) * (0.6 + 0.4 * grime));

    // Steel cap on top with a sky-lit edge.
    if d < 4.0 {
        col = vec3<f32>(0.040, 0.042, 0.046) * (0.85 + 0.3 * noise(p * vec2<f32>(0.2, 2.0)));
        col *= 1.0 - 0.5 * smoothstep(2.8, 4.0, d);
        col += rim_light() * 0.10 * (1.0 - smoothstep(0.0, 1.4, d));
    }

    // Ambient occlusion along the sides and bottom, not the sky-lit top.
    let top_nearest = 1.0 - smoothstep(0.0, 1.5, d - e);
    let ao = mix(0.35 + 0.65 * smoothstep(0.0, 12.0, e), 1.0, top_nearest);
    col *= ao;

    // In rain the outside walls darken and thin rivulets run down them.
    let b = biomes(p.x);
    let w = dot(b, wet[0]);
    if w > 0.0 {
        col *= 1.0 - 0.3 * w;
        let lane = floor(p.x / 5.0);
        let run = fract(p.y * 0.004 + wet[1].x * (0.25 + 0.3 * hash12(vec2<f32>(lane, 4.0))) + hash12(vec2<f32>(lane, 9.0)));
        let rivulet = step(0.8, hash12(vec2<f32>(lane, 6.0))) * smoothstep(0.75, 1.0, run) * (1.0 - smoothstep(1.0, 2.2, abs(fract(p.x / 5.0) * 5.0 - 2.5)));
        col += SHEEN * w * (0.05 * rivulet + 0.05 * (1.0 - smoothstep(0.0, 4.0, d)));
    }
    // Frost greys the concrete in winter, dust browns it on the steppe.
    col = by_biome(b, col, col * vec3<f32>(0.95, 1.0, 1.15), col * vec3<f32>(1.15, 1.05, 0.88), col);
    return col;
}

// Must match the storey height of houses in map.rs.
const STOREY: f32 = 210.0;
const WINDOW_EVERY: f32 = 150.0;
const WINDOW: vec4<f32> = vec4<f32>(50.0, 85.0, 100.0, 165.0);

// `d` is the height over the ground floor, `lx` the distance from the left wall.
fn interior_color(p: vec2<f32>, d: f32, lx: f32) -> vec3<f32> {
    let sd = d - STOREY * floor(d / STOREY);
    let wx = lx - WINDOW_EVERY * floor(lx / WINDOW_EVERY);
    let in_window = lx > 30.0 && wx > WINDOW.x && wx < WINDOW.z && sd > WINDOW.y && sd < WINDOW.w;
    // Window frames: a dark sill and jambs, a cross bar, broken panes gone.
    let frame = min(min(wx - WINDOW.x, WINDOW.z - wx), min(sd - WINDOW.y, WINDOW.w - sd));
    let bars = min(abs(wx - (WINDOW.x + WINDOW.z) * 0.5), abs(sd - 128.0));
    if in_window && frame > 3.0 && bars > 1.5 {
        discard;
    }

    // Plaster over brick. Where the plaster fell off, bricks show.
    let stripes = 0.92 + 0.08 * step(0.5, fract(p.x / 14.0));
    let upper = step(STOREY, d);
    let paper = mix(vec3<f32>(0.075, 0.066, 0.050), vec3<f32>(0.060, 0.070, 0.064), upper) * mix(1.0, stripes, 0.7);
    var plaster = paper * (0.7 + 0.5 * fbm(p * 0.02));
    // A darker painted band at the bottom of each room, under a rail.
    if sd < 55.0 {
        plaster = vec3<f32>(0.040, 0.044, 0.040) * (0.8 + 0.3 * fbm(p * 0.05));
    }
    if abs(sd - 56.0) < 1.5 {
        plaster = vec3<f32>(0.10, 0.075, 0.05);
    }
    // Where frames hung for years, the paper is still bright.
    let cell = floor((lx + 75.0) / WINDOW_EVERY);
    let hung = hash12(vec2<f32>(cell, floor(d / STOREY)));
    let px = lx + 75.0 - (cell + 0.5) * WINDOW_EVERY;
    if hung > 0.5 && abs(px) < 16.0 + 10.0 * hung && abs(sd - 120.0) < 12.0 + 8.0 * hung {
        plaster *= 1.35;
    }

    let row = floor(p.y / 12.0);
    let bx = fract((p.x + row * 13.0) / 26.0) * 26.0;
    let by = fract(p.y / 12.0) * 12.0;
    var brick = vec3<f32>(0.075, 0.034, 0.022) * (0.65 + 0.6 * hash12(vec2<f32>(floor((p.x + row * 13.0) / 26.0), row)));
    brick *= mix(0.35, 1.0, smoothstep(0.5, 1.5, min(min(bx, 26.0 - bx), by)));
    let peel_n = fbm(p * 0.012 + 3.1);
    let peel = smoothstep(0.58, 0.6, peel_n);
    var col = mix(plaster, brick, peel);
    // The plaster edge casts a thin shadow on the brick.
    col *= 1.0 - 0.5 * (smoothstep(0.55, 0.58, peel_n) - smoothstep(0.58, 0.6, peel_n));

    // Bullet pocks and a few big cracks.
    let pock = voronoi(p * 0.11);
    if pock.y < 0.08 && pock.x < 0.16 {
        col *= 0.3;
    }
    let crack = abs(noise(p * 0.03) - 0.5);
    col *= 1.0 - 0.6 * smoothstep(0.55, 0.75, noise(p * 0.008 + 9.0)) * (1.0 - smoothstep(0.0, 0.02, crack));

    if in_window {
        col = vec3<f32>(0.030, 0.020, 0.013) * (0.8 + 0.4 * noise(p * vec2<f32>(0.1, 0.6)));
        col += rim_light() * 0.05 * (1.0 - smoothstep(0.0, 1.5, frame));
    }

    // Soot climbs from each floor, the top of each room is dark.
    col *= mix(0.55, 1.0, smoothstep(0.0, 50.0, sd)) * mix(1.0, 0.55, smoothstep(140.0, 205.0, sd));
    // Daylight falls through each window and slants down the wall.
    let drop = WINDOW.y - sd;
    if drop > 0.0 && !in_window {
        let sx = wx + drop * 0.45;
        let edge = min(sx - WINDOW.x, WINDOW.z - sx);
        let shaft = smoothstep(-4.0, 8.0, edge) * (1.0 - smoothstep(0.0, 95.0, drop));
        col += rim_light() * 0.035 * shaft * step(30.0, lx);
    }
    // Light from each window spreads round it.
    let glow = length(vec2<f32>(wx - 75.0, (sd - 125.0) * 1.3));
    col += rim_light() * 0.022 * (1.0 - smoothstep(30.0, 110.0, glow)) * step(30.0, lx);
    return col * 0.9;
}

fn wood_color(p: vec2<f32>, d: f32, e: f32) -> vec3<f32> {
    let plank = fract(p.y / 9.0) * 9.0;
    let row = floor(p.y / 9.0);
    // Each plank its own length, tone and grain. The grain runs along it and bends round knots.
    let joint_every = 70.0 + 50.0 * hash12(vec2<f32>(row, 2.0));
    let along = p.x + hash12(vec2<f32>(row, 8.0)) * 200.0;
    let piece = floor(along / joint_every);
    let tone = 0.7 + 0.45 * hash12(vec2<f32>(piece, row));
    let knot = voronoi(vec2<f32>(along * 0.05, p.y * 0.25 + row * 3.0));
    let bend = (1.0 - smoothstep(0.0, 0.5, knot.x)) * 2.5 * step(knot.y, 0.25);
    let grain = noise(vec2<f32>(along * 0.04, (p.y + bend) * 1.6 + row * 11.0));
    var col = vec3<f32>(0.13, 0.082, 0.045) * tone * (0.78 + 0.3 * grain);
    if knot.y < 0.25 && knot.x < 0.12 {
        col *= 0.4;
    }
    // Butt joints between planks, with a nail on each side.
    let jx = fract(along / joint_every) * joint_every;
    col *= mix(0.4, 1.0, smoothstep(0.2, 1.0, min(jx, joint_every - jx)));
    let nail = length(vec2<f32>(min(jx, joint_every - jx) - 3.0, plank - 4.5));
    if nail < 0.8 {
        col = vec3<f32>(0.05, 0.045, 0.04) + rim_light() * 0.03;
    }
    // Weathered silver-grey on the upper side of each board.
    col = mix(col, vec3<f32>(0.085, 0.08, 0.072) * tone, 0.25 * smoothstep(5.0, 9.0, plank) * noise(p * vec2<f32>(0.03, 0.4)));
    col *= mix(0.45, 1.0, smoothstep(0.3, 1.2, min(plank, 9.0 - plank)));
    // Dark frame round the edge.
    if e < 4.0 {
        col = vec3<f32>(0.07, 0.045, 0.026) * (0.8 + 0.3 * noise(p * 0.3));
    }
    col *= mix(1.0, 0.6, smoothstep(0.0, 60.0, d));
    col += rim_light() * 0.06 * (1.0 - smoothstep(0.0, 1.5, d));
    return col;
}

// Must match BATTERED in terrain.rs: 1 to 3 is hit harder and harder, 4 is broken down to a stub.
// Soot, cracks, and dents knocked into the face, each with a lit lower lip. A stub has a raw top edge.
fn battered(base: vec3<f32>, p: vec2<f32>, d: f32, level: f32) -> vec3<f32> {
    var col = base * (1.0 - 0.08 * level);
    let dent = voronoi(p * 0.1 + level * 3.1);
    let size = 0.09 * level;
    if dent.x < size && dent.y < 0.6 {
        col *= 0.3;
        // The lower edge of a dent catches the light.
        col += vec3<f32>(0.05, 0.035, 0.025) * smoothstep(0.6, 1.0, dent.x / size) * step(dent.w, 0.0);
    }
    let crack = abs(noise(p * 0.07 + level * 1.7) - 0.5);
    col *= 1.0 - 0.85 * (1.0 - smoothstep(0.0, 0.012 * level, crack));
    if level > 3.5 && d < 3.0 {
        col = mix(col, vec3<f32>(0.22, 0.12, 0.075), 0.75 * (1.0 - d / 3.0));
    }
    return col;
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let p = in.world_position.xy;
    let d = in.uv.x;
    var rgb: vec3<f32>;
    if in.uv.y < -3500.0 {
        // Medkit box, 28 x 20: olive case with a white cross.
        let q = vec2<f32>(in.uv.x, in.uv.y + 4000.0);
        let c = abs(q - vec2<f32>(14.0, 10.0));
        rgb = vec3<f32>(0.07, 0.08, 0.05);
        if (c.x < 2.5 && c.y < 7.0) || (c.x < 7.0 && c.y < 2.5) {
            rgb = vec3<f32>(0.8, 0.8, 0.75);
        }
        rgb *= 0.8 + 0.3 * noise(p * 0.5);
    } else if in.uv.y < -1.5 {
        rgb = interior_color(p, d, -2.0 - in.uv.y);
    } else if in.uv.y >= 10000.0 {
        rgb = wood_color(p, d, in.uv.y - 10000.0);
    } else if in.uv.y < 0.0 {
        let b = biomes(p.x);
        if d < 0.0 {
            rgb = grass(p, d, b);
        } else {
            rgb = ground_color(p, d, b);
        }
    } else {
        let level = floor(in.uv.y / 1000.0);
        rgb = platform_color(p, d, in.uv.y - level * 1000.0);
        if level > 0.5 {
            rgb = battered(rgb, p, d, level);
        }
    }
    // Brighter means higher: its slope on screen stands in for the bumps.
    let height = dot(rgb, vec3<f32>(0.4, 0.4, 0.2));
    let slope = -vec2<f32>(dpdx(height), -dpdy(height)) / (height + 0.012);
    rgb = max(rgb * (1.0 + relief(p, clamp(slope * 2.5, vec2<f32>(-1.0), vec2<f32>(1.0)))), vec3<f32>(0.0));
    var color = vec4<f32>(rgb, 1.0);

@if(TONEMAP_IN_SHADER)
    color = tonemapping::tone_mapping(color, view.color_grading);
@if(SRGB_OUTPUT)
    color = vec4(linear_to_srgb(color.rgb), color.a);
@if(OKLAB_OUTPUT)
    color = vec4(linear_rgb_to_oklab(color.rgb), color.a);
    return color;
}
