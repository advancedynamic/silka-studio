//! Builds applications people can install: a project and a ready-made player
//! become an `.app`, `.dmg`, `.exe`, `.zip`, `.deb` or `.tar.gz`.
//!
//! See `docs/ARCHITECTURE.md`. Nothing is compiled, and all formats are written
//! here, so any computer can build for any other. Only the `.dmg` and the
//! signature of macOS need the programs of a Mac.
//!
//! Two builds of the same project give the same bytes, except for a `.dmg` and
//! everything that is signed with a certificate, because those contain the time.
//!
//! | Output | The player finds the project |
//! |---|---|
//! | `.app`, `.dmg` | `<Name>.app/Contents/Resources/project.pack` |
//! | `.exe` | at the end of the `.exe` |
//! | `.zip` | `<Name>/project.pack`, beside `<Name>.exe` |
//! | `.deb` | `/usr/lib/<id>/project.pack`, beside the program `<id>` |
//! | `.tar.gz` | `app/project.pack`, beside the program `app/<id>` |

mod app;
mod error;
mod files;
mod icon;
mod linux;
mod mac;
mod names;
mod pe;
mod runtimes;
mod target;
#[cfg(test)]
mod testing;
mod tool;
mod windows;

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use studio_model::pack::Pack;
use studio_model::{check, check_folder, Severity};

pub use error::BuildError;
pub use mac::{mac_identities, MacSigning};
pub use runtimes::Runtimes;
pub use target::{Output, Target};
pub use windows::WindowsSigning;

/// Stops a build from another thread. All clones are the same switch.
#[derive(Debug, Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    pub(crate) fn check(&self) -> Result<(), BuildError> {
        if self.is_cancelled() {
            Err(BuildError::Cancelled)
        } else {
            Ok(())
        }
    }
}

/// What a build is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Checking,
    Downloading,
    Building,
    Signing,
    /// Apple checks the application, which takes minutes.
    Notarizing,
    /// Not a step: something the user should know, to keep on the screen.
    Note,
    Done,
}

/// How far a build is.
#[derive(Debug, Clone, PartialEq)]
pub struct Progress {
    pub phase: Phase,
    /// Of the whole build, from 0 to 1. It never goes back.
    pub fraction: f32,
    /// A sentence for the user.
    pub message: String,
}

/// What can be chosen for a build. The default signs nothing with a certificate.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Who makes the application, as others see it in its properties.
    pub publisher: Option<String>,
    pub mac_signing: Option<MacSigning>,
    pub windows_signing: Option<WindowsSigning>,
    pub cancel: Cancel,
}

/// A finished build.
#[derive(Debug, Clone, PartialEq)]
pub struct Built {
    /// One for every output, in the order they were asked for.
    pub files: Vec<PathBuf>,
    /// What the user should know, for example that the application is not
    /// signed. Also sent as [`Phase::Note`].
    pub notes: Vec<String>,
}

/// The system the build runs on. It is a value so that tests can try the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Host {
    mac: bool,
}

impl Host {
    pub(crate) fn current() -> Self {
        Self {
            mac: cfg!(target_os = "macos"),
        }
    }

    pub(crate) fn allows(self, target: Target, output: Output) -> Result<(), String> {
        if self.mac {
            return Ok(());
        }
        match (target, output) {
            // An Apple chip starts nothing without a signature.
            (Target::MacArm64, _) => Err(
                "Applications for Macs with an Apple chip can only be made on a Mac, because they \
                 have to be signed there. Open the project in Silka Studio on a Mac."
                    .into(),
            ),
            (_, Output::MacDmg) => Err(
                "A disk image can only be made on a Mac. Choose “Application (.app)” instead."
                    .into(),
            ),
            _ => Ok(()),
        }
    }
}

/// Builds with the default [`Options`]. What the user should know arrives as
/// [`Phase::Note`].
pub fn build(
    folder: &Path,
    target: Target,
    outputs: &[Output],
    runtimes: &Runtimes,
    out: &Path,
    progress: &dyn Fn(Progress),
) -> Result<Vec<PathBuf>, BuildError> {
    let options = Options::default();
    build_with(folder, target, outputs, runtimes, out, &options, progress).map(|built| built.files)
}

