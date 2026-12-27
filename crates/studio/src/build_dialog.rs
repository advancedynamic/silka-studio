//! Making the finished application: for which system, what kind of file and
//! where, then how far it is and where the result went.
//!
//! The work itself is in `studio-package`. It runs on another thread and
//! leaves its progress in [`BuildState::news`], which the window reads before
//! every frame.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use silka::core::signals::{Runtime, Signal};
use silka::core::view::{pad, tagged};
use silka::platform::{share, wake_notifier};
use silka::prelude::*;
use silka::widgets::menu::item;
use silka::widgets::ToastTone;
use studio_model::check::Severity;
use studio_package::{
    build_with, BuildError, Built, Cancel, Options, Output, Phase, Progress, Runtimes, Target,
};

use crate::commands::{command, on, Command, Section, CMD};
use crate::dialogs::Dialog;
use crate::files::{folder_name, short_path, Pick};
use crate::kit::*;
use crate::studio::Studio;

pub const COMMANDS: &[Command] = &[command(
    Section::Run,
    "run.build",
    "Build the application…",
    on(CMD, 'b'),
    crate::commands::is_open,
    Studio::ask_build,
)
.first()];

/// What is chosen in the dialog.
#[derive(Debug, Clone, PartialEq)]
pub struct BuildForm {
    pub target: Target,
    pub outputs: Vec<Output>,
    /// The folder the files go in.
    pub place: PathBuf,
}

/// How far the build is.
#[derive(Debug, Clone, Default)]
pub enum Stage {
    #[default]
    Choosing,
    Building(Option<Progress>),
    Done(Built),
    Failed(String),
}

/// Everything a build needs. The same for the real one and one in a test.
pub struct Order {
    pub folder: PathBuf,
    pub form: BuildForm,
    pub cancel: Cancel,
}

type Builder = Arc<dyn Fn(&Order, &dyn Fn(Progress)) -> Result<Built, BuildError> + Send + Sync>;

pub struct BuildState {
    pub form: Signal<Option<BuildForm>>,
    pub stage: Signal<Stage>,
    news: Arc<Mutex<Option<Progress>>>,
    cancel: RefCell<Cancel>,
    builder: RefCell<Builder>,
}

impl BuildState {
    pub fn new(rt: &Runtime) -> Self {
        Self {
            form: rt.signal(None),
            stage: rt.signal(Stage::Choosing),
            news: Arc::default(),
            cancel: RefCell::default(),
            builder: RefCell::new(Arc::new(|order, progress| {
                let options = Options {
                    cancel: order.cancel.clone(),
                    ..Options::default()
                };
                build_with(
                    &order.folder,
                    order.form.target,
                    &order.form.outputs,
                    &Runtimes::new(),
                    &order.form.place,
                    &options,
                    progress,
                )
            })),
        }
    }

    /// Builds with something else than `studio-package`; for tests.
    pub fn build_with(
        &self,
        builder: impl Fn(&Order, &dyn Fn(Progress)) -> Result<Built, BuildError> + Send + Sync + 'static,
    ) {
        *self.builder.borrow_mut() = Arc::new(builder);
    }

    pub fn is_building(&self) -> bool {
        self.stage.peek_with(|s| matches!(s, Stage::Building(_)))
    }
}

impl Studio {
    pub fn ask_build(&self) {
        let name = self.peek(|p| p.name.clone()).unwrap_or_default();
        let place = self
            .default_place()
            .join(format!("{} builds", folder_name(&name)));
        self.build.form.update(|form| {
            let target = form
                .as_ref()
                .map(|f| f.target)
                .or(Target::current())
                .unwrap_or(Target::ALL[0]);
            let outputs = form
                .as_ref()
                .map(|f| f.outputs.clone())
                .unwrap_or_else(|| target.outputs()[..1].to_vec());
            *form = Some(BuildForm {
                target,
                outputs,
                place,
            });
        });
        if !self.build.is_building() {
            self.build.stage.set(Stage::Choosing);
        }
        self.dialog.set(Some(Dialog::Build));
    }

