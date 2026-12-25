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
    // Points stay clear of the cell edges, so every point nearer than 0.7 is in the four cells round p.
    let i = floor(p - 0.5);
    let f = p - i;
    var near = 64.0;
    var offset = vec2<f32>(0.0);
    var at = vec2<f32>(0.0);
    for (var k = 0; k < 4; k++) {
        let cell = vec2<f32>(f32(k & 1), f32(k >> 1u));
        let o = cell + hash22(i + cell) * 0.6 + 0.2 - f;
        let dist = dot(o, o);
        if dist < near {
            near = dist;
            offset = -o;
            at = cell;
        }
    }
    return vec4<f32>(sqrt(near), hash12(i + at + 31.7), offset);
}

// How much of a detail `size` wide still shows. It fades out before it gets smaller than a pixel.
fn shows(size: f32, px: f32) -> f32 {
    return 1.0 - smoothstep(0.45 * size, 1.1 * size, px);
}

// A stone in one cell of a voronoi, `r` is its radius as a share of the cell: lit from above, dark at its foot.
// Returns the shade in x and the cover in y.
fn stone(v: vec4<f32>, r: f32, px: f32) -> vec2<f32> {
    let a = atan2(v.w, v.z);
    let edge = r * (1.0 + 0.14 * sin(a * 3.0 + v.y * 40.0) + 0.08 * sin(a * 5.0 + v.y * 90.0));
    let lit = smoothstep(-0.25, 0.35, v.w / edge + 0.25 * v.z / edge);
    return vec2<f32>(mix(0.5, 1.2, lit), 1.0 - smoothstep(edge - px, edge + px, v.x));
}

