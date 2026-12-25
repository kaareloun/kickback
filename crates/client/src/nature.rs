//! Trees, bushes, reeds and ferns on the open ground. The sim places the trees and says when they fall, the rest is client
//! only. Each biome grows its own: oaks, maples and birches in autumn, snowy pines in winter, a few dead trees on the
//! steppe, reeds and willows in the marsh. `leaf.wesl` moves them in the wind. Bullets and blasts tear leaves off where
//! they pass, a blast in the branches breaks them, and a dry tree can catch fire and burn out.

use std::collections::HashMap;
use std::f32::consts::{FRAC_PI_2, PI, TAU};

use bevy::{
    asset::{AssetPath, RenderAssetUsages, embedded_asset, embedded_path},
    mesh::{Indices, MeshVertexBufferLayoutRef, PrimitiveTopology},
    prelude::*,
    render::render_resource::{AsBindGroup, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError},
    shader::ShaderRef,
    sprite_render::{AlphaMode2d, Material2d, Material2dKey, Material2dPipeline, Material2dPlugin},
};
use kickback_sim::Event;
use kickback_sim::biome::Biome;
use kickback_sim::collapse::{Stage, TreeKind, pick, spots, tilt};
use kickback_sim::map::{Map, Part};

use crate::{
    Noise, NoiseKind, Scatter, ScatterKind, Sim, SimEvent,
    camera::MainCamera,
    fixtures::{Fire, TreeFires},
    lighting::SceneLights,
    litter::Shed,
    soldier_view::{rgb, tone},
    weather::{Daylight, Weather},
    z,
};

/// Blasts strip leaves this far away.
const BLAST_REACH: f32 = 170.0;
/// A tree breaks this far over the ground.
const HINGE: f32 = 13.0;
const HOLES: usize = 8;
/// More trees than this never burn at once.
const MAX_BURNING: usize = 3;
/// How far the fire eats through a crown in a second.
const BURN_SPEED: f32 = 8.0;
const CORE: LinearRgba = LinearRgba::rgb(0.42, 0.26, 0.12);

// What a piece is. Must match leaf.wesl.
const WOOD: f32 = 0.0;
const LEAF: f32 = 1.0;
/// The foot of the trunk, which stays behind as the stump.
const BUTT: f32 = 2.0;
/// Raw wood that shows once the trunk broke.
const SPLINTER: f32 = 3.0;
const SNOW: f32 = 4.0;
/// The last of a branch, which goes with its leaves.
const TWIG: f32 = 5.0;

pub struct NaturePlugin;

impl Plugin for NaturePlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "leaf.wesl");
        app.add_plugins(Material2dPlugin::<LeafMaterial>::default()).add_systems(Update, (grow, disturb, burn, light, timber).chain());
    }
}

#[derive(ShaderType, Clone, Copy, PartialEq)]
struct LeafData {
    sun: Vec4,
    sky: Vec4,
    /// Height, bend from a push, shake of the leaves, 1 once the trunk broke.
    shape: Vec4,
    /// Where the fire started, how far it has burnt, the share of leaves that is gone.
    fire: Vec4,
    holes: [Vec4; HOLES],
    light: [Vec4; 2],
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct LeafMaterial {
    #[uniform(0)]
    data: LeafData,
}

impl Material2d for LeafMaterial {
    fn vertex_shader() -> ShaderRef {
        ShaderRef::Path(AssetPath::from_path_buf(embedded_path!("leaf.wesl")).with_source("embedded"))
    }

    fn fragment_shader() -> ShaderRef {
        Self::vertex_shader()
    }

    fn alpha_mode(&self) -> AlphaMode2d {
        AlphaMode2d::Opaque
    }

    fn specialize(
        _pipeline: &Material2dPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        _key: Material2dKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.vertex.buffers = vec![layout.0.get_layout(&[
            Mesh::ATTRIBUTE_POSITION.at_shader_location(0),
            Mesh::ATTRIBUTE_NORMAL.at_shader_location(1),
            Mesh::ATTRIBUTE_UV_0.at_shader_location(2),
            Mesh::ATTRIBUTE_UV_1.at_shader_location(3),
            Mesh::ATTRIBUTE_COLOR.at_shader_location(4),
        ])?];
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Oak,
    Maple,
    Birch,
    Willow,
    Pine,
    /// A dead tree, bare branches only.
    Bare,
    Bush,
    Reeds,
    /// Tall dry grass.
    Grass,
    Fern,
}

impl Kind {
    /// Low plants bend from the ground and soldiers push through them.
    fn low(self) -> bool {
        matches!(self, Kind::Bush | Kind::Reeds | Kind::Grass | Kind::Fern)
    }

    /// The marsh is too wet to burn.
    fn burns(self) -> bool {
        matches!(self, Kind::Oak | Kind::Maple | Kind::Birch | Kind::Pine | Kind::Bare | Kind::Bush)
    }
}

/// A tree of the sim, or its stump with `tree` `u16::MAX`.
#[derive(Component)]
struct Timber {
    tree: u16,
    /// Seconds since it broke.
    age: f32,
}

#[derive(Component)]
struct Plant {
    kind: Kind,
    base: Vec2,
    /// The leafy part as a circle round this point from the foot, for bullets and blasts.
    center: Vec2,
    radius: f32,
    /// Where the leaves hang, from the foot. Flames stand there.
    clumps: Vec<Vec2>,
    leaf: Vec3,
    /// Bend from being pushed or shot, springs back.
    lean: f32,
    lean_vel: f32,
    ruffle: f32,
    /// How far the fire has eaten. 0 does not burn.
    burnt: f32,
}

impl Plant {
    /// The trunk and the crown, for blasts: distance from `p` to the middle line.
    fn distance(&self, p: Vec2) -> f32 {
        let up = self.center;
        let t = ((p - self.base).dot(up) / up.length_squared().max(1.0)).clamp(0.0, 1.0);
        (self.base + up * t).distance(p)
    }
}

// ---- Meshes.

/// Pieces that each turn about their own pivot in the shader.
#[derive(Default)]
struct Foliage {
    pivot: Vec<[f32; 3]>,
    normal: Vec<[f32; 3]>,
    offset: Vec<[f32; 2]>,
    tag: Vec<[f32; 2]>,
    color: Vec<[f32; 4]>,
    index: Vec<u32>,
}

type Corner = (Vec2, Vec3, LinearRgba);

impl Foliage {
    /// One convex piece. `hold` 0..1 is how well it holds on, `sheer` how much light it lets through.
    fn piece(&mut self, what: f32, hold: f32, sheer: f32, pivot: Vec2, corners: &[Corner]) {
        let first = self.pivot.len() as u32;
        for &(at, n, c) in corners {
            self.pivot.push(pivot.extend(0.0).to_array());
            self.normal.push(n.to_array());
            self.offset.push((at - pivot).to_array());
            self.tag.push([hold, what]);
            self.color.push([c.red, c.green, c.blue, sheer]);
        }
        for i in 1..corners.len() as u32 - 1 {
            self.index.extend([first, first + i, first + i + 1]);
        }
    }

    /// A round piece of wood from `a` to `b`, half as wide as `wa` and `wb` to each side.
    fn wood(&mut self, what: f32, a: (Vec2, f32), b: (Vec2, f32), c: LinearRgba) {
        self.branch(what, 1.0, (a.0 + b.0) * 0.5, a, b, c);
    }

    fn branch(&mut self, what: f32, hold: f32, pivot: Vec2, (a, wa): (Vec2, f32), (b, wb): (Vec2, f32), c: LinearRgba) {
        let along = (b - a).normalize_or(Vec2::Y);
        let side = along.perp();
        // The pieces run into each other, so a bend shows no gap.
        let (a, b) = (a - along * wa * 0.45, b + along * wb * 0.45);
        for s in [-1.0, 1.0] {
            let out = (side * s).extend(0.25);
            let q = [(a, Vec3::Z, c), (a + side * s * wa, out, tone(c, 0.8)), (b + side * s * wb, out, tone(c, 0.8)), (b, Vec3::Z, c)];
            self.piece(what, hold, 0.0, pivot, &q);
        }
    }

