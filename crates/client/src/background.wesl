import bevy_sprite_render::mesh2d::{vertex_output::VertexOutput, view_bindings::{view, globals}};

struct Backdrop {
    color: vec4<f32>,
    // kind (0 sky, 1 layer, 2 fire, 3 battle, 4 windows), parallax, haze, seed or ground y
    params: vec4<f32>,
    // how much it is day, night (0..DARKEST) and dawn
    day: vec4<f32>,
    // the last heavy shell far off: where across the sky, when, how strong
    shell: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> material: Backdrop;
// The map's biomes, see Biomes in weather.rs: the share of each biome (autumn, winter, steppe, marsh) in the end,
// middle and centre bands, the band edges, then what falls and the fog in each biome now.
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var<uniform> biome: array<vec4<f32>, 6>;

// Must match CAM_REF_Y in background.rs.
const CAM_REF_Y: f32 = 200.0;
const SKY_PARALLAX: f32 = 0.03;
const SUN_Y: f32 = 455.0;
// How much higher the sun stands at noon. Must match post.rs.
const DAY_SUN_RISE: f32 = 260.0;
// Must match DARKEST in weather.rs.
const DARKEST: f32 = 0.62;

fn nightness() -> f32 {
    return clamp(material.day.y / DARKEST, 0.0, 1.0);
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

// Share of each biome at world x. Must match kickback_sim::biome.
fn biomes(x: f32) -> vec4<f32> {
    let e = biome[3];
    let d = min(x, e.w - x);
    let middle = smoothstep(e.x - e.z * 0.5, e.x + e.z * 0.5, d);
    let centre = smoothstep(e.y - e.z * 0.5, e.y + e.z * 0.5, d);
    return mix(mix(biome[0], biome[1], middle), biome[2], centre);
}

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3(0.2126, 0.7152, 0.0722));
}

// The dusk light of each biome: cold and pale over snow, dusty ochre over the steppe, grey green over the marsh.
fn biome_light(c: vec3<f32>, b: vec4<f32>) -> vec3<f32> {
    let l = luma(c);
    let winter = mix(c, l * vec3(0.8, 0.92, 1.3), 0.6) * 1.15;
    let steppe = c * vec3(1.15, 1.0, 0.68) + vec3(0.045, 0.028, 0.008);
    let marsh = mix(c, l * vec3(0.9, 1.05, 0.88), 0.45) * 0.95;
    return c + b.y * (winter - c) + b.z * (steppe - c) + b.w * (marsh - c);
}

// Where a point at backdrop height `y` with parallax `p` is, relative to the camera.
fn local_y(rel_y: f32, cam_y: f32, p: f32) -> f32 {
    return rel_y + CAM_REF_Y + p * (cam_y - CAM_REF_Y);
}

fn sun_rel(cam_y: f32) -> vec2<f32> {
    let half_width = 1.0 / view.clip_from_view[0][0];
    return vec2(0.3 * half_width, SUN_Y + DAY_SUN_RISE * (material.day.x + 0.55 * nightness()) - CAM_REF_Y - SKY_PARALLAX * (cam_y - CAM_REF_Y));
}

