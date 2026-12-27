//! Making the finished application: for which systems, what kinds of file and
//! where, then how far it is and where the result went.
//!
//! The work itself is in `studio-package`. It runs on another thread, one
//! system after the other, and leaves its progress in [`BuildState`], which the
//! window reads before every frame.

mod export;
mod form;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use silka::core::signals::{Runtime, Signal};
use silka::platform::{share, wake_notifier};
use silka::widgets::ToastTone;
use studio_model::check::Severity;
use studio_package::{
    build_with, mac_identities, BuildError, Built, Cancel, MacSigning, Options, Output, Phase,
    Progress, Runtimes, Target, WindowsSigning,
};

use crate::commands::{command, on, Command, Section, CMD};
use crate::dialogs::Dialog;
use crate::files::folder_name;
use crate::settings::ProjectChoices;
use crate::studio::Studio;

use export::ExportState;
pub use export::{ExportOrder, Exported};
pub use form::build_form;

pub const COMMANDS: &[Command] = &[
    command(
        Section::Run,
        "run.build",
        "Build the application…",
        on(CMD, 'b'),
        crate::commands::is_open,
        Studio::ask_build,
    )
    .first(),
    command(
        Section::Run,
        "run.export",
        "Export as a Rust project…",
        None,
        crate::commands::is_open,
        Studio::ask_export,
    ),
];

/// What is chosen in the dialog.
#[derive(Debug, Clone, PartialEq)]
pub struct BuildForm {
    /// The systems, each with its kinds of file.
    pub picks: Vec<(Target, Vec<Output>)>,
    /// The folder the files go in.
    pub place: PathBuf,
    /// Publisher and signing, remembered for this project on this computer.
    pub choices: ProjectChoices,
}

impl BuildForm {
    pub fn outputs(&self, target: Target) -> Option<&Vec<Output>> {
        self.picks
            .iter()
            .find(|(own, _)| *own == target)
            .map(|(_, outputs)| outputs)
    }

    /// Chooses a system, with the first kind of file it can have here, or takes
    /// it out.
    pub fn set_target(&mut self, target: Target, on: bool) {
        self.picks.retain(|(own, _)| *own != target);
        if on {
            let first = target
                .outputs()
                .iter()
                .copied()
                .find(|output| output.available_here(target).is_ok());
            self.picks.push((target, first.into_iter().collect()));
            self.picks
                .sort_by_key(|(own, _)| Target::ALL.iter().position(|t| t == own));
        }
    }

    pub fn set_output(&mut self, target: Target, output: Output, on: bool) {
        for (_, outputs) in self.picks.iter_mut().filter(|(own, _)| *own == target) {
            outputs.retain(|own| *own != output);
            if on {
                outputs.push(output);
            }
            outputs.sort_by_key(|own| target.outputs().iter().position(|o| o == own));
        }
    }

    pub fn is_for(&self, is: impl Fn(Target) -> bool) -> bool {
        self.picks.iter().any(|(target, _)| is(*target))
    }

    /// The settings for signing, or what is missing in them.
    fn options(&self) -> Result<Options, String> {
        let own = &self.choices;
        let filled = |text: &str, what: &str| match text.trim() {
            "" => Err(format!("{what} is missing under “Signing”.")),
            text => Ok(text.to_string()),
        };
        let mac_signing = if own.mac_on && self.is_for(is_mac) {
            Some(MacSigning {
                identity: filled(&own.mac_identity, "The certificate for Macs")?,
                notary_profile: Some(own.notary_profile.trim().to_string())
                    .filter(|name| !name.is_empty()),
            })
        } else {
            None
        };
        let windows = &own.windows;
        let windows_signing = if windows.on && self.is_for(is_windows) {
            let program = filled(&windows.program, "The program that signs for Windows")?;
            let time = filled(&windows.time, "The address of the time server")?;
            Some(if windows.files {
                WindowsSigning::osslsigncode(
                    program,
                    &filled(&windows.certificate, "The file with the certificate")?,
                    &filled(&windows.key, "The key for Windows")?,
                    &time,
                )
            } else {
                WindowsSigning::signtool(
                    program,
                    &filled(&windows.subject, "The name on the certificate")?,
                    &time,
                )
            })
        } else {
            None
        };
        Ok(Options {
            publisher: Some(own.publisher.trim().to_string()).filter(|name| !name.is_empty()),
            mac_signing,
            windows_signing,
            cancel: Cancel::default(),
        })
    }

