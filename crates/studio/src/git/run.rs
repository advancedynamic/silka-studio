//! Runs the Git program, carefully.
//!
//! A project can come from somebody else together with its Git settings, and
//! those can name programs to start: hooks, filters, a program for the network.
//! So nothing is run here that reads or writes the files of the project through
//! Git (no `checkout`, `status`, `add`, `commit` or `merge`), hooks are off, and
//! the network is only used after [`Git::risky_settings`] found nothing. Only
//! [`Git::far`] may use it at all: Git would otherwise ask another computer by
//! itself when a part of a version is missing.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command as Process, Stdio};
use std::sync::mpsc;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use studio_package::Cancel;

/// Nothing on this computer takes longer; the network gets more.
const QUICK: Duration = Duration::from_secs(60);
const NETWORK: Duration = Duration::from_secs(300);
/// The ways to another computer. `ext` is not one: it would run a program.
const ANYWHERE: &str = "file:https:ssh";
const NOWHERE: &str = "";
/// More than this is not a project of the Studio.
const MAX_OUTPUT: u64 = 512 << 20;

/// Why something with Git did not work, in words for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitError {
    /// There is no Git on this computer.
    Missing,
    Stopped,
    /// What to tell, and what Git said.
    Failed(String, String),
}

impl GitError {
    pub fn say(text: impl Into<String>) -> Self {
        Self::Failed(text.into(), String::new())
    }
}

impl std::fmt::Display for GitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing => f.write_str(
                "The program Git is not on this computer. Install it from git-scm.com and start \
                 the Studio again.",
            ),
            Self::Stopped => f.write_str("It was stopped."),
            Self::Failed(text, _) => f.write_str(text),
        }
    }
}

pub type Done<T> = Result<T, GitError>;

/// Git on this computer. Cheap to copy, and usable on another thread.
#[derive(Debug, Clone, Default)]
pub struct Tool {
    /// Extra variables, for tests that must not read the settings of the user.
    pub env: Vec<(String, OsString)>,
    /// Stops what is running with it.
    pub cancel: Cancel,
}

fn program() -> Option<&'static Path> {
    static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOUND
        .get_or_init(|| {
            if cfg!(target_os = "macos") {
                let own = ["/opt/homebrew/bin/git", "/usr/local/bin/git"];
                if let Some(path) = own.into_iter().find(|path| Path::new(path).exists()) {
                    return Some(path.into());
                }
                // Without the developer tools `git` on a Mac only offers to
                // install them, in a window nobody asked for.
                let tools = Process::new("/usr/bin/xcode-select")
                    .arg("-p")
                    .output()
                    .is_ok_and(|o| o.status.success());
                return tools.then(|| "/usr/bin/git".into());
            }
            Process::new("git")
                .arg("--version")
                .output()
                .is_ok_and(|o| o.status.success())
                .then(|| "git".into())
        })
        .as_deref()
}

/// Git in one folder.
#[derive(Clone)]
pub struct Git {
    folder: PathBuf,
    env: Vec<(String, OsString)>,
    /// The names of the hooks in the settings; `core.hooksPath` is not for
    /// these.
    hooks: Vec<String>,
    pub cancel: Cancel,
}

pub struct Answer {
    pub ok: bool,
    pub out: Vec<u8>,
    pub errors: String,
}

impl Answer {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.out).trim_end().to_string()
    }
}

impl Git {
    pub fn new(tool: &Tool, folder: &Path) -> Done<Self> {
        if program().is_none() {
            return Err(GitError::Missing);
        }
        // With a relative or empty path Git would work in the folder the
        // Studio was started from.
        let folder = std::fs::canonicalize(folder)
            .map_err(|_| GitError::say("The folder of the project is not there any more."))?;
        let mut git = Self {
            folder,
            env: tool.env.clone(),
            hooks: Vec::new(),
            cancel: tool.cancel.clone(),
        };
        // An old Git does not know this question, and no such hooks either.
        git.hooks = match git.settings() {
            Ok(all) => hook_names(all.iter().map(|(_, key)| key.as_str())),
            Err(GitError::Failed(_, why))
                if why.starts_with("git config: error: unknown option") =>
            {
                Vec::new()
            }
            Err(error) => return Err(error),
        };
        Ok(git)
    }