    /// One leaf, folded along its middle so its two halves catch the light differently.
    fn leaf(&mut self, hold: f32, sheer: f32, at: Vec2, dir: Vec2, long: f32, wide: f32, n: Vec3, c: LinearRgba) {
        let side = dir.perp() * wide * 0.5;
        let belly = at + dir * long * 0.42;
        let fold = side.normalize_or_zero().extend(0.0) * 0.45;
        let tip = at + dir * long;
        self.piece(LEAF, hold, sheer, at, &[(at, n, tone(c, 0.72)), (belly - side, n - fold, tone(c, 0.9)), (tip, n, tone(c, 1.12)), (belly + side, n + fold, c)]);
    }

    fn mesh(self) -> Mesh {
        Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.pivot)
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, self.normal)
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, self.offset)
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_1, self.tag)
            .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, self.color)
            .with_inserted_indices(Indices::U32(self.index))
    }
}

type Rng = fastrand::Rng;

/// Between -1 and 1.
fn sway(rng: &mut Rng) -> f32 {
    rng.f32() * 2.0 - 1.0
}

/// `c` a little lighter or darker, warmer or cooler.
fn vary(rng: &mut Rng, c: LinearRgba, by: f32) -> LinearRgba {
    let (k, warm) = (1.0 + by * sway(rng), 1.0 + by * 0.5 * sway(rng));
    LinearRgba::rgb(c.red * k * warm, c.green * k, c.blue * k / warm)
}

/// How well the clump at `c` holds on. Its branch asks too, so both go together.
fn grip(c: Vec2) -> f32 {
    0.4 + 0.55 * (c.x * 12.99 + c.y * 78.23).sin().abs()
}

/// A clump of leaves round `c`: a dark heart, then leaves that point out and down from it. `lit` 0..1 is how much of the sky
/// it sees, `out` the way out of the crown.
#[allow(clippy::too_many_arguments)]
fn clump(f: &mut Foliage, rng: &mut Rng, c: Vec2, r: Vec2, out: Vec2, lit: f32, look: &Look, front: bool) {
    let hue = vary(rng, look.leaf, 0.16);
    if !front {
        let phase = rng.f32() * TAU;
        let heart: Vec<Corner> = (0..11)
            .map(|i| {
                let a = Vec2::from_angle(i as f32 / 11.0 * TAU);
                let k = 0.8 + 0.14 * (a.to_angle() * 4.0 + phase).sin();
                (c + a * r * k * 0.86, (a * 0.5 + out * 0.3).extend(0.6), tone(hue, (0.26 + 0.26 * lit) * (1.0 + 0.3 * a.y)))
            })
            .collect();
        f.piece(LEAF, grip(c), 0.1, c, &heart);
    }
    let count = (r.x * r.y * look.dense * if front { 0.05 } else { 0.062 }) as usize;
    let mut spots: Vec<Vec2> = (0..count).map(|_| Vec2::from_angle(rng.f32() * TAU) * rng.f32().sqrt()).collect();
    // The top leaves lie over the lower ones.
    spots.sort_by(|a, b| a.y.total_cmp(&b.y));
    for s in spots {
        let s = if front { s * 0.72 } else { s * 1.02 };
        let dir = Vec2::from_angle((s + out * 0.35 + Vec2::Y * look.droop).to_angle() + 0.75 * sway(rng));
        let long = look.size.x * (0.75 + 0.5 * rng.f32());
        let shade = (0.42 + 0.68 * lit) * (0.74 + 0.36 * s.y) * if front { 1.14 } else { 0.86 };
        let c1 = if rng.f32() < look.mixed { look.other } else { hue };
        let color = tone(vary(rng, c1, 0.2), shade);
        let n = (s * 0.75 + out * 0.45 + Vec2::Y * 0.15).extend(0.55);
        f.leaf(0.1 + 0.9 * rng.f32(), 1.0, c + s * r - dir * long * 0.4, dir, long, look.size.y * (0.8 + 0.4 * rng.f32()), n, color);
    }
}

/// The leaves of one kind of tree.
struct Look {
    leaf: LinearRgba,
    /// Some leaves have another colour.
    other: LinearRgba,
    mixed: f32,
    /// Length and width of a leaf.
    size: Vec2,
    dense: f32,
    /// Below 0 they hang.
    droop: f32,
}

impl Look {
    fn hue(&self, rng: &mut Rng, by: f32) -> LinearRgba {
        let c = if rng.f32() < self.mixed { self.other } else { self.leaf };
        vary(rng, c, by)
    }
}

struct Branch {
    at: Vec2,
    from: usize,
    /// Cross section, half of its width squared.
    load: f32,
    /// The clump it leads to.
    tip: Vec2,
}

/// Grows branches from the trunk to every tip. A tip joins the nearest branch that does not lie above it.
fn branches(rng: &mut Rng, trunk: &[Vec2], tips: &[Vec2], twig: f32) -> Vec<Branch> {
    let mut all: Vec<Branch> = trunk.iter().enumerate().map(|(i, &at)| Branch { at, from: i.saturating_sub(1), load: 0.0, tip: at }).collect();
    let root = trunk[trunk.len() - 1];
    let mut order: Vec<Vec2> = tips.to_vec();
    order.sort_by(|a, b| a.distance(root).total_cmp(&b.distance(root)));
    for tip in order {
        let cost = |b: &Branch| {
            let d = tip - b.at;
            d.length() * (1.0 + 1.1 * (-d.y / d.length().max(1.0) + 0.1).max(0.0))
        };
        let near = (0..all.len()).min_by(|&a, &b| cost(&all[a]).total_cmp(&cost(&all[b]))).unwrap();
        let (a, d) = (all[near].at, tip - all[near].at);
        let mut from = near;
        let steps = (d.length() / 10.0).ceil().clamp(1.0, 8.0) as usize;
        let bow = d.perp() * 0.16 * if d.x > 0.0 { -1.0 } else { 1.0 } * (0.4 + rng.f32());
        for k in 1..=steps {
            let t = k as f32 / steps as f32;
            let knot = if k < steps { Vec2::new(sway(rng), sway(rng)) * 1.1 } else { Vec2::ZERO };
            all.push(Branch { at: a + d * t - bow * (t * (1.0 - t) * 4.0) + knot, from, load: 0.0, tip });
            from = all.len() - 1;
        }
        all[from].load += twig * twig;
    }
    for i in (1..all.len()).rev() {
        let load = all[i].load;
        let from = all[i].from;
        all[from].load += load;
    }
    all
}

/// Where the crown carries clumps: spread over an ellipse, each a little away from the others.
fn tips(rng: &mut Rng, center: Vec2, size: Vec2, apart: f32, most: usize) -> Vec<Vec2> {
    // Three heads of different size, so no crown is a ball.
    let heads = [(Vec2::new(0.12 * sway(rng), 0.24), 0.78), (Vec2::new(-0.5, -0.3 + 0.35 * rng.f32()), 0.4 + 0.24 * rng.f32()), (Vec2::new(0.5, -0.3 + 0.35 * rng.f32()), 0.4 + 0.24 * rng.f32())];
    let mut out: Vec<Vec2> = Vec::new();
    for i in 0..most * 14 {
        let (off, part) = heads[i % 3];
        let p = Vec2::from_angle(rng.f32() * TAU) * rng.f32().powf(0.42) * part + off;
        let at = center + p * size;
        if out.len() < most && out.iter().all(|o| o.distance(at) > apart) {
            out.push(at);
        }
    }
    out
}

struct Bark {
    color: LinearRgba,
    birch: bool,
}

