//! Soldier clips made in Blender (tools/anim). The data is in clips.rs, written by the exporter.

use bevy::math::{Vec2, vec2};

/// One pose, facing +x with the ground at y = 0. Hands and gun are relative to the shoulder.
pub struct Frame {
    pub hip: [f32; 2],
    pub lean: f32,
    pub head: f32,
    pub ankles: [[f32; 2]; 2],
    pub boots: [f32; 2],
    pub hands: [[f32; 2]; 2],
    pub gun: [f32; 2],
    pub gun_angle: f32,
    /// What the off hand holds: 0 nothing, 1 magazine, 2 shell, 3 big round.
    pub item: u8,
}

pub struct Clip {
    pub looped: bool,
    /// Distance walked in one loop, for clips played by distance. 0 for clips played by time.
    pub stride: f32,
    pub frames: &'static [Frame],
}

pub struct Pose {
    pub hip: Vec2,
    pub lean: f32,
    pub head: f32,
    pub ankles: [Vec2; 2],
    pub boots: [f32; 2],
    pub hands: [Vec2; 2],
    pub gun: Vec2,
    pub gun_angle: f32,
    pub item: u8,
}

impl Clip {
    /// From when to when, 0..1, a reload has the magazine out of the gun.
    pub fn handling(&self) -> (f32, f32) {
        let held = |f: &Frame| f.item == 1;
        let at = |i: Option<usize>| i.map_or(1.0, |i| i as f32 / (self.frames.len() - 1) as f32);
        (at(self.frames.iter().position(held)), at(self.frames.iter().rposition(held)))
    }

    /// The pose at `t`, 0..1 through the clip. Looped clips wrap.
    pub fn sample(&self, t: f32) -> Pose {
        let n = self.frames.len();
        let (span, t) = if self.looped { (n as f32, t.rem_euclid(1.0)) } else { ((n - 1) as f32, t.clamp(0.0, 1.0)) };
        let at = t * span;
        let i = (at as usize).min(n - 1);
        let (a, b) = (&self.frames[i], &self.frames[(i + 1) % n]);
        let u = if self.looped || i + 1 < n { at - i as f32 } else { 0.0 };
        let l = |x: f32, y: f32| x + (y - x) * u;
        let p = |x: [f32; 2], y: [f32; 2]| vec2(l(x[0], y[0]), l(x[1], y[1]));
        Pose {
            hip: p(a.hip, b.hip),
            lean: l(a.lean, b.lean),
            head: l(a.head, b.head),
            ankles: [p(a.ankles[0], b.ankles[0]), p(a.ankles[1], b.ankles[1])],
            boots: [l(a.boots[0], b.boots[0]), l(a.boots[1], b.boots[1])],
            hands: [p(a.hands[0], b.hands[0]), p(a.hands[1], b.hands[1])],
            gun: p(a.gun, b.gun),
            gun_angle: l(a.gun_angle, b.gun_angle),
            item: a.item,
        }
    }
}
