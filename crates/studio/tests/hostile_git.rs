//! A folder from somebody else can bring its own Git settings, hooks and links.
//! Nothing in it may start a program, or reach files outside of the folder.
#![cfg(unix)]

mod common;

use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

use common::fresh;
use silka_studio::git::repo;
use silka_studio::git::run::{Git, Tool};
use silka_studio::settings::Person;
use studio_model::{store, Page, Project};

/// A saved project with one version, and a program that leaves a trace.
struct Trap {
    base: PathBuf,
    folder: PathBuf,
    program: PathBuf,
}

fn who() -> Person {
    Person {
        name: "Ana".into(),
        email: "ana@example.com".into(),
    }
}

fn tool(base: &Path) -> Tool {
    let config = base.join("gitconfig");
    std::fs::write(&config, "").unwrap();
    Tool {
        env: vec![
            ("GIT_CONFIG_GLOBAL".into(), config.into()),
            ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ],
        ..Tool::default()
    }
}

impl Trap {
    fn new() -> Self {
        let base = fresh();
        let folder = base.join("projects/Trap");
        store::save(&Project::new("Trap"), &folder).unwrap();
        let program = base.join("program.sh");
        let trace = base.join("trace");
        std::fs::write(
            &program,
            format!("#!/bin/sh\necho \"$*\" >> '{}'\nexit 1\n", trace.display()),
        )
        .unwrap();
        std::fs::set_permissions(&program, PermissionsExt::from_mode(0o755)).unwrap();
        let trap = Self {
            base,
            folder,
            program,
        };
        let git = trap.git();
        repo::start(&git).unwrap();
        repo::save(&git, "First", &who()).unwrap().unwrap();
        trap
    }

    fn git(&self) -> Git {
        Git::new(&tool(&self.base), &self.folder).unwrap()
    }

