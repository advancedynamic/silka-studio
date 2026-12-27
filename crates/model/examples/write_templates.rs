//! Writes every template as a project folder:
//! `cargo run -p studio-model --example write_templates -- <folder>`.

use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let Some(folder) = std::env::args_os().nth(1).map(PathBuf::from) else {
        eprintln!("Name the folder to write to.");
        return ExitCode::FAILURE;
    };
    for template in studio_model::templates::TEMPLATES {
        let target = folder.join(template.key);
        if let Err(error) = studio_model::save(&template.project(template.title), &target) {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
        println!("{}", target.display());
    }
    ExitCode::SUCCESS
}
