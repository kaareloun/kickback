//! The machine halls, walkways and concrete islands of the rail yard and the dam. Nothing breaks them, so they are
//! built once per map. Client only.

use bevy::{camera::visibility::NoFrustumCulling, prelude::*};
use kickback_sim::{
    decks::{Deck, DeckKind},
    map::{Map, Material, Part},
    place::Place,
    train::RAIL,
    works::Hall,
};

use crate::{
    Sim,
    fx::{Batch, empty_mesh, srgb, tone},
    lighting::{PropMaterial, WritesDepth},
    works::{Pen, dark, hazard},
    z,
};

pub struct HallPlugin;

impl Plugin for HallPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, setup).add_systems(Update, build);
    }
}

#[derive(Component)]
struct HallMesh;

fn setup(mut commands: Commands, mut meshes: ResMut<Assets<Mesh>>, mut props: ResMut<Assets<PropMaterial>>) {
    commands.spawn((
        HallMesh,
        Mesh2d(meshes.add(empty_mesh())),
        MeshMaterial2d(props.add(PropMaterial { base: ColorMaterial::default(), extension: WritesDepth {} })),
        Transform::from_xyz(0.0, 0.0, z::BACKDROPS + 0.4),
        NoFrustumCulling,
    ));
}

fn build(sim: Res<Sim>, mesh: Single<&Mesh2d, With<HallMesh>>, mut meshes: ResMut<Assets<Mesh>>, mut seed: Local<Option<u64>>) {
    let map = &sim.0.map;
    if *seed == Some(map.seed) {
        return;
    }
    *seed = Some(map.seed);
    let Some(mut mesh) = meshes.get_mut(&mesh.0) else { return };
    let mut b = Batch::default();
    let dam = Place::of(map.seed) == Place::Dam;
    for h in &map.halls {
        hall(&mut b, h, dam);
    }
    for p in map.platforms.iter().filter(|p| p.part == Part::Works && p.material == Material::Concrete) {
        let low = p.points.iter().copied().reduce(Vec2::min).unwrap();
        let high = p.points.iter().copied().reduce(Vec2::max).unwrap();
        plinth(&mut b, Vec2::new((low.x + high.x) * 0.5, low.y + 10.0));
    }
    for d in map.decks.iter().filter(|d| d.kind == DeckKind::Catwalk) {
        match map.halls.iter().find(|h| d.a > h.min.x && d.b < h.max.x) {
            Some(h) => {
                let mut x = d.a + 30.0;
                while x < d.b {
                    b.bar(Vec2::new(x, d.y - 8.0), Vec2::new(x, h.max.y - 16.0), 2.0, srgb(0.16, 0.165, 0.17));
                    x += 118.0;
                }
            }
            None => legs(&mut b, map, d),
        }
        walkway(&mut b, d);
    }
    b.write(&mut mesh);
}

fn pen(b: &mut Batch, at: Vec2) -> Pen<'_> {
    Pen { batch: b, at, rot: Vec2::X, side: 1.0 }
}

/// Steel grating on a beam, with a yellow handrail behind it.
fn walkway(b: &mut Batch, d: &Deck) {
    let (w, steel, yellow) = (d.b - d.a, srgb(0.27, 0.28, 0.29), srgb(0.62, 0.46, 0.12));
    let mut p = pen(b, Vec2::new(d.a, d.y));
    for k in 0..=(w / 40.0) as usize {
        p.line((k as f32 * 40.0, 0.0), (k as f32 * 40.0, 37.0), 2.4, tone(yellow, 0.5));
    }
    p.line((0.0, 20.0), (w, 20.0), 1.8, tone(yellow, 0.6));
    p.line((0.0, 37.0), (w, 37.0), 3.0, tone(yellow, 0.85));
    p.line((0.0, 38.0), (w, 38.0), 1.0, tone(yellow, 1.5));
    p.face([(0.0, -20.0), (w, -20.0), (w, -8.0), (0.0, -8.0)], tone(steel, 0.35), tone(steel, 0.55));
    p.face([(0.0, -21.5), (w, -21.5), (w, -19.0), (0.0, -19.0)], tone(steel, 0.8), tone(steel, 0.8));
    p.face([(0.0, -8.0), (w, -8.0), (w, 0.0), (0.0, 0.0)], tone(steel, 0.45), tone(steel, 0.6));
    for k in 0..(w / 8.0) as usize {
        let x = k as f32 * 8.0;
        p.face([(x + 2.0, -6.6), (x + 6.0, -6.6), (x + 6.0, -2.8), (x + 2.0, -2.8)], dark(), tone(dark(), 0.6));
    }
    p.face([(0.0, -1.8), (w, -1.8), (w, 0.0), (0.0, 0.0)], tone(steel, 1.7), tone(steel, 2.1));
}