// Sky gradient plus the sun's glow, without clouds. Layers mix toward this for haze.
fn sky_haze(rel: vec2<f32>, cam_y: f32) -> vec3<f32> {
    let y = local_y(rel.y, cam_y, SKY_PARALLAX);
    let t = clamp((y - 190.0) / 560.0, 0.0, 1.0);
    var c = mix(vec3(0.5, 0.16, 0.05), vec3(0.28, 0.09, 0.04), smoothstep(0.0, 0.16, t));
    c = mix(c, vec3(0.085, 0.06, 0.06), smoothstep(0.1, 0.42, t));
    c = mix(c, vec3(0.022, 0.045, 0.058), smoothstep(0.35, 0.75, t));
    c = mix(c, vec3(0.006, 0.016, 0.03), smoothstep(0.7, 1.0, t));
    c = mix(c, vec3(0.002, 0.007, 0.016), smoothstep(750.0, 1500.0, y));
    c = mix(c, vec3(0.1, 0.04, 0.022), smoothstep(200.0, 40.0, y));
    let d = (rel - sun_rel(cam_y)) * vec2(1.0, 1.7);
    let r = length(d);
    c += vec3(1.0, 0.5, 0.18) * 0.42 * exp(-r / 70.0);
    c += vec3(0.9, 0.36, 0.1) * 0.22 * exp(-r / 260.0);
    c += vec3(0.6, 0.2, 0.06) * 0.12 * exp(-abs(d.y) / 90.0) * exp(-abs(d.x) / 1400.0);
    if material.day.x > 0.0 {
        // Noon: pale blue haze on the horizon, deep blue overhead, a small white glow round the sun.
        var noon = mix(vec3(0.7, 0.84, 1.0), vec3(0.32, 0.58, 1.0), smoothstep(0.0, 0.45, t));
        noon = mix(noon, vec3(0.14, 0.34, 0.85), smoothstep(0.4, 1.0, t));
        noon = mix(noon, vec3(0.08, 0.22, 0.65), smoothstep(750.0, 1500.0, y));
        noon = mix(noon, vec3(0.44, 0.52, 0.58), smoothstep(200.0, 40.0, y));
        noon += vec3(1.0, 0.96, 0.86) * (0.6 * exp(-r / 60.0) + 0.2 * exp(-r / 320.0));
        c = mix(c, noon, material.day.x);
    }
    if material.day.z > 0.0 {
        // Dawn: a rose horizon under lilac and slate blue, with a pale gold sun.
        var dawn = mix(vec3(0.62, 0.27, 0.2), vec3(0.42, 0.2, 0.24), smoothstep(0.0, 0.2, t));
        dawn = mix(dawn, vec3(0.17, 0.14, 0.27), smoothstep(0.15, 0.5, t));
        dawn = mix(dawn, vec3(0.055, 0.09, 0.2), smoothstep(0.45, 0.85, t));
        dawn = mix(dawn, vec3(0.02, 0.045, 0.12), smoothstep(750.0, 1500.0, y));
        dawn = mix(dawn, vec3(0.2, 0.12, 0.13), smoothstep(200.0, 40.0, y));
        dawn += vec3(1.0, 0.62, 0.34) * 0.45 * exp(-r / 85.0) + vec3(0.9, 0.42, 0.32) * 0.2 * exp(-r / 340.0);
        c = mix(c, dawn, material.day.z);
    }
    let night = nightness();
    if night > 0.0 {
        // Midnight: moonlit blue, with the glow of the burning town low on the horizon.
        var dark = mix(vec3(0.05, 0.062, 0.085), vec3(0.028, 0.05, 0.088), smoothstep(0.0, 0.25, t));
        dark = mix(dark, vec3(0.013, 0.027, 0.06), smoothstep(0.2, 0.7, t));
        dark = mix(dark, vec3(0.004, 0.01, 0.028), smoothstep(700.0, 1500.0, y));
        dark = mix(dark, vec3(0.018, 0.022, 0.032), smoothstep(200.0, 40.0, y));
        dark += vec3(0.5, 0.17, 0.05) * 0.3 * exp(-max(y - 215.0, 0.0) / 60.0) * (0.55 + 0.45 * sin(rel.x * 0.0021 + 1.0));
        dark += vec3(0.42, 0.56, 0.85) * (0.13 * exp(-r / 60.0) + 0.075 * exp(-r / 380.0));
        c = mix(c, dark, night);
    }
    return c;
}

// The light of the last heavy shell, see FarShell in weather.rs: a bright pop, then a weaker one from what it hit.
fn shell_light() -> f32 {
    let age = globals.time - material.shell.y;
    if age < 0.0 || age > 1.5 {
        return 0.0;
    }
    return material.shell.z * (exp(-age * 4.5) + 0.55 * exp(-max(age - 0.09, 0.0) * 9.0) * step(0.09, age));
}

// Beams that search the sky from behind the hills. Returns their light at this point of the sky.
fn searchlights(p: vec2<f32>) -> f32 {
    var sum = 0.0;
    for (var k = 0; k < 3; k++) {
        let kf = f32(k);
        let foot = vec2(-1050.0 + 980.0 * kf + 140.0 * sin(kf * 5.0), 235.0);
        let angle = 1.57 + 0.5 * sin(globals.time * (0.09 + 0.03 * kf) + kf * 2.4) + 0.16 * sin(globals.time * 0.31 + kf);
        let d = p - foot;
        let along = dot(d, vec2(cos(angle), sin(angle)));
        if along < 0.0 {
            continue;
        }
        let across = abs(dot(d, vec2(-sin(angle), cos(angle))));
        let width = 5.0 + along * 0.035;
        // It rises out of the haze, so it has no cut edge at the ridge.
        sum += (1.0 - smoothstep(0.0, width, across)) * exp(-along / 700.0) * smoothstep(40.0, 420.0, along) * 1.5;
    }
    return sum;
}

// The stars: one per grid cell at most, a few bright ones that twinkle.
fn stars(p: vec2<f32>) -> f32 {
    let q = p / 17.0;
    let cell = floor(q);
    let h = hash(cell + 11.7);
    if h < 0.86 {
        return 0.0;
    }
    let off = vec2(hash(cell + 1.9), hash(cell + 5.3)) * 0.7 + 0.15;
    let big = smoothstep(0.985, 1.0, h);
    let twinkle = 0.75 + 0.25 * sin(globals.time * (1.5 + 3.0 * h) + h * 90.0);
    return smoothstep(0.055 + 0.07 * big, 0.0, length(fract(q) - off)) * (0.25 + 0.75 * big) * twinkle;
}

