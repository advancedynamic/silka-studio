//! Runs one application made with Silka Studio.
//!
//! The project is, in this order: the path given as argument, `project.pack`
//! in the bundle or next to this program, or a pack at the end of this program.

// Without this, Windows opens a black console next to the application.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use studio_runtime::project::{find, LoadError};
use studio_runtime::watch::LOG;
use studio_runtime::{message_app, player_on, player_view, remote, self_test, Services};

fn main() -> ExitCode {
    let arguments: Vec<_> = std::env::args_os().skip(1).collect();
    if arguments.iter().any(|argument| argument == "--self-test") {
        return match self_test::run() {
            Ok(()) => {
                println!("Everything works.");
                ExitCode::SUCCESS
            }
            Err(why) => {
                eprintln!("{why}");
                ExitCode::FAILURE
            }
        };
    }
    // macOS and the options of a developer start with a dash.
    let path = arguments
        .iter()
        .find(|argument| !argument.to_string_lossy().starts_with('-'))
        .map(PathBuf::from);
    let page = arguments
        .iter()
        .find_map(|argument| argument.to_str()?.strip_prefix("--page="));
    let executable = std::env::current_exe().ok();
    let found = find(path.as_deref(), executable.as_deref());
    if arguments.iter().any(|argument| argument == "--headless") {
        let fine = match found {
            Ok(project) => remote::headless(project, page),
            Err(why) => {
                eprintln!("{why}");
                false
            }
        };
        return if fine {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    let watched = std::env::var_os(LOG).is_some();
    let window = match found {
        Ok(project) => {
            // Only the Studio starts it with a folder.
            let mut services = if path.as_deref().is_some_and(Path::is_dir) {
                Services::preview(&project.project.id)
            } else {
                Services::system(&project.project.id)
            };
            if watched {
                services.watch = Some(remote::told());
            }
            let app = player_on(project, services, page);
            if watched {
                remote::follow(app, path.filter(|path| path.is_dir()))
            } else {
                app
            }
        }
        Err(LoadError::None) => message_app("No application yet", LoadError::None.to_string()),
        Err(LoadError::Damaged(why)) => message_app("The application cannot be opened", why),
    };
    match window.run(player_view) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("The window cannot be opened: {error}");
            ExitCode::FAILURE
        }
    }
}
