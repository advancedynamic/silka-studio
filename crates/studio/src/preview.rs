//! Trying the application out: the real player in a window of its own, with
//! the project as it is now, saved or not.
//!
//! The player gets a copy, so that a preview never changes the project. When
//! the project changes the copy is written again after a moment of rest, and
//! the player takes it over or is started again on the page that was open.

pub mod log;
mod panel;
mod player;

use std::cell::{Cell, RefCell};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use silka::core::signals::{Runtime, Signal};
use silka::widgets::ToastTone;
use studio_model::document::Project;
use studio_model::store;

use crate::commands::{command, on, Command, Section, CMD, CMD_SHIFT};
use crate::files::copy_assets;
use crate::studio::Studio;

use log::{clean, Entries, Event, Kind};
pub use panel::run_log;
use player::{find_player, launch, sweep, Claim};
pub use player::{Program, Start};

pub const COMMANDS: &[Command] = &[
    command(
        Section::Run,
        "run.preview",
        "Preview",
        on(CMD, 'r'),
        crate::commands::is_open,
        Studio::start_preview,
    ),
    command(
        Section::Run,
        "run.stop",
        "Stop the preview",
        on(CMD_SHIFT, 'r'),
        |s| s.preview.running.peek(),
        Studio::stop_preview,
    ),
    command(
        Section::Run,
        "run.log",
        "Show what the preview does",
        None,
        crate::commands::is_open,
        Studio::show_run_log,
    ),
];

/// Starts the player with a project, or says why it cannot.
type Launch = Rc<dyn Fn(&Start) -> Result<Box<dyn Program>, String>>;

/// Whether a window that is open for `old` is also right for `new`. Its size,
/// its title and its colours are decided when it opens.
fn has_same_window(old: &Project, new: &Project) -> bool {
    old.window == new.window
        && old.theme == new.theme
        && old.icon == new.icon
        && old.id == new.id
        && old.name == new.name
        && old.navigation == new.navigation
}

/// Lines the player listens to.
const RELOAD: &str = r#"{"do": "reload"}"#;

pub struct PreviewState {
    /// Whether the application runs now.
    pub running: Signal<bool>,
    /// What the application did.
    pub entries: Signal<Entries>,
    /// The project changed and the running application does not show it yet.
    pub behind: Signal<bool>,
    /// An earlier version that is being tried out, by its note.
    pub earlier: Signal<Option<String>>,
    /// How long the project has to rest before the preview follows.
    pub follow_after: Cell<Duration>,
    launch: RefCell<Launch>,
    program: RefCell<Option<Box<dyn Program>>>,
    started: Cell<Option<Instant>>,
    page: RefCell<Option<String>>,
    can_reload: Cell<bool>,
    /// The last thing it wrote that is not for the Studio, for when it fails.
    last_words: RefCell<String>,
    /// What the application shows, and the revision it was looked at.
    shown: RefCell<Option<Project>>,
    seen: Cell<u64>,
    planned: Cell<bool>,
    claim: RefCell<Option<Claim>>,
}

impl PreviewState {
    pub fn new(rt: &Runtime) -> Self {
        Self {
            running: rt.signal(false),
            entries: rt.signal(Entries::default()),
            behind: rt.signal(false),
            earlier: rt.signal(None),
            follow_after: Cell::new(Duration::from_millis(1200)),
            launch: RefCell::new(Rc::new(|start| {
                let player = find_player().ok_or(
                    "The program that shows a preview is missing. Install Silka Studio again to \
                     get it back.",
                )?;
                launch(&player, start)
            })),
            program: RefCell::default(),
            started: Cell::new(None),
            page: RefCell::default(),
            can_reload: Cell::new(false),
            last_words: RefCell::default(),
            shown: RefCell::default(),
            seen: Cell::new(0),
            planned: Cell::new(false),
            claim: RefCell::default(),
        }
    }

    /// Uses something else than the player; for tests.
    pub fn launch_with(
        &self,
        launch: impl Fn(&Path) -> Result<Box<dyn Program>, String> + 'static,
    ) {
        self.start_with(move |start| launch(&start.folder));
    }

    /// The same, for a test that also looks at the page.
    pub fn start_with(
        &self,
        launch: impl Fn(&Start) -> Result<Box<dyn Program>, String> + 'static,
    ) {
        *self.launch.borrow_mut() = Rc::new(launch);
    }

    /// Runs this program as the player.
    pub fn use_player(&self, player: PathBuf) {
        self.start_with(move |start| launch(&player, start));
    }

    fn at(&self) -> Duration {
        self.started
            .get()
            .map_or(Duration::ZERO, |start| start.elapsed())
    }

    fn note(&self, kind: Kind, text: impl Into<String>, bad: bool) {
        let at = self.at();
        self.entries
            .update(|entries| entries.add(at, kind, text).bad = bad);
    }
}

impl Studio {
    fn previews(&self) -> PathBuf {
        self.places.data.join("preview")
    }

