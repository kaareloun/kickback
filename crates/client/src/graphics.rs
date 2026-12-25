use bevy::prelude::*;

/// The graphics setting. Each level only changes how much the GPU draws, never what the game shows.
#[derive(Resource, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Graphics {
    Low,
    Medium,
    High,
    Ultra,
}

impl Graphics {
    const ALL: [Graphics; 4] = [Graphics::Low, Graphics::Medium, Graphics::High, Graphics::Ultra];

    pub fn label(self) -> &'static str {
        match self {
            Graphics::Low => "LOW",
            Graphics::Medium => "MEDIUM",
            Graphics::High => "HIGH",
            Graphics::Ultra => "ULTRA",
        }
    }

    pub fn next(self) -> Graphics {
        Graphics::ALL[(self as usize + 1) % Graphics::ALL.len()]
    }

    /// The world renders at most this wide and is scaled up to the window. Most of the GPU time goes to
    /// full-screen passes, so this is the biggest saving.
    pub fn render_width(self) -> f32 {
        match self {
            Graphics::Low => 960.0,
            Graphics::Medium => 1366.0,
            Graphics::High => 1920.0,
            Graphics::Ultra => 3840.0,
        }
    }

    /// Four samples a pixel cost a third of the frame on a laptop GPU. The screen pass smooths the edges on every
    /// level, so the lower ones do without.
    pub fn msaa(self) -> Msaa {
        match self {
            Graphics::Low | Graphics::Medium => Msaa::Off,
            Graphics::High => Msaa::Sample2,
            Graphics::Ultra => Msaa::Sample4,
        }
    }

    pub fn bloom(self) -> bool {
        self != Graphics::Low
    }

    /// Drifting ash and paper scraps in the air.
    pub fn ash(self) -> bool {
        self != Graphics::Low
    }

    /// Lights that trace shadows through the solid map.
    pub fn shadow_lights(self) -> usize {
        match self {
            Graphics::Low => 2,
            Graphics::Medium => 6,
            Graphics::High => 12,
            Graphics::Ultra => 20,
        }
    }

    pub fn max_lights(self) -> usize {
        match self {
            Graphics::Low => 12,
            Graphics::Medium => 32,
            Graphics::High | Graphics::Ultra => 64,
        }
    }

    /// Scales the smoke, dust and spark limits.
    pub fn particles(self) -> f32 {
        match self {
            Graphics::Low => 0.35,
            Graphics::Medium => 0.65,
            Graphics::High => 1.0,
            Graphics::Ultra => 1.6,
        }
    }

    pub fn load() -> Graphics {
        let saved = crate::config_file("graphics").and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
        Graphics::ALL.into_iter().find(|g| g.label().eq_ignore_ascii_case(saved.trim())).unwrap_or(if cfg!(target_arch = "wasm32") {
            Graphics::Low
        } else {
            Graphics::Medium
        })
    }

    pub fn save(self) {
        let Some(file) = crate::config_file("graphics") else { return };
        // A setting that cannot be saved only resets next time.
        let _ = file.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(file, self.label());
    }
}