    /// Git in another folder.
    pub fn at(&self, folder: &Path) -> Done<Self> {
        let tool = Tool {
            env: self.env.clone(),
            cancel: self.cancel.clone(),
        };
        Self::new(&tool, folder)
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// The same with one more variable.
    pub fn with(&self, name: &str, value: impl Into<OsString>) -> Self {
        let mut git = self.clone();
        git.env.push((name.into(), value.into()));
        git
    }

    fn command(&self, protocols: &str) -> Process {
        let mut git = Process::new(program().unwrap_or(Path::new("git")));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // No console window next to the Studio.
            git.creation_flags(0x0800_0000);
        }
        // The Studio may have been started by something that works in another
        // repository.
        for (name, _) in std::env::vars_os() {
            let text = name.to_string_lossy();
            let keep = ["GIT_SSH", "GIT_SSL", "GIT_EXEC_PATH", "GIT_CONFIG_GLOBAL"];
            if text.starts_with("GIT_") && !keep.iter().any(|k| text.starts_with(k)) {
                git.env_remove(&name);
            }
        }
        git.arg("-C")
            .arg(&self.folder)
            .args(["--no-pager", "-c", "core.fsmonitor=false"])
            .args(["-c", "core.hooksPath=/dev/null"])
            .args(["-c", "log.showSignature=false"])
            .args(["-c", "core.quotePath=false"])
            .args(["-c", "gc.auto=0", "-c", "maintenance.auto=false"])
            .env("GIT_ALLOW_PROTOCOL", protocols)
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .env("LC_ALL", "C")
            .envs(self.env.iter().map(|(name, value)| (name, value)));
        // As variables, because the name of a hook can have a `=` in it.
        git.env("GIT_CONFIG_COUNT", self.hooks.len().to_string());
        for (n, name) in self.hooks.iter().enumerate() {
            git.env(
                format!("GIT_CONFIG_KEY_{n}"),
                format!("hook.{name}.enabled"),
            )
            .env(format!("GIT_CONFIG_VALUE_{n}"), "false");
        }
        git
    }

    /// Runs Git and gives its answer, also when it is a refusal.
    pub fn ask(&self, arguments: &[&str]) -> Done<Answer> {
        self.run(arguments, None, NOWHERE, QUICK)
    }

    /// Runs Git with something to read.
    pub fn give(&self, arguments: &[&str], input: Vec<u8>) -> Done<Vec<u8>> {
        let answer = self.run(arguments, Some(input), NOWHERE, QUICK)?;
        self.expect(arguments, answer).map(|answer| answer.out)
    }

    /// Runs Git; a refusal is an error.
    pub fn get(&self, arguments: &[&str]) -> Done<String> {
        let answer = self.ask(arguments)?;
        self.expect(arguments, answer).map(|answer| answer.text())
    }

    /// Runs Git for something on another computer.
    pub fn far(&self, arguments: &[&str]) -> Done<Answer> {
        self.run(arguments, None, ANYWHERE, NETWORK)
    }

    fn expect(&self, arguments: &[&str], answer: Answer) -> Done<Answer> {
        if answer.ok {
            return Ok(answer);
        }
        let what = arguments.first().copied().unwrap_or_default();
        Err(GitError::Failed(
            "Git could not do this. The project itself is not changed.".into(),
            format!("git {what}: {}", answer.errors.trim()),
        ))
    }

    fn run(
        &self,
        arguments: &[&str],
        input: Option<Vec<u8>>,
        protocols: &str,
        limit: Duration,
    ) -> Done<Answer> {
        if self.cancel.is_cancelled() {
            return Err(GitError::Stopped);
        }
        let failed = |error: std::io::Error| {
            GitError::Failed("Git cannot be started.".into(), error.to_string())
        };
        let mut command = self.command(protocols);
        command
            .args(arguments)
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().map_err(failed)?;
        // Everything flows at the same time, or one full pipe stops the others.
        if let (Some(mut to), Some(input)) = (child.stdin.take(), input) {
            std::thread::spawn(move || drop(to.write_all(&input)));
        }
        let (send, received) = mpsc::channel();
        let read = |from: Option<Box<dyn Read + Send>>, is_error: bool| {
            let send = send.clone();
            std::thread::spawn(move || {
                let mut bytes = Vec::new();
                if let Some(from) = from {
                    drop(from.take(MAX_OUTPUT).read_to_end(&mut bytes));
                }
                drop(send.send((is_error, bytes)));
            });
        };
        read(child.stdout.take().map(|o| Box::new(o) as _), false);
        read(child.stderr.take().map(|o| Box::new(o) as _), true);
        let start = Instant::now();
        let mut pause = Duration::from_millis(1);
        let status = loop {
            if let Some(status) = child.try_wait().map_err(failed)? {
                break status;
            }
            let stopped = self.cancel.is_cancelled();
            if stopped || start.elapsed() > limit {
                drop(child.kill());
                drop(child.wait());
                return Err(if stopped {
                    GitError::Stopped
                } else {
                    GitError::say("It took too long, so it was stopped. Try again later.")
                });
            }
            std::thread::sleep(pause);
            pause = (pause * 2).min(Duration::from_millis(30));
        };
        let (mut out, mut errors) = (Vec::new(), Vec::new());
        for _ in 0..2 {
            // A helper Git left running may keep a pipe open for ever.
            if let Ok((is_error, bytes)) = received.recv_timeout(Duration::from_secs(5)) {
                if is_error {
                    errors = bytes;
                } else {
                    out = bytes;
                }
            }
        }
        Ok(Answer {
            ok: status.success(),
            out,
            errors: String::from_utf8_lossy(&errors).into_owned(),
        })
    }