    /// One per running Studio, because two can be open.
    fn preview_folder(&self) -> PathBuf {
        self.previews().join(std::process::id().to_string())
    }

    /// Before the Studio closes: no program and no copy stays behind.
    pub(crate) fn stop_everything(&self) {
        self.stop_build();
        self.stop_sharing();
        self.stop_preview();
        let folder = self.preview_folder();
        drop(fs::remove_dir_all(&folder));
        if self.preview.claim.borrow_mut().take().is_some() {
            drop(fs::remove_file(folder.with_extension("lock")));
        }
    }

    /// Clears what a Studio that stopped without warning left behind.
    pub(crate) fn sweep_previews(&self) {
        let previews = self.previews();
        std::thread::spawn(move || sweep(&previews));
    }

    /// Writes `project` with the pictures of `pictures` where the player finds
    /// it. `fresh` empties the folder first; without it a running player can go
    /// on reading.
    fn write_preview(
        &self,
        project: &Project,
        pictures: Option<&Path>,
        fresh: bool,
    ) -> Result<PathBuf, String> {
        let folder = self.preview_folder();
        let whole = |error: std::io::Error| format!("The preview cannot be written: {error}");
        if fresh && folder.exists() {
            fs::remove_dir_all(&folder).map_err(whole)?;
        }
        store::private_folder(&folder).map_err(whole)?;
        let claim = &mut *self.preview.claim.borrow_mut();
        if claim.is_none() {
            *claim = Claim::on(&folder);
        }
        store::save(project, &folder).map_err(|error| error.to_string())?;
        // Without the pictures of a folder that is gone the rest still works.
        if let Some(own) = pictures.filter(|own| own.is_dir()) {
            copy_assets(own, &folder)?;
        }
        Ok(folder)
    }

    /// Starts the application, or starts it again with what changed.
    pub fn start_preview(&self) {
        self.finish_typing();
        self.stop_preview();
        self.preview.earlier.set_if_changed(None);
        self.preview.entries.update(Entries::clear);
        self.preview.started.set(Some(Instant::now()));
        *self.preview.page.borrow_mut() = None;
        self.launch_now();
    }

    /// Tries out an earlier version. It does not follow the project.
    pub(crate) fn preview_earlier(
        &self,
        title: &str,
        project: &Project,
        pictures: &[(String, Vec<u8>)],
    ) {
        self.stop_preview();
        self.preview.entries.update(Entries::clear);
        self.preview.started.set(Some(Instant::now()));
        *self.preview.page.borrow_mut() = None;
        self.preview.earlier.set(Some(title.into()));
        let started = self.write_preview(project, None, true).and_then(|folder| {
            for (path, bytes) in pictures {
                let file = crate::git::place_for_picture(&folder, path)?;
                store::write_atomic(&file, bytes).map_err(|error| error.to_string())?;
            }
            self.start_program(folder, None)
        });
        self.tell_started(started, format!("Started the version “{title}”"));
    }

    fn start_program(&self, folder: PathBuf, page: Option<String>) -> Result<(), String> {
        let launch = self.preview.launch.borrow().clone();
        let program = launch(&Start { folder, page })?;
        *self.preview.program.borrow_mut() = Some(program);
        self.preview.can_reload.set(false);
        self.preview.last_words.borrow_mut().clear();
        self.preview.running.set(true);
        Ok(())
    }

    fn tell_started(&self, started: Result<(), String>, words: String) {
        match started {
            Ok(()) => self.preview.note(Kind::Preview, words, false),
            Err(why) => {
                self.preview.earlier.set_if_changed(None);
                self.preview.note(Kind::Error, why.clone(), true);
                self.say(ToastTone::Error, why);
            }
        }
    }

    fn launch_now(&self) {
        let again = self.preview.page.borrow().clone();
        let started = match (self.peek(Clone::clone), self.folder.peek()) {
            (Some(project), Some(own)) => {
                let done = self
                    .write_preview(&project, Some(&own), true)
                    .and_then(|folder| {
                        let page = again.clone().filter(|id| project.page(id).is_some());
                        self.start_program(folder, page)
                    });
                *self.preview.shown.borrow_mut() = Some(project);
                self.preview.seen.set(self.revision.peek());
                done
            }
            _ => Err("There is no project open.".into()),
        };
        self.preview.behind.set_if_changed(false);
        let words = if again.is_some() {
            "Started again with your changes"
        } else {
            "Started"
        };
        self.tell_started(started, words.into());
    }

    pub fn stop_preview(&self) {
        let program = self.preview.program.borrow_mut().take();
        if let Some(mut program) = program {
            program.stop();
            self.preview.note(Kind::Preview, "Stopped", false);
        }
        self.preview.behind.set_if_changed(false);
        self.preview.running.set_if_changed(false);
    }