/// The trunk from the roots to `top`, through `line`. The part under the hinge can stay behind as a stump.
fn trunk(f: &mut Foliage, rng: &mut Rng, line: impl Fn(f32) -> Vec2, width: impl Fn(f32) -> f32, top: f32, bark: &Bark) {
    let mut ys = vec![-3.0, 1.5, 6.0, HINGE];
    while ys.last().unwrap() + 12.0 < top {
        ys.push(ys.last().unwrap() + 9.0 + 5.0 * rng.f32());
    }
    ys.push(top);
    for w in ys.windows(2) {
        let what = if w[0] < HINGE { BUTT } else { WOOD };
        f.wood(what, (line(w[0]), width(w[0])), (line(w[1]), width(w[1])), tone(bark.color, 0.94 + 0.12 * rng.f32()));
    }
    // Bark: dark cracks and light ridges along the trunk, or the black marks of a birch.
    let marks = (top * if bark.birch { 0.16 } else { 0.34 }) as usize;
    for _ in 0..marks {
        let y = rng.f32() * (top - 12.0);
        let (at, w) = (line(y), width(y));
        let u = sway(rng) * 0.8;
        let p = at + Vec2::X * u * w;
        let what = if y < HINGE { BUTT } else { WOOD };
        let n = Vec3::new(u, 0.0, 0.7);
        if bark.birch {
            let (l, h) = (w * (0.25 + 0.45 * rng.f32()), 0.5 + 0.9 * rng.f32());
            let c = tone(rgb(0.12, 0.11, 0.1), 0.8 + 0.4 * rng.f32());
            f.piece(what, 1.0, 0.0, p, &[(p - Vec2::X * l, n, c), (p - Vec2::Y * h, n, c), (p + Vec2::X * l, n, c), (p + Vec2::Y * h, n, c)]);
        } else {
            let long = (4.0 + 9.0 * rng.f32()).min(if y < HINGE { (HINGE - y).max(1.0) } else { 14.0 });
            let q = line(y + long) + Vec2::X * (u * width(y + long) + 0.4 * sway(rng));
            let c = tone(bark.color, if rng.f32() < 0.6 { 0.42 } else { 1.5 });
            let h = Vec2::X * (0.35 + 0.35 * rng.f32());
            f.piece(what, 1.0, 0.0, (p + q) * 0.5, &[(p, n, c), (p.lerp(q, 0.5) - h, n, c), (q, n, c), (p.lerp(q, 0.5) + h, n, c)]);
        }
    }
    // Roots that grip the ground.
    for s in [-1.0, 1.0, -0.45, 0.6] {
        let from = line(5.0) + Vec2::X * s * width(5.0) * 0.55;
        let to = Vec2::new(line(0.0).x + s * (width(0.0) + 5.0 + 6.0 * rng.f32()), -3.0);
        f.wood(BUTT, (from, 2.3), (to, 0.7), tone(bark.color, 0.85));
    }
    // Long spikes of raw wood where it breaks.
    let w = width(HINGE);
    for k in 0..6 {
        let x = (k as f32 / 5.0 * 2.0 - 1.0) * w * 0.86;
        let at = line(HINGE + 1.5) + Vec2::X * x;
        let long = 5.0 + 11.0 * rng.f32();
        let h = Vec2::X * w * 0.24;
        let c = tone(CORE, 0.8 + 0.5 * rng.f32());
        f.piece(SPLINTER, 1.0, 0.0, at, &[(at + h, Vec3::Z, c), (at - h, Vec3::Z, c), (at + Vec2::new(sway(rng) * 1.5, -long), Vec3::Z, tone(c, 1.3))]);
    }
}

/// What stays in the ground: a torn stump with its rings of raw wood.
fn stump(rng: &mut Rng, w: f32, bark: LinearRgba) -> Foliage {
    let mut f = Foliage::default();
    let bark = Bark { color: bark, birch: false };
    let width = |y: f32| w + 3.0 * (1.0 - y / HINGE).max(0.0).powi(2);
    for s in [-1.0, 1.0, -0.45, 0.6] {
        f.wood(WOOD, (Vec2::new(s * w * 0.55, 5.0), 2.3), (Vec2::new(s * (w + 9.0), -3.0), 0.7), tone(bark.color, 0.85));
    }
    for (a, b) in [(-3.0, 2.0), (2.0, 7.0), (7.0, HINGE - 1.0)] {
        f.wood(WOOD, (Vec2::Y * a, width(a)), (Vec2::Y * b, width(b)), bark.color);
    }
    for k in 0..9 {
        let x = (k as f32 / 8.0 * 2.0 - 1.0) * w * 0.9;
        let at = Vec2::new(x, HINGE - 2.0);
        let long = (4.0 + 17.0 * rng.f32() * rng.f32()) * (1.3 - (x / w).abs() * 0.5);
        let h = Vec2::X * w * 0.17;
        let c = tone(if k % 4 == 0 { bark.color } else { CORE }, 0.75 + 0.6 * rng.f32());
        f.piece(WOOD, 1.0, 0.0, at, &[(at - h - Vec2::Y * 2.0, Vec3::Z, tone(c, 0.7)), (at + h - Vec2::Y * 2.0, Vec3::Z, tone(c, 0.7)), (at + Vec2::new(sway(rng) * 2.0, long), Vec3::Z, tone(c, 1.25))]);
    }
    f
}

fn snowfall(f: &mut Foliage, rng: &mut Rng, a: Vec2, b: Vec2, deep: f32) {
    let up = (b - a).perp().normalize_or(Vec2::Y);
    let up = if up.y < 0.0 { -up } else { up };
    let c = tone(rgb(0.68, 0.71, 0.8), 0.9 + 0.14 * rng.f32());
    let n = (up * 0.8).extend(0.5);
    let mid = a.lerp(b, 0.5) + up * deep;
    f.piece(SNOW, 0.03 + 0.12 * rng.f32(), 0.0, (a + b) * 0.5, &[(a - up * 0.4, n, tone(c, 0.72)), (b - up * 0.4, n, tone(c, 0.72)), (b.lerp(mid, 0.4) + up * 0.3, n, c), (mid, n, tone(c, 1.08)), (a.lerp(mid, 0.4) + up * 0.3, n, c)]);
}

struct Grown {
    mesh: Foliage,
    center: Vec2,
    radius: f32,
    clumps: Vec<Vec2>,
    leaf: LinearRgba,
    /// How tall the wind takes it for.
    tall: f32,
    /// Half the width of the trunk where it breaks, and its bark.
    trunk: (f32, LinearRgba),
}

fn look(rng: &mut Rng, kind: Kind, biome: Biome) -> Look {
    let size = |x: f32, y: f32| Vec2::new(x, y);
    match (kind, biome) {
        (Kind::Oak, _) => Look { leaf: vary(rng, rgb(0.33, 0.39, 0.18), 0.14), other: rgb(0.6, 0.47, 0.18), mixed: 0.14, size: size(5.6, 3.1), dense: 1.7, droop: 0.0 },
        (Kind::Maple, _) => {
            let hues = [rgb(0.68, 0.34, 0.15), rgb(0.6, 0.24, 0.15), rgb(0.74, 0.5, 0.2)];
            Look { leaf: hues[rng.usize(..3)], other: hues[rng.usize(..3)], mixed: 0.3, size: size(5.4, 3.5), dense: 1.7, droop: -0.1 }
        }
        (Kind::Birch, _) => Look { leaf: vary(rng, rgb(0.78, 0.63, 0.24), 0.1), other: rgb(0.5, 0.52, 0.22), mixed: 0.25, size: size(4.2, 2.5), dense: 2.0, droop: -0.45 },
        (Kind::Willow, _) => Look { leaf: vary(rng, rgb(0.36, 0.43, 0.22), 0.12), other: rgb(0.52, 0.52, 0.26), mixed: 0.15, size: size(8.6, 2.3), dense: 0.8, droop: -1.6 },
        (Kind::Pine, _) => Look { leaf: vary(rng, rgb(0.18, 0.31, 0.22), 0.12), other: rgb(0.36, 0.3, 0.17), mixed: 0.04, size: size(6.6, 2.4), dense: 1.0, droop: -0.6 },
        (_, Biome::Winter) => Look { leaf: vary(rng, rgb(0.17, 0.25, 0.15), 0.12), other: rgb(0.34, 0.2, 0.12), mixed: 0.2, size: size(5.4, 2.8), dense: 0.7, droop: 0.1 },
        (Kind::Bush, Biome::Steppe) => Look { leaf: vary(rng, rgb(0.5, 0.41, 0.2), 0.12), other: rgb(0.4, 0.28, 0.13), mixed: 0.3, size: size(5.6, 2.4), dense: 0.75, droop: 0.3 },
        (Kind::Bush, Biome::Autumn) if rng.f32() < 0.4 => Look { leaf: vary(rng, rgb(0.58, 0.29, 0.16), 0.15), other: rgb(0.64, 0.47, 0.2), mixed: 0.35, size: size(4.4, 2.6), dense: 1.5, droop: 0.1 },
        (Kind::Grass, _) => Look { leaf: vary(rng, rgb(0.55, 0.45, 0.22), 0.12), other: rgb(0.4, 0.3, 0.15), mixed: 0.2, size: size(1.0, 1.0), dense: 1.0, droop: 0.0 },
        (Kind::Reeds, _) => Look { leaf: vary(rng, rgb(0.36, 0.37, 0.19), 0.12), other: rgb(0.44, 0.38, 0.21), mixed: 0.3, size: size(1.0, 1.0), dense: 1.0, droop: 0.0 },
        _ => Look { leaf: vary(rng, rgb(0.31, 0.4, 0.19), 0.14), other: rgb(0.48, 0.46, 0.2), mixed: 0.14, size: size(4.4, 2.6), dense: 1.6, droop: 0.1 },
    }
}

