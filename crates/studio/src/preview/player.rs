//! The player as a program of its own, and the copy of the project it shows.

use std::collections::VecDeque;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command as Process, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use silka::platform::wake_notifier;

use super::log::{LOG, MAX_LINE, MAX_WAITING};

/// A program that was started.
pub trait Program: Send {
    /// `None` while it runs, then whether it ended well.
    fn ended(&mut self) -> Option<bool>;
    fn stop(&mut self);
    /// The lines it wrote since the last time.
    fn news(&mut self) -> Vec<String> {
        Vec::new()
    }
    /// Sends it a line; `false` when it does not listen.
    fn tell(&mut self, _line: &str) -> bool {
        false
    }
}

/// What to show.
pub struct Start {
    pub folder: PathBuf,
    /// The page to open, when it is not the start page.
    pub page: Option<String>,
}

type Lines = Arc<Mutex<VecDeque<String>>>;

struct Player {
    child: Child,
    input: Option<ChildStdin>,
    lines: Lines,
}

impl Program for Player {
    fn ended(&mut self) -> Option<bool> {
        match self.child.try_wait() {
            Ok(None) => None,
            Ok(Some(status)) => Some(status.success()),
            Err(_) => Some(false),
        }
    }

    fn stop(&mut self) {
        self.input = None;
        drop(self.child.kill());
        drop(self.child.wait());
    }

    fn news(&mut self) -> Vec<String> {
        let mut lines = self.lines.lock().unwrap_or_else(PoisonError::into_inner);
        lines.drain(..).collect()
    }

    fn tell(&mut self, line: &str) -> bool {
        let sent = self.input.as_mut().is_some_and(|input| {
            writeln!(input, "{line}")
                .and_then(|()| input.flush())
                .is_ok()
        });
        if !sent {
            self.input = None;
        }
        sent
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Reads until the program ends, so that it never waits for somebody to empty
/// the pipe. It has a thread of its own because it lasts as long as the player.
fn listen(from: impl Read + Send + 'static, lines: Lines) {
    std::thread::spawn(move || {
        let wake = wake_notifier();
        let mut from = BufReader::new(from);
        let mut line = Vec::new();
        loop {
            line.clear();
            let limit = MAX_LINE as u64 + 1;
            match (&mut from).take(limit).read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
            if line.len() > MAX_LINE {
                // The rest of a line that is too long is thrown away.
                while !line.ends_with(b"\n") {
                    line.clear();
                    match (&mut from).take(limit).read_until(b'\n', &mut line) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {}
                    }
                }
                continue;
            }
            let text = String::from_utf8_lossy(&line).trim_end().to_string();
            let mut waiting = lines.lock().unwrap_or_else(PoisonError::into_inner);
            if waiting.len() >= MAX_WAITING {
                waiting.pop_front();
            }
            waiting.push_back(text);
            drop(waiting);
            wake();
        }
        // The pipe closes just before the program is gone, and the window has
        // to look when it is.
        for wait in [50, 300, 2000] {
            std::thread::sleep(Duration::from_millis(wait));
            wake();
        }
    });
}

/// The player that came with the Studio.
pub fn find_player() -> Option<PathBuf> {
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

/// Starts this program with a project. An older player does not know the
/// options and ignores them.
pub fn launch(player: &Path, start: &Start) -> Result<Box<dyn Program>, String> {
    let mut process = Process::new(player);
    process.arg(&start.folder);
    if let Some(page) = &start.page {
        process.arg(format!("--page={page}"));
    }
    let mut child = process
        .env(LOG, "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("The preview cannot be started: {error}"))?;
    let lines = Lines::default();
    if let Some(out) = child.stdout.take() {
        listen(out, lines.clone());
    }
    if let Some(err) = child.stderr.take() {
        listen(err, lines.clone());
    }
    Ok(Box::new(Player {
        input: child.stdin.take(),
        child,
        lines,
    }))
}

// ---------------------------------------------------------------------------
// The copies
// ---------------------------------------------------------------------------

/// Says that the copy in the folder next to it is in use. The system gives it
/// up when the Studio ends, however it ends.
pub struct Claim(#[allow(dead_code)] fs::File);

fn claim_file(folder: &Path) -> PathBuf {
    folder.with_extension("lock")
}

impl Claim {
    pub fn on(folder: &Path) -> Option<Self> {
        let file = fs::File::options()
            .create(true)
            .write(true)
            .truncate(false)
            .open(claim_file(folder))
            .ok()?;
        file.try_lock().ok()?;
        Some(Self(file))
    }
}

/// Removes copies that a Studio which stopped without warning left behind.
/// Gives how many that were.
pub fn sweep(previews: &Path) -> usize {
    let mut removed = 0;
    for entry in fs::read_dir(previews).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        // Only what the Studio makes here: a folder named after a process.
        let own = !name.is_empty() && name.bytes().all(|b| b.is_ascii_digit());
        if !own || !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let folder = entry.path();
        if name == std::process::id().to_string() {
            continue;
        }
        let claim = claim_file(&folder);
        let left = if claim.exists() {
            Claim::on(&folder).is_some()
        } else {
            // Made by a Studio that did not leave a claim yet; only its age
            // can tell.
            entry
                .metadata()
                .and_then(|info| info.modified())
                .ok()
                .and_then(|when| SystemTime::now().duration_since(when).ok())
                .is_some_and(|age| age > Duration::from_secs(2 * 86_400))
        };
        if left && fs::remove_dir_all(&folder).is_ok() {
            drop(fs::remove_file(&claim));
            removed += 1;
        }
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_copies_without_an_owner_are_removed() {
        let base = std::env::temp_dir().join(format!("studio-sweep-{}", std::process::id()));
        for name in ["1", "2", "3", "notes"] {
            fs::create_dir_all(base.join(name)).unwrap();
            fs::write(base.join(name).join("project.json"), "{}").unwrap();
        }
        // The first Studio is gone, the second still runs, and the third is an
        // older one that may still run.
        drop(Claim::on(&base.join("1")).unwrap());
        let running = Claim::on(&base.join("2")).unwrap();
        assert_eq!(sweep(&base), 1);
        assert!(!base.join("1").exists());
        for left in ["2", "3", "notes"] {
            assert!(base.join(left).join("project.json").exists(), "{left}");
        }
        drop(running);
        assert_eq!(sweep(&base), 1);
        assert!(!base.join("2").exists());
    }
}
