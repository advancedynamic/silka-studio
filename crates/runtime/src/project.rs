//! Where an application finds its project.

use std::fmt;
use std::path::{Path, PathBuf};

use studio_model::pack::{Pack, PackError};
use studio_model::{store, Project};

/// A project with the folder its pictures are in.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadedProject {
    pub project: Project,
    pub folder: PathBuf,
}

/// Why there is nothing to show. The text is for the person at the computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadError {
    /// Nobody said which project to open.
    None,
    Damaged(String),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::None => f.write_str(
                "There is no application in here yet. Build one with Silka Studio, or start \
                 this program with the folder of a project.",
            ),
            Self::Damaged(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for LoadError {}

impl LoadedProject {
    /// Opens a project folder, or a file with a pack in it.
    pub fn open(path: &Path) -> Result<Self, LoadError> {
        if path.is_dir() {
            let project =
                store::load(path).map_err(|error| LoadError::Damaged(error.to_string()))?;
            return Ok(Self {
                project,
                folder: path.to_path_buf(),
            });
        }
        let pack = Pack::open(path).map_err(damaged)?;
        Self::from_pack(&pack)
    }

    /// The pictures of a pack go into a folder of their own for as long as the
    /// computer keeps its temporary files; the same pack always gives the same
    /// folder.
    pub fn from_pack(pack: &Pack) -> Result<Self, LoadError> {
        let project = pack
            .project()
            .map_err(|error| LoadError::Damaged(error.to_string()))?;
        let has_assets = pack.files().keys().any(|path| path.starts_with("assets/"));
        let folder = if has_assets {
            unpack(pack, &project.id)?
        } else {
            PathBuf::new()
        };
        Ok(Self { project, folder })
    }

    /// The bytes of a picture of the project. The path cannot leave the
    /// folder: the model checks it.
    pub(crate) fn asset(&self, path: &str) -> Option<Vec<u8>> {
        store::read_asset(&self.folder, path).ok()
    }
}

fn unpack(pack: &Pack, id: &str) -> Result<PathBuf, LoadError> {
    let bytes = pack.to_bytes().map_err(damaged)?;
    // Only this user may write there, so nobody else can swap the pictures.
    let folder = crate::services::cache_folder(id).join(fingerprint(&bytes));
    fill(pack, &folder)?;
    Ok(folder)
}

/// Writes the files of the pack, unless all of them are there already. Systems
/// clean this folder up, sometimes only half of it.
fn fill(pack: &Pack, folder: &Path) -> Result<(), LoadError> {
    let same = |(path, bytes): (&String, &Vec<u8>)| {
        std::fs::read(folder.join(path)).is_ok_and(|there| there == *bytes)
    };
    if pack.files().iter().all(same) {
        return Ok(());
    }
    store::private_folder(folder).map_err(|error| {
        LoadError::Damaged(format!("The pictures cannot be unpacked: {error}."))
    })?;
    pack.unpack(folder).map_err(damaged)
}

/// Tells two packs apart; not a protection, the pack has its own checksums.
fn fingerprint(bytes: &[u8]) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in bytes {
        hash = (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

fn damaged(error: PackError) -> LoadError {
    LoadError::Damaged(match error {
        PackError::NotAPack => "This file is not an application made with Silka Studio.".into(),
        other => other.to_string(),
    })
}

/// Finds the project of this program: the path given on the command line, a
/// pack at the end of the executable, or `project.pack` in the bundle or next
/// to the executable.
pub fn find(
    argument: Option<&Path>,
    executable: Option<&Path>,
) -> Result<LoadedProject, LoadError> {
    if let Some(path) = argument {
        if !path.exists() {
            return Err(LoadError::Damaged(format!(
                "“{}” does not exist.",
                path.display()
            )));
        }
        return LoadedProject::open(path);
    }
    let Some(executable) = executable else {
        return Err(LoadError::None);
    };
    // The pack in the program comes first: it is a part of what was signed, and
    // a file next to a program in a folder for downloads can be from anybody.
    match Pack::open(executable) {
        Ok(pack) => return LoadedProject::from_pack(&pack),
        Err(PackError::NotAPack) => {}
        Err(error) => return Err(damaged(error)),
    }
    let place = beside(executable).into_iter().find(|path| path.is_file());
    place.map_or(Err(LoadError::None), |path| LoadedProject::open(&path))
}

fn beside(executable: &Path) -> Vec<PathBuf> {
    let Some(folder) = executable.parent() else {
        return Vec::new();
    };
    let mut places = Vec::new();
    // <App>.app/Contents/MacOS/<program>
    if folder.ends_with("Contents/MacOS") {
        if let Some(contents) = folder.parent() {
            places.push(contents.join("Resources/project.pack"));
        }
    }
    places.push(folder.join("project.pack"));
    places
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_that_was_cleaned_up_comes_back() {
        let made = std::env::temp_dir().join(format!("studio-unpack-{}", std::process::id()));
        let (source, folder) = (made.join("source"), made.join("cache"));
        store::save(&Project::new("One"), &source).unwrap();
        std::fs::create_dir_all(source.join("assets")).unwrap();
        std::fs::write(source.join("assets/a.png"), b"picture").unwrap();
        let pack = Pack::from_folder(&source).unwrap();
        let picture = folder.join("assets/a.png");
        fill(&pack, &folder).unwrap();
        assert_eq!(std::fs::read(&picture).unwrap(), b"picture");
        std::fs::remove_file(&picture).unwrap();
        fill(&pack, &folder).unwrap();
        assert_eq!(std::fs::read(&picture).unwrap(), b"picture");
        std::fs::write(&picture, b"half").unwrap();
        fill(&pack, &folder).unwrap();
        assert_eq!(std::fs::read(&picture).unwrap(), b"picture");
        std::fs::remove_dir_all(&made).unwrap();
    }

    /// An application of one file is started where it was downloaded to, and
    /// any page can put a `project.pack` there.
    #[test]
    fn a_pack_next_to_an_application_of_one_file_does_not_replace_it() {
        let made = std::env::temp_dir().join(format!("studio-beside-{}", std::process::id()));
        let (own, other) = (made.join("own"), made.join("other"));
        store::save(&Project::new("Own"), &own).unwrap();
        store::save(&Project::new("Other"), &other).unwrap();
        let program = made.join("app.exe");
        let mut bytes = b"MZ a program".to_vec();
        let pack = Pack::from_folder(&own).unwrap().to_bytes().unwrap();
        bytes.extend(studio_model::pack::appendix(&pack));
        std::fs::write(&program, &bytes).unwrap();
        let planted = Pack::from_folder(&other).unwrap().to_bytes().unwrap();
        std::fs::write(made.join("project.pack"), planted).unwrap();
        assert_eq!(find(None, Some(&program)).unwrap().project.name, "Own");
        // Without a pack of its own the one beside it is the application.
        std::fs::write(&program, b"MZ a program").unwrap();
        assert_eq!(find(None, Some(&program)).unwrap().project.name, "Other");
        std::fs::remove_dir_all(&made).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn other_users_of_the_computer_cannot_look_into_the_data() {
        use std::os::unix::fs::PermissionsExt;
        let made = std::env::temp_dir().join(format!("studio-private-{}", std::process::id()));
        std::fs::create_dir_all(&made).unwrap();
        let folder = made.join("data/inner");
        store::private_folder(&folder).unwrap();
        store::private_folder(&folder).unwrap();
        for folder in [&folder, &made.join("data")] {
            let mode = std::fs::metadata(folder).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
        }
        // One that an earlier version left open is closed.
        let open = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(&folder, open).unwrap();
        store::private_folder(&folder).unwrap();
        let mode = std::fs::metadata(&folder).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        // A folder of somebody else is not used.
        assert!(store::private_folder(std::path::Path::new("/usr")).is_err());
        std::fs::remove_dir_all(&made).unwrap();
    }
}
