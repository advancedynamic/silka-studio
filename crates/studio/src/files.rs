//! Projects on disk: new, open, save, and what happens when something goes
//! wrong in between.
//!
//! A project always has a folder, from the moment it is made. Work that is not
//! saved yet is kept in a recovery file next to the settings of the Studio, not
//! in the project folder, where it would end up in backups and in exports.

use std::collections::hash_map::DefaultHasher;
use std::collections::BTreeMap;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use silka::platform::wake_notifier;
use silka::platform::watch::{watch_with, Recursion, Watch};
use silka::widgets::ToastTone;
use studio_model::document::Project;
use studio_model::editor::Editor;
use studio_model::store::{self, StoreError};
use studio_model::templates;

use crate::dialogs::Dialog;
use crate::studio::Studio;

type Files = BTreeMap<String, Vec<u8>>;

/// The project folder as the Studio last saw it.
#[derive(Default)]
pub struct Disk {
    seen: Files,
    watch: Option<Watch>,
    /// The folder is gone and the user knows.
    lost: bool,
}

/// Something only the window can do: show a file dialog of the system.
pub struct Request {
    pub kind: Pick,
    pub title: String,
    /// The folder the dialog starts in.
    pub start: PathBuf,
    pub(crate) then: Box<dyn FnOnce(PathBuf)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    Folder,
    Image,
}

/// What to do after the open project is out of the way.
#[derive(Debug, Clone, PartialEq)]
pub enum Next {
    Start,
    Quit,
    Open(PathBuf),
    /// Make a project from this template.
    New(&'static str),
}

/// Unsaved work, kept in case the Studio stops without warning.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Recovery {
    pub name: String,
    pub folder: PathBuf,
    /// Seconds since 1970.
    pub when: u64,
    files: BTreeMap<String, String>,
}

impl Recovery {
    /// "5 minutes ago", for the question whether to restore it.
    pub fn age(&self) -> String {
        let minutes = now().saturating_sub(self.when) / 60;
        let count = |n: u64, what: &str| format!("{n} {what}{} ago", if n == 1 { "" } else { "s" });
        match minutes {
            0 => "less than a minute ago".into(),
            1..=59 => count(minutes, "minute"),
            60..=1439 => count(minutes / 60, "hour"),
            _ => count(minutes / 1440, "day"),
        }
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn recovery_folder(data: &Path) -> PathBuf {
    data.join("recovery")
}

fn recovery_file(data: &Path, folder: &Path) -> PathBuf {
    let mut hasher = DefaultHasher::new();
    folder.hash(&mut hasher);
    recovery_folder(data).join(format!("{:016x}.json", hasher.finish()))
}

fn read_recovery(file: &Path) -> Option<Recovery> {
    serde_json::from_slice(&fs::read(file).ok()?).ok()
}

/// The files of the project itself, as they are; pictures are not looked at.
fn read_project_files(folder: &Path) -> Files {
    let mut files = Files::new();
    let mut add = |name: String| {
        if let Ok(bytes) = fs::read(folder.join(&name)) {
            files.insert(name, bytes);
        }
    };
    add(store::PROJECT_FILE.into());
    for entry in fs::read_dir(folder.join("pages"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".json") && !name.starts_with('.') {
            add(format!("pages/{name}"));
        }
    }
    files
}

/// A folder name for a project: what was typed, without the characters some
/// systems do not allow.
pub fn folder_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| {
            if c.is_control() || "/\\:*?\"<>|".contains(c) {
                ' '
            } else {
                c
            }
        })
        .collect();
    let words: Vec<_> = clean.split_whitespace().collect();
    words.join(" ").trim_matches([' ', '.']).to_string()
}

/// `~` for the home folder, so that a path fits in a list.
pub fn short_path(path: &Path) -> String {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    match home.and_then(|home| path.strip_prefix(home).ok().map(Path::to_path_buf)) {
        Some(rest) => Path::new("~").join(rest).display().to_string(),
        None => path.display().to_string(),
    }
}