fn sky(rel: vec2<f32>, cam: vec2<f32>) -> vec3<f32> {
    let t = globals.time;
    let y = local_y(rel.y, cam.y, SKY_PARALLAX);
    let x = rel.x + 0.05 * cam.x;
    var c = sky_haze(rel, cam.y);

    let sun = rel - sun_rel(cam.y);
    let disc = smoothstep(28.0, 22.0, length(sun));
    let night = nightness();
    if night > 0.0 {
        c += vec3(0.7, 0.8, 1.0) * stars(vec2(x, y)) * smoothstep(330.0, 620.0, y) * night;
        // The moon has grey seas and a shaded limb.
        let m = sun / 28.0;
        let seas = 0.62 + 0.38 * smoothstep(0.3, 0.62, fbm(m * 1.7 + 3.0, 3));
        let limb = sqrt(max(1.0 - dot(m, m), 0.0));
        c = mix(c, vec3(0.8, 0.88, 1.0) * seas * (0.45 + 0.75 * limb), smoothstep(28.5, 27.0, length(sun)) * night);
    }
    let sun_color = mix(mix(vec3(1.0, 0.62, 0.3) * 0.85, vec3(1.0, 0.97, 0.9) * 3.0, material.day.x), vec3(1.25, 0.85, 0.6), material.day.z);
    c = mix(c, sun_color, disc * 0.85 * (1.0 - night));

    // Smoke streaks low across the sun.
    // Noise is the costly part; skip it where the result cannot show.
    if abs(y - 330.0) < 320.0 {
        let streak = fbm(vec2(x / 1500.0 + t * 0.006, y / 26.0), 2);
        let streak_a = smoothstep(0.5, 0.78, streak) * exp(-abs(y - 330.0) / 70.0);
        c = mix(c, c * 0.55 + vec3(0.03, 0.012, 0.008), streak_a * 0.7);
    }

    // A battle far off: now and then a shell flash low behind the hills lights the clouds from below.
    var flash = 0.0;
    let slot = floor(t / 1.7);
    for (var k = 0; k < 2; k++) {
        let s = slot - f32(k);
        if hash(vec2(s, 4.1)) > 0.45 {
            let age = t - (s + 0.6 * hash(vec2(s, 9.7))) * 1.7;
            // A bright pop, then a second weaker one: the shell, then what it hit.
            let env = select(0.0, exp(-age * 6.0) + 0.5 * exp(-max(age - 0.14, 0.0) * 7.0) * step(0.14, age), age >= 0.0);
            let at = vec2((hash(vec2(s, 2.3)) - 0.5) * 3600.0, 290.0);
            let d = vec2(x, y) - at;
            flash += env * exp(-length(d * vec2(0.45, 1.0)) / 230.0) * (0.5 + 0.5 * hash(vec2(s, 6.6)));
        }
    }
    // A heavy shell: its light flickers up behind the hills. The boom follows.
    flash += shell_light() * 1.9 * exp(-length((vec2(x, y) - vec2(material.shell.x, 280.0)) * vec2(0.5, 1.0)) / 360.0);
    // The war searches the sky for planes when it is dark.
    var beams = max(night, 0.45 * (1.0 - material.day.x) * (1.0 - material.day.z));
    if beams > 0.02 && y > 260.0 {
        beams *= searchlights(vec2(x, y));
    } else {
        beams = 0.0;
    }
    c += vec3(0.42, 0.52, 0.66) * beams * 0.17;
    c += vec3(1.0, 0.55, 0.25) * flash * 0.3;
    // Each of those shells leaves a dark column of smoke that climbs and leans with the wind, then thins out.
    for (var k = 0; k < 6; k++) {
        let s = slot - f32(k);
        let age = t - (s + 0.6 * hash(vec2(s, 9.7))) * 1.7;
        let up = y - 290.0;
        if hash(vec2(s, 4.1)) > 0.45 && age > 0.0 && up > 0.0 {
            let rise = 40.0 + age * 26.0;
            let cx = (hash(vec2(s, 2.3)) - 0.5) * 3600.0 + up * 0.4 + sin(up * 0.03 + s) * 6.0;
            let w = 10.0 + up * 0.3;
            let body = (1.0 - smoothstep(w * 0.5, w, abs(x - cx))) * (1.0 - smoothstep(rise * 0.6, rise, up)) * exp(-age / 8.0);
            if body > 0.0 {
                let puff = 0.55 + 0.45 * fbm(vec2(x / 38.0, (y - t * 14.0) / 38.0), 2);
                c = mix(c, mix(vec3(0.08, 0.065, 0.06), vec3(0.24, 0.23, 0.22), material.day.x), body * puff * 0.5);
            }
        }
    }

    // Cloud and smoke bands, lit from below near the sun.
    let band = smoothstep(260.0, 420.0, y) * (1.0 - smoothstep(820.0, 1150.0, y));
    let lit = clamp(exp(-length(sun) / 520.0) * 1.2 + (1.0 - smoothstep(300.0, 650.0, y)) * 0.35 + flash * 1.6, 0.0, 1.0);
    if band > 0.0 {
        let cp = vec2(x / 850.0 + t * 0.004, y / 120.0);
        let warp = noise(cp * vec2(0.6, 1.0) + vec2(t * 0.002, 3.7)) * 0.5;
        let n = fbm(cp + vec2(warp * 1.4, warp * 0.3), 3);
        let dens = smoothstep(0.46, 0.78, n) * band;
        if dens > 0.0 {
            let underside = smoothstep(0.55, 0.4, noise(cp + vec2(0.0, 0.08)) * 0.75);
            let dusk_cloud = mix(vec3(0.03, 0.03, 0.038), vec3(0.62, 0.23, 0.08), lit * (0.45 + 0.55 * underside));
            let noon_cloud = mix(vec3(0.4, 0.43, 0.48), vec3(0.92, 0.92, 0.94), 0.3 + 0.7 * underside);
            // At dawn the undersides catch rose, at night only the edges near the moon turn silver.
            let dawn_cloud = mix(vec3(0.09, 0.08, 0.14), vec3(0.72, 0.36, 0.33), lit * (0.4 + 0.6 * underside));
            let night_cloud = mix(vec3(0.012, 0.018, 0.032), vec3(0.17, 0.22, 0.33), exp(-length(sun) / 260.0) * (0.35 + 0.65 * underside)) + vec3(0.4, 0.2, 0.08) * flash * 0.5 + vec3(0.16, 0.2, 0.26) * beams;
            let cloud = mix(mix(mix(dusk_cloud, noon_cloud, material.day.x), dawn_cloud, material.day.z), night_cloud, night);
            c = mix(c, cloud, dens * 0.8);
        }
    }

    // Dust specks drifting in the light.
    let dp = (rel + cam * 0.5 + vec2(t * 11.0, sin(t * 0.4) * 5.0)) / 19.0;
    let cell = floor(dp);
    let off = vec2(hash(cell), hash(cell + 7.3)) * 0.8 + 0.1;
    let speck = smoothstep(0.09, 0.0, length(fract(dp) - off)) * step(0.94, hash(cell + 3.1));
    c += vec3(0.55, 0.36, 0.22) * speck * 0.07 * (0.4 + lit) * (1.0 - night);
    return biome_light(c, biomes(cam.x + rel.x));
}