    /// The choices to remember.
    fn remembered(&self) -> ProjectChoices {
        ProjectChoices {
            builds: self
                .picks
                .iter()
                .map(|(target, outputs)| {
                    let outputs = outputs.iter().map(|o| o.key().to_string()).collect();
                    (target.key().to_string(), outputs)
                })
                .collect(),
            place: Some(self.place.clone()),
            ..self.choices.clone()
        }
    }
}

pub(crate) fn is_mac(target: Target) -> bool {
    matches!(target, Target::MacArm64 | Target::MacX64)
}

pub(crate) fn is_windows(target: Target) -> bool {
    matches!(target, Target::WindowsX64 | Target::WindowsArm64)
}

/// How far the build for one system is.
#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    Waiting,
    Working(Option<Progress>),
    Ready(Built),
    /// What went wrong, and what the program said that failed.
    Failed(String, Option<String>),
    Stopped,
}

pub type Parts = Vec<(Target, Part)>;

/// How far the whole build is.
#[derive(Debug, Clone, Default)]
pub enum Stage {
    #[default]
    Choosing,
    Building(Parts),
    /// At least one system is ready.
    Done(Parts),
    Failed(String),
}

/// Everything a build for one system needs. The same for the real one and one
/// in a test.
pub struct Order {
    pub folder: PathBuf,
    pub target: Target,
    pub outputs: Vec<Output>,
    pub form: BuildForm,
    pub options: Options,
}

type Builder = Arc<dyn Fn(&Order, &dyn Fn(Progress)) -> Result<Built, BuildError> + Send + Sync>;
type Identities = Arc<dyn Fn() -> Vec<String> + Send + Sync>;
type Reveal = Rc<dyn Fn(&std::path::Path) -> Result<(), String>>;

pub struct BuildState {
    pub form: Signal<Option<BuildForm>>,
    pub stage: Signal<Stage>,
    /// The certificates for Macs on this computer, once somebody wants to sign.
    pub identities: Signal<Option<Vec<String>>>,
    pub export: ExportState,
    /// The publisher in the settings of the project, with the folder it is of.
    pub(crate) publisher: Signal<(PathBuf, String)>,
    /// Roles that were added in the settings and no page asks for yet.
    /// With the project they are for.
    pub(crate) new_roles: Signal<(PathBuf, Vec<String>)>,
    pub(crate) new_role: Signal<String>,
    news: Arc<Mutex<Option<Parts>>>,
    cancel: RefCell<Cancel>,
    builder: RefCell<Builder>,
    find_identities: RefCell<Identities>,
    show: RefCell<Reveal>,
}