/// What holds up one end of a bay over the valley: a concrete pier, or a steel frame for the upper walkway.
fn legs(b: &mut Batch, map: &Map, d: &Deck) {
    let (ground, steel) = (map.ground_height(d.a), srgb(0.24, 0.25, 0.26));
    let mut p = pen(b, Vec2::new(d.a, 0.0));
    if d.y > RAIL {
        for s in [-1.0, 1.0] {
            p.line((s * 17.0, RAIL), (s * 9.0, d.y - 20.0), 5.0, tone(steel, 0.8));
        }
        for k in 0..3 {
            let (y0, y1) = (RAIL + 4.0 + k as f32 * 41.0, RAIL + 45.0 + k as f32 * 41.0);
            let (w0, w1) = (17.0 - k as f32 * 2.5, 14.5 - k as f32 * 2.5);
            p.line((-w0, y0), (w1, y1), 2.2, tone(steel, 0.65));
            p.line((w0, y0), (-w1, y1), 2.2, tone(steel, 0.5));
            p.line((-w1, y1), (w1, y1), 2.6, tone(steel, 0.75));
        }
    } else if d.y - ground > 60.0 {
        let c = srgb(0.36, 0.37, 0.36);
        p.face([(-19.0, ground - 20.0), (19.0, ground - 20.0), (15.0, d.y - 34.0), (-15.0, d.y - 34.0)], tone(c, 0.42), tone(c, 0.8));
        p.face([(-19.0, ground - 20.0), (-11.0, ground - 20.0), (-9.0, d.y - 34.0), (-15.0, d.y - 34.0)], tone(c, 0.6), tone(c, 1.15));
        p.face([(-15.0, d.y - 34.0), (15.0, d.y - 34.0), (34.0, d.y - 20.0), (-34.0, d.y - 20.0)], tone(c, 0.7), tone(c, 1.0));
        for k in 1..4 {
            let y = ground + k as f32 * 44.0;
            p.line((-17.0, y), (17.0, y), 1.4, tone(c, 0.4));
        }
        // Where the river stood in wet years.
        p.face([(-18.5, ground - 4.0), (18.5, ground - 4.0), (18.0, ground + 30.0), (-18.0, ground + 30.0)], srgb(0.1, 0.13, 0.09), srgb(0.2, 0.24, 0.17));
    }
}