fn layer(rel: vec2<f32>, cam: vec2<f32>) -> vec3<f32> {
    let t = globals.time;
    let p = material.params.y;
    let haze = material.params.z;
    let ground = material.params.w;
    let y = local_y(rel.y, cam.y, p);
    let x = rel.x + p * cam.x;
    let grain = 0.82 + 0.27 * noise(vec2(x / 70.0, y / 30.0));
    let b = biomes(cam.x + rel.x);
    // Snowy ranges are paler, the steppe browner, the marsh greener.
    let tint = vec3(1.0) + b.y * (vec3(1.35, 1.5, 1.8) - 1.0) + b.z * (vec3(1.5, 1.15, 0.8) - 1.0) + b.w * (vec3(0.95, 1.25, 1.0) - 1.0);
    // By day the ranges show their olive and brown instead of a dusk silhouette.
    var base = material.color.rgb * grain * tint * (1.0 + material.day.x * vec3(5.5, 7.5, 5.5)) * mix(vec3(1.0), vec3(0.45, 0.7, 1.0), nightness());
    let sky = biome_light(sky_haze(rel, cam.y), b);
    // Snow on the peaks of the far ranges, lit by the dusk.
    let snowline = 400.0 + 45.0 * fbm(vec2(x / 260.0, 3.0), 2);
    if b.y > 0.0 && p < 0.1 && y > snowline {
        let snow = mix(mix(vec3(0.24, 0.2, 0.24), sky * 1.6, 0.35), vec3(0.75, 0.8, 0.86), material.day.x * 0.7) * (0.8 + 0.25 * noise(vec2(x / 14.0, y / 40.0)));
        base = mix(base, snow, b.y * smoothstep(snowline, snowline + 6.0, y));
    }
    var mist = 0.0;
    if y < ground + 110.0 {
        let drift = fbm(vec2(x / 380.0 + t * 0.012, y / 60.0), 2);
        mist = (1.0 - smoothstep(ground - 20.0, ground + 110.0, y)) * (0.45 + 0.55 * drift) * (1.0 + 0.8 * b.w);
    }
    // Fog, snow and dust in the air hide the far ranges more.
    let fall = b * biome[4];
    let thick = clamp(dot(b, biome[5]) * 0.5 + fall.y * 0.3 + fall.z * 0.4 + b.z * 0.08, 0.0, 1.0) * step(p, 1.0);
    let f = haze + (1.0 - haze) * clamp(0.35 * mist + thick * (1.0 - p), 0.0, 1.0);
    // Shapes in front of the camera stay near black at any hour.
    if p > 1.0 {
        return mix(vec3(0.014, 0.014, 0.017) * grain * (1.0 + 1.6 * material.day.x), sky, 0.12 * f + 0.02 * material.day.x);
    }
    // A far shell lights the haze between the ranges, so they stand out against it for a moment.
    let glow = shell_light() * exp(-length(vec2(rel.x + 0.05 * cam.x - material.shell.x, (y - ground - 60.0) * 1.6)) / 420.0);
    return mix(base, sky, f) + vec3(1.0, 0.5, 0.2) * glow * haze * 0.55;
}

