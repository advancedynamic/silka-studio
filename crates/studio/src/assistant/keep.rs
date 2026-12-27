//! What the assistant remembers between two runs: the chosen service and the
//! conversations. Both are next to the settings of the Studio and never in a
//! project, which may be given to somebody else. The key is in the keychain.

use std::collections::hash_map::DefaultHasher;
use std::collections::BTreeSet;
use std::fs;
use std::hash::{Hash, Hasher};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use studio_assistant::without_secrets;

const FILE: &str = "assistant.json";
/// Entries of a conversation that are kept.
const MOST: usize = 200;

/// The service the user chose.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Chosen {
    pub address: String,
    pub model: String,
    /// The address the user agreed to send to, after seeing what is sent.
    pub agreed: String,
    /// Example rows of tables may be sent too.
    pub examples: bool,
    /// The addresses there is a key for in the keychain. Without this list the
    /// keychain would be asked, and with it the user, for no reason.
    pub keyed: BTreeSet<String>,
}

impl Chosen {
    pub fn load(data: &Path) -> Self {
        read(&data.join(FILE)).unwrap_or_default()
    }

    pub fn save(&self, data: &Path) -> Result<(), String> {
        write(&data.join(FILE), self)
    }

    pub fn is_ready(&self) -> bool {
        !self.address.is_empty() && !self.model.is_empty()
    }

    pub fn is_agreed(&self) -> bool {
        self.is_ready() && self.agreed == self.address
    }

    pub fn has_key(&self) -> bool {
        self.keyed.contains(&self.address)
    }

    /// Where the words go, as a person would say it.
    pub fn place(&self) -> String {
        place(&self.address)
    }
}

/// The name of the computer in an address.
pub fn place(address: &str) -> String {
    let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
    let host = rest.split('/').next().unwrap_or_default();
    let name = host.rsplit_once(':').map_or(host, |(name, _)| name);
    if ["localhost", "127.0.0.1", "[::1]"].contains(&name) {
        "this computer".into()
    } else {
        host.into()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Who {
    #[default]
    User,
    Assistant,
    /// The Studio says why there is no answer.
    Trouble,
}

/// What became of a proposal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fate {
    /// There was none.
    #[default]
    Nothing,
    Open,
    Kept,
    Dropped,
    /// The next one took its place.
    Replaced,
}

/// One entry of a conversation.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Said {
    pub who: Who,
    pub text: String,
    /// The user wanted only words.
    pub explain: bool,
    pub changes: Vec<String>,
    pub outside: Vec<String>,
    pub problems: Vec<String>,
    /// Answers to choose from.
    pub choices: Vec<String>,
    /// The address, the model or the key has to be corrected.
    pub settings: bool,
    pub fate: Fate,
}

impl Said {
    /// Somebody may have pasted a key in the conversation.
    fn without_secrets(&self) -> Self {
        let clean = |texts: &[String]| texts.iter().map(|t| without_secrets(t)).collect();
        Self {
            text: without_secrets(&self.text),
            changes: clean(&self.changes),
            outside: clean(&self.outside),
            problems: clean(&self.problems),
            choices: clean(&self.choices),
            ..self.clone()
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Talk {
    folder: PathBuf,
    said: Vec<Said>,
}

fn talk_file(data: &Path, folder: &Path) -> PathBuf {
    let mut hasher = DefaultHasher::new();
    folder.hash(&mut hasher);
    data.join("assistant")
        .join(format!("{:016x}.json", hasher.finish()))
}

pub fn load_talk(data: &Path, folder: &Path) -> Vec<Said> {
    let talk: Talk = read(&talk_file(data, folder)).unwrap_or_default();
    if talk.folder != folder {
        return Vec::new();
    }
    let mut said = talk.said;
    for one in &mut said {
        // The proposal itself is not kept, only what was in it.
        if one.fate == Fate::Open {
            one.fate = Fate::Dropped;
        }
    }
    said
}

pub fn save_talk(data: &Path, folder: &Path, said: &[Said]) -> Result<(), String> {
    write(
        &talk_file(data, folder),
        &Talk {
            folder: folder.to_path_buf(),
            said: said[said.len().saturating_sub(MOST)..]
                .iter()
                .map(Said::without_secrets)
                .collect(),
        },
    )
}

pub fn forget_talk(data: &Path, folder: &Path) -> Result<(), String> {
    match fs::remove_file(talk_file(data, folder)) {
        Err(error) if error.kind() != ErrorKind::NotFound => {
            Err(format!("The conversation cannot be deleted: {error}"))
        }
        _ => Ok(()),
    }
}

fn read<T: for<'a> Deserialize<'a>>(file: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(file).ok()?).ok()
}

fn write(file: &Path, value: &impl Serialize) -> Result<(), String> {
    let text = serde_json::to_vec_pretty(value).map_err(|error| error.to_string())?;
    if let Some(folder) = file.parent() {
        studio_model::store::private_folder(folder).map_err(|error| error.to_string())?;
    }
    studio_model::store::write_atomic(file, &text).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_is_named_without_the_technical_parts() {
        assert_eq!(place("http://localhost:11434/v1"), "this computer");
        assert_eq!(place("http://[::1]:80/v1"), "this computer");
        assert_eq!(place("https://ai.example.com/v1"), "ai.example.com");
        assert_eq!(
            place("https://localhost.example.com/v1"),
            "localhost.example.com"
        );
    }

    #[test]
    fn a_key_somebody_typed_is_not_kept() {
        let key = "sk_live_abcdefgh12345";
        let data = std::env::temp_dir().join(format!("studio-talk-{}", std::process::id()));
        let folder = Path::new("/projects/shop");
        let said = Said {
            text: format!("Use {key} for the service"),
            changes: vec![format!("Set to {key}")],
            ..Said::default()
        };
        save_talk(&data, folder, &[said]).unwrap();
        let kept = fs::read_to_string(talk_file(&data, folder)).unwrap();
        assert!(
            kept.contains("for the service") && !kept.contains(key),
            "{kept}"
        );
        fs::remove_dir_all(&data).unwrap();
    }
}
