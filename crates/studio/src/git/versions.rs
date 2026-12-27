//! Saving a version, looking at an earlier one and going back to it.

use std::collections::BTreeMap;
use std::rc::Rc;

use silka::widgets::ToastTone;
use studio_model::document::PageId;
use studio_model::store;

use super::repo::{self, Snapshot, Version};
use super::run::{Done, Git, GitError};
use super::words::{self, Change};
use super::{restore, History};
use crate::studio::Studio;

/// An earlier version that is being looked at.
#[derive(Debug, Clone, PartialEq)]
pub struct Earlier {
    pub version: Version,
    pub snapshot: Snapshot,
    /// The page on the picture.
    pub page: PageId,
}

/// How many versions the list of activity explains.
const EXPLAINED: usize = 40;

/// What a version changed, compared with the one before it.
fn explain(git: &Git, version: &Version) -> Done<Vec<Change>> {
    let new = repo::snapshot(git, &version.id)?;
    // Before the project was there, there is nothing to compare with.
    let old = version
        .parents
        .first()
        .and_then(|parent| repo::snapshot(git, parent).ok());
    Ok(words::describe(
        old.as_ref().map(|s| (&s.project, &s.tree)),
        (&new.project, &new.tree),
    ))
}

/// Pictures of a version that the project does not have, or has differently,
/// with their content.
type Pictures = Vec<(String, Vec<u8>)>;

fn missing_pictures(git: &Git, snapshot: &Snapshot) -> Done<Pictures> {
    let now = repo::disk_tree(git, false)?;
    let paths: Vec<_> = snapshot
        .tree
        .iter()
        .filter(|(path, blob)| {
            repo::is_picture(path) && now.get(*path).map(|b| &b.id) != Some(&blob.id)
        })
        .collect();
    let ids: Vec<_> = paths.iter().map(|(_, blob)| blob.id.as_str()).collect();
    let bytes = repo::contents(git, &ids)?;
    let names = paths.into_iter().map(|(path, _)| path.clone());
    Ok(names.zip(bytes).collect())
}

impl Studio {
    /// Saves the project and keeps it as a version.
    pub fn save_version(&self) {
        // Saving can have a question of its own, which comes first.
        if self.peek_dirty() && !self.save() {
            return;
        }
        let first = self
            .history
            .history
            .peek_with(|h| matches!(&**h, History::None(_)));
        let (note, who) = (self.history.note.peek(), self.version_person());
        if who.name.trim().is_empty() {
            self.history.error.set(Some((
                "Fill in your name, so that others see who saved the version.".into(),
                String::new(),
            )));
            self.focus_on("version person");
            return;
        }
        self.with_git(
            Some("Saving the version…"),
            move |git| {
                if first {
                    repo::start(git)?;
                }
                repo::save(git, &note, &who)
            },
            |studio, done| {
                match done {
                    Ok(Some(_)) => {
                        studio.history.note.set(String::new());
                        studio.say(ToastTone::Success, "The version is saved.");
                    }
                    Ok(None) => {
                        studio.say(ToastTone::Info, "Nothing changed since the last version.");
                    }
                    Err(error) => studio.history_failed(&error),
                }
                studio.read_history();
            },
        );
    }

    /// Shows what a version changed.
    pub fn choose_version(&self, id: &str) {
        self.history.chosen.set_if_changed(Some(id.into()));
        self.explain_versions(vec![id.into()]);
    }

    /// Works out what the newest versions changed, for the list of activity.
    pub(super) fn explain_newest(&self) {
        let ids = self.history.history.peek_with(|history| match &**history {
            History::Kept(overview) => overview
                .versions
                .iter()
                .take(EXPLAINED)
                .map(|v| v.id.clone())
                .collect(),
            _ => Vec::new(),
        });
        self.explain_versions(ids);
    }

    fn explain_versions(&self, ids: Vec<String>) {
        let wanted: Vec<Version> = {
            let mut asked = self.history.asked.borrow_mut();
            self.history.history.peek_with(|history| match &**history {
                History::Kept(overview) => overview
                    .versions
                    .iter()
                    .filter(|v| ids.contains(&v.id) && asked.insert(v.id.clone()))
                    .cloned()
                    .collect(),
                _ => Vec::new(),
            })
        };
        // One after the other: each takes a few programs.
        self.explain_next(wanted.into());
    }

    fn explain_next(&self, mut left: std::collections::VecDeque<Version>) {
        let Some(version) = left.pop_front() else {
            return;
        };
        let id = version.id.clone();
        self.with_git(
            None,
            move |git| explain(git, &version),
            move |studio, done| {
                let found = Rc::new(done.map_err(|error| error.to_string()));
                studio.history.changes.update(|all| {
                    all.insert(id, found);
                });
                studio.explain_next(left);
            },
        );
    }

    /// Opens a version to look at. The project stays as it is.
    pub fn look_at_version(&self, version: &Version) {
        self.choose_version(&version.id);
        let own = version.clone();
        self.with_git(
            Some("Opening the version…"),
            move |git| repo::snapshot(git, &own.id),
            {
                let version = version.clone();
                move |studio, done: Done<Snapshot>| match done {
                    Ok(snapshot) => {
                        let open = studio.page.peek();
                        let page = if snapshot.project.page(&open).is_some() {
                            open
                        } else {
                            snapshot.project.start_page.clone()
                        };
                        studio.history.earlier.set(Some(Rc::new(Earlier {
                            version,
                            snapshot,
                            page,
                        })));
                        studio.open_panel("An earlier version", 680.0, super::panel::earlier);
                    }
                    Err(error) => studio.history_failed(&error),
                }
            },
        );
    }