// Distance from `p` to the segment from `a` to `b`.
fn segment(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let ab = b - a;
    let h = clamp(dot(p - a, ab) / max(dot(ab, ab), 1e-4), 0.0, 1.0);
    return length(p - a - ab * h);
}

// Lit windows in the far town. Some flicker like candles, and when shells fall close they go dark for a while.
fn windows(rel: vec2<f32>, cam: vec2<f32>) -> vec4<f32> {
    let p = material.params.y;
    let id = floor(vec2(rel.x + p * cam.x, local_y(rel.y, cam.y, p)) / vec2(9.0, 14.0));
    let h = hash(id + 3.0);
    let t = globals.time;
    let candle = 0.75 + 0.25 * noise(vec2(t * (2.0 + 6.0 * h), h * 90.0));
    let awake = smoothstep(0.12, 0.2, hash(vec2(h * 71.0, floor(t / 23.0 + h * 9.0))));
    let color = mix(vec3(1.0, 0.5, 0.16), vec3(1.0, 0.72, 0.4), hash(id + 9.0));
    let lit = max(nightness(), 0.75 * (1.0 - material.day.x) * (1.0 - 0.5 * material.day.z));
    return vec4(color * (0.35 + 0.55 * h), candle * awake * lit * 0.85);
}

fn turned(p: vec2<f32>, a: f32) -> vec2<f32> {
    return vec2(p.x * cos(a) + p.y * sin(a), p.y * cos(a) - p.x * sin(a));
}

// A helicopter seen from the side, nose to +x, about 40 long.
fn helicopter(p: vec2<f32>) -> f32 {
    let body = smoothstep(1.08, 0.92, length((p - vec2(3.0, 0.0)) * vec2(1.0 / 11.0, 1.0 / 5.0)));
    let boom = smoothstep(1.4, 0.6, segment(p, vec2(-4.0, 1.5), vec2(-24.0, 3.5)));
    let fin = smoothstep(1.4, 0.6, segment(p, vec2(-24.0, 3.0), vec2(-27.0, 9.0)));
    let mast = smoothstep(1.2, 0.5, segment(p, vec2(2.0, 4.0), vec2(2.0, 8.0)));
    let skid = smoothstep(1.0, 0.4, segment(p, vec2(-5.0, -7.5), vec2(10.0, -7.5)));
    let reach = 25.0 * (0.55 + 0.45 * abs(sin(globals.time * 31.0)));
    let rotor = smoothstep(1.1, 0.3, abs(p.y - 8.5)) * step(abs(p.x - 2.0), reach) * 0.75;
    return max(max(max(body, boom), max(fin, mast)), max(skid, rotor));
}

// A bird: two wings that beat, glide and beat again.
fn bird(p: vec2<f32>, seed: f32) -> f32 {
    let t = globals.time;
    let beat = sin(t * (7.0 + 2.0 * seed) + seed * 40.0) * smoothstep(-0.4, 0.5, sin(t * 0.9 + seed * 20.0));
    let q = vec2(abs(p.x), p.y);
    let wing = segment(q, vec2(0.0, 0.0), vec2(3.2, 1.0 + 1.9 * beat));
    let tip = segment(q, vec2(3.2, 1.0 + 1.9 * beat), vec2(6.0, 0.2 + 3.0 * beat));
    return smoothstep(1.0, 0.35, min(wing, tip));
}