fn plinth(b: &mut Batch, foot: Vec2) {
    let c = srgb(0.38, 0.39, 0.38);
    let mut p = pen(b, foot);
    p.face([(-151.0, -10.0), (151.0, -10.0), (151.0, 0.0), (-151.0, 0.0)], tone(c, 0.3), tone(c, 0.45));
    p.face([(-150.0, 0.0), (150.0, 0.0), (86.0, 84.0), (-86.0, 84.0)], tone(c, 0.5), tone(c, 0.95));
    p.face([(-150.0, 0.0), (-120.0, 0.0), (-66.0, 84.0), (-86.0, 84.0)], tone(c, 0.7), tone(c, 1.25));
    for k in 1..4 {
        let (y, w) = (k as f32 * 21.0, 150.0 - k as f32 * 16.0);
        p.line((-w, y), (w, y), 1.3, tone(c, 0.38));
    }
    for x in [-64.0, 0.0, 64.0] {
        p.line((x * 1.5, 0.0), (x, 78.0), 1.3, tone(c, 0.38));
    }
    p.face([(-146.0, 0.0), (146.0, 0.0), (126.0, 26.0), (-126.0, 26.0)], srgb(0.1, 0.13, 0.09), tone(c, 0.68));
    hazard(&mut p, -84.0, 72.0, 84.0, 80.0);
    p.face([(-90.0, 79.0), (90.0, 79.0), (90.0, 84.0), (-90.0, 84.0)], tone(c, 0.9), tone(c, 1.6));
}