impl BuildState {
    pub fn new(rt: &Runtime) -> Self {
        Self {
            form: rt.signal(None),
            stage: rt.signal(Stage::Choosing),
            identities: rt.signal(None),
            export: ExportState::new(rt),
            publisher: rt.signal(<(PathBuf, String)>::default()),
            new_roles: rt.signal(<(PathBuf, Vec<String>)>::default()),
            new_role: rt.signal(String::new()),
            news: Arc::default(),
            cancel: RefCell::default(),
            builder: RefCell::new(Arc::new(|order, progress| {
                build_with(
                    &order.folder,
                    order.target,
                    &order.outputs,
                    &Runtimes::new(),
                    &order.form.place,
                    &order.options,
                    progress,
                )
            })),
            find_identities: RefCell::new(Arc::new(mac_identities)),
            show: RefCell::new(Rc::new(|file| {
                share::reveal(file).map_err(|error| error.to_string())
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

    /// Takes the certificates from somewhere else; for tests.
    pub fn identities_from(&self, find: impl Fn() -> Vec<String> + Send + Sync + 'static) {
        *self.find_identities.borrow_mut() = Arc::new(find);
    }

    /// Shows files in something else than the program of the system; for tests.
    pub fn show_with(&self, show: impl Fn(&std::path::Path) -> Result<(), String> + 'static) {
        *self.show.borrow_mut() = Rc::new(show);
    }

    pub fn is_building(&self) -> bool {
        self.stage.peek_with(|s| matches!(s, Stage::Building(_)))
    }
}

/// "Show in Finder", with the name it has on this system.
pub(crate) fn show_in() -> &'static str {
    if cfg!(target_os = "macos") {
        "Show in Finder"
    } else if cfg!(windows) {
        "Show in Explorer"
    } else {
        "Show the folder"
    }
}

impl Studio {
    /// What was chosen for this project before, on this computer.
    pub fn project_choices(&self) -> ProjectChoices {
        self.folder
            .peek()
            .map_or_else(ProjectChoices::default, |f| {
                ProjectChoices::load(&self.places.data, &f)
            })
    }

    pub(crate) fn keep_choices(&self, choices: &ProjectChoices) {
        if let Some(folder) = self.folder.peek() {
            if let Err(error) = choices.save(&self.places.data, &folder) {
                eprintln!("Silka Studio: the choices were not kept: {error}");
            }
        }
    }

    pub fn ask_build(&self) {
        // While it builds, the dialog shows how far it is.
        if self.build.is_building() {
            self.dialog.set(Some(Dialog::Build));
            return;
        }
        let name = self.peek(|p| p.name.clone()).unwrap_or_default();
        let choices = self.project_choices();
        let mut form = BuildForm {
            picks: Vec::new(),
            place: choices.place.clone().unwrap_or_else(|| {
                self.default_place()
                    .join(format!("{} builds", folder_name(&name)))
            }),
            choices: choices.clone(),
        };
        for (target, outputs) in &choices.builds {
            let Some(target) = Target::from_key(target) else {
                continue;
            };
            form.set_target(target, true);
            for output in target.outputs() {
                let on = outputs.iter().any(|key| key == output.key())
                    && output.available_here(target).is_ok();
                form.set_output(target, *output, on);
            }
        }
        if form.picks.is_empty() {
            form.set_target(Target::current().unwrap_or(Target::ALL[0]), true);
        }
        if form.choices.mac_on {
            self.find_identities();
        }
        self.build.form.set(Some(form));
        self.build.stage.set(Stage::Choosing);
        self.dialog.set(Some(Dialog::Build));
    }

    /// Looks for certificates, away from the window and only when they are
    /// needed: it reads the keychain.
    pub(crate) fn find_identities(&self) {
        let Some(tasks) = self.tasks.get() else {
            return;
        };
        if self.build.identities.peek_with(Option::is_some) {
            return;
        }
        let find = self.build.find_identities.borrow().clone();
        let studio = self.clone();
        tasks.spawn_blocking(
            move |_| find(),
            move |found| {
                if let [only] = found.as_slice() {
                    let only = only.clone();
                    studio.build.form.update(|form| {
                        if let Some(form) = form {
                            if form.choices.mac_identity.is_empty() {
                                form.choices.mac_identity = only;
                            }
                        }
                    });
                }
                studio.build.identities.set(Some(found));
            },
        );
    }

    /// Saves the project and builds what was chosen.
    pub fn start_build(&self) {
        let (Some(form), Some(folder)) = (self.build.form.peek(), self.folder.peek()) else {
            return;
        };
        if self.build.is_building() {
            return;
        }
        let refuse = |why: String| self.build.stage.set(Stage::Failed(why));
        if form.picks.is_empty() {
            refuse("Choose at least one system.".into());
            return;
        }
        if let Some((target, _)) = form.picks.iter().find(|(_, outputs)| outputs.is_empty()) {
            refuse(format!("Choose a kind of file for {}.", target.title()));
            return;
        }
        let options = match form.options() {
            Ok(options) => options,
            Err(why) => {
                refuse(why);
                return;
            }
        };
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
                refuse(format!(
                    "The project has {}. Solve {} first; they are listed below the page.",
                    if n == 1 {
                        "a mistake".into()
                    } else {
                        format!("{n} mistakes")
                    },
                    if n == 1 { "it" } else { "them" },
                ));
                return;
            }
        }
        self.keep_choices(&form.remembered());
        let Some(tasks) = self.tasks.get() else {
            return;
        };
        *self.build.cancel.borrow_mut() = options.cancel.clone();
        *self
            .build
            .news
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        let parts: Parts = form
            .picks
            .iter()
            .map(|(target, _)| (*target, Part::Waiting))
            .collect();
        self.build.stage.set(Stage::Building(parts.clone()));
        let (news, builder) = (self.build.news.clone(), self.build.builder.borrow().clone());
        let studio = self.clone();
        tasks.spawn_blocking(
            move |_| build_all(&folder, &form, &options, parts, &builder, &news),
            move |parts| studio.build_ended(parts),
        );
    }

    fn build_ended(&self, parts: Parts) {
        let hidden = self.dialog.peek_with(|d| *d != Some(Dialog::Build));
        let ready = parts.iter().any(|(_, p)| matches!(p, Part::Ready(_)));
        let failed: Vec<_> = parts
            .iter()
            .filter_map(|(target, part)| match part {
                Part::Failed(why, _) => Some((target, why)),
                _ => None,
            })
            .collect();
        let stage = if ready {
            if hidden {
                let (tone, words) = if failed.is_empty() {
                    (ToastTone::Success, "The application is ready.")
                } else {
                    (
                        ToastTone::Warning,
                        "The application is ready, but not for all systems.",
                    )
                };
                self.say(tone, words);
            }
            Stage::Done(parts)
        } else if failed.is_empty() {
            Stage::Choosing
        } else {
            let one = parts.len() == 1;
            let mut why: Vec<_> = failed
                .iter()
                .map(|(target, why)| {
                    if one {
                        (*why).clone()
                    } else {
                        format!("{}: {why}", target.title())
                    }
                })
                .collect();
            why.dedup();
            let why = why.join("\n");
            if hidden {
                self.say(ToastTone::Error, format!("The build failed. {why}"));
            }
            Stage::Failed(why)
        };
        self.build.stage.set(stage);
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
        if let Some(parts) = news {
            if self.build.is_building() {
                self.build.stage.set(Stage::Building(parts));
            }
        }
    }

    pub(crate) fn change_build(&self, change: impl FnOnce(&mut BuildForm)) {
        self.build.form.update(|form| {
            if let Some(form) = form {
                change(form);
            }
        });
        if !self.build.is_building() {
            self.build.stage.set(Stage::Choosing);
        }
    }

    pub(crate) fn show_file(&self, file: &std::path::Path) {
        let show = self.build.show.borrow().clone();
        if let Err(error) = show(file) {
            self.say(
                ToastTone::Error,
                format!("The folder cannot be shown: {error}"),
            );
        }
    }
}

/// One system after the other: two at a time would only wait for each other,
/// and a failure in one says nothing about the next.
fn build_all(
    folder: &std::path::Path,
    form: &BuildForm,
    options: &Options,
    mut parts: Parts,
    builder: &Builder,
    news: &Arc<Mutex<Option<Parts>>>,
) -> Parts {
    let wake = wake_notifier();
    let tell = |parts: &Parts| {
        *news.lock().unwrap_or_else(PoisonError::into_inner) = Some(parts.clone());
        wake();
    };
    if let Err(error) = std::fs::create_dir_all(&form.place) {
        let why = format!("The folder cannot be made: {error}");
        for (_, part) in &mut parts {
            *part = Part::Failed(why.clone(), None);
        }
        return parts;
    }
    for (at, (target, outputs)) in form.picks.iter().enumerate() {
        if options.cancel.is_cancelled() {
            parts[at].1 = Part::Stopped;
            continue;
        }
        parts[at].1 = Part::Working(None);
        tell(&parts);
        let order = Order {
            folder: folder.to_path_buf(),
            target: *target,
            outputs: outputs.clone(),
            form: form.clone(),
            options: options.clone(),
        };
        let now = RefCell::new(parts.clone());
        let done = builder(&order, &|progress| {
            // A note is shown at the end, with the result.
            if progress.phase != Phase::Note {
                now.borrow_mut()[at].1 = Part::Working(Some(progress));
                tell(&now.borrow());
            }
        });
        parts[at].1 = match done {
            Ok(built) => Part::Ready(built),
            Err(BuildError::Cancelled) => Part::Stopped,
            Err(error) => Part::Failed(error.to_string(), error.details()),
        };
        tell(&parts);
    }
    parts
}

/// Shows the folder with the result.
pub(crate) fn reveal(studio: &Studio) {
    let file = studio.build.stage.peek_with(|stage| match stage {
        Stage::Done(parts) => parts.iter().find_map(|(_, part)| match part {
            Part::Ready(built) => built.files.first().cloned(),
            _ => None,
        }),
        _ => None,
    });
    if let Some(file) = file {
        studio.show_file(&file);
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
    use crate::settings::WindowsChoice;

    fn form(targets: &[Target]) -> BuildForm {
        let mut form = BuildForm {
            picks: Vec::new(),
            place: PathBuf::from("/out"),
            choices: ProjectChoices::default(),
        };
        for target in targets {
            form.set_target(*target, true);
        }
        form
    }

    #[test]
    fn systems_and_files_stay_in_the_order_of_the_list() {
        let mut form = form(&[Target::LinuxX64, Target::WindowsX64]);
        assert_eq!(form.picks[0].0, Target::WindowsX64);
        form.set_output(Target::LinuxX64, Output::LinuxTarGz, true);
        form.set_output(Target::LinuxX64, Output::LinuxDeb, false);
        form.set_output(Target::LinuxX64, Output::LinuxDeb, true);
        assert_eq!(
            form.outputs(Target::LinuxX64).unwrap()[..],
            [Output::LinuxDeb, Output::LinuxTarGz]
        );
        let kept = form.remembered();
        assert_eq!(
            kept.builds[1],
            ("linux-x64".into(), vec!["deb".into(), "tar.gz".into()])
        );
    }

    #[test]
    fn signing_is_only_asked_for_the_systems_that_are_built() {
        let mut form = form(&[Target::LinuxX64]);
        form.choices.mac_on = true;
        form.choices.windows.on = true;
        let options = form.options().unwrap();
        assert!(options.mac_signing.is_none() && options.windows_signing.is_none());
        form.set_target(Target::WindowsX64, true);
        assert!(form.options().unwrap_err().contains("program that signs"));
        form.choices.windows = WindowsChoice {
            on: true,
            program: "signtool.exe".into(),
            subject: "Ann's Shop".into(),
            time: "http://time.example".into(),
            ..WindowsChoice::default()
        };
        let signing = form.options().unwrap().windows_signing.unwrap();
        assert!(signing.arguments.iter().any(|a| a == "Ann's Shop"));
        form.set_target(Target::MacX64, true);
        assert!(form.options().unwrap_err().contains("certificate for Macs"));
        form.choices.mac_identity = "Developer ID Application: Ann (T)".into();
        form.choices.notary_profile = " ".into();
        let mac = form.options().unwrap().mac_signing.unwrap();
        assert_eq!(mac.notary_profile, None);
    }
}