fn fire(uv: vec2<f32>) -> vec4<f32> {
    let t = globals.time;
    let seed = material.params.w;
    let x = uv.x - 0.5;
    let y = 1.0 - uv.y;

    let flicker = 0.7 + 0.3 * noise(vec2(t * 7.0, seed)) + 0.15 * noise(vec2(t * 19.0, seed + 4.0));
    let core = vec2(x * 7.0, (y - 0.05) * 22.0);
    let glow = exp(-dot(core, core) * 1.6) * flicker;
    let halo = exp(-length(vec2(x * 4.5, (y - 0.05) * 9.0)) * 2.2) * flicker;

    let wind = 0.1 * pow(y, 1.5);
    let width = 0.03 + 0.3 * y;
    let sx = (x - wind) / width;
    let n = fbm(vec2(sx * 0.8 + seed, y * 3.2 - t * 0.12), 4);
    let column = exp(-sx * sx * 2.2) * smoothstep(0.03, 0.14, y) * (1.0 - smoothstep(0.55, 1.0, y));
    let smoke = clamp(column * smoothstep(0.22, 0.6, n) * 1.3, 0.0, 0.8);
    let smoke_col = mix(vec3(0.06, 0.05, 0.048), vec3(0.5, 0.16, 0.04) * flicker, exp(-y * 9.0));

    let light = vec3(4.0, 1.3, 0.3) * glow + vec3(0.9, 0.28, 0.06) * halo * 0.5;
    let a = clamp(smoke + glow * 0.9 + halo * 0.25, 0.0, 1.0);
    return vec4((smoke_col * smoke + light) / max(a, 0.001), a);
}

// Must match the parallax of the ridge the far fights sit on in background.rs.
const BATTLE_PARALLAX: f32 = 0.12;
const FIGHT_EVERY: f32 = 1400.0;