/// Builds one plant round its foot at (0, 0). `height` is only for trees.
fn plant(rng: &mut Rng, kind: Kind, biome: Biome, height: f32) -> Grown {
    let look = look(rng, kind, biome);
    let snowy = biome == Biome::Winter;
    let mut f = Foliage::default();
    match kind {
        Kind::Bush => {
            let (w, h) = (17.0 + rng.f32() * 17.0, 10.0 + rng.f32() * 9.0);
            let clumps: Vec<Vec2> = (0..5).map(|i| Vec2::new((i as f32 / 4.0 * 2.0 - 1.0) * w * 0.66 + 2.0 * sway(rng), h * (1.02 - 0.42 * (i as f32 / 2.0 - 1.0).abs() + 0.2 * rng.f32()))).collect();
            for c in &clumps {
                f.wood(WOOD, (Vec2::new(c.x * 0.3, -2.0), 1.1), (*c, 0.4), rgb(0.17, 0.12, 0.08));
            }
            let mut order = clumps.clone();
            order.sort_by(|a, b| b.y.total_cmp(&a.y));
            for front in [false, true] {
                for c in &order {
                    let r = Vec2::new(w * 0.42, h * 0.62);
                    clump(&mut f, rng, *c, r, Vec2::new(c.x / w, 0.5), 0.55 + 0.45 * c.y / (h * 1.3), &look, front);
                }
            }
            if snowy {
                for c in &order {
                    for _ in 0..3 {
                        let a = *c + Vec2::new(sway(rng) * w * 0.3, h * (0.25 + 0.35 * rng.f32()));
                        let half = Vec2::X * (4.0 + 4.0 * rng.f32());
                        snowfall(&mut f, rng, a - half, a + half, 1.8);
                    }
                }
            } else if rng.f32() < 0.3 {
                // Berries.
                for _ in 0..9 {
                    let p = clumps[rng.usize(..5)] + Vec2::new(sway(rng) * w * 0.3, sway(rng) * h * 0.4);
                    let c = rgb(0.62, 0.08, 0.07);
                    let r = 0.9 + 0.5 * rng.f32();
                    f.piece(LEAF, 0.5, 0.2, p, &[(p + Vec2::X * r, Vec3::X, c), (p + Vec2::Y * r, Vec3::Y, tone(c, 1.4)), (p - Vec2::X * r, Vec3::Z, c), (p - Vec2::Y * r, Vec3::NEG_Y, tone(c, 0.6))]);
                }
            }
            Grown { mesh: f, center: Vec2::new(0.0, h * 0.8), radius: w, clumps, leaf: look.leaf, tall: h * 2.6, trunk: (0.0, look.leaf) }
        }
        Kind::Reeds | Kind::Grass | Kind::Fern => {
            let (w, tall) = match kind {
                Kind::Reeds => (10.0 + rng.f32() * 12.0, 45.0 + rng.f32() * 40.0),
                Kind::Grass => (13.0 + rng.f32() * 14.0, 17.0 + rng.f32() * 17.0),
                _ => (4.0, 17.0 + rng.f32() * 10.0),
            };
            let blades = if kind == Kind::Fern { 7 + rng.usize(..4) } else { 11 + rng.usize(..9) };
            for k in 0..blades {
                let u = if kind == Kind::Fern { k as f32 / (blades - 1) as f32 * 2.0 - 1.0 } else { sway(rng) };
                let from = Vec2::new(u * w * 0.5, -1.0);
                let long = tall * (0.55 + 0.5 * rng.f32());
                let fan = if kind == Kind::Fern { 1.0 } else { 0.32 };
                let dir = Vec2::from_angle(FRAC_PI_2 - u * fan + 0.12 * sway(rng));
                // A blade bows over to the side it leans to.
                let fall = Vec2::new(dir.x.signum() * (0.1 + dir.x.abs()), -0.55) * long * if kind == Kind::Fern { 0.5 } else { 0.16 };
                let at = |t: f32| from + dir * long * t + fall * t * t;
                let c = look.hue(rng, 0.22);
                let hold = 0.15 + 0.85 * rng.f32();
                let half = if kind == Kind::Reeds { 1.35 } else { 0.75 };
                for (a, b) in [(0.0, 0.4), (0.4, 0.75), (0.75, 1.0)] {
                    let width = |t: f32| half * (1.0 - t).powf(0.6) + 0.12;
                    let side = (at(b) - at(a)).normalize_or(Vec2::Y).perp();
                    let n = |s: f32| (side * s * 0.6 + Vec2::Y * 0.3).extend(0.6);
                    let c = |t: f32| tone(c, 0.5 + 0.65 * t);
                    f.piece(LEAF, hold, 0.8, from, &[(at(a) - side * width(a), n(-1.0), c(a)), (at(b) - side * width(b), n(-1.0), c(b)), (at(b) + side * width(b), n(1.0), c(b)), (at(a) + side * width(a), n(1.0), c(a))]);
                    if kind == Kind::Fern {
                        for i in 0..4 {
                            let t = a + (b - a) * (i as f32 + 0.5) / 4.0;
                            for s in [-1.0, 1.0] {
                                let d = (side * s + (at(b) - at(a)).normalize_or(Vec2::Y) * 0.55).normalize();
                                f.leaf(hold, 1.0, at(t), d, (5.4 * (1.12 - t)).max(1.0), 1.9, (d * 0.5 + Vec2::Y * 0.4).extend(0.6), c(t.max(0.3)));
                            }
                        }
                    }
                }
                if kind == Kind::Reeds && rng.f32() < 0.35 {
                    let brown = rgb(0.27, 0.15, 0.08);
                    let (a, b) = (at(0.78), at(0.97));
                    let side = (b - a).normalize_or(Vec2::Y).perp() * 1.9;
                    f.piece(LEAF, hold, 0.0, from, &[(a - side * 0.8, -side.extend(-0.6), brown), (b - side, -side.extend(-0.6), brown), (b + side, side.extend(0.6), tone(brown, 1.3)), (a + side * 0.8, side.extend(0.6), brown)]);
                } else if kind == Kind::Grass && rng.f32() < 0.6 {
                    for i in 0..4 {
                        let d = Vec2::from_angle(dir.to_angle() + if i % 2 == 0 { 0.6 } else { -0.6 });
                        f.leaf(hold, 0.6, at(0.8 + 0.06 * i as f32), d, 3.4, 1.2, d.extend(0.6), tone(c, 1.2));
                    }
                }
            }
            Grown { mesh: f, center: Vec2::new(0.0, tall * 0.5), radius: w.max(tall * 0.4), clumps: vec![Vec2::Y * tall * 0.4], leaf: look.leaf, tall: tall * 1.15, trunk: (0.0, look.leaf) }
        }
        Kind::Pine => pine(f, rng, &look, height, snowy),
        _ => broadleaf(f, rng, kind, &look, height, snowy),
    }
}

