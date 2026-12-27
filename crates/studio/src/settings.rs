//! What the Studio remembers between two runs.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const FILE: &str = "studio.json";
const MAX_RECENT: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Look {
    #[default]
    System,
    Light,
    Dark,
}

/// A project that was open before.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recent {
    pub name: String,
    pub folder: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub left: bool,
    pub right: bool,
    pub bottom: bool,
    pub left_width: f32,
    pub right_width: f32,
    pub bottom_height: f32,
    pub look: Look,
    pub recent: Vec<Recent>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            left: true,
            right: true,
            bottom: false,
            left_width: 232.0,
            right_width: 288.0,
            bottom_height: 160.0,
            look: Look::System,
            recent: Vec::new(),
        }
    }
}

impl Settings {
    /// Damaged settings are not worth a message: the Studio starts as new.
    pub fn load(data: &Path) -> Self {
        fs::read(data.join(FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Self>(&bytes).ok())
            .map(Self::sound)
            .unwrap_or_default()
    }

    pub fn save(&self, data: &Path) -> io::Result<()> {
        fs::create_dir_all(data)?;
        let text = serde_json::to_vec_pretty(self)?;
        studio_model::store::write_atomic(&data.join(FILE), &text)
            .map_err(|error| io::Error::other(error.to_string()))
    }

    /// Sizes that leave something to see, also after a hand edited file.
    pub fn sound(mut self) -> Self {
        let clamp = |v: f32, min: f32, max: f32| {
            if v.is_finite() {
                v.clamp(min, max)
            } else {
                min
            }
        };
        self.left_width = clamp(self.left_width, 180.0, 420.0);
        self.right_width = clamp(self.right_width, 240.0, 480.0);
        self.bottom_height = clamp(self.bottom_height, 80.0, 420.0);
        self
    }

    pub fn note(&mut self, name: String, folder: PathBuf) {
        self.forget(&folder);
        self.recent.insert(0, Recent { name, folder });
        self.recent.truncate(MAX_RECENT);
    }

    pub fn forget(&mut self, folder: &Path) {
        self.recent.retain(|r| r.folder != folder);
    }
}