fn hall(b: &mut Batch, h: &Hall, dam: bool) {
    let (w, tall) = (h.max.x - h.min.x, h.max.y - h.min.y);
    let steel = if dam { srgb(0.22, 0.29, 0.31) } else { srgb(0.3, 0.2, 0.15) };
    let mut p = pen(b, h.min);
    // The lower wall: tiles at the dam, tarred boards in the repair shop.
    let (low, high) = if dam { (srgb(0.1, 0.17, 0.18), srgb(0.16, 0.26, 0.27)) } else { (srgb(0.08, 0.06, 0.055), srgb(0.15, 0.105, 0.09)) };
    p.face([(20.0, 0.0), (w - 20.0, 0.0), (w - 20.0, 62.0), (20.0, 62.0)], low, high);
    p.face([(20.0, 60.0), (w - 20.0, 60.0), (w - 20.0, 63.5), (20.0, 63.5)], tone(high, 1.7), tone(high, 1.7));
    for k in 0..(w / 22.0) as usize - 1 {
        let x = 26.0 + k as f32 * 22.0;
        p.line((x, 0.0), (x, 60.0), 1.0, tone(low, 0.7));
    }
    // Columns between the windows, the crane beam on them and the roof trusses.
    let posts = (w / 150.0) as usize;
    for k in 0..=posts {
        let x = 26.0 + k as f32 * (w - 52.0) / posts as f32;
        p.face([(x - 8.0, 0.0), (x + 8.0, 0.0), (x + 8.0, tall - 14.0), (x - 8.0, tall - 14.0)], tone(steel, 0.4), tone(steel, 0.55));
        p.face([(x - 8.0, 0.0), (x - 4.5, 0.0), (x - 4.5, tall - 14.0), (x - 8.0, tall - 14.0)], tone(steel, 0.8), tone(steel, 1.1));
        p.face([(x + 4.5, 0.0), (x + 8.0, 0.0), (x + 8.0, tall - 14.0), (x + 4.5, tall - 14.0)], tone(steel, 0.6), tone(steel, 0.8));
        p.face([(x - 11.0, 0.0), (x + 11.0, 0.0), (x + 11.0, 9.0), (x - 11.0, 9.0)], tone(steel, 0.5), tone(steel, 0.9));
    }
    let rail = tall - 62.0;
    p.plate(20.0, rail - 8.0, w - 20.0, rail, tone(steel, 0.8));
    p.line((20.0, tall - 48.0), (w - 20.0, tall - 48.0), 3.4, tone(steel, 0.75));
    for k in 0..(w / 36.0) as usize {
        let (x, up) = (22.0 + k as f32 * 36.0, k % 2 == 0);
        let (y0, y1) = if up { (tall - 48.0, tall - 16.0) } else { (tall - 16.0, tall - 48.0) };
        p.line((x, y0), ((x + 36.0).min(w - 20.0), y1), 2.6, tone(steel, 0.6));
    }
    // The crane on its rails, with a load on the hook.
    let at = w * 0.44;
    p.plate(at - 52.0, rail, at + 52.0, rail + 13.0, srgb(0.6, 0.43, 0.1));
    hazard(&mut p, at - 50.0, rail + 2.0, at - 22.0, rail + 11.0);
    p.plate(at - 14.0, rail - 14.0, at + 14.0, rail, tone(dark(), 1.8));
    for x in [-4.0, 4.0] {
        p.line((at + x, rail - 14.0), (at + x * 0.4, rail - 46.0), 1.3, tone(dark(), 1.6));
    }
    p.plate(at - 6.0, rail - 56.0, at + 6.0, rail - 46.0, srgb(0.6, 0.43, 0.1));
    p.line((at, rail - 56.0), (at, rail - 64.0), 3.0, dark());
    for k in 1..=3 {
        machine(&mut p, w * k as f32 / 4.0, dam);
    }
    // Pipes along the wall, a switchboard and its lamps.
    for (y, c) in [(74.0, srgb(0.34, 0.16, 0.1)), (84.0, srgb(0.2, 0.25, 0.27))] {
        p.line((20.0, y), (w - 20.0, y), 5.0, tone(c, 0.75));
        p.line((20.0, y + 1.6), (w - 20.0, y + 1.6), 1.2, tone(c, 1.7));
    }
    for (k, x) in [w * 0.375 - 26.0, w * 0.375 + 26.0, w * 0.875].into_iter().enumerate() {
        let c = srgb(0.3, 0.34, 0.33);
        p.plate(x - 21.0, 0.0, x + 21.0, 78.0, tone(c, 0.7));
        for (dx, dy) in [(-11.0, 62.0), (0.0, 62.0), (11.0, 62.0), (-11.0, 47.0), (0.0, 47.0), (11.0, 47.0)] {
            p.batch.solid(h.min + Vec2::new(x + dx, dy), Vec2::splat(7.5), 0.0, srgb(0.7, 0.68, 0.58));
            let turn = Vec2::from_angle(0.5 + (k as f32 * 1.7 + dx * 0.3 + dy).sin().abs() * 2.0) * 3.0;
            p.line((x + dx, dy - 2.0), (x + dx + turn.x, dy - 2.0 + turn.y), 1.0, dark());
        }
        for (i, dx) in [-12.0, -4.0, 4.0, 12.0].into_iter().enumerate() {
            let lit = if i == 3 { Vec4::new(2.6, 0.3, 0.12, 1.0) } else { Vec4::new(0.35, 1.7, 0.6, 1.0) };
            p.batch.solid(h.min + Vec2::new(x + dx, 33.0), Vec2::splat(3.4), 0.785, lit);
        }
    }
    // The ends of the walls over the doors.
    for x in [0.0, w - 20.0] {
        hazard(&mut p, x, 116.0, x + 20.0, 125.0);
    }
    // The roof: a deep steel edge, then what stands on it.
    p.face([(-16.0, tall - 14.0), (w + 16.0, tall - 14.0), (w + 16.0, tall), (-16.0, tall)], tone(steel, 0.4), tone(steel, 0.9));
    for k in 0..(w / 13.0) as usize {
        p.line((-10.0 + k as f32 * 13.0, tall - 13.0), (-10.0 + k as f32 * 13.0, tall - 2.0), 1.2, tone(steel, 0.35));
    }
    p.face([(-18.0, tall - 2.4), (w + 18.0, tall - 2.4), (w + 18.0, tall), (-18.0, tall)], tone(steel, 1.7), tone(steel, 1.7));
    if dam {
        for k in 0..6 {
            bushing(&mut p, w * (0.1 + 0.16 * k as f32), tall);
        }
    } else {
        let teeth = (w / 94.0) as usize;
        for k in 0..teeth {
            let (x, glass) = (k as f32 * w / teeth as f32, srgb(0.5, 0.56, 0.6));
            let wide = w / teeth as f32;
            p.face([(x + 9.0, tall), (x + wide, tall), (x + 10.0, tall + 52.0), (x + 9.0, tall + 52.0)], srgb(0.06, 0.065, 0.08), srgb(0.13, 0.135, 0.155));
            p.face([(x, tall), (x + 9.0, tall), (x + 10.0, tall + 53.0), (x + 5.0, tall + 53.0)], tone(glass, 0.35), tone(glass, 0.9));
        }
    }
}