/// Stages of drooping boughs with hanging needles, the lowest first so each stage lies over the one below.
fn pine(mut f: Foliage, rng: &mut Rng, look: &Look, height: f32, snowy: bool) -> Grown {
    let bark = Bark { color: vary(rng, rgb(0.25, 0.17, 0.12), 0.12), birch: false };
    let lean = 0.05 * sway(rng) * height;
    let line = move |y: f32| Vec2::new(lean * (y / height).max(0.0).powi(2), y);
    let base = 3.0 + height * 0.014;
    let width = move |y: f32| (base * (1.0 - y / height)).max(0.6) + 2.4 * (1.0 - y / 9.0).max(0.0).powi(2);
    trunk(&mut f, rng, line, width, height * 0.97, &bark);
    let mut clumps = Vec::new();
    let stages = (height / 11.5) as usize;
    for i in 0..stages {
        let t = i as f32 / (stages - 1) as f32;
        let y = height * (0.17 + 0.8 * t);
        let reach = height * (0.235 * (1.0 - t).powf(0.8) + 0.016) * (0.86 + 0.28 * rng.f32());
        if i % 2 == 0 {
            clumps.push(line(y) + Vec2::X * sway(rng) * reach * 0.5);
        }
        // Three boughs behind, the long ones to both sides, then the short ones towards the eye.
        for (side, far, dark) in [(-0.62, 0.75, 0.55), (0.62, 0.75, 0.55), (-1.0, 1.0, 0.85), (1.0, 1.0, 0.85), (-0.35, 0.62, 1.05), (0.4, 0.66, 1.05)] {
            let long = reach * far * (0.85 + 0.3 * rng.f32());
            let from = line(y + 3.0 * sway(rng));
            let sag = long * (0.34 + 0.16 * (1.0 - t));
            let at = |u: f32| from + Vec2::new(side * long * u, -sag * u + sag * 0.55 * u * u * u);
            if dark < 1.0 {
                f.wood(WOOD, (from, 1.0), (at(0.9), 0.35), tone(bark.color, 0.7));
            }
            let sprays = (long / 2.4).max(3.0) as usize;
            for k in 0..sprays {
                let u = (k as f32 + 0.2 + 0.6 * rng.f32()) / sprays as f32;
                let p = at(u);
                let hang = Vec2::from_angle(-FRAC_PI_2 + side.signum() * (0.35 + 0.75 * u) + 0.3 * sway(rng));
                let size = look.size.x * (1.18 - 0.45 * u) * (0.8 + 0.4 * rng.f32()) * (0.62 + 0.5 * (1.0 - t));
                let shade = dark * (0.62 + 0.5 * u) * (0.8 + 0.35 * t);
                let c = tone(look.hue(rng, 0.18), shade);
                let n = Vec2::new(side * 0.7, 0.35).extend(0.5);
                f.leaf(0.1 + 0.9 * rng.f32(), 0.45, p + Vec2::Y * 1.4, hang, size, size * 0.46, n, c);
                // The lighter needles along the top of the bough.
                let along = Vec2::from_angle(if side > 0.0 { -0.12 } else { PI + 0.12 } + 0.4 * sway(rng));
                f.leaf(0.1 + 0.9 * rng.f32(), 0.45, p + Vec2::Y * 1.2, along, size * 0.8, size * 0.36, (n.truncate() + Vec2::Y * 0.6).extend(0.5), tone(c, 1.28));
            }
            if snowy {
                for (a, b) in [(0.1, 0.42), (0.36, 0.72), (0.66, 1.0)] {
                    if rng.f32() < 0.8 * dark + 0.1 {
                        let deep = 1.5 + 1.8 * rng.f32() * far;
                        snowfall(&mut f, rng, at(a) + Vec2::Y * 1.8, at(b) + Vec2::Y * 1.6, deep);
                    }
                }
            }
        }
    }
    let top = line(height * 0.95);
    for k in 0..5 {
        let d = Vec2::from_angle(FRAC_PI_2 + (k as f32 - 2.0) * 0.34);
        f.leaf(0.5 + 0.5 * rng.f32(), 0.45, top, d, height * 0.055, 2.2, (d * 0.6).extend(0.5), look.leaf);
    }
    Grown { mesh: f, center: Vec2::new(lean * 0.4, height * 0.52), radius: height * 0.34, clumps, leaf: look.leaf, tall: height, trunk: (width(HINGE), bark.color) }
}

fn broadleaf(mut f: Foliage, rng: &mut Rng, kind: Kind, look: &Look, height: f32, snowy: bool) -> Grown {
    let color = match kind {
        Kind::Birch => rgb(0.68, 0.66, 0.6),
        Kind::Bare => vary(rng, rgb(0.3, 0.26, 0.22), 0.12),
        Kind::Maple => vary(rng, rgb(0.27, 0.2, 0.15), 0.1),
        _ => vary(rng, rgb(0.23, 0.18, 0.13), 0.12),
    };
    let bark = Bark { color, birch: kind == Kind::Birch };
    let slim = if kind == Kind::Birch { 0.62 } else { 1.0 };
    let lean = 0.13 * sway(rng) * height;
    let wave = (rng.f32() * TAU, 1.6 + 2.0 * rng.f32());
    let line = move |y: f32| {
        let t = (y / height).max(0.0);
        Vec2::new(lean * t * t + wave.1 * ((t * 7.0 + wave.0).sin() - wave.0.sin()) * t.min(0.3) * 3.0, y)
    };
    let base = (4.2 + height * 0.016) * slim;
    let fork = height * if kind == Kind::Birch { 0.62 } else { 0.42 };
    let width = move |y: f32| base * (1.0 - 0.42 * y / fork) + 3.4 * slim * (1.0 - y / 11.0).max(0.0).powi(2);
    let center = line(height * if kind == Kind::Willow { 0.7 } else { 0.68 });
    let size = match kind {
        Kind::Birch => Vec2::new(height * (0.17 + 0.04 * rng.f32()), height * 0.31),
        Kind::Willow => Vec2::new(height * 0.33, height * 0.2),
        Kind::Bare => Vec2::new(height * (0.27 + 0.08 * rng.f32()), height * 0.28),
        _ => Vec2::new(height * (0.33 + 0.1 * rng.f32()), height * 0.28),
    };
    let (apart, most) = if kind == Kind::Bare { (height * 0.085, 26) } else { (height * 0.1, 23) };
    let clumps = tips(rng, center, size, apart, most);
    trunk(&mut f, rng, line, width, fork, &bark);
    // The first knots go up the trunk, so low branches leave it before the fork.
    let stem: Vec<Vec2> = [0.62, 0.8, 1.0].map(|k| line(fork * k)).to_vec();
    let mut grown = branches(rng, &stem, &clumps, if kind == Kind::Bare { 0.75 } else { 0.85 });
    let whole = width(fork) * 1.02;
    let scale = whole / grown[2].load.sqrt().max(0.1);
    let half = move |load: f32| (load.sqrt() * scale).min(whole).max(0.55);
    let lit = |c: Vec2| ((c - center) / size).y * 0.5 + 0.5;
    let out = |c: Vec2| ((c - center) / size).clamp_length_max(1.0);
    let r = Vec2::splat(height * if kind == Kind::Birch { 0.088 } else { 0.098 });
    let mut order = clumps.clone();
    order.sort_by(|a, b| b.y.total_cmp(&a.y));
    let leafy = kind != Kind::Bare;
    if leafy {
        for c in &order {
            let r = r * (0.9 + 0.3 * rng.f32());
            clump(&mut f, rng, *c, r, out(*c), lit(*c) * 0.7, look, false);
        }
    }
    let last = grown.len();
    if kind == Kind::Bare {
        // Twigs on every branch end.
        for i in stem.len()..last {
            let ends = grown[i].load < 1.2;
            for _ in 0..if ends { 1 + rng.usize(..3) } else { usize::from(rng.f32() < 0.12) } {
                let d = grown[i].at - grown[grown[i].from].at;
                let a = d.to_angle() + 0.95 * sway(rng);
                let to = grown[i].at + Vec2::from_angle(a + (FRAC_PI_2 - a) * 0.15) * height * (0.035 + 0.05 * rng.f32());
                let tip = grown[i].tip;
                grown.push(Branch { at: to, from: i, load: 0.12, tip });
            }
        }
    }
    for b in grown.iter().skip(stem.len()) {
        let a = &grown[b.from];
        let thick = half(b.load);
        let (wa, wb) = (half(a.load).min(thick * 1.25), thick);
        // The end that only carries one clump goes when a blast takes that.
        let (what, pivot) = if b.load < 0.8 { (TWIG, b.tip) } else { (WOOD, (a.at + b.at) * 0.5) };
        f.branch(what, grip(b.tip), pivot, (a.at, wa), (b.at, wb), tone(bark.color, if bark.birch && thick < 1.6 { 0.35 } else { 0.86 }));
        if snowy && (b.at - a.at).normalize_or_zero().y < 0.85 {
            snowfall(&mut f, rng, a.at + Vec2::Y * wa * 0.7, b.at + Vec2::Y * wb * 0.7, 0.9 + 0.5 * thick);
        }
    }
    if leafy {
        for c in &order {
            let shift = Vec2::new(sway(rng), sway(rng)) * r * 0.3;
            clump(&mut f, rng, *c + shift, r * 0.95, out(*c), lit(*c), look, true);
        }
    }
    if kind == Kind::Willow {
        // Long strings of narrow leaves that hang from the crown.
        for c in &order {
            for _ in 0..4 {
                let from = *c + Vec2::new(sway(rng) * r.x, -r.y * 0.3);
                let long = (from.y - height * 0.16).max(20.0) * (0.45 + 0.45 * rng.f32());
                let shade = 0.6 + 0.5 * lit(*c) + 0.12 * sway(rng);
                let side = out(*c).x;
                let at = |t: f32| from + Vec2::new(side * 9.0 * (t * PI * 0.5).sin(), -long * t);
                let steps = (long / 5.0) as usize;
                for k in 0..steps {
                    let t = k as f32 / steps as f32;
                    let d = Vec2::from_angle(-FRAC_PI_2 + 0.6 * if k % 2 == 0 { 1.0 } else { -1.0 } * (0.6 + 0.5 * rng.f32()));
                    f.leaf(0.1 + 0.9 * rng.f32(), 1.0, at(t), d, look.size.x * (1.05 - 0.35 * t), look.size.y, (Vec2::new(side, 0.2) + d * 0.3).extend(0.55), tone(vary(rng, look.leaf, 0.2), shade * (1.05 - 0.25 * t)));
                }
            }
        }
    }
    Grown { mesh: f, center, radius: size.x.max(size.y), clumps, leaf: if leafy { look.leaf } else { bark.color }, tall: height, trunk: (width(HINGE), bark.color) }
}

