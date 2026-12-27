//! Working on one project with others: sending versions and getting theirs.

use std::collections::BTreeMap;
use std::rc::Rc;

use silka::widgets::ToastTone;

use super::merge::{combine, Combined, Conflict, Keep};
use super::repo::{self, Meeting, Snapshot};
use super::run::{Done, Git, GitError};
use super::{History, Shown};
use crate::studio::Studio;

/// The work of others next to mine, while the user decides.
#[derive(Debug, Clone, PartialEq)]
pub struct Open {
    pub conflicts: Vec<Conflict>,
    meeting: Meeting,
    base: Option<Snapshot>,
    mine: Snapshot,
    theirs: Snapshot,
}

/// What getting came to.
enum Got {
    /// The project is not shared.
    NotShared,
    Nothing,
    Fits(Meeting, Box<Combined>),
    Questions(Box<Open>),
}

fn get(git: &Git) -> Done<Got> {
    let Some(remote) = repo::fetch(git)? else {
        return Ok(Got::NotShared);
    };
    let Some(meeting) = repo::meeting(git, &remote)? else {
        return Ok(Got::Nothing);
    };
    let theirs = repo::snapshot(git, &meeting.theirs).map_err(|error| match error {
        GitError::Failed(_, details) => GitError::Failed(
            "What is shared at this address is not a project of the Studio, or one of a newer \
             Studio."
                .into(),
            details,
        ),
        error => error,
    })?;
    let mine = repo::snapshot(git, &meeting.mine)?;
    let base = match &meeting.base {
        Some(base) => repo::snapshot(git, base).ok(),
        None => None,
    };
    let done = combine(base.as_ref(), &mine, &theirs, &BTreeMap::new());
    Ok(match done.map_err(no_fit)? {
        Ok(combined) => Got::Fits(meeting, Box::new(combined)),
        Err(conflicts) => Got::Questions(Box::new(Open {
            conflicts,
            meeting,
            base,
            mine,
            theirs,
        })),
    })
}

fn no_fit(why: String) -> GitError {
    GitError::Failed(
        "Your version and the one of the others cannot be put together, so nothing was changed."
            .into(),
        why,
    )
}

impl Studio {
    /// Everything of this computer is in a version. Says so when it is not.
    fn all_kept(&self) -> bool {
        let changed = self
            .history
            .history
            .peek_with(|h| matches!(&**h, History::Kept(overview) if overview.changed));
        if !changed && !self.peek_dirty() {
            return true;
        }
        self.history.error.set(Some((
            "Save a version of your own changes first. Then nothing can get lost.".into(),
            String::new(),
        )));
        self.focus_on("version note");
        false
    }

    /// Gets what others sent and puts it together with what is here.
    pub fn get_versions(&self) {
        if !self.all_kept() {
            return;
        }
        self.with_git(
            Some("Getting the versions of others…"),
            get,
            |studio, done| {
                match done {
                    Ok(Got::NotShared) => studio.show_sharing(),
                    Ok(Got::Nothing) => {
                        studio.say(ToastTone::Info, "You have everything the others sent.");
                    }
                    Ok(Got::Fits(meeting, combined)) => studio.take_combined(&meeting, &combined),
                    Ok(Got::Questions(open)) => {
                        studio.history.answers.set(BTreeMap::new());
                        studio.history.open.set(Some(Rc::new(*open)));
                        studio.history.shown.set_if_changed(Shown::Versions);
                        studio.make_room_for_history();
                    }
                    Err(error) => studio.history_failed(&error),
                }
                studio.read_history();
            },
        );
    }

    /// Writes the outcome. This happens in the window, in one go, so that the
    /// project cannot change halfway.
    fn take_combined(&self, meeting: &Meeting, combined: &Combined) {
        if self.peek_dirty() {
            self.all_kept();
            return;
        }
        let done = self.git_now().and_then(|git| {
            let who = self.version_person();
            repo::settle(&git, meeting, &combined.project, &combined.files, &who)
        });
        // Also after a failure: what is on disk counts.
        self.reload_quietly();
        match done {
            Ok(()) => {
                self.history.open.set(None);
                self.say(
                    ToastTone::Success,
                    "The versions of the others are in your project.",
                );
            }
            Err(error) => self.history_failed(&error),
        }
    }

    /// For one page or setting: whose to take.
    pub fn answer_conflict(&self, key: &str, keep: Keep) {
        self.history.answers.update(|answers| {
            answers.insert(key.into(), keep);
        });
    }

    /// Puts everything together after all questions are answered.
    pub fn finish_getting(&self) {
        let Some(open) = self.history.open.peek() else {
            return;
        };
        let answers = self.history.answers.peek();
        let done = combine(open.base.as_ref(), &open.mine, &open.theirs, &answers);
        match done.map_err(no_fit) {
            Ok(Ok(combined)) => self.take_combined(&open.meeting, &combined),
            Ok(Err(_)) => {}
            Err(error) => self.history_failed(&error),
        }
        self.read_history();
    }

    /// Leaves the versions of the others for another time.
    pub fn stop_getting(&self) {
        self.history.open.set(None);
        self.history.answers.set(BTreeMap::new());
    }

    /// Gives the others the versions of this computer.
    pub fn send_versions(&self) {
        self.with_git(
            Some("Sending your versions…"),
            repo::send,
            |studio, done| {
                match done {
                    Ok(()) => studio.say(ToastTone::Success, "Your versions are sent."),
                    Err(error) => studio.history_failed(&error),
                }
                studio.read_history();
            },
        );
    }

    pub fn show_sharing(&self) {
        self.history.shown.set_if_changed(Shown::Sharing);
    }

    /// Remembers the address that was typed, when there is a place there.
    pub fn connect_sharing(&self) {
        let Some(address) = self.history.address.peek() else {
            return;
        };
        if let Err(why) = repo::check_address(&address) {
            self.history.error.set(Some((why, String::new())));
            return;
        }
        self.with_git(
            Some("Looking for the address…"),
            move |git| repo::connect(git, &address),
            |studio, done| {
                match done {
                    Ok(()) => {
                        studio.history.address.set(None);
                        studio.history.shown.set_if_changed(Shown::Versions);
                        studio.say(
                            ToastTone::Success,
                            "The project is connected. “Send” gives the others your versions.",
                        );
                    }
                    Err(error) => studio.history_failed(&error),
                }
                studio.read_history();
            },
        );
    }
}