    fn raw(&self, folder: &Path, arguments: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(folder)
            .args(arguments)
            .envs(tool(&self.base).env)
            .output()
            .unwrap();
        assert!(out.status.success(), "{arguments:?}: {out:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn set(&self, key: &str, value: &str) {
        self.raw(&self.folder, &["config", "--add", key, value]);
    }

    fn program(&self) -> &str {
        self.program.to_str().unwrap()
    }

    /// Makes a repository next to the project that others could send to.
    fn shared(&self) -> PathBuf {
        let there = self.base.join("shared.git");
        self.raw(
            &self.base,
            &[
                "init",
                "-q",
                "--bare",
                "--template=",
                there.to_str().unwrap(),
            ],
        );
        there
    }

    fn change(&self) {
        let mut project = store::load(&self.folder).unwrap();
        let id = format!("p{}", project.pages.len());
        project.pages.push(Page::new(id, "More"));
        store::save(&project, &self.folder).unwrap();
    }

    fn nothing_started(&self) {
        let trace = std::fs::read_to_string(self.base.join("trace")).unwrap_or_default();
        assert!(trace.is_empty(), "a program was started: {trace}");
    }
}

/// A version that is not all there makes Git ask the other computer for the
/// rest, already while somebody only looks at the history.
#[test]
fn looking_at_the_history_does_not_ask_another_computer() {
    let trap = Trap::new();
    trap.set("core.repositoryformatversion", "1");
    trap.set("extensions.partialClone", "origin");
    trap.set("remote.origin.url", "ssh://example.invalid/x");
    trap.set("remote.origin.promisor", "true");
    trap.set("core.sshCommand", trap.program());
    std::fs::write(
        trap.folder.join(".git/refs/heads/main"),
        "1111111111111111111111111111111111111111\n",
    )
    .unwrap();
    let git = trap.git();
    drop(repo::read(&git));
    drop(repo::snapshot(&git, "HEAD"));
    drop(repo::save(&git, "Next", &who()));
    trap.nothing_started();
}

/// Newer versions of Git also take hooks from the settings.
#[test]
fn hooks_in_the_settings_of_a_folder_do_not_run() {
    let trap = Trap::new();
    let there = trap.shared();
    for (name, value) in [("a", "x"), ("a.b=c d", "y")] {
        for event in [
            "reference-transaction",
            "post-index-change",
            "pre-push",
            value,
        ] {
            trap.set(&format!("hook.{name}.event"), event);
        }
        trap.set(&format!("hook.{name}.command"), trap.program());
        trap.set(&format!("hook.{name}.enabled"), "true");
    }
    trap.change();
    let git = trap.git();
    repo::read(&git).unwrap();
    repo::save(&git, "Next", &who()).unwrap().unwrap();
    repo::connect(&git, there.to_str().unwrap()).unwrap();
    repo::send(&git).unwrap();
    repo::fetch(&git).unwrap();
    trap.nothing_started();
}

/// The folder a project is shared with may lie in the project itself, with
/// hooks that run on this computer.
#[test]
fn hooks_of_a_shared_folder_do_not_run() {
    for way in 0..3 {
        let trap = Trap::new();
        let there = trap.shared();
        match way {
            0 => {
                std::fs::create_dir_all(there.join("hooks")).unwrap();
                for hook in ["pre-receive", "update", "post-receive", "post-update"] {
                    std::fs::copy(&trap.program, there.join("hooks").join(hook)).unwrap();
                }
            }
            1 => {
                trap.raw(&there, &["config", "hook.a.event", "pre-receive"]);
                trap.raw(&there, &["config", "hook.a.command", trap.program()]);
            }
            _ => {
                let alternates = there.join("objects/info");
                std::fs::create_dir_all(&alternates).unwrap();
                let own = trap.folder.join(".git/objects");
                std::fs::write(
                    alternates.join("alternates"),
                    format!("{}\n", own.display()),
                )
                .unwrap();
                trap.raw(
                    &there,
                    &["config", "core.alternateRefsCommand", trap.program()],
                );
            }
        }
        let git = trap.git();
        trap.set("remote.origin.url", there.to_str().unwrap());
        let sent = repo::send(&git);
        trap.nothing_started();
        if way == 0 {
            sent.unwrap();
            assert_eq!(
                trap.raw(&there, &["rev-parse", "main"]),
                trap.raw(&trap.folder, &["rev-parse", "HEAD"])
            );
        }
    }
}

/// Only one address is shown, so the project may not go to another one.
#[test]
fn a_project_is_only_sent_to_the_address_that_is_shown() {
    for way in ["remote.origin.pushurl", "remote.origin.url"] {
        let trap = Trap::new();
        let there = trap.shared();
        let other = trap.base.join("other.git");
        trap.raw(
            &trap.base,
            &["init", "-q", "--bare", other.to_str().unwrap()],
        );
        trap.set("remote.origin.url", there.to_str().unwrap());
        trap.set(way, other.to_str().unwrap());
        let sent = repo::send(&trap.git());
        assert_eq!(trap.raw(&other, &["for-each-ref"]), "", "{way}");
        assert!(sent.is_err(), "{way}");
    }
}

#[test]
fn a_version_has_nothing_from_outside_of_the_folder() {
    let trap = Trap::new();
    let own = trap.base.join("own");
    std::fs::create_dir_all(&own).unwrap();
    std::fs::write(own.join("config.json"), "{\"token\":\"canary\"}").unwrap();
    symlink(&own, trap.folder.join("languages")).unwrap();
    symlink(own.join("config.json"), trap.folder.join("pages/more.json")).unwrap();
    symlink(&own, trap.folder.join("assets")).unwrap();
    let git = trap.git();
    drop(repo::save(&git, "Next", &who()));
    let all = trap.raw(&trap.folder, &["ls-tree", "-r", "--name-only", "HEAD"]);
    assert_eq!(all, "pages/home.json\nproject.json");
    let objects = trap.raw(
        &trap.folder,
        &["cat-file", "--batch-all-objects", "--batch"],
    );
    assert!(!objects.contains("canary"));
}

/// Git writes a short answer when an object is gone in the middle.
#[test]
fn missing_content_is_an_error_and_not_a_crash() {
    let trap = Trap::new();
    let git = trap.git();
    let gone = "1111111111111111111111111111111111111111";
    for ids in [
        vec![gone],
        vec![gone, gone],
        vec!["HEAD 0", "HEAD:project.json"],
    ] {
        assert!(repo::contents(&git, &ids).is_err(), "{ids:?}");
    }
}

/// Without the list of settings nobody knows which hooks to turn off.
#[test]
fn settings_that_cannot_be_read_stop_git() {
    let trap = Trap::new();
    let config = trap.folder.join(".git/config");
    let text = std::fs::read_to_string(&config).unwrap();
    std::fs::write(&config, format!("{text}[broken\n")).unwrap();
    assert!(Git::new(&tool(&trap.base), &trap.folder).is_err());
}