// A war going on far away: tracers traded across a ridge, hits that leave smoke, and now and then a plane
// high up with flak bursting round it. Light adds up, smoke and planes cover.
fn battle(rel: vec2<f32>, cam: vec2<f32>) -> vec4<f32> {
    let t = globals.time;
    let x = rel.x + BATTLE_PARALLAX * cam.x;
    let y = local_y(rel.y, cam.y, BATTLE_PARALLAX);
    var light = vec3(0.0);
    var dark = 0.0;

    if y < 420.0 {
        let cell = floor(x / FIGHT_EVERY);
        for (var k = -1; k <= 1; k++) {
            let c = cell + f32(k);
            let a = vec2(c * FIGHT_EVERY + 200.0 + 300.0 * hash(vec2(c, 1.0)), 262.0 + 40.0 * hash(vec2(c, 2.0)));
            let b = vec2(a.x + 350.0 + 300.0 * hash(vec2(c, 3.0)), 262.0 + 40.0 * hash(vec2(c, 4.0)));
            if abs(x - (a.x + b.x) * 0.5) > 700.0 {
                continue;
            }
            // Fire comes in bursts of a few seconds, then a lull.
            let burst = floor(t / 3.0 + hash(vec2(c, 5.0)));
            if hash(vec2(c, burst)) > 0.35 {
                for (var n = 0; n < 8; n++) {
                    let nf = f32(n);
                    let run = t * 0.9 + hash(vec2(c, nf + 10.0));
                    let s = fract(run);
                    if hash(vec2(c * 7.0 + nf, floor(run))) < 0.4 {
                        continue;
                    }
                    // Odd rounds go the other way.
                    let src = select(a, b, n % 2 == 1);
                    let dst = select(b, a, n % 2 == 1);
                    let arc = vec2(0.0, sin(s * 3.14159) * (10.0 + 20.0 * hash(vec2(c, nf + 20.0))));
                    let head = mix(src, dst, s) + arc;
                    let tail = mix(src, dst, max(s - 0.03, 0.0)) + vec2(0.0, sin(max(s - 0.03, 0.0) * 3.14159) * arc.y / max(sin(s * 3.14159), 0.01));
                    let d = segment(vec2(x, y), tail, head);
                    light += vec3(1.0, 0.5, 0.18) * (exp(-d * d * 1.5) * 1.6 + exp(-d / 3.0) * 0.12);
                    // The muzzle flashes as the round leaves.
                    let m = length(vec2(x, y) - src);
                    light += vec3(1.0, 0.7, 0.35) * exp(-m / 4.0) * smoothstep(0.04, 0.0, s) * 1.5;
                }
            }
            // A heavier hit now and then: a flash, then smoke that climbs and spreads.
            let slot = floor(t / 4.5 + hash(vec2(c, 6.0)));
            for (var j = 0; j < 2; j++) {
                let sl = slot - f32(j);
                if hash(vec2(c, sl + 30.0)) < 0.5 {
                    continue;
                }
                let age = t - (sl - hash(vec2(c, 6.0))) * 4.5;
                let at = mix(a, b, hash(vec2(c, sl + 40.0)));
                let o = vec2(x, y) - at;
                light += vec3(1.0, 0.55, 0.2) * exp(-length(o * vec2(0.6, 1.0)) / 12.0) * exp(-age * 6.0) * 3.0;
                let up = o.y - age * 9.0;
                let r = 6.0 + age * 4.0;
                let puff = exp(-dot(vec2(o.x - up * 0.25, up), vec2(o.x - up * 0.25, up)) / (r * r)) * exp(-age / 3.0);
                dark = max(dark, puff * (0.5 + 0.5 * noise(vec2(x, y - t * 9.0) / 7.0)) * 0.7);
            }
        }
    }

    // Guns on the ground sweep the sky with streams of tracers when it is dark.
    let darkness = max(nightness(), 0.6 * (1.0 - material.day.x) * (1.0 - material.day.z));
    if darkness > 0.05 && y > 240.0 {
        for (var k = 0; k < 2; k++) {
            let kf = f32(k);
            let gun = floor((x + 900.0 * kf) / 2300.0);
            let slot = floor(t / 6.5 + kf * 0.5);
            if hash(vec2(gun + 40.0 * kf, slot)) < 0.45 {
                continue;
            }
            let foot = vec2((gun + 0.3 + 0.4 * hash(vec2(gun, 70.0 + kf))) * 2300.0 - 900.0 * kf, 250.0);
            let since = t - (slot - kf * 0.5) * 6.5;
            let aim = 1.57 + 0.75 * (hash(vec2(gun, slot + 80.0)) - 0.5) * 2.0 + 0.16 * sin(since * 1.1);
            let d = vec2(x, y) - foot;
            let along = dot(d, vec2(cos(aim), sin(aim)));
            // Rounds that leave later follow the swinging barrel, so the stream hangs in a curve.
            let across = dot(d, vec2(-sin(aim), cos(aim))) + along * along * 0.00022 * select(-1.0, 1.0, aim > 1.57);
            if along > 0.0 && along < 900.0 && abs(across) < 9.0 {
                let run = along / 46.0 - since * 11.0;
                let id = floor(run);
                // Four seconds of fire, then the last rounds climb away.
                let fired = since - along / 506.0;
                if fired > 0.0 && fired < 3.6 && hash(vec2(id, slot)) > 0.2 {
                    let o = vec2((fract(run) - 0.5) * 46.0, across);
                    let dot_light = exp(-dot(o * vec2(0.22, 0.9), o * vec2(0.22, 0.9))) + 0.1 * exp(-length(o) / 5.0);
                    light += vec3(1.0, 0.42, 0.14) * dot_light * 1.5 * darkness * (1.0 - along / 900.0);
                }
            }
        }
    }

    // Two helicopters fly over the front now and then, low over the ridges. At night they search the ground.
    let sortie = floor(t / 41.0);
    if hash(vec2(sortie, 90.0)) > 0.35 {
        let half_width = 1.0 / view.clip_from_view[0][0];
        let dir = select(-1.0, 1.0, hash(vec2(sortie, 91.0)) > 0.5);
        for (var k = 0; k < 2; k++) {
            let kf = f32(k);
            let age = t - sortie * 41.0 - kf * 1.3;
            let at = vec2(dir * (age * 74.0 - half_width - 260.0), 372.0 + 60.0 * hash(vec2(sortie, 92.0)) + 26.0 * kf + 5.0 * sin(t * 0.9 + kf * 2.0));
            let o = vec2((rel.x - at.x) * dir, y - at.y);
            if abs(o.x) < 60.0 && abs(o.y) < 40.0 {
                dark = max(dark, helicopter(turned(o, -0.1) / (0.8 - 0.14 * kf)) * 0.92);
                light += vec3(1.0, 0.12, 0.06) * exp(-length(o - vec2(-20.0, 2.0)) / 2.2) * step(0.86, fract(t * 1.1 + kf * 0.4)) * 2.0;
            }
            if k == 0 && o.y < 0.0 && o.y > -190.0 && darkness > 0.05 {
                let lean = 0.25 * sin(t * 0.7) - 0.2;
                let wide = 3.0 - o.y * 0.11;
                light += vec3(0.5, 0.62, 0.8) * (1.0 - smoothstep(wide * 0.3, wide, abs(o.x - 6.0 + o.y * lean))) * (1.0 + o.y / 190.0) * 0.22 * darkness;
            }
        }
    }

    // A flock of crows drifts over when the shooting far off lets it.
    let flight = floor(t / 27.0);
    if hash(vec2(flight, 95.0)) > 0.3 && nightness() < 0.6 {
        let half_width = 1.0 / view.clip_from_view[0][0];
        let age = t - flight * 27.0;
        let lead = vec2(age * 88.0 - half_width - 160.0, 330.0 + 130.0 * hash(vec2(flight, 96.0)) + 12.0 * sin(age * 0.5));
        let o = vec2(rel.x, y) - lead;
        if abs(o.x) < 190.0 && abs(o.y) < 70.0 {
            for (var k = 0; k < 11; k++) {
                let h = hash(vec2(f32(k), flight));
                let g = hash(vec2(f32(k) + 20.0, flight));
                let place = vec2(-170.0 * h + 60.0, 90.0 * (g - 0.5)) + vec2(9.0 * sin(t * 0.7 + 30.0 * h), 7.0 * sin(t * 1.1 + 30.0 * g));
                dark = max(dark, bird((o - place) / (0.75 + 0.5 * g), h) * 0.85);
            }
        }
    }

    // A plane crosses every half minute or so, high and small. Some trail smoke and sink.
    let lane = floor(t / 32.0);
    if hash(vec2(lane, 50.0)) > 0.3 {
        let age = t - lane * 32.0;
        let dir = select(-1.0, 1.0, hash(vec2(lane, 51.0)) > 0.5);
        let hit = hash(vec2(lane, 52.0)) > 0.6;
        let half_width = 1.0 / view.clip_from_view[0][0];
        let px = dir * (age * 110.0 - half_width - 300.0);
        let py = 400.0 + 120.0 * hash(vec2(lane, 53.0)) - select(0.0, age * age * 0.12, hit);
        let local = vec2((rel.x - px) * dir, local_y(rel.y, cam.y, SKY_PARALLAX) - py);
        if abs(local.y) < 40.0 && local.x > -1200.0 && local.x < 40.0 {
            let body = length(local * vec2(1.0 / 15.0, 1.0 / 2.6));
            let fin = step(-14.0, local.x) * step(local.x, -8.0) * step(0.0, local.y) * step(local.y, (local.x + 14.0) * 1.2);
            let wing = length((local - vec2(1.0, -1.0)) * vec2(1.0 / 7.0, 1.0 / 1.2));
            dark = max(dark, max(max(smoothstep(1.1, 0.9, body), fin), smoothstep(1.1, 0.9, wing)) * 0.95);
            if hit && local.x < -10.0 {
                let back = -local.x;
                let w = 2.0 + back * 0.02;
                let trail = exp(-local.y * local.y / (w * w)) * exp(-back / 500.0) * (0.4 + 0.6 * noise(vec2(rel.x / 9.0, t)));
                dark = max(dark, trail * 0.6);
                light += vec3(1.0, 0.45, 0.1) * exp(-length(local + vec2(4.0, 0.0)) / 2.5) * (0.6 + 0.4 * noise(vec2(t * 20.0, 0.0)));
            }
        }
        // Flak bursts round its path: a pop of light, then a small dark puff that hangs.
        for (var f = 0; f < 5; f++) {
            let ff = f32(f);
            let born = floor(age / 0.7) * 0.7 - ff * 0.7;
            let fa = age - born;
            if born < 0.0 || hash(vec2(lane * 13.0 + born, 60.0)) < 0.45 {
                continue;
            }
            let bx = dir * (born * 110.0 - half_width - 300.0) + dir * (60.0 + 80.0 * hash(vec2(born, lane + 61.0))) * (hash(vec2(born, lane + 62.0)) - 0.3);
            let by = 400.0 + 120.0 * hash(vec2(lane, 53.0)) + 60.0 * (hash(vec2(born, lane + 63.0)) - 0.5);
            let o = vec2(rel.x - bx, local_y(rel.y, cam.y, SKY_PARALLAX) - by);
            light += vec3(1.0, 0.75, 0.4) * exp(-length(o) / 3.0) * exp(-fa * 14.0) * 2.0;
            let r = 3.0 + fa * 3.0;
            dark = max(dark, exp(-dot(o, o) / (r * r)) * exp(-fa / 2.5) * 0.8);
        }
    }

    let a = clamp(dark + max(light.r, max(light.g, light.b)), 0.0, 1.0);
    let smoke = vec3(0.025, 0.02, 0.022);
    return vec4((smoke * dark + light) / max(a, 0.001), a);
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let cam = view.world_position.xy;
    let rel = in.world_position.xy - cam;
    let kind = material.params.x;
    if kind > 3.5 {
        return windows(rel, cam);
    }
    if kind > 2.5 {
        return battle(rel, cam);
    }
    if kind > 1.5 {
        return fire(in.uv);
    }
    var c: vec3<f32>;
    if kind > 0.5 {
        c = layer(rel, cam);
    } else {
        c = sky(rel, cam);
    }
    c += (hash(in.position.xy) - 0.5) / 255.0;
    return vec4(c, 1.0);
}