    /// Runs an earlier version in a window of its own.
    pub fn try_version(&self, earlier: &Earlier) {
        let snapshot = earlier.snapshot.clone();
        let title = earlier.version.what.clone();
        self.with_git(
            Some("Opening the version…"),
            move |git| {
                let paths: Vec<_> = snapshot
                    .tree
                    .iter()
                    .filter(|(path, _)| repo::is_picture(path))
                    .collect();
                let ids: Vec<_> = paths.iter().map(|(_, blob)| blob.id.as_str()).collect();
                let bytes = repo::contents(git, &ids)?;
                let names = paths.into_iter().map(|(path, _)| path.clone());
                let pictures: Pictures = names.zip(bytes).collect();
                Ok((snapshot.project, pictures))
            },
            move |studio, done| match done {
                Ok((project, pictures)) => studio.preview_earlier(&title, &project, &pictures),
                Err(error) => studio.history_failed(&error),
            },
        );
    }

    /// Makes the project what it was in a version, as one change that can be
    /// undone. Pictures that are in the way of older ones stay: the older ones
    /// get another name.
    pub fn go_back_to(&self, version: &Version) {
        let (id, note) = (version.id.clone(), version.what.clone());
        self.with_git(
            Some("Going back…"),
            move |git| {
                let snapshot = repo::snapshot(git, &id)?;
                let pictures = missing_pictures(git, &snapshot)?;
                Ok((snapshot.project, pictures))
            },
            move |studio, done| {
                let done = done.and_then(|(project, pictures)| {
                    studio
                        .put_back(&note, &project, pictures)
                        .map_err(GitError::say)
                });
                match done {
                    Ok(true) => {
                        studio.close_dialog();
                        studio.say(
                            ToastTone::Success,
                            format!("The project is as it was in “{note}”. You can undo this."),
                        );
                    }
                    Ok(false) => {
                        studio.say(ToastTone::Info, "The project is already like this version.");
                    }
                    Err(error) => {
                        studio.close_dialog();
                        studio.history_failed(&error);
                    }
                }
            },
        );
    }

    fn put_back(
        &self,
        note: &str,
        target: &studio_model::document::Project,
        pictures: Pictures,
    ) -> Result<bool, String> {
        let (Some(now), Some(folder)) = (self.peek(Clone::clone), self.folder.peek()) else {
            return Err("There is no project open.".into());
        };
        // Worked out before anything is written.
        restore::changes(&now, target)?;
        let mut renamed = BTreeMap::new();
        for (path, bytes) in pictures {
            let new = free_picture(&folder, &path, &bytes)?;
            if new != path {
                renamed.insert(path, new);
            }
        }
        let target = restore::with_pictures(target, &renamed)?;
        let edits = restore::changes(&now, &target)?;
        let done = self.edit_all(format!("Go back to “{note}”"), edits);
        Ok(done.is_some_and(|outcome| outcome.changed))
    }
}

/// Where a picture goes that is not there yet, with the folders around it.
/// Never outside the project, also when a folder in it is a link.
pub(crate) fn place_for_picture(
    folder: &std::path::Path,
    path: &str,
) -> Result<std::path::PathBuf, String> {
    let failed = |error: std::io::Error| format!("The picture cannot be written: {error}");
    let outside = || format!("“{path}” is not in the folder for pictures.");
    if !repo::is_picture(path) {
        return Err(outside());
    }
    let file = folder.join(path);
    let parent = file.parent().unwrap_or(folder);
    // The part that is there already must not lead out of the project, or the
    // rest would be made somewhere else.
    let root = folder.canonicalize().map_err(failed)?;
    let there = parent.ancestors().find(|p| p.exists()).unwrap_or(folder);
    if !there.canonicalize().map_err(failed)?.starts_with(root) {
        return Err(outside());
    }
    std::fs::create_dir_all(parent).map_err(failed)?;
    Ok(file)
}

/// Writes a picture where nothing is in the way. The same content is never
/// written twice.
pub(super) fn free_picture(
    folder: &std::path::Path,
    path: &str,
    bytes: &[u8],
) -> Result<String, String> {
    let (stem, ending) = match path.rsplit_once('.') {
        Some((stem, ending)) if !ending.contains('/') => (stem, format!(".{ending}")),
        _ => (path, String::new()),
    };
    for number in 1..1000 {
        let name = if number == 1 {
            path.to_string()
        } else {
            format!("{stem}-{number}{ending}")
        };
        let file = place_for_picture(folder, &name)?;
        if let Ok(there) = std::fs::symlink_metadata(&file) {
            if there.is_file() && std::fs::read(&file).is_ok_and(|old| old == bytes) {
                return Ok(name);
            }
            continue;
        }
        store::write_atomic(&file, bytes).map_err(|error| error.to_string())?;
        return Ok(name);
    }
    Err(format!("There are too many pictures called “{path}”."))
}

#[cfg(test)]
mod tests {
    /// The store refuses a picture that is a link, so the project would show
    /// nothing. A pipe would even stop the Studio for ever.
    #[cfg(unix)]
    #[test]
    fn something_that_is_no_file_does_not_count_as_the_same_picture() {
        let base = std::env::temp_dir().join(format!("studio-free-{}", std::process::id()));
        let assets = base.join("assets");
        std::fs::create_dir_all(&assets).unwrap();
        std::fs::write(base.join("away"), "picture").unwrap();
        std::os::unix::fs::symlink(base.join("away"), assets.join("a.png")).unwrap();
        let name = super::free_picture(&base, "assets/a.png", b"picture").unwrap();
        assert_eq!(name, "assets/a-2.png");
        let again = super::free_picture(&base, "assets/a.png", b"picture").unwrap();
        assert_eq!(again, name, "the same picture is not written twice");
        std::fs::remove_dir_all(&base).unwrap();
    }
}
