//! Trying the application out: the real player in a window of its own, with
//! the project as it is now, saved or not.
//!
//! The player gets a copy, so that a preview never changes the project and
//! typing on does not disturb the application that runs.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command as Process, Stdio};
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use silka::core::signals::{Runtime, Signal};
use silka::widgets::ToastTone;
use studio_model::store;

use crate::commands::{command, on, Command, Section, CMD, CMD_SHIFT};
use crate::files::copy_assets;
use crate::studio::Studio;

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
];

/// A program that was started.
pub trait Program: Send {
    /// `None` while it runs, then whether it ended well.
    fn ended(&mut self) -> Option<bool>;
    fn stop(&mut self);
}

impl Program for Child {
    fn ended(&mut self) -> Option<bool> {
        match self.try_wait() {
            Ok(None) => None,
            Ok(Some(status)) => Some(status.success()),
            Err(_) => Some(false),
        }
    }

    fn stop(&mut self) {
        drop(self.kill());
        drop(self.wait());
    }
}

/// Starts the player with a project folder, or says why it cannot.
type Launch = Rc<dyn Fn(&Path) -> Result<Box<dyn Program>, String>>;
type Running = Arc<Mutex<Option<Box<dyn Program>>>>;

pub struct PreviewState {
    /// Whether the application runs now.
    pub running: Signal<bool>,
    launch: RefCell<Launch>,
    program: RefCell<Running>,
}

impl PreviewState {
    pub fn new(rt: &Runtime) -> Self {
        Self {
            running: rt.signal(false),
            launch: RefCell::new(Rc::new(launch_player)),
            program: RefCell::default(),
        }
    }

    /// Uses something else than the player; for tests.
    pub fn launch_with(
        &self,
        launch: impl Fn(&Path) -> Result<Box<dyn Program>, String> + 'static,
    ) {
        *self.launch.borrow_mut() = Rc::new(launch);
    }
}

/// The player that came with the Studio.
fn player() -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "silka-player.exe"
    } else {
        "silka-player"
    };
    let chosen = std::env::var_os("SILKA_STUDIO_PLAYER").map(PathBuf::from);
    let beside = std::env::current_exe()
        .ok()
        .and_then(|program| program.canonicalize().ok())
        .and_then(|program| program.parent().map(PathBuf::from))
        .into_iter()
        .flat_map(|folder| {
            let own = studio_package::Target::current().map(|target| {
                [
                    folder.join("runtimes").join(target.key()).join(name),
                    folder
                        .join("../Resources/runtimes")
                        .join(target.key())
                        .join(name),
                ]
            });
            std::iter::once(folder.join(name)).chain(own.into_iter().flatten())
        });
    // The same variable the Build dialog reads, for a Studio run with cargo.
    let shared = std::env::var_os("SILKA_STUDIO_RUNTIMES")
        .filter(|folder| !folder.is_empty())
        .and_then(|folder| {
            let target = studio_package::Target::current()?;
            Some(PathBuf::from(folder).join(target.key()).join(name))
        });
    chosen
        .into_iter()
        .chain(shared)
        .chain(beside)
        .find(|path| path.is_file())
}

fn launch_player(project: &Path) -> Result<Box<dyn Program>, String> {
    let player = player().ok_or(
        "The program that shows a preview is missing. Install Silka Studio again to get it back.",
    )?;
    Process::new(player)
        .arg(project)
        .stdin(Stdio::null())
        .spawn()
        .map(|child| Box::new(child) as Box<dyn Program>)
        .map_err(|error| format!("The preview cannot be started: {error}"))
}

impl Studio {
    /// One per running Studio, because two can be open.
    fn preview_folder(&self) -> PathBuf {
        self.places
            .data
            .join("preview")
            .join(std::process::id().to_string())
    }

    /// Before the Studio closes: no program and no copy stays behind.
    pub(crate) fn stop_everything(&self) {
        self.stop_build();
        self.stop_preview();
        drop(fs::remove_dir_all(self.preview_folder()));
    }

    /// The project as it is now, in a folder of the Studio.
    fn write_preview(&self) -> Result<PathBuf, String> {
        let (Some(project), Some(own)) = (self.peek(Clone::clone), self.folder.peek()) else {
            return Err("There is no project open.".into());
        };
        let folder = self.preview_folder();
        let whole = |error: std::io::Error| format!("The preview cannot be written: {error}");
        if folder.exists() {
            fs::remove_dir_all(&folder).map_err(whole)?;
        }
        fs::create_dir_all(&folder).map_err(whole)?;
        store::save(&project, &folder).map_err(|error| error.to_string())?;
        // Without the pictures of a folder that is gone the rest still works.
        if own.is_dir() {
            copy_assets(&own, &folder)?;
        }
        Ok(folder)
    }

    /// Starts the application, or starts it again with what changed.
    pub fn start_preview(&self) {
        self.finish_typing();
        self.stop_preview();
        let launch = self.preview.launch.borrow().clone();
        let started = self.write_preview().and_then(|folder| launch(&folder));
        let program = match started {
            Ok(program) => Arc::new(Mutex::new(Some(program))),
            Err(why) => {
                self.say(ToastTone::Error, why);
                return;
            }
        };
        self.preview.running.set(true);
        *self.preview.program.borrow_mut() = program.clone();
        let Some(tasks) = self.tasks.get() else {
            return;
        };
        let (studio, watched) = (self.clone(), program.clone());
        tasks.spawn_blocking(
            move |_| loop {
                {
                    let mut now = watched.lock().unwrap_or_else(PoisonError::into_inner);
                    // Empty when it was stopped from here.
                    let Some(program) = now.as_mut() else {
                        return true;
                    };
                    if let Some(well) = program.ended() {
                        *now = None;
                        return well;
                    }
                }
                std::thread::sleep(Duration::from_millis(200));
            },
            move |well| {
                // Another one may have taken its place.
                if !Arc::ptr_eq(&studio.preview.program.borrow(), &program) {
                    return;
                }
                studio.preview.running.set_if_changed(false);
                if !well {
                    studio.say(ToastTone::Error, "The preview stopped because of an error.");
                }
            },
        );
    }

    pub fn stop_preview(&self) {
        let running = self.preview.program.borrow().clone();
        let program = running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(mut program) = program {
            program.stop();
        }
        self.preview.running.set_if_changed(false);
    }
}