/// Where a project called `name` goes in `place`, or why it cannot go there.
pub fn new_folder(place: &str, name: &str) -> Result<PathBuf, String> {
    let dir = folder_name(name);
    if dir.is_empty() {
        return Err("Type a name for the project.".into());
    }
    let place = match (place.strip_prefix("~"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => PathBuf::from(home).join(rest.trim_start_matches(['/', '\\'])),
        _ => PathBuf::from(place),
    };
    if !place.is_absolute() {
        return Err("Choose the folder where the project has to go.".into());
    }
    let folder = place.join(dir);
    let used = fs::read_dir(&folder).is_ok_and(|mut entries| entries.next().is_some());
    if used || folder.is_file() {
        return Err("There is already something with this name. Choose another name.".into());
    }
    Ok(folder)
}

/// Copies the pictures of one project folder to another.
pub(crate) fn copy_assets(from: &Path, to: &Path) -> Result<(), String> {
    for asset in store::list_assets(from).map_err(|error| error.to_string())? {
        // `list_assets` only gives paths that stay inside a project.
        let target = to.join(&asset);
        let copy = || -> Result<(), StoreError> {
            let bytes = store::read_asset(from, &asset)?;
            store::write_atomic(&target, &bytes)
        };
        fs::create_dir_all(target.parent().unwrap_or(to))
            .map_err(|error| error.to_string())
            .and_then(|()| copy().map_err(|error| error.to_string()))
            .map_err(|error| format!("“{asset}” is not copied: {error}"))?;
    }
    Ok(())
}

impl Studio {
    // -- dialogs of the system ----------------------------------------------

    pub fn ask(
        &self,
        kind: Pick,
        title: &str,
        start: PathBuf,
        then: impl FnOnce(PathBuf) + 'static,
    ) {
        self.requests.borrow_mut().push(Request {
            kind,
            title: title.into(),
            start,
            then: Box::new(then),
        });
        wake_notifier()();
    }

    /// The oldest question that waits for the window.
    pub fn take_request(&self) -> Option<Request> {
        let mut requests = self.requests.borrow_mut();
        (!requests.is_empty()).then(|| requests.remove(0))
    }

    /// Answers the oldest question without a dialog.
    pub fn answer(&self, path: impl Into<PathBuf>) -> bool {
        match self.take_request() {
            Some(request) => {
                (request.then)(path.into());
                true
            }
            None => false,
        }
    }

    // -- new, open, close ---------------------------------------------------

    /// The question for a name and a place.
    pub fn ask_new(&self, template: &'static str) {
        self.leave(Next::New(template));
    }

    /// The folder new projects are put in: next to the last one, if any.
    pub fn default_place(&self) -> PathBuf {
        self.settings
            .peek_with(|s| {
                s.recent
                    .first()
                    .and_then(|r| r.folder.parent().map(PathBuf::from))
            })
            .filter(|p| p.is_dir())
            .unwrap_or_else(|| self.places.projects.clone())
    }

    pub fn create(&self, template: &str, name: &str, place: &str) -> Result<(), String> {
        let name = name.trim();
        let folder = new_folder(place, name)?;
        let template = templates::template(template).ok_or("This template is not there.")?;
        let project = template.project(name);
        self.write(&project, &folder)?;
        self.show_saved(project, folder);
        Ok(())
    }

    fn write(&self, project: &Project, folder: &Path) -> Result<(), String> {
        fs::create_dir_all(folder)
            .map_err(|error| format!("The folder cannot be made: {error}"))?;
        store::save(project, folder).map_err(|error| error.to_string())
    }

    fn show_saved(&self, project: Project, folder: PathBuf) {
        let name = project.name.clone();
        self.show(Some(Editor::new(project)), Some(folder.clone()));
        self.look_at_disk(&folder);
        self.change_settings(|s| s.note(name, folder));
    }

    fn look_at_disk(&self, folder: &Path) {
        let mut disk = self.disk.borrow_mut();
        disk.seen = read_project_files(folder);
        disk.lost = false;
        if disk.watch.as_ref().is_none_or(|w| w.path() != folder) {
            // Without a watch the check before saving still finds a change.
            let wake = wake_notifier();
            disk.watch = watch_with(folder, Recursion::On, move |_| wake()).ok();
        }
    }

    pub fn ask_open(&self) {
        let studio = self.clone();
        self.ask(
            Pick::Folder,
            "Open a project",
            self.default_place(),
            move |folder| {
                studio.leave(Next::Open(folder));
            },
        );
    }

    /// Opens a project. One with unsaved work from an earlier time asks what
    /// to do with that first.
    pub fn open(&self, folder: &Path) {
        // The same folder by another name would be another entry in the list.
        let folder = fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
        match read_recovery(&recovery_file(&self.places.data, &folder)) {
            Some(recovery) => self.dialog.set(Some(Dialog::Restore(recovery))),
            None => self.open_saved(&folder),
        }
    }

    fn open_saved(&self, folder: &Path) {
        let unfinished = folder.join(".saving.json").exists();
        match store::load(folder) {
            Ok(project) => {
                if unfinished {
                    // The last save was cut off. The model has put it right in
                    // memory; writing it now makes the folder right as well.
                    if let Err(error) = store::save(&project, folder) {
                        self.say(ToastTone::Error, error.to_string());
                    }
                }
                self.show_saved(project, folder.to_path_buf());
            }
            Err(error) => {
                let gone = !folder.is_dir();
                if gone {
                    self.change_settings(|s| s.forget(folder));
                }
                self.dialog.set(Some(Dialog::Message {
                    title: "The project cannot be opened".into(),
                    text: match error {
                        _ if gone => format!(
                            "The folder “{}” is not there any more. It was moved or removed.",
                            short_path(folder)
                        ),
                        StoreError::NotAProject(_) => {
                            "There is no project in this folder. Choose the folder that has the \
                             name of the project."
                                .into()
                        }
                        error => error.to_string(),
                    },
                }));
            }
        }
    }

    /// Goes on with `next`, after asking about unsaved work.
    pub fn leave(&self, next: Next) {
        self.finish_typing();
        if self.peek_dirty() {
            self.dialog.set(Some(Dialog::Unsaved(next)));
        } else {
            self.go_on(next);
        }
    }

    pub(crate) fn save_and_leave(&self, next: Next) {
        self.dialog.set(None);
        if self.save() {
            self.go_on(next);
        }
    }

    pub(crate) fn drop_and_leave(&self, next: Next) {
        self.dialog.set(None);
        self.remove_recovery();
        // Nothing may bring the dropped work back while the next thing opens.
        self.with_editor(Editor::mark_saved);
        self.go_on(next);
    }

    fn go_on(&self, next: Next) {
        match next {
            Next::Start => self.close(),
            Next::Quit => {
                self.stop_everything();
                let exit = self.exit.borrow().clone();
                exit();
            }
            Next::Open(folder) => self.open(&folder),
            Next::New(template) => {
                let title =
                    templates::template(template).map_or("My application", |t| match t.key {
                        "blank" => "My application",
                        _ => t.title,
                    });
                let place = self.default_place();
                // The first free name, so that Create works right away.
                let name = std::iter::once(title.to_string())
                    .chain((2..100).map(|n| format!("{title} {n}")))
                    .find(|name| !place.join(folder_name(name)).exists())
                    .unwrap_or_default();
                self.dialog.set(Some(Dialog::New {
                    template,
                    name,
                    place: short_path(&place),
                    error: None,
                }));
            }
        }
    }

    fn close(&self) {
        self.stop_preview();
        *self.disk.borrow_mut() = Disk::default();
        self.show(None, None);
    }

    // -- save ---------------------------------------------------------------

    /// Saves the project; `false` when it could not, or when there is a
    /// question to answer first.
    pub fn save(&self) -> bool {
        let Some(folder) = self.folder.peek() else {
            return false;
        };
        self.finish_typing();
        if !folder.is_dir() {
            self.dialog.set(Some(Dialog::Lost));
            return false;
        }
        if self.disk_changed(&folder) {
            self.dialog.set(Some(Dialog::Changed));
            return false;
        }
        self.save_over()
    }

    /// Saves without looking whether another program changed the files.
    pub(crate) fn save_over(&self) -> bool {
        let (Some(folder), Some(project)) = (self.folder.peek(), self.peek(Project::clone)) else {
            return false;
        };
        match self.write(&project, &folder) {
            Ok(()) => {
                self.with_editor(Editor::mark_saved);
                self.look_at_disk(&folder);
                self.remove_recovery();
                self.change_settings(|s| s.note(project.name, folder));
                self.refresh();
                true
            }
            Err(error) => {
                self.dialog.set(Some(Dialog::Message {
                    title: "The project is not saved".into(),
                    text: format!(
                        "{error}\n\nYour work is still here. Try again, or save it in another \
                         place."
                    ),
                }));
                false
            }
        }
    }

    pub fn ask_save_as(&self) {
        let Some(name) = self.peek(|p| p.name.clone()) else {
            return;
        };
        self.dialog.set(Some(Dialog::SaveAs {
            name: format!("{name} copy"),
            place: short_path(&self.default_place()),
            error: None,
        }));
    }

    /// Saves everything in a new folder and goes on there.
    pub fn save_as(&self, name: &str, place: &str) -> Result<(), String> {
        let folder = new_folder(place, name)?;
        let (Some(old), Some(project)) = (self.folder.peek(), self.peek(Project::clone)) else {
            return Err("There is no project open.".into());
        };
        self.write(&project, &folder)?;
        // The pictures the project uses, unless its folder was lost.
        if old.is_dir() {
            copy_assets(&old, &folder)?;
        }
        self.remove_recovery();
        self.with_editor(Editor::mark_saved);
        self.folder.set(Some(folder.clone()));
        self.look_at_disk(&folder);
        self.change_settings(|s| s.note(project.name, folder));
        self.refresh();
        Ok(())
    }

    // -- changes by another program ------------------------------------------

    fn disk_changed(&self, folder: &Path) -> bool {
        let now = read_project_files(folder);
        // A folder that is gone is not a change: saving makes it again.
        !now.is_empty() && now != self.disk.borrow().seen
    }

    /// Looks whether the watch saw something. Called for every frame.
    pub(crate) fn poll_disk(&self) {
        self.poll_build();
        let seen = self
            .disk
            .borrow()
            .watch
            .as_ref()
            .is_some_and(|w| !w.poll().is_empty());
        if seen {
            self.check_disk();
        }
    }

    /// Takes over what another program changed, or asks when there is unsaved
    /// work here as well.
    pub fn check_disk(&self) {
        let Some(folder) = self.folder.peek() else {
            return;
        };
        if !folder.is_dir() {
            // Said once; saving asks again.
            if !self.disk.borrow().lost && self.dialog.peek_with(Option::is_none) {
                self.disk.borrow_mut().lost = true;
                self.dialog.set(Some(Dialog::Lost));
            }
            return;
        }
        if !self.disk_changed(&folder) {
            return;
        }
        if self.peek_dirty() {
            if self.dialog.peek_with(Option::is_none) {
                self.dialog.set(Some(Dialog::Changed));
            }
        } else {
            self.reload();
        }
    }

    /// Opens the files again as they are now on disk.
    pub(crate) fn reload(&self) {
        let Some(folder) = self.folder.peek() else {
            return;
        };
        match store::load(&folder) {
            Ok(project) => {
                let (page, selection) = (self.page.peek(), self.selection.peek());
                self.remove_recovery();
                self.show_saved(project, folder);
                if self.peek(|p| p.page(&page).is_some()) == Some(true) {
                    self.page.set(page);
                    self.selection.set(selection);
                    self.refresh();
                }
                self.forget_missing();
                self.say(
                    ToastTone::Info,
                    "Another program changed the project. The new version is open.",
                );
            }
            // Often a program that is still writing; the next change or the
            // next save looks again.
            Err(error) => self.say(
                ToastTone::Warning,
                format!("Another program changed the project, but it cannot be read: {error}"),
            ),
        }
    }

    fn forget_missing(&self) {
        let left = self.peek_page(|_, page| {
            let mut nodes = self.selection.peek();
            nodes.retain(|id| page.root.find(id).is_some());
            nodes
        });
        self.selection.set_if_changed(left.unwrap_or_default());
    }

    // -- recovery -----------------------------------------------------------

    /// Writes unsaved work to the recovery file after a short while. Changes
    /// that follow each other quickly are written once.
    pub(crate) fn plan_recovery(&self) {
        let Some(tasks) = self.tasks.get() else {
            return;
        };
        if self.recovery_planned.replace(true) {
            return;
        }
        let (wait, studio) = (self.autosave_after.get(), self.clone());
        tasks.spawn_blocking(
            move |_| std::thread::sleep(wait),
            move |()| {
                studio.recovery_planned.set(false);
                studio.write_recovery();
            },
        );
    }

    fn write_recovery(&self) {
        let (Some(folder), Some(tasks)) = (self.folder.peek(), self.tasks.get()) else {
            return;
        };
        if !self.peek_dirty() {
            return;
        }
        let Some(recovery) = self.peek(|project| {
            let files = store::to_files(project).ok()?;
            Some(Recovery {
                name: project.name.clone(),
                folder: folder.clone(),
                when: now(),
                files: files
                    .into_iter()
                    .filter_map(|(name, bytes)| Some((name, String::from_utf8(bytes).ok()?)))
                    .collect(),
            })
        }) else {
            return;
        };
        let file = recovery_file(&self.places.data, &folder);
        let (written, studio, session) = (file.clone(), self.clone(), self.session.get());
        tasks.spawn_blocking(
            move |_| {
                fs::create_dir_all(file.parent().unwrap_or(&file))?;
                let bytes = serde_json::to_vec(&recovery)?;
                store::write_atomic(&file, &bytes)
                    .map_err(|error| std::io::Error::other(error.to_string()))
            },
            move |done| match done {
                // Saved or dropped while this was being written.
                Ok(()) if studio.session.get() != session || !studio.peek_dirty() => {
                    drop(fs::remove_file(&written));
                }
                Ok(()) => {}
                Err(error) => eprintln!("Silka Studio: no recovery file: {error}"),
            },
        );
    }

    fn remove_recovery(&self) {
        if let Some(folder) = self.folder.peek() {
            drop(fs::remove_file(recovery_file(&self.places.data, &folder)));
        }
    }

    /// Unsaved work of an earlier run, the newest first.
    pub fn recoveries(&self) -> Vec<Recovery> {
        let mut found: Vec<_> = fs::read_dir(recovery_folder(&self.places.data))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| read_recovery(&entry.path()))
            .collect();
        found.sort_by_key(|r| std::cmp::Reverse(r.when));
        found
    }

    /// Asked once when the Studio starts after it stopped without warning.
    pub fn offer_recovery(&self) {
        if let Some(recovery) = self.recoveries().into_iter().next() {
            self.dialog.set(Some(Dialog::Restore(recovery)));
        }
    }

    pub(crate) fn restore(&self, recovery: &Recovery) {
        self.dialog.set(None);
        let files = recovery
            .files
            .iter()
            .map(|(name, text)| (name.clone(), text.clone().into_bytes()))
            .collect();
        match store::from_files(&files) {
            Ok(project) => {
                let mut editor = Editor::new(project);
                editor.mark_unsaved();
                self.show(Some(editor), Some(recovery.folder.clone()));
                self.look_at_disk(&recovery.folder);
                self.say(
                    ToastTone::Success,
                    "Your work is back. Save it to keep it in the project.",
                );
            }
            Err(error) => {
                self.dialog.set(Some(Dialog::Message {
                    title: "The work cannot be restored".into(),
                    text: error.to_string(),
                }));
            }
        }
    }

    /// Throws the recovered work away and opens the project as it was saved.
    pub(crate) fn drop_recovery(&self, recovery: &Recovery) {
        self.dialog.set(None);
        drop(fs::remove_file(recovery_file(
            &self.places.data,
            &recovery.folder,
        )));
        self.open_saved(&recovery.folder);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_name_is_safe_on_every_system() {
        assert_eq!(folder_name("Orders: 2026/27 "), "Orders 2026 27");
        assert_eq!(folder_name("../.."), "");
        assert_eq!(folder_name("Café"), "Café");
    }

    #[test]
    fn a_project_never_goes_into_a_folder_with_something_in_it() {
        let place = std::env::temp_dir().join(format!("studio-new-{}", std::process::id()));
        fs::create_dir_all(place.join("Used")).unwrap();
        fs::write(place.join("Used/letter.txt"), "keep me").unwrap();
        let place = place.display().to_string();
        assert!(new_folder(&place, "Used").is_err());
        assert!(new_folder(&place, "Free").is_ok());
        assert!(new_folder(&place, "  ").is_err());
        assert!(new_folder("somewhere", "Free").is_err());
    }
}
