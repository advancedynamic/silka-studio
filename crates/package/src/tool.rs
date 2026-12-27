//! Runs a program of the system, and stops it when the build is stopped.

use std::ffi::OsStr;
use std::fs;
use std::io::{Read, Seek};
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::thread;
use std::time::Duration;

use crate::error::BuildError;
use crate::files::WorkFolder;
use crate::Cancel;

pub struct Answer {
    pub status: ExitStatus,
    pub text: String,
    /// Everything it wrote as an error.
    pub errors: String,
}

impl Answer {
    /// For the details of an error message.
    pub fn everything(&self) -> String {
        format!(
            "{}\n{}\n{}",
            self.status,
            self.errors.trim(),
            self.text.trim()
        )
        .trim()
        .to_string()
    }
}

/// Starts a program and waits for it. `Err` means it could not be started or
/// the build was stopped; a program that fails still gives an answer.
pub fn run<S: AsRef<OsStr>>(
    program: &Path,
    arguments: &[S],
    cancel: &Cancel,
) -> Result<Answer, BuildError> {
    cancel.check()?;
    let failed = |error: std::io::Error| BuildError::Tool {
        message: format!(
            "The program “{}” could not be started. Check that it is installed.",
            program.file_name().unwrap_or_default().to_string_lossy()
        ),
        details: format!("{}: {error}", program.display()),
    };
    // Its answers go to files: a pipe that nobody empties would block it.
    let work = WorkFolder::new()?;
    let open = |name: &str| {
        fs::File::options()
            .read(true)
            .write(true)
            .create_new(true)
            .open(work.path().join(name))
    };
    let mut out = open("out").map_err(failed)?;
    let mut err = open("err").map_err(failed)?;
    let mut command = Command::new(program);
    command
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(out.try_clone().map_err(failed)?)
        .stderr(err.try_clone().map_err(failed)?);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command.spawn().map_err(failed)?;
    let status = loop {
        if let Some(status) = child.try_wait().map_err(failed)? {
            break status;
        }
        if cancel.is_cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(BuildError::Cancelled);
        }
        thread::sleep(Duration::from_millis(30));
    };
    let read = |file: &mut fs::File| {
        let mut bytes = Vec::new();
        let _ = file.rewind();
        let _ = file.take(1 << 20).read_to_end(&mut bytes);
        String::from_utf8_lossy(&bytes).into_owned()
    };
    Ok(Answer {
        status,
        text: read(&mut out),
        errors: read(&mut err),
    })
}

/// Like [`run`], but a program that reports a failure is an error with this
/// message.
pub fn succeed<S: AsRef<OsStr>>(
    program: &Path,
    arguments: &[S],
    cancel: &Cancel,
    message: &str,
) -> Result<Answer, BuildError> {
    let answer = run(program, arguments, cancel)?;
    if answer.status.success() {
        Ok(answer)
    } else {
        Err(BuildError::Tool {
            message: message.to_string(),
            details: answer.everything(),
        })
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn answers_failures_and_stopping() {
        let sh = Path::new("/bin/sh");
        let cancel = Cancel::default();
        let answer = run(sh, &["-c", "echo yes; echo no >&2; exit 3"], &cancel).unwrap();
        assert_eq!(answer.text, "yes\n");
        assert_eq!(answer.errors, "no\n");
        assert_eq!(answer.status.code(), Some(3));

        let error = succeed(sh, &["-c", "echo why >&2; exit 1"], &cancel, "It failed.")
            .err()
            .unwrap();
        assert_eq!(error.to_string(), "It failed.");
        assert!(error.details().unwrap().contains("why"));

        let error = run(Path::new("/no/such-tool"), &[""], &cancel)
            .err()
            .unwrap();
        assert!(error.to_string().contains("such-tool"));

        // More output than a pipe holds.
        let answer = run(sh, &["-c", "head -c 300000 /dev/zero"], &cancel).unwrap();
        assert_eq!(answer.text.len(), 300_000);

        let stop = cancel.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(200));
            stop.cancel();
        });
        let start = Instant::now();
        let result = run(sh, &["-c", "exec sleep 30"], &cancel);
        assert!(matches!(result, Err(BuildError::Cancelled)));
        assert!(start.elapsed() < Duration::from_secs(10));
    }
}