/// A generator at the dam, a boiler in the repair shop. The sim gives both the same shape.
fn machine(p: &mut Pen, x: f32, dam: bool) {
    let c = if dam { srgb(0.16, 0.34, 0.33) } else { srgb(0.2, 0.2, 0.21) };
    let ink = tone(c, 0.3);
    p.face([(x - 43.5, 0.0), (x + 43.5, 0.0), (x + 37.5, 35.0), (x - 37.5, 35.0)], ink, ink);
    p.face([(x - 37.5, 33.0), (x + 37.5, 33.0), (x + 19.0, 47.4), (x - 19.0, 47.4)], ink, ink);
    p.face([(x - 42.0, 0.0), (x + 42.0, 0.0), (x + 36.0, 34.0), (x - 36.0, 34.0)], tone(c, 0.55), tone(c, 1.0));
    p.face([(x - 36.0, 34.0), (x + 36.0, 34.0), (x + 18.0, 46.0), (x - 18.0, 46.0)], tone(c, 1.0), tone(c, 1.5));
    p.face([(x - 42.0, 0.0), (x - 30.0, 0.0), (x - 26.0, 34.0), (x - 36.0, 34.0)], tone(c, 0.85), tone(c, 1.5));
    p.face([(x - 18.0, 44.4), (x + 18.0, 44.4), (x + 18.0, 46.0), (x - 18.0, 46.0)], tone(c, 2.2), tone(c, 2.2));
    for k in 0..6 {
        let (x0, x1) = (-27.0 + k as f32 * 11.0, -23.0 + k as f32 * 9.4);
        p.line((x + x0, 3.0), (x + x1, 31.0), 1.4, tone(c, 0.4));
    }
    p.face([(x - 43.0, 0.0), (x + 43.0, 0.0), (x + 42.0, 6.0), (x - 42.0, 6.0)], tone(c, 0.4), tone(c, 0.7));
    let band = if dam { srgb(0.72, 0.4, 0.1) } else { srgb(0.5, 0.36, 0.14) };
    p.face([(x - 37.0, 28.5), (x + 37.0, 28.5), (x + 36.3, 32.5), (x - 36.3, 32.5)], tone(band, 0.8), band);
    if dam {
        p.plate(x - 9.0, 46.0, x + 9.0, 53.0, tone(c, 1.1));
        p.batch.solid(p.at + Vec2::new(x, 40.0), Vec2::splat(4.0), 0.785, Vec4::new(0.35, 1.9, 0.7, 1.0));
    } else {
        p.batch.solid(p.at + Vec2::new(x + 8.0, 39.0), Vec2::splat(6.0), 0.785, srgb(0.75, 0.6, 0.25));
        p.batch.solid(p.at + Vec2::new(x + 8.0, 39.0), Vec2::splat(3.6), 0.785, srgb(0.85, 0.83, 0.75));
    }
}

/// Brown porcelain on the roof of the power station, where the cables leave.
fn bushing(p: &mut Pen, x: f32, y: f32) {
    let c = srgb(0.36, 0.17, 0.1);
    p.plate(x - 11.0, y, x + 11.0, y + 9.0, srgb(0.25, 0.29, 0.29));
    for k in 0..7 {
        let (y, w) = (y + 10.0 + k as f32 * 6.4, 9.0 - k as f32 * 0.6);
        p.face([(x - w, y), (x + w, y), (x + w - 2.5, y + 4.6), (x - w + 2.5, y + 4.6)], tone(c, 0.6), tone(c, 1.5));
    }
    p.line((x, y + 54.0), (x, y + 66.0), 2.0, srgb(0.4, 0.42, 0.42));
}