/// Builds the project in `folder` for one system and puts the files into `out`.
///
/// It takes seconds, or minutes when something is downloaded or checked by
/// Apple, so do not call it on the thread that draws. A file with the same name
/// is replaced; when a build fails, what it has not finished is not left behind.
pub fn build_with(
    folder: &Path,
    target: Target,
    outputs: &[Output],
    runtimes: &Runtimes,
    out: &Path,
    options: &Options,
    progress: &dyn Fn(Progress),
) -> Result<Built, BuildError> {
    let build = Build {
        target,
        out,
        options,
        progress,
        host: Host::current(),
        tools: mac::Tools::default(),
        reached: Cell::new(0.0),
    };
    build.run(folder, outputs, runtimes)
}

struct Build<'a> {
    target: Target,
    out: &'a Path,
    options: &'a Options,
    progress: &'a dyn Fn(Progress),
    host: Host,
    tools: mac::Tools,
    /// The highest fraction so far. A download can start again.
    reached: Cell<f32>,
}

/// The share of the whole that is spent before the files are written.
const PREPARED: f32 = 0.5;

impl Build<'_> {
    /// Says what comes next, and stops here if the user wants that.
    fn step(&self, phase: Phase, fraction: f32, message: String) -> Result<(), BuildError> {
        self.options.cancel.check()?;
        self.tell(phase, fraction, message);
        Ok(())
    }

    fn tell(&self, phase: Phase, fraction: f32, message: String) {
        self.reached.set(self.reached.get().max(fraction));
        (self.progress)(Progress {
            phase,
            fraction: self.reached.get(),
            message,
        });
    }

    fn run(
        &self,
        folder: &Path,
        outputs: &[Output],
        runtimes: &Runtimes,
    ) -> Result<Built, BuildError> {
        let target = self.target;
        if outputs.is_empty() {
            return Err(BuildError::NothingToBuild);
        }
        for &output in outputs {
            if !target.outputs().contains(&output) {
                return Err(BuildError::WrongOutput { target, output });
            }
            self.host
                .allows(target, output)
                .map_err(BuildError::NotOnThisSystem)?;
        }

        self.step(Phase::Checking, 0.0, "Checking the project".into())?;
        let pack = Pack::from_folder(folder)?;
        let project = pack.project()?;
        let mut problems = check_folder(&project, folder);
        problems.retain(|problem| problem.severity == Severity::Error);
        if !problems.is_empty() {
            return Err(BuildError::Problems(problems));
        }

        let system = target.title();
        if !runtimes.is_here(target) {
            self.step(
                Phase::Downloading,
                0.05,
                format!("Downloading the files for {system}"),
            )?;
        }
        let player = runtimes.player(target, &self.options.cancel, &|done, total| {
            let part = if total == 0 {
                0.0
            } else {
                (done as f32 / total as f32).min(1.0)
            };
            self.tell(
                Phase::Downloading,
                0.05 + part * (PREPARED - 0.05),
                format!(
                    "Downloading the files for {system} ({} of {} MB)",
                    megabytes(done),
                    megabytes(total.max(done))
                ),
            );
        })?;

        self.step(
            Phase::Building,
            PREPARED,
            format!("Making the application for {system}"),
        )?;
        let pack = pack.without_examples()?;
        let app = app::App::new(&project, &pack, player, self.options.publisher.as_deref())?;
        let mut notes: Vec<String> = app.icon.note.clone().into_iter().collect();
        let id = check::example_id(&project);
        notes.extend(id.map(|warning| format!("{} {}", warning.message, warning.fix)));
        let made = match target {
            Target::MacArm64 | Target::MacX64 => self.mac(&app, outputs)?,
            Target::WindowsX64 | Target::WindowsArm64 => self.windows(&app, outputs)?,
            Target::LinuxX64 | Target::LinuxArm64 => self.linux(&app, outputs)?,
        };
        notes.extend(self.unsigned_note());
        for note in &notes {
            self.tell(Phase::Note, 1.0, note.clone());
        }
        self.tell(Phase::Done, 1.0, "The application is ready".into());
        // An output that was asked for twice is made once.
        let find = |output: &Output| {
            let made = made.iter().find(|(kind, _)| kind == output);
            made.map(|(_, path)| path.clone())
        };
        Ok(Built {
            files: outputs.iter().filter_map(find).collect(),
            notes,
        })
    }

    /// What the people who get the application will see without a certificate.
    fn unsigned_note(&self) -> Option<String> {
        let text = match self.target {
            Target::MacArm64 | Target::MacX64 => match &self.options.mac_signing {
                Some(signing) if self.host.mac && signing.notary_profile.is_some() => return None,
                Some(_) if self.host.mac => {
                    "Apple has not checked this application, so a Mac warns the first time it is \
                     opened. Choose an account for the check by Apple to avoid that."
                }
                Some(_) => {
                    "This application is not signed, because that only works on a Mac. A Mac \
                     refuses it the first time; it can then be allowed in System Settings, \
                     Privacy & Security, with “Open Anyway”."
                }
                None => {
                    "This application is not signed with an Apple certificate. A Mac that gets it \
                     over the internet refuses it the first time; it can then be allowed in \
                     System Settings, Privacy & Security, with “Open Anyway”."
                }
            },
            Target::WindowsX64 | Target::WindowsArm64 => {
                if self.options.windows_signing.is_some() {
                    return None;
                }
                "This application is not signed. Windows may warn the first time it is started; \
                 “More info” and then “Run anyway” opens it."
            }
            Target::LinuxX64 | Target::LinuxArm64 => return None,
        };
        Some(text.into())
    }

    fn mac(
        &self,
        app: &app::App,
        outputs: &[Output],
    ) -> Result<Vec<(Output, PathBuf)>, BuildError> {
        let cancel = &self.options.cancel;
        let title = |ending: &str| {
            self.out
                .join(app.release_name(&app.file_name, self.target, ending))
        };
        if !self.host.mac {
            // Only the `.app` gets here, see `Host::allows`.
            let path = title("app.zip");
            files::place_bytes(&path, &mac::app_in_zip(app)?)?;
            return Ok(vec![(Output::MacApp, path)]);
        }
        let work = files::WorkFolder::new()?;
        let path = mac::write_app(app, work.path())?;
        let signing = self.options.mac_signing.as_ref();
        self.step(Phase::Signing, 0.6, "Signing the application".into())?;
        mac::sign_app(&path, signing, &self.tools, cancel)?;
        let notary = signing.and_then(|signing| signing.notary_profile.as_deref());
        if let Some(profile) = notary {
            self.step(
                Phase::Notarizing,
                0.65,
                "Apple is checking the application. This can take some minutes.".into(),
            )?;
            mac::notarize(&path, profile, &self.tools, cancel)?;
        }

        let mut made = Vec::new();
        if outputs.contains(&Output::MacDmg) {
            self.step(Phase::Building, 0.75, "Making the disk image".into())?;
            let volume = format!("{} {}", app.file_name, app.version);
            let folder = work.path().join("image");
            let image = mac::write_dmg(&path, &volume, &folder, &self.tools, cancel)?;
            if let Some(signing) = signing {
                mac::sign_dmg(&image, &signing.identity, &self.tools, cancel)?;
            }
            if let Some(profile) = notary {
                self.step(
                    Phase::Notarizing,
                    0.85,
                    "Apple is checking the disk image. This can take some minutes.".into(),
                )?;
                mac::notarize(&image, profile, &self.tools, cancel)?;
            }
            cancel.check()?;
            let target = title("dmg");
            files::place_file(&target, &image)?;
            made.push((Output::MacDmg, target));
        }
        if outputs.contains(&Output::MacApp) {
            cancel.check()?;
            // The name of the folder is the name people see, so the system is
            // in the folder around it.
            let target = self
                .out
                .join(self.target.key())
                .join(path.file_name().unwrap_or_default());
            files::place_folder(&target, &path)?;
            made.push((Output::MacApp, target));
        }
        Ok(made)
    }

    fn windows(
        &self,
        app: &app::App,
        outputs: &[Output],
    ) -> Result<Vec<(Output, PathBuf)>, BuildError> {
        let cancel = &self.options.cancel;
        let signing = self.options.windows_signing.as_ref();
        let program = windows::program(app)?;
        let mut made = Vec::new();
        for (output, fraction) in [(Output::WindowsExe, 0.6), (Output::WindowsZip, 0.8)] {
            if !outputs.contains(&output) {
                continue;
            }
            match signing {
                Some(_) => self.step(Phase::Signing, fraction, "Signing the program".into())?,
                None => self.step(Phase::Building, fraction, "Writing the program".into())?,
            }
            let bytes = if output == Output::WindowsExe {
                windows::single_file(app, &program, signing, cancel)?
            } else {
                windows::zip(app, &program, signing, cancel)?
            };
            made.push((output, bytes));
        }
        self.place(app, made)
    }

    fn linux(
        &self,
        app: &app::App,
        outputs: &[Output],
    ) -> Result<Vec<(Output, PathBuf)>, BuildError> {
        let mut made = Vec::new();
        if outputs.contains(&Output::LinuxDeb) {
            self.step(Phase::Building, 0.6, "Making the package".into())?;
            made.push((Output::LinuxDeb, linux::deb(app, self.target)?));
        }
        if outputs.contains(&Output::LinuxTarGz) {
            self.step(Phase::Building, 0.8, "Making the archive".into())?;
            made.push((Output::LinuxTarGz, linux::tar_gz_package(app)?));
        }
        self.place(app, made)
    }

    /// Writes all files at the end, so a build that fails half-way leaves none.
    fn place(
        &self,
        app: &app::App,
        made: Vec<(Output, Vec<u8>)>,
    ) -> Result<Vec<(Output, PathBuf)>, BuildError> {
        self.options.cancel.check()?;
        let mut paths = Vec::new();
        for (output, bytes) in made {
            let name = match output {
                Output::LinuxDeb => linux::deb_name(app, self.target),
                Output::LinuxTarGz => app.release_name(&app.plain_name, self.target, output.key()),
                _ => app.release_name(&app.file_name, self.target, output.key()),
            };
            let path = self.out.join(name);
            files::place_bytes(&path, &bytes)?;
            paths.push((output, path));
        }
        Ok(paths)
    }
}

