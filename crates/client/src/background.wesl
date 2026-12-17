import bevy_sprite_render::mesh2d::{vertex_output::VertexOutput, view_bindings::{view, globals}};

struct Backdrop {
    color: vec4<f32>,
    // kind (0 sky, 1 layer, 2 fire), parallax, haze, seed or ground y
    params: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> material: Backdrop;

// Must match CAM_REF_Y in background.rs.
const CAM_REF_Y: f32 = 200.0;
const SKY_PARALLAX: f32 = 0.03;
const SUN_Y: f32 = 455.0;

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

// Where a point at backdrop height `y` with parallax `p` is, relative to the camera.
fn local_y(rel_y: f32, cam_y: f32, p: f32) -> f32 {
    return rel_y + CAM_REF_Y + p * (cam_y - CAM_REF_Y);
}

fn sun_rel(cam_y: f32) -> vec2<f32> {
    let half_width = 1.0 / view.clip_from_view[0][0];
    return vec2(0.3 * half_width, SUN_Y - CAM_REF_Y - SKY_PARALLAX * (cam_y - CAM_REF_Y));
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
    return c;
}

fn sky(rel: vec2<f32>, cam: vec2<f32>) -> vec3<f32> {
    let t = globals.time;
    let y = local_y(rel.y, cam.y, SKY_PARALLAX);
    let x = rel.x + 0.05 * cam.x;
    var c = sky_haze(rel, cam.y);

    let sun = rel - sun_rel(cam.y);
    let disc = smoothstep(28.0, 22.0, length(sun));
    c = mix(c, vec3(1.0, 0.62, 0.3) * 0.85, disc * 0.85);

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
                c = mix(c, vec3(0.08, 0.065, 0.06), body * puff * 0.5);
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
            let cloud = mix(vec3(0.03, 0.03, 0.038), vec3(0.62, 0.23, 0.08), lit * (0.45 + 0.55 * underside));
            c = mix(c, cloud, dens * 0.8);
        }
    }

    // Dust specks drifting in the light.
    let dp = (rel + cam * 0.5 + vec2(t * 11.0, sin(t * 0.4) * 5.0)) / 19.0;
    let cell = floor(dp);
    let off = vec2(hash(cell), hash(cell + 7.3)) * 0.8 + 0.1;
    let speck = smoothstep(0.09, 0.0, length(fract(dp) - off)) * step(0.94, hash(cell + 3.1));
    c += vec3(0.55, 0.36, 0.22) * speck * 0.07 * (0.4 + lit);
    return c;
}

fn layer(rel: vec2<f32>, cam: vec2<f32>) -> vec3<f32> {
    let t = globals.time;
    let p = material.params.y;
    let haze = material.params.z;
    let ground = material.params.w;
    let y = local_y(rel.y, cam.y, p);
    let x = rel.x + p * cam.x;
    let grain = 0.82 + 0.27 * noise(vec2(x / 70.0, y / 30.0));
    let base = material.color.rgb * grain;
    var mist = 0.0;
    if y < ground + 110.0 {
        let drift = fbm(vec2(x / 380.0 + t * 0.012, y / 60.0), 2);
        mist = (1.0 - smoothstep(ground - 20.0, ground + 110.0, y)) * (0.45 + 0.55 * drift);
    }
    let f = haze + (1.0 - haze) * 0.35 * mist;
    return mix(base, sky_haze(rel, cam.y), f);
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

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let cam = view.world_position.xy;
    let rel = in.world_position.xy - cam;
    let kind = material.params.x;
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
