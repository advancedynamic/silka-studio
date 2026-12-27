//! Where the application keeps things on this computer.

use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// The database and the remembered variables are in here.
    pub folder: PathBuf,
    /// Off in tests: then nothing asks a web service or the keychain.
    pub live: bool,
}

impl Place {
    /// The usual folder for the data of an application, by its id.
    pub fn of_user(id: &str) -> Self {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let data = if cfg!(target_os = "windows") {
            std::env::var_os("APPDATA").map(PathBuf::from)
        } else if cfg!(target_os = "macos") {
            home.map(|home| home.join("Library/Application Support"))
        } else {
            std::env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .filter(|folder| folder.is_absolute())
                .or_else(|| home.map(|home| home.join(".local/share")))
        };
        Self {
            folder: data.unwrap_or_else(std::env::temp_dir).join(id),
            live: true,
        }
    }

    /// An empty folder of its own for one test.
    pub fn for_test(name: &str) -> Self {
        let name = format!("{}-{name}-{}", env!("CARGO_PKG_NAME"), std::process::id());
        let folder = std::env::temp_dir().join(name);
        // Left behind by a process that had the same number.
        let _nothing_there = std::fs::remove_dir_all(&folder);
        Self {
            folder,
            live: false,
        }
    }

    /// The file of the local tables.
    pub fn database(&self) -> PathBuf {
        self.folder.join("data.sqlite")
    }
}
