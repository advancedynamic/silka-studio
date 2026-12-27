//! What the Studio remembers between two runs.

use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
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

/// Who saves versions, as the others who work on a project see it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Person {
    pub name: String,
    pub email: String,
}

/// A folder with components that several projects use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryPlace {
    pub name: String,
    pub folder: PathBuf,
    /// Where the folder was fetched from, for one that is shared with Git.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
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
    pub person: Person,
    pub libraries: Vec<LibraryPlace>,
    /// The preview shows changes without being asked.
    pub follow: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            left: true,
            right: true,
            bottom: false,
            left_width: 232.0,
            right_width: 288.0,
            bottom_height: 220.0,
            look: Look::System,
            recent: Vec::new(),
            person: Person::default(),
            libraries: Vec::new(),
            follow: true,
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
        studio_model::store::private_folder(data)?;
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
        self.left_width = clamp(self.left_width, 180.0, 640.0);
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

/// How the user signs programs for Windows. There is no place for a password
/// here on purpose: the certificate belongs in the certificate store.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowsChoice {
    pub on: bool,
    /// `osslsigncode` and files, instead of `signtool` and the certificate store.
    pub files: bool,
    pub program: String,
    /// A part of the name on the certificate, for `signtool`.
    pub subject: String,
    pub certificate: String,
    pub key: String,
    /// The address of the server that confirms when it was signed.
    pub time: String,
}

/// What was chosen for one project. It is kept with the settings of the Studio,
/// because certificates and folders belong to a person and not to the project.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectChoices {
    pub publisher: String,
    /// Systems with their kinds of file, by key: `mac-arm64` with `dmg`.
    pub builds: Vec<(String, Vec<String>)>,
    pub place: Option<PathBuf>,
    pub mac_on: bool,
    pub mac_identity: String,
    pub notary_profile: String,
    pub windows: WindowsChoice,
    pub export_place: Option<PathBuf>,
}

fn choices_file(data: &Path, project: &Path) -> PathBuf {
    let mut hasher = DefaultHasher::new();
    project.hash(&mut hasher);
    data.join("choices")
        .join(format!("{:016x}.json", hasher.finish()))
}

impl ProjectChoices {
    pub fn load(data: &Path, project: &Path) -> Self {
        fs::read(choices_file(data, project))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, data: &Path, project: &Path) -> io::Result<()> {
        let file = choices_file(data, project);
        studio_model::store::private_folder(&data.join("choices"))?;
        let text = serde_json::to_vec_pretty(self)?;
        studio_model::store::write_atomic(&file, &text)
            .map_err(|error| io::Error::other(error.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_belong_to_one_project_and_stay_out_of_its_folder() {
        let base = std::env::temp_dir().join(format!("studio-choices-{}", std::process::id()));
        let (data, one, two) = (base.join("data"), base.join("one"), base.join("two"));
        fs::create_dir_all(&one).unwrap();
        let choices = ProjectChoices {
            publisher: "Ann's Shop".into(),
            builds: vec![("windows-x64".into(), vec!["zip".into()])],
            ..ProjectChoices::default()
        };
        choices.save(&data, &one).unwrap();
        assert_eq!(ProjectChoices::load(&data, &one), choices);
        assert_eq!(ProjectChoices::load(&data, &two), ProjectChoices::default());
        assert_eq!(fs::read_dir(&one).unwrap().count(), 0);
    }

    #[test]
    fn settings_of_an_earlier_studio_still_load() {
        let old: Settings = serde_json::from_str(r#"{"left": false, "recent": []}"#).unwrap();
        assert!(!old.left && old.follow && old.libraries.is_empty());
    }
}