// ---- The living field.

fn grow(
    mut commands: Commands,
    sim: Res<Sim>,
    daylight: Res<Daylight>,
    weather: Res<Weather>,
    mut grown: Local<Option<(u64, u32)>>,
    old: Query<Entity, Or<(With<Plant>, With<Timber>)>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<LeafMaterial>>,
) {
    let map = &sim.0.map;
    let before = grown.replace((map.seed, map.revision));
    if before.is_some_and(|(seed, revision)| seed == map.seed && revision <= map.revision) {
        return;
    }
    for e in &old {
        commands.entity(e).despawn();
    }
    let mut spawn = |rng: &mut Rng, kind: Kind, biome: Biome, base: Vec2, height: f32, tree: Option<u16>, depth: f32| {
        let grown = plant(rng, kind, biome, height);
        let mut data = LeafData {
            sun: daylight.sun().extend(daylight.night),
            sky: daylight.sky().extend(weather.wind),
            shape: Vec4::new(grown.tall, 0.0, 0.0, 0.0),
            fire: Vec4::ZERO,
            holes: [Vec4::ZERO; HOLES],
            light: [Vec4::ZERO; 2],
        };
        let plant = Plant { kind, base, center: grown.center, radius: grown.radius, clumps: grown.clumps, leaf: Vec3::new(grown.leaf.red, grown.leaf.green, grown.leaf.blue), lean: 0.0, lean_vel: 0.0, ruffle: 0.0, burnt: 0.0 };
        // What earlier shells did to it, for a player who joins late.
        for h in map.hits.iter().filter(|h| h.radius > 10.0 && plant.distance(h.pos) < plant.radius + 60.0) {
            tear(&mut data, h.pos - base, h.radius * 1.4);
        }
        let mut entity = commands.spawn((Mesh2d(meshes.add(grown.mesh.mesh())), MeshMaterial2d(materials.add(LeafMaterial { data })), Transform::from_translation(base.extend(depth)), plant));
        if let Some(tree) = tree {
            entity.insert((Timber { tree, age: 0.0 }, Stump { half: grown.trunk.0, bark: grown.trunk.1 }));
        }
    };
    for (i, tree) in map.structure.trees.iter().enumerate() {
        let mut rng = Rng::with_seed(map.seed ^ 0x7AEE ^ (i as u64) << 20);
        let kind = match tree.kind {
            TreeKind::Broadleaf if tree.biome == Biome::Marsh => Kind::Willow,
            TreeKind::Broadleaf if rng.f32() < 0.3 => Kind::Birch,
            TreeKind::Broadleaf => Kind::Oak,
            TreeKind::Autumn => Kind::Maple,
            TreeKind::Pine => Kind::Pine,
            TreeKind::Bare => Kind::Bare,
        };
        let depth = z::BACKDROPS + 2.0 + rng.f32();
        spawn(&mut rng, kind, tree.biome, tree.foot, tree.height, Some(i as u16), depth);
        if matches!(tree.biome, Biome::Autumn | Biome::Marsh) {
            for _ in 0..rng.usize(..3) {
                let x = tree.foot.x + sway(&mut rng) * 46.0;
                spawn(&mut rng, Kind::Fern, tree.biome, Vec2::new(x, map.ground_height(x) - 2.0), 0.0, None, depth + 0.02);
            }
        }
    }
    let mut rng = Rng::with_seed(map.seed ^ 0xB054);
    for x in spots(map, &mut rng, (110.0, 330.0), 40.0) {
        let biome = pick(map, &mut rng, x);
        let kind = match (biome, rng.f32()) {
            (Biome::Winter, r) if r < 0.4 => continue,
            (Biome::Steppe, r) if r < 0.75 => Kind::Grass,
            (Biome::Marsh, r) if r < 0.8 => Kind::Reeds,
            (Biome::Winter, r) if r < 0.75 => Kind::Pine,
            (Biome::Autumn, r) if r < 0.3 => [Kind::Birch, Kind::Maple, Kind::Pine][rng.usize(..3)],
            _ => Kind::Bush,
        };
        // Young trees, too thin to stop anything.
        if !kind.low() {
            let base = Vec2::new(x, map.ground_height(x) - 2.0);
            let (height, depth) = (58.0 + 42.0 * rng.f32(), z::BACKDROPS + 1.2 + rng.f32() * 0.7);
            spawn(&mut rng, kind, biome, base, height, None, depth);
            continue;
        }
        // Most bushes stand behind the fighters. Low ones in front hide a crouching soldier, not a standing one.
        let depth = if rng.f32() < 0.3 { z::SOLDIERS + 1.2 } else { z::BACKDROPS + 4.0 + rng.f32() };
        let base = |x: f32| Vec2::new(x, map.ground_height(x) - 2.0);
        spawn(&mut rng, kind, biome, base(x), 0.0, None, depth);
        // Reeds and grass grow in beds of a few clumps.
        if matches!(kind, Kind::Reeds | Kind::Grass) {
            for k in 1..2 + rng.usize(..3) {
                let x = x + k as f32 * (18.0 + rng.f32() * 16.0);
                spawn(&mut rng, kind, biome, base(x), 0.0, None, depth + 0.01 * k as f32);
            }
        }
    }
}

