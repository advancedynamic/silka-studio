//! The history of the project: saving versions, looking at them, going back,
//! and working on a project with others.
//!
//! Git does the keeping, but the words here are those of somebody who has never
//! heard of it. [`repo`] talks to Git, [`words`] says what changed, [`merge`]
//! puts the work of two people together, and [`restore`] goes back.
//!
//! Two rules keep the work of the user safe. Going back is a change like any
//! other, which can be undone. And nothing from others is written before
//! everything on this computer is saved as a version.

pub mod library;
pub mod merge;
mod panel;
pub mod repo;
mod restore;
pub mod run;
mod sharing;
mod versions;
pub mod words;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::rc::Rc;

use silka::core::signals::{Runtime, Signal};
use silka::widgets::ToastTone;
use studio_package::Cancel;

use crate::commands::{command, on, Command, Section, CMD_ALT};
use crate::settings::Person;
use crate::studio::{BottomTab, Studio};

use library::LibraryState;
use merge::Keep;
pub use panel::history;
pub use repo::{History, Overview, Version};
use run::{Done, Git, GitError, Tool};
pub use sharing::Open;
pub(crate) use versions::place_for_picture;
pub use versions::Earlier;
use words::Change;

/// The commands of this module, shown in every menu.
pub const COMMANDS: &[Command] = &[
    command(
        Section::File,
        "history.save",
        "Save a version…",
        on(CMD_ALT, 's'),
        crate::commands::is_open,
        Studio::ask_version,
    )
    .first(),
    command(
        Section::Arrange,
        "library.open",
        "Component library…",
        on(CMD_ALT, 'l'),
        crate::commands::is_open,
        Studio::open_library,
    )
    .first(),
];

/// The height the history needs to be useful.
const HEIGHT: f32 = 260.0;

/// What the panel shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Shown {
    #[default]
    Versions,
    /// Who changed what.
    Activity,
    /// Working with others.
    Sharing,
}

/// The changes of a version, once they are worked out.
pub type Changes = Result<Vec<Change>, String>;

pub struct HistoryState {
    pub history: Signal<Rc<History>>,
    pub shown: Signal<Shown>,
    /// The note for the next version.
    pub note: Signal<String>,
    /// The version whose changes are shown.
    pub chosen: Signal<Option<String>>,
    pub changes: Signal<BTreeMap<String, Rc<Changes>>>,
    /// Only the versions of this person.
    pub only: Signal<Option<String>>,
    /// Something that takes a while: what to say about it.
    pub busy: Signal<Option<&'static str>>,
    /// What went wrong, and what Git said about it.
    pub error: Signal<Option<(String, String)>>,
    /// The address that is being typed.
    pub address: Signal<Option<String>>,
    /// Work of others that does not fit with mine by itself.
    pub open: Signal<Option<Rc<Open>>>,
    pub answers: Signal<BTreeMap<String, Keep>>,
    /// The version in the dialog.
    pub earlier: Signal<Option<Rc<Earlier>>>,
    pub library: LibraryState,
    /// How Git is started; tests keep it away from the settings of the user.
    pub tool: RefCell<Tool>,
    cancel: RefCell<Cancel>,
    /// The project the history was read for, and its folder.
    read_for: Cell<Option<u64>>,
    folder: RefCell<Option<PathBuf>>,
    asked: RefCell<BTreeSet<String>>,
    /// The cursor belongs in the note as soon as the history is read.
    wants_note: Cell<bool>,
}

impl HistoryState {
    pub fn new(rt: &Runtime) -> Self {
        Self {
            history: rt.signal(Rc::default()),
            shown: rt.signal(Shown::default()),
            note: rt.signal(String::new()),
            chosen: rt.signal(None),
            changes: rt.signal(BTreeMap::new()),
            only: rt.signal(None),
            busy: rt.signal(None),
            error: rt.signal(None),
            address: rt.signal(None),
            open: rt.signal(None),
            answers: rt.signal(BTreeMap::new()),
            earlier: rt.signal(None),
            library: LibraryState::new(rt),
            tool: RefCell::default(),
            cancel: RefCell::default(),
            read_for: Cell::new(None),
            folder: RefCell::default(),
            asked: RefCell::default(),
            wants_note: Cell::new(false),
        }
    }
}

