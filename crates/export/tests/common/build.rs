//! Exporting into a folder of its own, and running cargo in there.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use studio_export::{export, ExportOptions, ExportReport, SilkaSource};
use studio_model::Project;

/// A folder for one test that goes away with it.
pub struct Folder(PathBuf);

impl Folder {
    pub fn new(name: &str) -> Self {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        let name = format!("{name}-{}-{count}", std::process::id());
        // Not in the target folder: cargo would take the project for a part of
        // the workspace around it.
        let path = std::env::temp_dir().join(format!("silka-export-{name}"));
        std::fs::create_dir_all(&path).expect("the folder is made");
        Self(path)
    }

    pub fn join(&self, path: &str) -> PathBuf {
        self.0.join(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        // Kept after a failure, to look at the code.
        if !std::thread::panicking() {
            let _still_in_use = std::fs::remove_dir_all(&self.0);
        }
    }
}

/// The copy of silka next to this repository, or the one in `SILKA_PATH`.
pub fn silka() -> SilkaSource {
    let beside = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../silka/crates/silka");
    let path = std::env::var_os("SILKA_PATH").map_or(beside, PathBuf::from);
    SilkaSource::Path(path.canonicalize().unwrap_or(path))
}

pub fn options() -> ExportOptions {
    ExportOptions {
        silka: silka(),
        ..ExportOptions::default()
    }
}

/// Exports a project without a folder of its own, so without pictures.
pub fn exported(project: &Project, folder: &Folder, out: &str) -> ExportReport {
    let result = export(
        project,
        &folder.join("project"),
        &folder.join(out),
        &options(),
    );
    result.unwrap_or_else(|error| panic!("{}: {error}", project.name))
}

/// Every file of an export, by its path.
pub fn files(folder: &Path) -> BTreeMap<String, Vec<u8>> {
    fn add(folder: &Path, start: &str, all: &mut BTreeMap<String, Vec<u8>>) {
        for entry in std::fs::read_dir(folder).expect("the folder is there") {
            let entry = entry.expect("the entry can be read");
            let name = format!("{start}{}", entry.file_name().to_string_lossy());
            if entry.path().is_dir() {
                add(&entry.path(), &format!("{name}/"), all);
            } else {
                all.insert(
                    name,
                    std::fs::read(entry.path()).expect("the file can be read"),
                );
            }
        }
    }
    let mut all = BTreeMap::new();
    add(folder, "", &mut all);
    all
}

/// Runs cargo in an exported project and gives what it printed. All of them
/// share one target folder, so silka is built once.
pub fn cargo(folder: &Path, arguments: &[&str]) -> String {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let output = Command::new(env!("CARGO"))
        .args(arguments)
        .current_dir(folder)
        .env(
            "CARGO_TARGET_DIR",
            Path::new(env!("CARGO_TARGET_TMPDIR")).join("exported"),
        )
        .env("RUSTFLAGS", "-D warnings")
        // A page with every component is deeper than a debug build likes.
        .env("RUST_MIN_STACK", "67108864")
        .output()
        .expect("cargo starts");
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    let (out, err) = (text(&output.stdout), text(&output.stderr));
    assert!(
        output.status.success(),
        "cargo {} failed in {}\n{out}\n{err}",
        arguments.join(" "),
        folder.display()
    );
    out
}

/// Puts a test for the application next to the one that comes with it.
pub fn put(folder: &Path, test: &str) {
    let tests = folder.join("tests");
    std::fs::write(tests.join("drive.rs"), test).expect("the test is written");
    let help = include_str!("../drive/help.rs");
    std::fs::write(tests.join("help.rs"), help).expect("the test is written");
}

/// What has to be right for every export: warnings, layout, lints and the
/// tests that come with it.
pub fn check(folder: &Path) {
    cargo(folder, &["fmt", "--", "--check"]);
    cargo(folder, &["check", "--all-targets"]);
    cargo(folder, &["clippy", "--all-targets", "--", "-D", "warnings"]);
    cargo(folder, &["test"]);
}

/// Puts a test into an exported project and runs it.
pub fn drive(folder: &Path, test: &str) {
    put(folder, test);
    check(folder);
}