    /// Saves the project and builds what was chosen.
    pub fn start_build(&self) {
        let (Some(form), Some(folder)) = (self.build.form.peek(), self.folder.peek()) else {
            return;
        };
        if self.build.is_building() || form.outputs.is_empty() {
            return;
        }
        // The build reads the folder. Saving can have a question of its own,
        // which then takes the place of this dialog.
        if self.peek_dirty() && !self.save() {
            return;
        }
        let errors = self.problems();
        let errors = errors.iter().filter(|p| p.severity == Severity::Error);
        match errors.count() {
            0 => {}
            n => {
                self.build.stage.set(Stage::Failed(format!(
                    "The project has {}. Solve {} first; they are listed below the page.",
                    if n == 1 {
                        "a mistake".into()
                    } else {
                        format!("{n} mistakes")
                    },
                    if n == 1 { "it" } else { "them" },
                )));
                return;
            }
        }
        let Some(tasks) = self.tasks.get() else {
            return;
        };
        let cancel = Cancel::default();
        *self.build.cancel.borrow_mut() = cancel.clone();
        *self
            .build
            .news
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        self.build.stage.set(Stage::Building(None));
        let (news, builder) = (self.build.news.clone(), self.build.builder.borrow().clone());
        let order = Order {
            folder,
            form,
            cancel,
        };
        let studio = self.clone();
        tasks.spawn_blocking(
            move |_| {
                std::fs::create_dir_all(&order.form.place)
                    .map_err(|error| format!("The folder cannot be made: {error}"))?;
                let wake = wake_notifier();
                let tell = move |progress: Progress| {
                    *news.lock().unwrap_or_else(PoisonError::into_inner) = Some(progress);
                    wake();
                };
                builder(&order, &tell).map_err(|error| match error {
                    BuildError::Cancelled => String::new(),
                    error => error.to_string(),
                })
            },
            move |done| {
                let hidden = studio.dialog.peek_with(|d| *d != Some(Dialog::Build));
                match done {
                    Ok(built) => {
                        if hidden {
                            studio.say(ToastTone::Success, "The application is ready.");
                        }
                        studio.build.stage.set(Stage::Done(built));
                    }
                    Err(why) if why.is_empty() => studio.build.stage.set(Stage::Choosing),
                    Err(why) => {
                        if hidden {
                            studio.say(ToastTone::Error, format!("The build failed. {why}"));
                        }
                        studio.build.stage.set(Stage::Failed(why));
                    }
                }
            },
        );
    }

    pub fn stop_build(&self) {
        self.build.cancel.borrow().cancel();
    }

    /// Takes over how far the build is. Called before every frame.
    pub(crate) fn poll_build(&self) {
        let news = self
            .build
            .news
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        // A note stays on the screen at the end, with the result.
        if let Some(progress) = news.filter(|p| p.phase != Phase::Note) {
            if self.build.is_building() {
                self.build.stage.set(Stage::Building(Some(progress)));
            }
        }
    }

    fn change_build(&self, change: impl FnOnce(&mut BuildForm)) {
        self.build.form.update(|form| {
            if let Some(form) = form {
                change(form);
            }
        });
        if !self.build.is_building() {
            self.build.stage.set(Stage::Choosing);
        }
    }
}

/// What is in the dialog; its buttons are in [`crate::dialogs`].
pub fn build_form(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let Some(form) = studio.build.form.get() else {
        return gap(0.0, 0.0);
    };
    let stage = studio.build.stage.get();
    match stage {
        Stage::Building(progress) => building(progress.as_ref()),
        Stage::Done(built) => done(&built),
        Stage::Choosing => choosing(&studio, &form, None),
        Stage::Failed(why) => choosing(&studio, &form, Some(&why)),
    }
}