    /// Takes over what the application wrote, and notices that it ended or that
    /// the project changed. Called before every frame.
    pub(crate) fn poll_preview(&self) {
        let (news, ended) = match self.preview.program.borrow_mut().as_mut() {
            None => return,
            Some(program) => {
                let ended = program.ended();
                (program.news(), ended)
            }
        };
        self.take_news(news);
        if let Some(well) = ended {
            *self.preview.program.borrow_mut() = None;
            self.preview.running.set_if_changed(false);
            self.preview.behind.set_if_changed(false);
            if well {
                self.preview.note(Kind::Preview, "Closed", false);
            } else {
                let last = std::mem::take(&mut *self.preview.last_words.borrow_mut());
                let why = "The preview stopped because of an error.";
                let words = if last.is_empty() {
                    why.to_string()
                } else {
                    format!("{why} {last}")
                };
                self.preview.note(Kind::Error, words, true);
                self.say(ToastTone::Error, why);
            }
            return;
        }
        self.look_for_changes();
    }

    fn take_news(&self, news: Vec<String>) {
        if news.is_empty() {
            return;
        }
        let at = self.preview.at();
        let mut events = Vec::new();
        for line in news {
            match Event::read(&line) {
                Some(Event::Hello { reload, .. }) => self.preview.can_reload.set(reload),
                Some(event) => {
                    if let Event::Page { id } = &event {
                        *self.preview.page.borrow_mut() = Some(id.clone());
                    }
                    events.push(event);
                }
                None if line.trim().is_empty() || line.starts_with(log::PREFIX.trim_end()) => {}
                None => *self.preview.last_words.borrow_mut() = clean(&line),
            }
        }
        if events.is_empty() {
            return;
        }
        let name = |id: &str| {
            let name = self.page_name(&id.to_string());
            if name.is_empty() {
                id.to_string()
            } else {
                name
            }
        };
        self.preview.entries.update(|entries| {
            for event in events {
                entries.note(at, event, &name);
            }
        });
    }

    fn look_for_changes(&self) {
        let own = &self.preview;
        let revision = self.revision.peek();
        if own.seen.get() == revision || own.earlier.peek_with(Option::is_some) {
            return;
        }
        // Saving also counts as a revision, but there is nothing new to show.
        let same = self.peek(|now| own.shown.borrow().as_ref() == Some(now)) == Some(true);
        own.seen.set(revision);
        own.behind.set_if_changed(!same);
        if !same && self.settings.peek_with(|s| s.follow) {
            self.plan_follow();
        }
    }

    /// Follows the project once it was left alone for a while. A window that
    /// starts again takes the keyboard, so nobody may be typing.
    pub(crate) fn plan_follow(&self) {
        let Some(tasks) = self.tasks.get() else {
            return;
        };
        if self.preview.planned.replace(true) {
            return;
        }
        let (wait, studio) = (self.preview.follow_after.get(), self.clone());
        let before = self.revision.peek();
        tasks.spawn_blocking(
            move |_| std::thread::sleep(wait),
            move |()| {
                studio.preview.planned.set(false);
                let own = &studio.preview;
                if !own.running.peek()
                    || !own.behind.peek()
                    || !studio.settings.peek_with(|s| s.follow)
                {
                    return;
                }
                let busy = studio.revision.peek() != before
                    || (studio.typing_text.get() && !own.can_reload.get());
                if busy {
                    studio.plan_follow();
                } else {
                    studio.refresh_preview();
                }
            },
        );
    }

    /// Shows the changes in the application that runs.
    pub fn refresh_preview(&self) {
        let own = &self.preview;
        if !own.running.peek() || own.earlier.peek_with(Option::is_some) {
            self.start_preview();
            return;
        }
        let (Some(project), Some(folder)) = (self.peek(Clone::clone), self.folder.peek()) else {
            return;
        };
        let same_window = own
            .shown
            .borrow()
            .as_ref()
            .is_some_and(|shown| has_same_window(shown, &project));
        if own.can_reload.get() && same_window {
            let sent = self.write_preview(&project, Some(&folder), false).map(|_| {
                let program = &mut *own.program.borrow_mut();
                program.as_mut().is_some_and(|p| p.tell(RELOAD))
            });
            if sent == Ok(true) {
                *own.shown.borrow_mut() = Some(project);
                own.seen.set(self.revision.peek());
                own.behind.set_if_changed(false);
                own.note(Kind::Preview, "Shows your changes", false);
                return;
            }
        }
        let program = own.program.borrow_mut().take();
        if let Some(mut program) = program {
            program.stop();
        }
        if own.page.borrow().is_none() {
            // An older player does not say where it is.
            *own.page.borrow_mut() = self.peek(|p| p.start_page.clone());
        }
        self.launch_now();
        if own.program.borrow().is_none() {
            own.running.set_if_changed(false);
        }
    }

    /// Shows the list of what happened, below the page.
    pub fn show_run_log(&self) {
        let there = self.settings.peek_with(|s| s.bottom)
            && self.bottom_tab.peek() == crate::studio::BottomTab::Preview;
        if !there {
            self.open_bottom(crate::studio::BottomTab::Preview);
        }
    }
}
