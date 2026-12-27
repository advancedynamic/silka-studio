//! The history of the project, for people who keep it with Git.
//!
//! It only reads: the versions that were saved with Git, by this or another
//! program. Saving a version, starting a history and going back to an older
//! version are still to come, and belong in this module.

use std::cell::Cell;
use std::path::Path;
use std::process::{Command as Process, Stdio};
use std::rc::Rc;

use silka::core::signals::{Runtime, Signal};
use silka::core::view::pad;
use silka::prelude::*;

use crate::commands::Command;
use crate::kit::*;
use crate::studio::Studio;

/// The commands of this panel, shown in every menu.
pub const COMMANDS: &[Command] = &[];

const MOST: &str = "200";

#[derive(Debug, Clone, PartialEq)]
pub struct Version {
    pub id: String,
    pub who: String,
    /// "3 days ago"
    pub when: String,
    pub what: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum History {
    #[default]
    Loading,
    /// Git is not on this computer.
    NoGit,
    /// The project is not kept with Git.
    None,
    Versions(Vec<Version>),
}

pub struct HistoryState {
    pub history: Signal<Rc<History>>,
    /// The project the history was read for.
    read_for: Cell<Option<u64>>,
}

impl HistoryState {
    pub fn new(rt: &Runtime) -> Self {
        Self {
            history: rt.signal(Rc::default()),
            read_for: Cell::new(None),
        }
    }
}

/// Runs Git in the folder. `None` when there is no Git.
///
/// A project can come from somebody else together with its Git settings, so
/// nothing is run that lets those start a program: no `status` (filters and
/// `fsmonitor`), no signatures, no pager.
fn git(folder: &Path, arguments: &[&str]) -> Option<std::process::Output> {
    // Without the developer tools, `git` on a Mac only offers to install them.
    let mut program = "git";
    if cfg!(target_os = "macos") {
        let tools = Process::new("/usr/bin/xcode-select")
            .arg("-p")
            .output()
            .is_ok_and(|o| o.status.success());
        let own = ["/opt/homebrew/bin/git", "/usr/local/bin/git"];
        match own.into_iter().find(|path| Path::new(path).exists()) {
            Some(path) => program = path,
            None if !tools => return None,
            None => {}
        }
    }
    let mut git = Process::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // No console window next to the Studio.
        git.creation_flags(0x0800_0000);
    }
    git.arg("-C")
        .arg(folder)
        .args(["--no-pager", "-c", "core.fsmonitor=false"])
        .args(["-c", "log.showSignature=false"])
        .args(arguments)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .output()
        .ok()
}

pub(crate) fn read_history(folder: &Path) -> History {
    let format = "--format=%h%x1f%an%x1f%ar%x1f%s";
    let log = ["log", "-n", MOST, "--no-ext-diff", format, "--", "."];
    match git(folder, &log) {
        None => History::NoGit,
        Some(output) if !output.status.success() => History::None,
        Some(output) => versions(&String::from_utf8_lossy(&output.stdout)),
    }
}

fn versions(log: &str) -> History {
    let found: Vec<_> = log
        .lines()
        .filter_map(|line| {
            let mut parts = line.splitn(4, '\u{1f}').map(str::to_string);
            Some(Version {
                id: parts.next()?,
                who: parts.next()?,
                when: parts.next()?,
                what: parts.next()?,
            })
        })
        .collect();
    if found.is_empty() {
        History::None
    } else {
        History::Versions(found)
    }
}

impl Studio {
    /// Reads the history again, away from the window.
    pub fn read_history(&self) {
        let (Some(folder), Some(tasks)) = (self.folder.peek(), self.tasks.get()) else {
            return;
        };
        let session = self.session.get();
        self.history.read_for.set(Some(session));
        let studio = self.clone();
        tasks.spawn_blocking(
            move |_| read_history(&folder),
            move |found| {
                if studio.session.get() == session {
                    studio.history.history.set(Rc::new(found));
                }
            },
        );
    }
}

/// The panel. A component of its own, so it can keep state.
pub fn history(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    studio.folder.get();
    if studio.history.read_for.get() != Some(studio.session.get()) {
        studio.read_history();
    }
    let found = studio.history.history.get();
    let versions =
        match &*found {
            History::Loading => return nothing("Reading the history…", ""),
            History::NoGit => return nothing(
                "Git is not on this computer",
                "Git keeps every saved version of a project. Install it from git-scm.com to see \
                 them here.",
            ),
            History::None => {
                return nothing(
                    "No earlier versions",
                    "This project is not kept with Git. When it is, every saved version is listed \
                 here.",
                )
            }
            History::Versions(versions) => versions,
        };
    let rows = versions.iter().map(|v| {
        pad(
            edges(0.0, EDGE, 0.0, EDGE),
            line(
                ROW,
                10.0,
                [
                    wide(110.0, faint(&v.when)),
                    wide(130.0, faint(&v.who)),
                    cut(body(&v.what)),
                ],
            ),
        )
        .key(v.id.as_str())
        .into()
    });
    scroll_view(stretched(rows)).focusable(false).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lines_of_git_become_versions() {
        let log = "a1\u{1f}Ann\u{1f}2 days ago\u{1f}Add a page\nbroken\n";
        let History::Versions(found) = versions(log) else {
            panic!("versions");
        };
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].what, "Add a page");
        assert_eq!(versions(""), History::None);
    }

    #[test]
    fn a_folder_without_git_has_no_history() {
        let folder = std::env::temp_dir().join(format!("studio-no-git-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        assert!(matches!(
            read_history(&folder),
            History::None | History::NoGit
        ));
    }
}