fn choosing(studio: &Studio, form: &BuildForm, error: Option<&str>) -> View {
    let (s, now) = (studio.clone(), form.target);
    let system = popup_button(
        studio,
        "System",
        body(now.title()),
        now.title(),
        move || {
            Target::ALL
                .into_iter()
                .map(|t| item(t.key(), t.title()).radio(t == now).into())
                .collect()
        },
        move |key| {
            if let Some(target) = Target::from_key(key) {
                s.change_build(|f| {
                    f.target = target;
                    f.outputs = target
                        .outputs()
                        .iter()
                        .copied()
                        .find(|o| o.available_here(target).is_ok())
                        .into_iter()
                        .collect();
                });
            }
        },
    );
    let outputs = form.target.outputs().iter().map(|&output| {
        let refused = output.available_here(form.target).err();
        let s = studio.clone();
        let box_ = small_switch(output.title(), form.outputs.contains(&output), move |on| {
            s.change_build(|f| {
                f.outputs.retain(|o| *o != output);
                if on {
                    f.outputs.push(output);
                }
            });
        });
        let control = if refused.is_some() {
            gap(34.0, FIELD)
        } else {
            wide(34.0, box_)
        };
        let words = refused.unwrap_or_else(|| output.help().into());
        View::from(
            row([
                control,
                expanded(
                    column([
                        View::from(pad(edges(3.0, 0.0, 0.0, 0.0), body(output.title()))),
                        small(words).into(),
                    ])
                    .cross(CrossAlign::Stretch),
                )
                .into(),
            ])
            .spacing(8.0)
            .cross(CrossAlign::Start),
        )
    });
    let (s, place) = (studio.clone(), form.place.clone());
    let folder = row([
        cut(body(end_of_path(&form.place))),
        push("Choose…", true)
            .on_press(move |_| {
                let studio = s.clone();
                let start = nearest(&place);
                s.ask(Pick::Folder, "Choose a folder", start, move |folder| {
                    studio.change_build(|f| f.place = folder);
                });
            })
            .into(),
    ])
    .spacing(6.0)
    .cross(CrossAlign::Center);
    let mut parts = vec![
        named("System", system),
        named(
            "Files",
            column(outputs).spacing(8.0).cross(CrossAlign::Stretch),
        ),
        named("Folder", folder),
    ];
    if studio.peek(|p| p.id.starts_with("com.example.")) == Some(true) {
        parts.push(
            small(
                "The identifier of this application is still an example. Choose your own in the \
                 project settings before you give the application to others.",
            )
            .into(),
        );
    }
    if let Some(error) = error {
        parts.push(problem_text(error).into());
    }
    column(parts)
        .spacing(12.0)
        .cross(CrossAlign::Stretch)
        .into()
}

/// The last folders of a path, which are the ones the user knows.
fn end_of_path(path: &Path) -> String {
    let whole = short_path(path);
    if whole.chars().count() <= 34 {
        return whole;
    }
    let names: Vec<_> = path
        .iter()
        .map(|name| name.to_string_lossy().into_owned())
        .collect();
    let last = names.len().saturating_sub(2);
    format!("…/{}", names[last..].join("/"))
}

/// The folder itself, or the first one around it that is there.
fn nearest(folder: &Path) -> PathBuf {
    folder
        .ancestors()
        .find(|p| p.is_dir())
        .map(PathBuf::from)
        .unwrap_or_default()
}

fn building(progress: Option<&Progress>) -> View {
    let (part, words) = progress.map_or((0.0, "Starting…".into()), |p| {
        (p.fraction, p.message.clone())
    });
    column([
        tagged("build progress", progress_bar(part)),
        small(words).into(),
    ])
    .spacing(8.0)
    .cross(CrossAlign::Stretch)
    .into()
}

fn done(built: &Built) -> View {
    let files = built.files.iter().map(|file| {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        View::from(body(name))
    });
    let notes = built
        .notes
        .iter()
        .map(|note| View::from(small(note.as_str())));
    column(files.chain(notes))
        .spacing(6.0)
        .cross(CrossAlign::Stretch)
        .into()
}

/// Shows the folder with the result.
pub(crate) fn reveal(studio: &Studio) {
    let file = studio.build.stage.peek_with(|stage| match stage {
        Stage::Done(built) => built.files.first().cloned(),
        _ => None,
    });
    let shown = file.map(|file| share::reveal(&file));
    if let Some(Err(error)) = shown {
        studio.say(
            ToastTone::Error,
            format!("The folder cannot be shown: {error}"),
        );
    }
}

pub(crate) fn title(stage: &Stage) -> &'static str {
    match stage {
        Stage::Choosing | Stage::Failed(_) => "Build the application",
        Stage::Building(_) => "Building…",
        Stage::Done(_) => "The application is ready",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_path_keeps_the_end_that_is_known() {
        assert_eq!(end_of_path(Path::new("/a/b")), "/a/b");
        let long = Path::new("/some/very/long/way/to/get/to/projects/Sales builds");
        assert_eq!(end_of_path(long), "…/projects/Sales builds");
    }
}
