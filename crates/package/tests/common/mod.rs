//! What the tests share. Not every test uses everything.
#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

use studio_model::{save, templates};
use studio_package::Target;

/// A folder that disappears after the test.
pub struct Folder(PathBuf);

impl Folder {
    pub fn new(name: &str) -> Self {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        let name = format!("studio-package-{name}-{}-{count}", std::process::id());
        let path = std::env::temp_dir().join(name);
        fs::create_dir_all(&path).unwrap();
        // macOS reaches it through a link, and Docker wants the real path.
        Self(path.canonicalize().unwrap())
    }

    pub fn join(&self, name: impl AsRef<Path>) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn project(folder: &Path, name: &str) {
    let mut project = templates::form(name);
    project.id = "com.mycompany.shop".into();
    project.version = "1.2.3".into();
    save(&project, folder).unwrap();
}

/// Compiles a program that opens the project where a player looks for it and
/// prints its first bytes. `false` when this computer cannot compile for the
/// target.
pub fn tiny_player(target: Target, folder: &Path) -> bool {
    let triple = match target {
        Target::MacArm64 => "aarch64-apple-darwin",
        Target::MacX64 => "x86_64-apple-darwin",
        _ => return false,
    };
    let source = r#"
        fn main() {
            let program = std::env::current_exe().unwrap().canonicalize().unwrap();
            let contents = program.parent().unwrap().parent().unwrap();
            let pack = std::fs::read(contents.join("Resources/project.pack")).unwrap();
            println!("{}", std::str::from_utf8(&pack[..8]).unwrap());
        }
    "#;
    let file = folder.join(format!("{target}.rs"));
    fs::create_dir_all(folder).unwrap();
    fs::write(&file, source).unwrap();
    let made = folder.join(format!("{target}-player"));
    let done = Command::new("rustc")
        .args(["--edition", "2021", "--target", triple, "-o"])
        .args([&made, &file])
        .output()
        .unwrap();
    if !done.status.success() {
        return false;
    }
    fs::create_dir_all(folder.join(target.key())).unwrap();
    fs::rename(made, folder.join(target.key()).join("silka-player")).unwrap();
    true
}

/// Runs a program that has to succeed.
pub fn run(command: &mut Command) {
    output(command);
}

pub fn output(command: &mut Command) -> String {
    let done = command.output().unwrap();
    let text = String::from_utf8_lossy(&done.stdout).into_owned();
    assert!(
        done.status.success(),
        "{command:?}\n{text}{}",
        String::from_utf8_lossy(&done.stderr)
    );
    text
}