// Layers a spade would cut through: dark topsoil under the turf, paler subsoil with stones, then beds of rock.
// Each layer is a calm flat tone with a clear edge, so the soldiers in front stand out.
// `dug` is 1 in a crater and fades out past its rim. `bare` ground under a roof has no turf.
fn ground_color(p: vec2<f32>, d: f32, b: vec4<f32>, px: f32, dug: f32, bare: bool) -> vec3<f32> {
    let top = by_biome(b, vec3<f32>(0.046, 0.030, 0.019), vec3<f32>(0.046, 0.041, 0.042), vec3<f32>(0.104, 0.070, 0.040), vec3<f32>(0.027, 0.025, 0.018));
    let sub = by_biome(b, vec3<f32>(0.092, 0.060, 0.036), vec3<f32>(0.076, 0.066, 0.062), vec3<f32>(0.146, 0.102, 0.060), vec3<f32>(0.062, 0.055, 0.041));
    let clay = by_biome(b, vec3<f32>(0.128, 0.070, 0.034), vec3<f32>(0.080, 0.076, 0.084), vec3<f32>(0.176, 0.106, 0.052), vec3<f32>(0.066, 0.064, 0.050));
    let bed = by_biome(b, vec3<f32>(0.074, 0.060, 0.050), vec3<f32>(0.066, 0.066, 0.072), vec3<f32>(0.125, 0.092, 0.062), vec3<f32>(0.050, 0.050, 0.046));

    let clods = noise(p * 0.11) - 0.5;
    let grain = (noise(p * 0.8) - 0.5) * shows(1.6, px);
    let roll = noise(vec2<f32>(p.x * 0.012, 1.7)) - 0.5;
    let top_edge = 27.0 + 26.0 * roll + 7.0 * (noise(vec2<f32>(p.x * 0.06, 4.2)) - 0.5) + 3.0 * clods;
    let sub_edge = 104.0 + 60.0 * (noise(vec2<f32>(p.x * 0.007, 8.3)) - 0.5) + 10.0 * (noise(vec2<f32>(p.x * 0.05, 6.1)) - 0.5);

    // Beds of rock: tilted, wavy, each with its own shade and a dark joint on top.
    let s = p.y + 46.0 * noise(vec2<f32>(p.x * 0.004, 2.0)) + 5.0 * noise(vec2<f32>(p.x * 0.04, p.y * 0.01)) + p.x * 0.035;
    let under = fract(-s / 31.0) * 31.0;
    let shade = hash12(vec2<f32>(floor(-s / 31.0), 3.0));
    var rock = bed * (0.55 + 0.75 * shade) * (1.0 + 0.10 * (noise(p * vec2<f32>(0.02, 0.4)) - 0.5));
    rock *= mix(0.5, 1.0, smoothstep(0.4, 1.4 + px, under)) * (1.0 + 0.22 * (1.0 - smoothstep(1.4, 4.5, under)));

    // Under each edge lies a soft shadow of the layer above.
    let in_top = 1.0 - smoothstep(top_edge - px * 0.5, top_edge + px * 0.5 + 0.4, d);
    let in_rock = smoothstep(sub_edge - px * 0.5, sub_edge + px * 0.5 + 0.4, d);
    // A band of clay cuts across the subsoil, with a seam of gravel on top.
    let seam = top_edge + (sub_edge - top_edge) * (0.52 + 0.7 * (noise(vec2<f32>(p.x * 0.009, 21.0)) - 0.5)) + 5.0 * (noise(vec2<f32>(p.x * 0.07, 15.0)) - 0.5);
    let in_clay = smoothstep(seam - px * 0.5, seam + px * 0.5 + 0.4, d);
    let veins = 1.0 + 0.16 * (noise(vec2<f32>(p.x * 0.012, d * 0.22)) - 0.5);
    let loam = mix(sub, clay * veins * mix(0.72, 1.0, smoothstep(0.0, 9.0, d - seam)), in_clay);
    var col = loam * (1.0 + 0.20 * clods) * mix(0.62, 1.0, smoothstep(0.0, 13.0, d - top_edge));
    let big = voronoi(p / 34.0);
    // Stones lie in loose groups, with calm earth between them.
    let crowd = 0.6 * smoothstep(0.35, 0.75, noise(p * vec2<f32>(0.006, 0.014) + 3.0));
    let r = 0.09 + 0.18 * pow(fract(big.y * 7.13), 1.7);
    let big_stone = stone(big, r, px / 34.0);
    if big.y < crowd {
        // The hollow round a stone, then the stone.
        col *= mix(0.7, 1.0, smoothstep(r, r + 0.10, big.x + 0.05 * big.w));
        col = mix(col, bed * (1.05 + 0.5 * fract(big.y * 13.7)) * big_stone.x, big_stone.y);
    }
    col = mix(col, rock * mix(0.6, 1.0, smoothstep(0.0, 12.0, d - sub_edge)), in_rock);
    col = mix(col, top * (1.0 + 0.24 * clods), in_top);

    // Pebbles in the topsoil and the subsoil.
    let v = voronoi(p / 11.0);
    if v.y < 0.13 + 0.6 * (1.0 - smoothstep(3.0, 7.5, abs(d - seam + 3.0))) {
        let peb = stone(v, 0.11 + 0.10 * fract(v.y * 31.0), px / 11.0);
        col = mix(col, bed * 1.15 * peb.x, peb.y * (1.0 - in_rock) * shows(3.0, px));
    }
    // Roots hang from the turf.
    let strand = floor(p.x / 17.0);
    let wander = (noise(vec2<f32>(d * 0.10, strand * 3.7)) - 0.5) * 9.0;
    let long = 34.0 * hash12(vec2<f32>(strand, 11.0));
    let off = abs(p.x - (strand + 0.5) * 17.0 - wander);
    let hair = (1.0 - smoothstep(0.35, 0.55 + px, off)) * (1.0 - smoothstep(long * 0.6, long + 0.1, d)) * step(0.45, hash12(vec2<f32>(strand, 12.0)));
    col = mix(col, sub * 0.8 + 0.02, 0.6 * hair * (1.0 - b.z) * (1.0 - in_rock));

    col *= 1.0 + 0.22 * grain;

    // Deeper is darker and cooler.
    let deep = smoothstep(40.0, 380.0, d);
    col = mix(col, col.bbb * vec3<f32>(0.7, 0.85, 1.15), deep * 0.55) * mix(1.0, 0.42, deep);

    // A crater: burnt black on the skin, torn fresh earth under it.
    var crater = col;
    if dug > 0.0 {
        let burn = 11.0 + 9.0 * (noise(vec2<f32>(p.x * 0.05, 3.0)) - 0.5) + 4.0 * (noise(p * 0.3) - 0.5);
        let torn = 2.0 * burn + 5.0 * (noise(vec2<f32>(p.x * 0.09, 9.0)) - 0.5);
        crater = mix(loam * (1.25 + 0.6 * clods), col * mix(0.72, 1.0, smoothstep(0.0, 9.0, d - torn)), smoothstep(torn - 3.0, torn + 3.0, d));
        crater = mix(vec3<f32>(0.011, 0.010, 0.010) * (1.0 + grain), crater, smoothstep(burn - 2.0, burn + 1.5, d));
    }
    if bare {
        return col;
    }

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

    // The rim of the crater is ragged.
    col = mix(col, crater, smoothstep(0.35, 0.65, dug + 0.5 * (noise(p * 0.16) - 0.5)) * step(0.001, dug));

    // Rim light where the surface meets the sky.
    // Freshly dug earth is wet and catches more of it.
    let fresh = saturate(dug * 2.0);
    col += rim_light() * (0.06 + 0.13 * fresh) * (1.0 - smoothstep(0.0, 2.5 + 2.5 * fresh * noise(p * 0.2), d));

    // Rain soaks the top soil: darker mud with a glossy skin and wet stones that catch the sky.
    let w = wetness(b) * (1.0 - smoothstep(10.0, 90.0, d));
    col *= 1.0 - 0.4 * w;
    let gloss = pow(noise(p * vec2<f32>(0.08, 0.5) + vec2<f32>(0.0, wet[1].x * 0.05)), 4.0);
    col += SHEEN * w * (0.08 * (1.0 - smoothstep(0.0, 3.0, d)) + 0.06 * gloss);
    col += SHEEN * w * 0.05 * big_stone.y * step(big.y, crowd) * step(0.0, big.w) * (1.0 - in_top);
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

// Snow on a top edge under the open sky, down to a ragged line.
fn snow_cap(col: vec3<f32>, p: vec2<f32>, d: f32, winter: f32, px: f32) -> vec3<f32> {
    let depth = winter * (4.5 + 3.0 * noise(vec2<f32>(p.x * 0.09, 5.0)) + 2.5 * smoothstep(0.6, 0.9, noise(vec2<f32>(p.x * 0.22, 9.0))));
    let snow = SNOW * (0.85 + 0.25 * (1.0 - d / max(depth, 0.001)));
    return mix(col * mix(0.6, 1.0, smoothstep(0.0, 3.0, d - depth)), snow, 1.0 - smoothstep(depth - 0.5 * px, depth + 0.5 * px, d));
}

// Poured concrete: pale and plain, with the joints and tie holes of its formwork and dark streaks from the rain.
fn concrete_color(p: vec2<f32>, d: f32, px: f32) -> vec3<f32> {
    let panel = vec2<f32>(floor(p.x / 64.0), floor(p.y / 40.0));
    let q = p - panel * vec2<f32>(64.0, 40.0);
    var col = vec3<f32>(0.112, 0.109, 0.101) * (0.92 + 0.12 * hash12(panel + 0.5));
    // Board marks run along it, wide stains lie over it.
    col *= 1.0 + 0.12 * (noise(p * vec2<f32>(0.015, 0.32)) - 0.5) + 0.36 * (noise(p * vec2<f32>(0.03, 0.022)) - 0.5);
    let joint = min(min(q.x, 64.0 - q.x), min(q.y, 40.0 - q.y));
    col *= mix(0.62, 1.0, smoothstep(0.3, 0.9 + px, joint));
    let tie = length(vec2<f32>(min(q.x, 64.0 - q.x) - 9.0, min(q.y, 40.0 - q.y) - 9.0));
    col *= mix(0.62, 1.0, smoothstep(0.9, 1.4 + px, tie));
    // Rain streaks from the top.
    let streak = smoothstep(0.52, 0.8, noise(vec2<f32>(p.x * 0.19, 2.0))) * (1.0 - smoothstep(0.0, 26.0 + 40.0 * noise(vec2<f32>(p.x * 0.05, 7.0)), d));
    col *= 1.0 - 0.38 * streak;
    // Chips from old fights, each with a lit lower lip.
    let chip = voronoi(p / 27.0);
    let size = 0.05 + 0.09 * fract(chip.y * 17.0);
    if chip.y < 0.2 && chip.x < size {
        col *= mix(0.5, 1.45, smoothstep(0.0, -0.8, chip.w / size));
    }
    return col;
}

// Courses of brick with pale mortar. `level` 1 to 3 knocks more and more faces off, 4 is a stub with a raw top.
fn brick_color(p: vec2<f32>, d: f32, level: f32, px: f32) -> vec3<f32> {
    let size = vec2<f32>(12.5, 6.25);
    let row = floor(p.y / size.y);
    let x = p.x + size.x * 0.5 * (row - 2.0 * floor(row * 0.5));
    let id = vec2<f32>(floor(x / size.x), row);
    let q = vec2<f32>(x, p.y) - id * size;
    let edge = min(min(q.x, size.x - q.x), min(q.y, size.y - q.y));
    let tone = hash12(id + 0.5);
    // Close to a pixel wide the joints melt into the wall.
    let fine = shows(2.2, px);
    var face = mix(vec3<f32>(0.100, 0.037, 0.024), vec3<f32>(0.158, 0.070, 0.042), tone) * mix(1.0, 0.62, step(0.86, fract(tone * 13.0)));
    face *= 1.0 + 0.22 * (q.y / size.y - 0.5) * fine;
    var mortar = vec3<f32>(0.108, 0.095, 0.080);
    // Smoke and damp over the years.
    let stain = 0.78 + 0.44 * noise(p * vec2<f32>(0.035, 0.02));
    // Fresh breaks are bright: the burnt skin of the brick is gone.
    let raw = vec3<f32>(0.24, 0.104, 0.055) * (0.75 + 0.5 * tone);
    if level > 0.5 {
        let lost = hash12(id + 41.0);
        if lost < 0.15 * min(level, 3.0) {
            face = mix(raw, vec3<f32>(0.022, 0.014, 0.012), smoothstep(1.2, 3.0, q.y));
        } else if lost < 0.24 * min(level, 3.0) {
            face = mix(face, raw, 0.75);
        }
        mortar *= 1.0 - 0.18 * level;
    }
    if level > 3.5 {
        face = mix(raw, face, smoothstep(5.0, 11.0, d + 4.0 * (tone - 0.5)));
    }
    let joint = smoothstep(0.35, 0.75 + px * 0.5, edge);
    return mix(mortar, face, mix(0.86, joint, fine)) * stain;
}

// A riveted steel girder: deck plate, web, bottom flange. Blue-grey, with rust only where water sits.
fn steel_color(p: vec2<f32>, d: f32, level: f32, px: f32) -> vec3<f32> {
    let paint = vec3<f32>(0.062, 0.074, 0.088);
    var col = paint * (0.92 + 0.16 * noise(p * vec2<f32>(0.03, 0.5)));
    let rust = vec3<f32>(0.115, 0.050, 0.022);
    if level < 3.5 {
        // Must match SLAB in map.rs.
        let foot = 16.0 - d;
        col *= mix(0.45, 1.0, smoothstep(3.4, 6.5, d));
        col = mix(col, paint * 1.7, 1.0 - smoothstep(3.0, 3.4 + px * 0.5, d));
        col = mix(col, paint * 1.35, 1.0 - smoothstep(2.4, 2.8 + px * 0.5, foot));
        let rivet = length(vec2<f32>(fract(p.x / 9.0) * 9.0 - 4.5, d - 8.3));
        col = mix(col, paint * 2.1, (1.0 - smoothstep(0.8, 1.1 + px * 0.5, rivet)) * shows(2.4, px));
        col = mix(col, rust, 0.7 * smoothstep(0.62, 0.8, noise(vec2<f32>(p.x * 0.09, 3.0))) * smoothstep(3.0, 5.0, d));
    }
    if level > 0.5 {
        // Burnt paint, and bright scars where the steel is bare.
        let scar = noise(p * vec2<f32>(0.16, 0.22) + 7.0);
        col = mix(col, vec3<f32>(0.017, 0.015, 0.015), (0.2 + 0.18 * level) * smoothstep(0.35, 0.6, scar));
        let hit = voronoi(p * 0.11 + 3.1);
        if hit.y < 0.14 * level && hit.x < 0.2 {
            col = mix(vec3<f32>(0.010), vec3<f32>(0.13, 0.135, 0.145), smoothstep(0.10, 0.16, hit.x));
        }
    }
    if level > 3.5 {
        col = mix(vec3<f32>(0.26, 0.20, 0.16), col, smoothstep(0.8, 2.2, d));
    }
    return col;
}

// `e` is the distance to the nearest outer edge, `kind` 0 concrete, 2 brick, 3 steel.
fn platform_color(p: vec2<f32>, d: f32, e: f32, kind: f32, level: f32, open: bool, px: f32) -> vec3<f32> {
    var col: vec3<f32>;
    if kind > 2.5 {
        col = steel_color(p, d, level, px);
    } else if kind > 1.5 {
        col = brick_color(p, d, level, px);
        // A stone coping on whole walls, sills and roofs.
        if level < 3.5 {
            let cap = vec3<f32>(0.150, 0.142, 0.126) * (0.85 + 0.25 * hash12(vec2<f32>(floor(p.x / 21.0), 2.0)));
            let gap = abs(fract(p.x / 21.0) - 0.5) * 21.0;
            col *= mix(0.55, 1.0, smoothstep(4.2, 7.0, d));
            col = mix(cap * mix(1.0, 0.55, smoothstep(10.1 - px * 0.5, 10.5, gap)), col, smoothstep(4.0, 4.3 + px * 0.5, d));
        }
    } else {
        col = concrete_color(p, d, px);
        // Grime gathers lower down.
        col *= mix(1.0, 0.6, smoothstep(10.0, 130.0, d));
    }
    // A dark line along the sides and the underside sets the wall off from what is behind it.
    let top_nearest = 1.0 - smoothstep(0.0, 1.5, d - e);
    col *= mix(mix(0.45, 1.0, smoothstep(0.4, 2.4, e)), 1.0, top_nearest);
    col += rim_light() * 0.11 * (1.0 - smoothstep(0.0, 1.5, d));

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
    // Frost greys the walls in winter, dust browns them on the steppe.
    col = by_biome(b, col, col * vec3<f32>(0.95, 1.0, 1.15), col * vec3<f32>(1.15, 1.05, 0.88), col);
    if open && b.y > 0.02 && level < 3.5 {
        col = snow_cap(col, p, d, b.y, px);
    }
    return col;
}

// A chunk of a fallen wall. It lies at any angle, so it shows no courses.
fn rubble_color(p: vec2<f32>, kind: f32) -> vec3<f32> {
    let tone = 0.6 + 0.7 * noise(p * 0.13);
    if kind > 2.5 {
        return vec3<f32>(0.050, 0.050, 0.054) * tone;
    }
    return select(vec3<f32>(0.115, 0.110, 0.102), vec3<f32>(0.165, 0.066, 0.038), kind > 1.5) * tone;
}

// Broken bricks, mortar and plaster in a heap: a brick-shaped lump in one cell of a voronoi, lit on top.
// Returns the shade in x and the cover in y.
fn lump(v: vec4<f32>, r: f32, px: f32) -> vec2<f32> {
    let a = (fract(v.y * 91.7) - 0.5) * 2.2;
    let q = vec2<f32>(v.z * cos(a) + v.w * sin(a), v.w * cos(a) - v.z * sin(a));
    let e = max(abs(q.x), abs(q.y) * 1.7);
    return vec2<f32>(mix(0.55, 1.3, smoothstep(-0.5, 0.6, v.w / r + 0.2 * v.z / r)), 1.0 - smoothstep(r - px, r + px, e));
}

fn lump_tone(h: f32) -> vec3<f32> {
    let k = fract(h * 23.7);
    if k < 0.5 {
        return vec3<f32>(0.150, 0.062, 0.037) * (0.7 + 0.6 * fract(h * 57.0));
    }
    return select(vec3<f32>(0.150, 0.138, 0.112), vec3<f32>(0.098, 0.093, 0.086), k < 0.8) * (0.75 + 0.5 * fract(h * 41.0));
}

fn heap_color(p: vec2<f32>, d: f32, px: f32) -> vec3<f32> {
    var col = vec3<f32>(0.060, 0.043, 0.033) * (0.6 + 0.7 * noise(p * 0.35));
    let small = voronoi(p / 7.0 + 11.0);
    let s = lump(small, 0.36, px / 7.0);
    col = mix(col, lump_tone(small.y) * 0.8 * s.x, s.y * shows(3.5, px));
    let middle = voronoi(p / 15.0 + 3.0);
    let m = lump(middle, 0.38, px / 15.0);
    if middle.y < 0.7 {
        col *= mix(0.55, 1.0, smoothstep(0.30, 0.55, middle.x));
        col = mix(col, lump_tone(middle.y) * m.x, m.y);
    }
    let big = voronoi(p / 34.0);
    let b = lump(big, 0.36, px / 34.0);
    if big.y < 0.34 {
        col *= mix(0.5, 1.0, smoothstep(0.30, 0.52, big.x));
        // A lump of wall that held together still shows its courses.
        col = mix(col, brick_color(p.yx * vec2<f32>(1.0, 0.9), 100.0, 2.0, px) * b.x, b.y);
    }
    // Plaster dust settled on top, and little light reaches the bottom.
    col = mix(col, vec3<f32>(0.128, 0.112, 0.092) * (0.8 + 0.4 * noise(p * 0.4)), 0.45 * (1.0 - smoothstep(0.0, 9.0, d + 8.0 * (noise(p * 0.12) - 0.5))));
    col *= mix(1.0, 0.45, smoothstep(8.0, 75.0, d));
    col += rim_light() * 0.07 * (1.0 - smoothstep(0.0, 2.0, d));
    let b2 = biomes(p.x);
    if b2.y > 0.02 {
        col = snow_cap(col, p, d + 2.0, b2.y * 0.6, px);
    }
    return col * (1.0 - 0.25 * dot(b2, wet[0]));
}

// Must match BUNKER_W in map.rs.
const BUNKER_W: f32 = 230.0;

// The back wall of a bunker, `d` over its floor: bare concrete round a long firing slit.
fn bunker_color(p: vec2<f32>, d: f32, lx: f32, px: f32) -> vec3<f32> {
    let slit = max(abs(lx - BUNKER_W * 0.5) - 78.0, abs(d - 70.0) - 7.0);
    if slit < 0.0 {
        discard;
    }
    var col = concrete_color(p, 200.0, px) * 0.55;
    // The slit widens inwards: a dark lintel, a lit sill.
    let splay = 1.0 - smoothstep(5.0 - px * 0.5, 5.0 + px * 0.5, slit);
    col = mix(col, vec3<f32>(0.075, 0.073, 0.068) * select(0.45, 1.5, d < 70.0), splay);
    col *= mix(0.6, 1.0, smoothstep(0.0, 40.0, d)) * mix(1.0, 0.5, smoothstep(74.0, 104.0, d));
    col *= mix(0.55, 1.0, smoothstep(0.0, 26.0, min(lx, BUNKER_W - lx)));
    return col;
}

// Must match the storey height of houses in map.rs.
const STOREY: f32 = 210.0;
const WINDOW_EVERY: f32 = 150.0;
const WINDOW: vec4<f32> = vec4<f32>(50.0, 85.0, 100.0, 165.0);

// `d` is the height over the ground floor, `lx` the distance from the left wall.
fn interior_color(p: vec2<f32>, d: f32, lx: f32, px: f32) -> vec3<f32> {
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
    // A darker painted band at the bottom of each room, under a rail.
    let low = sd < 55.0;
    let stain = fbm(p * select(0.02, 0.05, low));
    var plaster = select(paper * (0.7 + 0.5 * stain), vec3<f32>(0.040, 0.044, 0.040) * (0.8 + 0.3 * stain), low);
    if abs(sd - 56.0) < 1.5 {
        plaster = vec3<f32>(0.10, 0.075, 0.05);
    }
    // Where frames hung for years, the paper is still bright.
    let cell = floor((lx + 75.0) / WINDOW_EVERY);
    let hung = hash12(vec2<f32>(cell, floor(d / STOREY)));
    let from_mid = lx + 75.0 - (cell + 0.5) * WINDOW_EVERY;
    if hung > 0.5 && abs(from_mid) < 16.0 + 10.0 * hung && abs(sd - 120.0) < 12.0 + 8.0 * hung {
        plaster *= 1.35;
    }

    let peel_n = fbm(p * 0.012 + 3.1);
    let peel = smoothstep(0.58, 0.6, peel_n);
    var col = plaster;
    if peel > 0.0 {
        col = mix(plaster, brick_color(p, 100.0, 0.0, px) * 0.55, peel);
    }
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

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    var p = in.world_position.xy;
@if(VERTEX_COLORS)
    p = in.color.xy;
    let d = in.uv.x;
    // World units in a pixel.
    let px = length(vec2<f32>(dpdx(p.x), dpdy(p.x)));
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
    } else if in.uv.y < -1999.0 {
        rgb = bunker_color(p, d, -2000.0 - in.uv.y, px);
    } else if in.uv.y < -1.5 {
        rgb = interior_color(p, d, -2.0 - in.uv.y, px);
    } else if in.uv.y < 0.0 {
        let b = biomes(p.x);
        if d < 0.0 {
            rgb = grass(p, d, b);
        } else {
            rgb = ground_color(p, d, b, px, saturate((-1.0 - in.uv.y) * 4.0), in.uv.y < -1.3);
        }
    } else {
        // What it is made of, how battered it is and whether the sky is over it: see terrain.rs.
        let kind = floor(in.uv.y / 10000.0);
        let rest = in.uv.y - kind * 10000.0;
        let level = floor(rest / 1000.0);
        let open = rest - level * 1000.0 >= 500.0;
        let e = rest - level * 1000.0 - select(0.0, 500.0, open);
        if kind == 4.0 {
            rgb = heap_color(p, d, px);
        } else if kind == 1.0 {
            rgb = wood_color(p, d, e);
        } else if level > 4.5 {
            rgb = rubble_color(p, kind);
        } else {
            rgb = platform_color(p, d, e, kind, level, open, px);
        }
    }
@if(VERTEX_COLORS)
    rgb *= in.color.z;
    // Brighter means higher: its slope on screen stands in for the bumps.
    let height = dot(rgb, vec3<f32>(0.4, 0.4, 0.2));
    let slope = -vec2<f32>(dpdx(height), -dpdy(height)) / (height + 0.012);
    rgb = max(rgb * (1.0 + relief(in.world_position.xy, clamp(slope * 2.5, vec2<f32>(-1.0), vec2<f32>(1.0)))), vec3<f32>(0.0));
    var color = vec4<f32>(rgb, 1.0);

@if(TONEMAP_IN_SHADER)
    color = tonemapping::tone_mapping(color, view.color_grading);
@if(SRGB_OUTPUT)
    color = vec4(linear_to_srgb(color.rgb), color.a);
@if(OKLAB_OUTPUT)
    color = vec4(linear_rgb_to_oklab(color.rgb), color.a);
    return color;
}