    /// Where every setting comes from, and its name.
    fn settings(&self) -> Done<Vec<(String, String)>> {
        let list = self.give(
            &["config", "--list", "--show-scope", "--includes", "-z"],
            Vec::new(),
        )?;
        let list = String::from_utf8_lossy(&list).into_owned();
        let mut parts = list.split('\0');
        let mut found = Vec::new();
        while let (Some(scope), Some(entry)) = (parts.next(), parts.next()) {
            let key = entry.split('\n').next().unwrap_or_default();
            found.push((scope.to_string(), key.to_string()));
        }
        Ok(found)
    }

    /// Settings that came with the folder and make Git start a program or go to
    /// another address while it sends or gets. Those of the user are fine.
    pub fn risky_settings(&self) -> Done<Vec<String>> {
        let mut own: Vec<_> = self
            .settings()?
            .into_iter()
            .filter(|(scope, _)| matches!(scope.as_str(), "local" | "worktree"))
            .map(|(_, key)| key)
            .collect();
        own.sort();
        // Git sends to every address of a remote, and only one is shown.
        let twice = |key: &str| is_address(key) && own.iter().filter(|k| *k == key).count() > 1;
        let mut found: Vec<_> = own
            .iter()
            .filter(|key| is_risky(key) || twice(key))
            .cloned()
            .collect();
        found.dedup();
        Ok(found)
    }

    /// Whether the settings have hooks of their own.
    pub fn has_hooks(&self) -> bool {
        !self.hooks.is_empty()
    }
}

/// `a` for `hook.a.command`.
fn hook_names<'a>(keys: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut names: Vec<_> = keys
        .filter_map(|key| key.strip_prefix("hook.")?.rsplit_once('.'))
        .map(|(name, _)| name.to_string())
        .collect();
    names.sort();
    names.dedup();
    names
}

fn is_address(key: &str) -> bool {
    key.starts_with("remote.") && key.ends_with(".url")
}

/// `key` as Git writes it: section and last part in small letters.
fn is_risky(key: &str) -> bool {
    let (section, rest) = key.split_once('.').unwrap_or((key, ""));
    let last = rest.rsplit('.').next().unwrap_or_default();
    match section {
        "core" => matches!(
            last,
            "sshcommand" | "gitproxy" | "askpass" | "alternaterefscommand"
        ),
        "remote" => matches!(
            last,
            "uploadpack" | "receivepack" | "vcs" | "proxy" | "pushurl" | "promisor"
        ),
        "extensions" => last == "partialclone",
        "credential" | "url" | "protocol" | "http" | "https" => true,
        "uploadpack" | "gpg" => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_that_start_programs_are_known() {
        for key in [
            "core.sshcommand",
            "remote.origin.uploadpack",
            "remote.origin.pushurl",
            "remote.a.b.promisor",
            "extensions.partialclone",
            "credential.helper",
            "url.ext::sh -c x.insteadof",
            "http.proxy",
        ] {
            assert!(is_risky(key), "{key}");
        }
        for key in [
            "core.bare",
            "remote.origin.url",
            "remote.origin.fetch",
            "branch.main.merge",
            "user.name",
        ] {
            assert!(!is_risky(key), "{key}");
        }
    }

    #[test]
    fn an_empty_folder_name_is_not_the_current_folder() {
        assert!(Git::new(&Tool::default(), Path::new("")).is_err());
    }
}