/// The trunk where it will break, for the stump it leaves.
#[derive(Component)]
struct Stump {
    half: f32,
    bark: LinearRgba,
}

/// Tears a bare spot at `at`, from the foot. Close ones grow together, and the smallest gives way when all are used.
fn tear(data: &mut LeafData, at: Vec2, r: f32) {
    let near = data.holes.iter().position(|h| h.z > 0.0 && h.truncate().truncate().distance(at) < (h.z + r) * 0.45);
    if let Some(h) = near.map(|i| &mut data.holes[i]) {
        h.z = (h.z * h.z + r * r).sqrt().min(90.0).max(h.z);
        return;
    }
    let least = data.holes.iter_mut().min_by(|a, b| a.z.total_cmp(&b.z)).unwrap();
    if least.z < r {
        *least = at.extend(r).extend(0.0);
    }
}

/// Bullets through the leaves and soldiers walking through bushes shake them and knock leaves off. A blast strips the side
/// it hits, breaks the branches there and can set a dry tree on fire.
#[allow(clippy::too_many_arguments)]
fn disturb(
    mut commands: Commands,
    sim: Res<Sim>,
    weather: Res<Weather>,
    mut events: MessageReader<SimEvent>,
    mut shed: MessageWriter<Shed>,
    mut scatter: MessageWriter<Scatter>,
    mut plants: Query<(Entity, &mut Plant, &MeshMaterial2d<LeafMaterial>, Option<&Timber>)>,
    mut materials: ResMut<Assets<LeafMaterial>>,
    camera: Single<&Transform, With<MainCamera>>,
    mut last: Local<HashMap<u32, Vec2>>,
    time: Res<Time>,
) {
    let dt = time.delta_secs().min(0.05);
    let world = &sim.0;
    let blasts: Vec<Vec2> = events.read().filter_map(|SimEvent(e)| if let Event::Explosion { pos, .. } | Event::StrikeLanded { pos } = *e { Some(pos) } else { None }).collect();
    let mut burning = plants.iter().filter(|p| p.1.burnt > 0.0).count();
    for (entity, mut p, material, timber) in &mut plants {
        let standing = timber.is_none_or(|t| t.age == 0.0);
        let leaf = p.leaf;
        let mut drop = |at: Vec2, spread: f32, vel: Vec2, count: usize| {
            for _ in 0..count {
                let off = Vec2::new(fastrand::f32() - 0.5, fastrand::f32() - 0.5) * 2.0 * spread;
                shed.write(Shed { at: at + off, vel: vel * (0.3 + 0.9 * fastrand::f32()) + off, color: leaf * (0.8 + 0.6 * fastrand::f32()) });
            }
        };
        let leafy = p.kind != Kind::Bare && p.burnt < p.radius;
        for &at in &blasts {
            let d = p.distance(at) - p.radius * 0.55;
            if d > BLAST_REACH || !standing {
                continue;
            }
            let near = (1.0 - d.max(0.0) / BLAST_REACH).clamp(0.0, 1.0);
            let away = p.base + p.center - at;
            if timber.is_none() && at.distance(p.base) < 46.0 {
                if !p.kind.low() {
                    let push = Vec2::new(away.x.signum() * 160.0, 220.0);
                    scatter.write(Scatter { kind: ScatterKind::Splinters(Vec3::new(0.2, 0.14, 0.08)), min: p.base - Vec2::X * 6.0, max: p.base + Vec2::new(6.0, p.center.y), push });
                }
                drop(p.base + p.center, p.radius * 0.6, away.normalize_or(Vec2::Y) * 260.0, 14);
                commands.entity(entity).despawn();
                break;
            }
            if let Some(mut m) = materials.get_mut(&material.0) {
                let data = &mut m.data;
                data.fire.w = (data.fire.w + 0.3 * near * near).min(0.92);
                if d < 40.0 {
                    tear(data, at - p.base, 50.0);
                }
                if p.kind.burns() && p.burnt == 0.0 && burning < MAX_BURNING && d < 60.0 && weather.rain < 0.3 && fastrand::f32() < 0.4 {
                    let from = p.clumps.iter().copied().min_by(|a, b| (p.base + *a).distance(at).total_cmp(&(p.base + *b).distance(at))).unwrap_or(p.center);
                    (data.fire.x, data.fire.y) = (from.x, from.y);
                    p.burnt = 1.0;
                    burning += 1;
                }
            }
            if leafy {
                drop(p.base + p.center, p.radius * 0.8, away.normalize_or(Vec2::Y) * 240.0 * near, (34.0 * near) as usize);
            }
            if d < 40.0 && !p.kind.low() {
                let mid = at.lerp(p.base + p.center, 0.5);
                scatter.write(Scatter { kind: ScatterKind::Splinters(Vec3::new(0.2, 0.14, 0.08)), min: mid - 20.0, max: mid + 20.0, push: away.normalize_or(Vec2::Y) * 200.0 });
            }
            p.lean_vel += away.x.signum() * 2.6 * near;
            p.ruffle += 1.4 * near;
        }
        for b in &world.bullets {
            let Some(&from) = last.get(&b.id) else { continue };
            let d = b.pos - from;
            let middle = p.base + p.center;
            let t = ((middle - from).dot(d) / d.length_squared().max(1.0)).clamp(0.0, 1.0);
            let at = from + d * t;
            if !standing || !leafy || at.distance(middle) > p.radius * 0.9 {
                continue;
            }
            p.lean_vel += d.x.signum() * if p.kind.low() { 0.9 } else { 0.05 };
            p.ruffle = (p.ruffle + 0.12).min(0.8);
            drop(at, 5.0, b.vel.normalize_or_zero() * 80.0, 1 + fastrand::usize(..3));
            if let Some(mut m) = materials.get_mut(&material.0) {
                tear(&mut m.data, at - p.base, 6.0 + 3.0 * fastrand::f32());
            }
        }
        if p.kind.low() {
            for s in world.soldiers.iter().filter(|s| s.alive && s.vel.x.abs() > 40.0) {
                if (s.pos.x - p.base.x).abs() < p.radius && (s.pos.y - p.base.y).abs() < 20.0 {
                    p.lean_vel += s.vel.x * 0.05 * dt;
                    p.ruffle = p.ruffle.max(0.25);
                    if fastrand::f32() < 0.03 {
                        drop(p.base + p.center, p.radius * 0.5, Vec2::new(s.vel.x * 0.3, 40.0), 1);
                    }
                }
            }
        } else if leafy && p.kind != Kind::Pine && (p.base.x - camera.translation.x).abs() < 1100.0 && fastrand::f32() < dt * (0.12 + 0.5 * weather.wind) {
            drop(p.base + p.center, p.radius * 0.7, Vec2::ZERO, 1);
        }
    }
    *last = world.bullets.iter().map(|b| (b.id, b.pos)).collect();
}

/// The fire eats through the crown from where it began, with flames where it is now.
fn burn(time: Res<Time>, weather: Res<Weather>, mut fires: ResMut<TreeFires>, mut plants: Query<(&mut Plant, &Transform, &MeshMaterial2d<LeafMaterial>)>, mut materials: ResMut<Assets<LeafMaterial>>) {
    fires.0.clear();
    let dt = time.delta_secs().min(0.05);
    for (mut p, tf, material) in plants.iter_mut().filter(|p| p.0.burnt > 0.0) {
        let whole = p.radius * 2.6 + 40.0;
        if p.burnt > whole {
            continue;
        }
        p.burnt += dt * BURN_SPEED * (0.7 + 0.8 * weather.wind) * if p.kind.low() { 0.6 } else { 1.0 };
        let Some(mut m) = materials.get_mut(&material.0) else { continue };
        m.data.fire.z = p.burnt;
        let from = m.data.fire.truncate().truncate();
        let front = p.clumps.iter().map(|c| (*c, p.burnt - c.distance(from))).filter(|c| (-8.0..58.0).contains(&c.1));
        for (k, (at, deep)) in front.take(7).enumerate() {
            let power = ((deep + 8.0) / 18.0).min(1.0) * ((58.0 - deep) / 34.0).min(1.0);
            let at = tf.transform_point(at.extend(0.0)).truncate();
            let size = if p.kind.low() { Vec2::new(24.0, 40.0) } else { Vec2::new(34.0, 66.0) };
            fires.0.push(Fire { at: at - Vec2::Y * 10.0, size: size * (0.35 + 0.65 * power), seed: p.base.x * 0.01 + k as f32 * 3.7, light: if k == 0 { 420.0 * power } else { 0.0 }, smoke: if k == 0 { 480.0 } else { 0.0 }, barrel: None });
        }
    }
}

