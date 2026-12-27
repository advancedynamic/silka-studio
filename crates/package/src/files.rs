//! Writing into the folder of the user, and a private folder to work in.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::error::{at, BuildError};

/// The time of every file in an archive: 1 January 2024. A fixed time makes two
/// builds of the same project identical.
pub const FILE_TIME: u64 = 1_704_067_200;

fn unique() -> String {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    // The clock is in it because a process number is used again after a crash.
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_nanos());
    format!("{}-{count}-{time:x}", std::process::id())
}

/// A new folder that disappears again, also when a build fails.
pub struct WorkFolder(PathBuf);

impl WorkFolder {
    /// In the temporary folder of the system and not in the folder of the user:
    /// that one may be synchronised, and iCloud marks files in a way that
    /// `codesign` refuses.
    pub fn new() -> Result<Self, BuildError> {
        let path = std::env::temp_dir().join(format!("silka-studio-{}", unique()));
        fs::create_dir_all(std::env::temp_dir()).map_err(at(&path))?;
        // The project is in it, and others may use this computer.
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut maker = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut maker, 0o700);
        maker.create(&path).map_err(at(&path))?;
        Ok(Self(path))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for WorkFolder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn create_folder(path: &Path) -> Result<(), BuildError> {
    fs::create_dir_all(path).map_err(at(path))
}

pub fn write(path: &Path, bytes: &[u8]) -> Result<(), BuildError> {
    if let Some(parent) = path.parent() {
        create_folder(parent)?;
    }
    fs::write(path, bytes).map_err(at(path))
}

/// Lets a file be started. Windows does not need this.
pub fn make_executable(path: &Path) -> Result<(), BuildError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).map_err(at(path))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// Puts finished bytes in place, so that there is never half a file.
pub fn place_bytes(path: &Path, bytes: &[u8]) -> Result<(), BuildError> {
    place(path, |next| {
        let mut file = fs::File::create(next)?;
        file.write_all(bytes)?;
        file.sync_all()
    })
}

/// Copies a finished file in place.
pub fn place_file(path: &Path, from: &Path) -> Result<(), BuildError> {
    place(path, |next| fs::copy(from, next).map(|_| ()))
}

/// Copies a finished folder, such as an `.app`, in place of an older one.
pub fn place_folder(path: &Path, from: &Path) -> Result<(), BuildError> {
    place(path, |next| copy_folder(from, next))
}

fn place(path: &Path, make: impl FnOnce(&Path) -> io::Result<()>) -> Result<(), BuildError> {
    if let Some(parent) = path.parent() {
        create_folder(parent)?;
    }
    let mark = unique();
    let next = path.with_file_name(format!(".silka-{mark}.new"));
    let old = path.with_file_name(format!(".silka-{mark}.old"));
    let result = make(&next).and_then(|()| {
        // A folder with something in it cannot be replaced by a rename, so the
        // old one steps aside and comes back when the rename fails.
        let exists = fs::symlink_metadata(path).is_ok_and(|info| info.is_dir());
        if exists {
            fs::rename(path, &old)?;
        }
        fs::rename(&next, path).inspect_err(|_| {
            if exists {
                let _ = fs::rename(&old, path);
            }
        })
    });
    remove(&next);
    if result.is_ok() {
        remove(&old);
    }
    result.map_err(at(path))
}

/// Removes something this module has made, whatever it is.
fn remove(path: &Path) {
    let _ = match fs::symlink_metadata(path) {
        Ok(info) if info.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(_) => Ok(()),
    };
}

pub fn copy_folder(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy_folder(&entry.path(), &target)?;
        } else if kind.is_file() {
            // `copy` takes the executable bit along.
            fs::copy(entry.path(), &target)?;
        } else {
            return Err(io::Error::other("a link in a finished application"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_replaced_as_a_whole_and_nothing_is_left_behind() {
        let work = WorkFolder::new().unwrap();
        let (new, out) = (work.path().join("new"), work.path().join("out"));
        write(&new.join("a/b"), b"new").unwrap();
        write(&out.join("X.app/old"), b"old").unwrap();
        place_folder(&out.join("X.app"), &new).unwrap();
        assert_eq!(fs::read(out.join("X.app/a/b")).unwrap(), b"new");
        assert!(!out.join("X.app/old").exists());
        assert_eq!(fs::read_dir(&out).unwrap().count(), 1);

        place_bytes(&out.join("f"), b"1").unwrap();
        place_bytes(&out.join("f"), b"2").unwrap();
        assert_eq!(fs::read(out.join("f")).unwrap(), b"2");
        assert_eq!(fs::read_dir(&out).unwrap().count(), 2);
    }

    #[test]
    fn a_failure_keeps_the_old_folder() {
        let work = WorkFolder::new().unwrap();
        let old = work.path().join("X.app");
        write(&old.join("old"), b"old").unwrap();
        assert!(place_folder(&old, &work.path().join("missing")).is_err());
        assert_eq!(fs::read(old.join("old")).unwrap(), b"old");
        assert_eq!(fs::read_dir(work.path()).unwrap().count(), 1);
    }

    #[test]
    fn the_work_folder_disappears() {
        let work = WorkFolder::new().unwrap();
        let path = work.path().to_path_buf();
        write(&path.join("a/b/c"), b"x").unwrap();
        drop(work);
        assert!(!path.exists());
    }

    #[cfg(unix)]
    #[test]
    fn other_users_of_the_computer_cannot_look_into_a_build() {
        use std::os::unix::fs::PermissionsExt;
        let work = WorkFolder::new().unwrap();
        let mode = fs::metadata(work.path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }
}
