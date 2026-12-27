//! Runs one application made with Silka Studio.
//!
//! The project is, in this order: the path given as argument, `project.pack`
//! in the bundle or next to this program, or a pack at the end of this program.

// Without this, Windows opens a black console next to the application.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use studio_runtime::project::{find, LoadError};
use studio_runtime::{message_app, player_view, player_with, self_test, Services};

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
    let executable = std::env::current_exe().ok();
    let window = match find(path.as_deref(), executable.as_deref()) {
        Ok(project) => {
            let id = data_id(&project.project.id, path.as_deref());
            player_with(project, Services::system(&id))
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

/// A project folder is a preview. It has data of its own, so that trying
/// something out never changes the data of the finished application.
fn data_id(id: &str, path: Option<&Path>) -> String {
    if path.is_some_and(Path::is_dir) {
        format!("{id}.preview")
    } else {
        id.into()
    }
}
