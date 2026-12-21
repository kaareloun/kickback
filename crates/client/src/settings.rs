use bevy::prelude::*;

/// Settings on a 0..1 slider, saved together.
#[derive(Resource, Clone, Copy, PartialEq, Debug)]
pub struct Settings {
    pub sound: f32,
    pub music: f32,
    pub shake: f32,
}

impl Settings {
    pub fn load() -> Settings {
        let saved = crate::config_file("levels").and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
        let mut levels = saved.split_whitespace().map(|v| v.parse().unwrap_or(1.0f32).clamp(0.0, 1.0));
        let mut next = || levels.next().unwrap_or(1.0);
        Settings { sound: next(), music: next(), shake: next() }
    }

    pub fn save(self) {
        let Some(file) = crate::config_file("levels") else { return };
        // A setting that cannot be saved only resets next time.
        let _ = file.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(file, format!("{:.2} {:.2} {:.2}", self.sound, self.music, self.shake));
    }
}