fn megabytes(bytes: u64) -> u64 {
    bytes.div_ceil(1_000_000)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::WorkFolder;
    use crate::testing::{app, fake_player};
    use std::cell::RefCell;
    use std::fs;
    use studio_model::{save, templates};

    fn build_on(
        host: Host,
        target: Target,
        outputs: &[Output],
        out: &Path,
    ) -> Result<Built, BuildError> {
        let mut project = templates::form("My Shop");
        project.id = "com.mycompany.shop".into();
        build_project(&project, host, target, outputs, out)
    }

    fn build_project(
        project: &studio_model::Project,
        host: Host,
        target: Target,
        outputs: &[Output],
        out: &Path,
    ) -> Result<Built, BuildError> {
        let work = WorkFolder::new().unwrap();
        save(project, &work.path().join("project")).unwrap();
        let player = work.path().join("players").join(target.release_file());
        files::write(&player, &fake_player(target)).unwrap();
        let options = Options::default();
        let seen = RefCell::new(Vec::new());
        let build = Build {
            target,
            out,
            options: &options,
            progress: &|progress| seen.borrow_mut().push(progress),
            host,
            tools: mac::Tools::default(),
            reached: Cell::new(0.0),
        };
        let runtimes = Runtimes::in_folder(work.path().join("players"));
        let result = build.run(&work.path().join("project"), outputs, &runtimes);
        let seen = seen.into_inner();
        assert!(seen.windows(2).all(|p| p[0].fraction <= p[1].fraction));
        if let Ok(built) = &result {
            assert_eq!(seen.last().unwrap().phase, Phase::Done);
            let notes = seen.iter().filter(|p| p.phase == Phase::Note);
            assert_eq!(notes.count(), built.notes.len());
        }
        result
    }

    const WINDOWS_HOST: Host = Host { mac: false };

    #[test]
    fn away_from_a_mac_an_intel_app_is_made_in_a_zip_and_said_to_be_unsigned() {
        let work = WorkFolder::new().unwrap();
        let built = build_on(WINDOWS_HOST, Target::MacX64, &[Output::MacApp], work.path()).unwrap();
        assert!(built.notes[0].contains("not signed"));
        let bytes = fs::read(&built.files[0]).unwrap();
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let program = zip.by_name("My Shop.app/Contents/MacOS/my-shop").unwrap();
        assert_eq!(program.unix_mode().unwrap() & 0o777, 0o755);
        drop(program);
        assert!(zip
            .by_name("My Shop.app/Contents/Resources/project.pack")
            .is_ok());

        for (target, output) in [
            (Target::MacArm64, Output::MacApp),
            (Target::MacArm64, Output::MacDmg),
            (Target::MacX64, Output::MacDmg),
        ] {
            let error = build_on(WINDOWS_HOST, target, &[output], work.path()).unwrap_err();
            assert!(error.to_string().contains("on a Mac"), "{error}");
        }
    }

    #[test]
    fn wrong_choices_are_explained() {
        let work = WorkFolder::new().unwrap();
        let build = |outputs| build_on(WINDOWS_HOST, Target::WindowsX64, outputs, work.path());
        assert!(matches!(build(&[]), Err(BuildError::NothingToBuild)));
        let error = build(&[Output::LinuxDeb]).unwrap_err();
        assert!(error.to_string().contains("cannot be made for Windows"));
        assert_eq!(fs::read_dir(work.path()).unwrap().count(), 0);
    }

    #[test]
    fn the_files_come_back_in_the_order_asked_for() {
        let work = WorkFolder::new().unwrap();
        for target in [Target::WindowsArm64, Target::LinuxArm64] {
            let mut outputs = target.outputs().to_vec();
            outputs.reverse();
            let built = build_on(WINDOWS_HOST, target, &outputs, work.path()).unwrap();
            for (output, file) in outputs.iter().zip(&built.files) {
                assert!(file.to_string_lossy().ends_with(output.key()), "{file:?}");
                assert!(file.is_file());
            }
        }
        assert_eq!(fs::read_dir(work.path()).unwrap().count(), 4);
    }

    #[test]
    fn the_same_project_gives_the_same_bytes() {
        let once = app(Target::LinuxX64);
        let again = app(Target::LinuxX64);
        let deb = |app| linux::deb(app, Target::LinuxX64).unwrap();
        assert!(deb(&once) == deb(&again));
        assert!(linux::tar_gz_package(&once).unwrap() == linux::tar_gz_package(&again).unwrap());
        let windows = |_| {
            let app = app(Target::WindowsX64);
            let program = windows::program(&app).unwrap();
            let cancel = Cancel::default();
            (
                windows::single_file(&app, &program, None, &cancel).unwrap(),
                windows::zip(&app, &program, None, &cancel).unwrap(),
            )
        };
        assert!(windows(0) == windows(1));
        let mac = |_| mac::app_in_zip(&app(Target::MacX64)).unwrap();
        assert!(mac(0) == mac(1));
    }

    /// The examples can be real records somebody tried a service with. They are
    /// only for designing, and anybody can take a finished application apart.
    #[test]
    fn example_rows_do_not_go_into_the_application() {
        use studio_model::{Record, RestSource, SourceKind, Value};
        let mut project = templates::dashboard("My Shop");
        project.id = "com.mycompany.shop".into();
        let mut service = studio_model::DataSource::new(
            "customers",
            SourceKind::Rest(RestSource {
                base_url: "https://example.com".into(),
                ..RestSource::default()
            }),
        );
        let row = |mark: &str| Record::from([("name".to_string(), Value::text(mark))]);
        service.sample_rows = vec![row("canary customer")];
        project.sources.push(service);
        project.sources.push(studio_model::DataSource::new(
            "colours",
            SourceKind::Sample(studio_model::SampleSource {
                rows: vec![row("a real row")],
                ..Default::default()
            }),
        ));
        let work = WorkFolder::new().unwrap();
        let output = [Output::WindowsExe];
        let made = build_project(
            &project,
            WINDOWS_HOST,
            Target::WindowsX64,
            &output,
            work.path(),
        );
        let pack = studio_model::pack::Pack::open(&made.unwrap().files[0]).unwrap();
        let has = |mark: &str| {
            let mut files = pack.files().values();
            files.any(|bytes| String::from_utf8_lossy(bytes).contains(mark))
        };
        assert!(has("a real row") && !has("canary"));
    }

    #[test]
    fn a_project_cannot_choose_an_id_or_version_that_is_more_than_that() {
        let work = WorkFolder::new().unwrap();
        for (id, version) in [
            ("com.a.b'; touch x; '", "1.0.0"),
            ("com.a.$(id)", "1.0.0"),
            ("../../evil.b", "1.0.0"),
            ("com.a.b\nDepends: evil", "1.0.0"),
            ("com.mycompany.shop", "1.0.0'"),
            ("com.mycompany.shop", "../1.0.0"),
            ("com.mycompany.shop", "1.0.0\nX: y"),
        ] {
            let mut project = templates::form("My Shop");
            (project.id, project.version) = (id.into(), version.into());
            for target in [Target::MacX64, Target::WindowsX64, Target::LinuxX64] {
                let output = &target.outputs()[..1];
                let made = build_project(&project, WINDOWS_HOST, target, output, work.path());
                let refused = matches!(
                    made,
                    Err(BuildError::Problems(_) | BuildError::NotOnThisSystem(_))
                );
                assert!(refused, "{id} {version}");
            }
        }
        assert_eq!(fs::read_dir(work.path()).unwrap().count(), 0);
    }
}