impl Studio {
    /// Does something with Git away from the window. `doing` is what the panel
    /// says meanwhile; without it nobody has to wait. The answer is dropped
    /// when another project was opened.
    fn with_git<T: Send + 'static>(
        &self,
        doing: Option<&'static str>,
        work: impl FnOnce(&Git) -> Done<T> + Send + 'static,
        then: impl FnOnce(&Studio, Done<T>) + 'static,
    ) {
        let (Some(folder), Some(tasks)) = (self.folder.peek(), self.tasks.get()) else {
            return;
        };
        let own = &self.history;
        if doing.is_some() {
            if own.busy.peek_with(Option::is_some) {
                return;
            }
            own.busy.set(doing);
            own.error.set_if_changed(None);
            *own.cancel.borrow_mut() = Cancel::default();
        }
        let mut tool = own.tool.borrow().clone();
        if doing.is_some() {
            tool.cancel = own.cancel.borrow().clone();
        }
        let (studio, session) = (self.clone(), self.session.get());
        let waits = doing.is_some();
        tasks.spawn_blocking(
            move |_| work(&Git::new(&tool, &folder)?),
            move |done| {
                if waits {
                    studio.history.busy.set(None);
                }
                if studio.session.get() == session {
                    then(&studio, done);
                }
            },
        );
    }

    /// Git for something that is over in a moment, in the window itself.
    fn git_now(&self) -> Done<Git> {
        let folder = self
            .folder
            .peek()
            .ok_or_else(|| GitError::say("There is no project open."))?;
        Git::new(&self.history.tool.borrow(), &folder)
    }

    fn history_failed(&self, error: &GitError) {
        let details = match error {
            GitError::Stopped => {
                self.say(ToastTone::Info, "Stopped.");
                return;
            }
            GitError::Failed(_, details) => crate::preview::log::clean(details),
            GitError::Missing => String::new(),
        };
        self.history.error.set(Some((error.to_string(), details)));
    }

    pub fn stop_sharing(&self) {
        self.history.cancel.borrow().cancel();
        self.history.library.cancel.borrow().cancel();
    }

    /// Reads the history again, away from the window.
    pub fn read_history(&self) {
        self.history.read_for.set(Some(self.session.get()));
        let folder = self.folder.peek();
        if self.history.folder.replace(folder.clone()) != folder {
            // Another project, and not the same one read again.
            let own = &self.history;
            own.chosen.set_if_changed(None);
            own.changes.update(BTreeMap::clear);
            own.asked.borrow_mut().clear();
            own.only.set_if_changed(None);
            own.error.set_if_changed(None);
            own.address.set_if_changed(None);
            own.open.set(None);
            own.note.set_if_changed(String::new());
        }
        self.with_git(None, repo::read, |studio, done| {
            let found = match done {
                Ok(found) => found,
                Err(GitError::Missing) => History::NoGit,
                Err(error) => History::Failed(error.to_string()),
            };
            studio.history.history.set(Rc::new(found));
            if studio.history.wants_note.take() {
                studio.focus_on("version note");
            }
        });
    }

    /// The history on the screen has to follow what is saved.
    pub(crate) fn history_may_be_old(&self) {
        if self.history.read_for.get() == Some(self.session.get()) {
            self.read_history();
        }
    }

    /// Opens the history with the cursor where the note goes.
    pub fn ask_version(&self) {
        self.history.shown.set_if_changed(Shown::Versions);
        let there =
            self.settings.peek_with(|s| s.bottom) && self.bottom_tab.peek() == BottomTab::History;
        self.make_room_for_history();
        if !there {
            self.open_bottom(BottomTab::History);
        }
        let known = self.history.read_for.get() == Some(self.session.get())
            && self
                .history
                .history
                .peek_with(|h| !matches!(**h, History::Loading));
        self.history.wants_note.set(!known);
        self.focus_on("version note");
    }

    fn make_room_for_history(&self) {
        if self.settings.peek_with(|s| s.bottom_height) < HEIGHT {
            self.change_settings(|s| s.bottom_height = HEIGHT);
        }
    }

    /// The name on new versions: what was typed here, or else what Git knows.
    pub fn version_person(&self) -> Person {
        let own = self.settings.peek_with(|s| s.person.clone());
        if !own.name.trim().is_empty() {
            return own;
        }
        self.history.history.peek_with(|history| match &**history {
            History::None(person) => person.clone(),
            History::Kept(overview) => overview.person.clone(),
            _ => Person::default(),
        })
    }
}