/// Springs back from pushes, and takes the light of the day and of what flashes near by.
#[allow(clippy::type_complexity)]
fn light(
    time: Res<Time>,
    daylight: Res<Daylight>,
    weather: Res<Weather>,
    scene: Res<SceneLights>,
    camera: Single<(&Transform, &Projection), With<MainCamera>>,
    mut plants: Query<(&mut Plant, &Transform, &MeshMaterial2d<LeafMaterial>)>,
    mut materials: ResMut<Assets<LeafMaterial>>,
) {
    let dt = time.delta_secs().min(0.05);
    let half = if let Projection::Orthographic(o) = camera.1 { o.area.width() * 0.5 } else { return };
    for (mut p, tf, material) in &mut plants {
        let accel = -60.0 * p.lean - 7.0 * p.lean_vel;
        p.lean_vel += accel * dt;
        p.lean = (p.lean + p.lean_vel * dt).clamp(-0.3, 0.3);
        p.ruffle *= (-1.8 * dt).exp();
        let Some(now) = materials.get(&material.0).map(|m| m.data) else { continue };
        let mut data = now;
        data.sun = daylight.sun().extend(daylight.night);
        data.sky = daylight.sky().extend((weather.wind * 20.0).round() / 20.0);
        // In steps, so a plant at rest is not sent to the GPU again.
        data.shape.y = (p.lean * 400.0).round() / 400.0;
        data.shape.z = (p.ruffle * 40.0).round() / 40.0;
        let middle = p.base + p.center;
        if (middle.x - camera.0.translation.x).abs() < half + p.radius {
            let near = scene.brightest::<1>(middle)[0].filter(|l| l.0.distance(middle) < l.1 + p.radius);
            data.light = near.map_or([Vec4::ZERO; 2], |(at, r, c)| {
                let own = tf.rotation.inverse() * (at.extend(0.0) - tf.translation.truncate().extend(0.0));
                [Vec4::new(own.x.round(), own.y.round(), r, 0.0), ((c * 10.0).round() / 10.0).extend(0.0)]
            });
        }
        if data != now
            && let Some(mut m) = materials.get_mut(&material.0)
        {
            m.data = data;
        }
    }
}

/// Trees that break go over, lie there as a log or lean on a house, and burst when the log does.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn timber(
    mut commands: Commands,
    sim: Res<Sim>,
    time: Res<Time>,
    mut timbers: Query<(Entity, &mut Timber, &mut Transform, &MeshMaterial2d<LeafMaterial>, &Plant, &Stump)>,
    mut fresh: Local<bool>,
    mut scatter: MessageWriter<Scatter>,
    mut shed: MessageWriter<Shed>,
    mut noise: MessageWriter<Noise>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<LeafMaterial>>,
) {
    let dt = time.delta_secs().min(0.05);
    let map: &Map = &sim.0.map;
    if timbers.is_empty() {
        *fresh = true;
        return;
    }
    // Trees that fell before this player came lie there already.
    let joined = std::mem::take(&mut *fresh);
    for (entity, mut timber, mut tf, material, plant, foot) in &mut timbers {
        let Some(tree) = map.structure.trees.get(timber.tree as usize) else { continue };
        if tree.stage == Stage::Standing {
            continue;
        }
        let wood = Vec3::new(0.12, 0.085, 0.05);
        let middle = tree.foot + Vec2::new(tree.dir * tree.height * 0.4, 14.0);
        if timber.age == 0.0 {
            let mut rng = Rng::with_seed(timber.tree as u64);
            if let Some(m) = materials.get(&material.0) {
                let mut left = m.clone();
                (left.data.fire, left.data.holes, left.data.shape.y) = (Vec4::ZERO, [Vec4::ZERO; HOLES], 0.0);
                let stump = (Mesh2d(meshes.add(stump(&mut rng, foot.half, foot.bark).mesh())), MeshMaterial2d(materials.add(left)), Transform::from_translation(tree.foot.extend(z::BACKDROPS + 3.2)));
                commands.spawn((stump, Timber { tree: u16::MAX, age: 0.0 }));
            }
            if let Some(mut m) = materials.get_mut(&material.0) {
                m.data.shape.w = 1.0;
            }
            if !joined {
                let at = tree.foot + Vec2::Y * HINGE;
                for push in [Vec2::new(-tree.dir * 130.0, 190.0), Vec2::new(tree.dir * 160.0, 240.0)] {
                    scatter.write(Scatter { kind: ScatterKind::Splinters(wood * 1.6), min: at - 10.0, max: at + 12.0, push });
                }
                noise.write(Noise { kind: NoiseKind::Crack, pos: at, volume: 1.0 });
            }
        }
        let before = timber.age;
        timber.age += if joined { 60.0 } else { dt };
        let raw = |age: f32| (tilt(tree.height, age) * (age / 0.12).min(1.0)).min(tree.rest);
        let mut angle = raw(timber.age);
        if angle >= tree.rest {
            // It bounces once on its branches.
            let since = timber.age - kickback_sim::collapse::tilt_seconds(tree.height, tree.rest);
            angle -= 0.09 * (-5.0 * since).exp() * (since * 11.0).sin().abs();
            if raw(before) < tree.rest {
                // Half of its leaves stay where it hits the ground.
                if let Some(mut m) = materials.get_mut(&material.0) {
                    m.data.fire.w = (m.data.fire.w + 0.4).min(0.92);
                }
                if !joined {
                    scatter.write(Scatter { kind: ScatterKind::Dust, min: middle - Vec2::new(tree.height * 0.35, 12.0), max: middle + Vec2::new(tree.height * 0.35, 6.0), push: Vec2::new(tree.dir * 40.0, 0.0) });
                    scatter.write(Scatter { kind: ScatterKind::Splinters(wood), min: middle - 30.0, max: middle + 30.0, push: Vec2::Y * 120.0 });
                    noise.write(Noise { kind: NoiseKind::Thud, pos: middle, volume: 1.0 });
                    for _ in 0..if plant.kind == Kind::Bare || plant.burnt > plant.radius { 0 } else { 60 } {
                        let at = tf.transform_point((plant.center + Vec2::new(fastrand::f32() - 0.5, fastrand::f32() - 0.5) * 1.6 * plant.radius).extend(0.0)).truncate();
                        shed.write(Shed { at: at.max(Vec2::new(f32::MIN, map.ground_height(at.x))), vel: Vec2::new(tree.dir * 60.0, 60.0 + 160.0 * fastrand::f32()), color: plant.leaf * (0.8 + 0.6 * fastrand::f32()) });
                    }
                }
            }
        }
        let hinge = tree.foot + Vec2::Y * HINGE;
        let at = hinge + Vec2::from_angle(-tree.dir * angle).rotate(tree.foot - hinge);
        (tf.translation.x, tf.translation.y) = (at.x, at.y);
        tf.rotation = Quat::from_rotation_z(-tree.dir * angle);
        if tree.stage == Stage::Gone && tree.rest > 1.1 {
            tf.translation.z = z::SOLDIERS - 1.4;
            // The log is solid until something breaks it.
            if !map.platforms.iter().any(|p| p.part == Part::Tree(timber.tree)) {
                let half = Vec2::new(tree.height * 0.3, 10.0);
                scatter.write(Scatter { kind: ScatterKind::Splinters(wood), min: middle - half, max: middle + half, push: Vec2::Y * 200.0 });
                noise.write(Noise { kind: NoiseKind::Crack, pos: middle, volume: 0.8 });
                commands.entity(entity).despawn();
            }
        }
    }
}
