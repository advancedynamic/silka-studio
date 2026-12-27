//! Builds a project from the command line, for developers and CI.
//!
//! ```text
//! cargo run -p studio-package --example build -- templates/admin all --out dist
//! cargo run -p studio-package --example build -- my-app windows-x64 exe,zip --out dist
//! ```

use std::cell::RefCell;
use std::path::PathBuf;
use std::process::ExitCode;

use studio_package::{
    build_with, MacSigning, Options, Output, Phase, Runtimes, Target, WindowsSigning,
};

const HELP: &str = "\
Usage: build <project folder> <system> [<files>] [options]

  <system>   mac-arm64, mac-x64, windows-x64, windows-arm64, linux-x64,
             linux-arm64, several with commas, or all
  <files>    app, dmg, exe, zip, deb, tar.gz, several with commas.
             Without it, everything this computer can make for the system.

Options:
  --out <folder>              where the files go (dist)
  --runtimes <folder>         take the players from here and download nothing
  --publisher <name>          who makes the application
  --mac-identity <name>       sign with this certificate in the keychain
  --notary-profile <name>     and let Apple check it, with this account from
                              `xcrun notarytool store-credentials`
  --sign-windows <command>    sign Windows programs; {in} is the program, and
                              {out} the signed one if it is another file. Split
                              at spaces, so put a longer command into a script
";

fn main() -> ExitCode {
    match run(std::env::args().skip(1).collect()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

fn run(arguments: Vec<String>) -> Result<(), String> {
    let mut plain = Vec::new();
    let mut out = PathBuf::from("dist");
    let mut runtimes = Runtimes::new();
    let mut options = Options::default();
    let (mut identity, mut notary_profile) = (None, None);
    let mut rest = arguments.into_iter();
    while let Some(argument) = rest.next() {
        let mut value = || {
            rest.next()
                .ok_or_else(|| format!("{argument} needs something behind it.\n\n{HELP}"))
        };
        match argument.as_str() {
            "-h" | "--help" => {
                print!("{HELP}");
                return Ok(());
            }
            "--out" => out = value()?.into(),
            "--runtimes" => runtimes = Runtimes::in_folder(value()?),
            "--publisher" => options.publisher = Some(value()?),
            "--mac-identity" => identity = Some(value()?),
            "--notary-profile" => notary_profile = Some(value()?),
            "--sign-windows" => {
                let command = value()?;
                let mut words = command.split_whitespace().map(String::from);
                options.windows_signing = Some(WindowsSigning {
                    program: words.next().unwrap_or_default().into(),
                    arguments: words.collect(),
                });
            }
            option if option.starts_with('-') => {
                return Err(format!("{option} is not known.\n\n{HELP}"))
            }
            _ => plain.push(argument),
        }
    }
    let (folder, systems, files) = match plain.as_slice() {
        [folder, systems] => (folder, systems, None),
        [folder, systems, files] => (folder, systems, Some(files)),
        _ => return Err(HELP.into()),
    };
    options.mac_signing = match (identity, notary_profile) {
        (Some(identity), notary_profile) => Some(MacSigning {
            identity,
            notary_profile,
        }),
        (None, Some(_)) => return Err("--notary-profile needs --mac-identity as well.".into()),
        (None, None) => None,
    };
    let targets = if systems == "all" {
        Target::ALL.to_vec()
    } else {
        systems
            .split(',')
            .map(str::parse)
            .collect::<Result<Vec<Target>, _>>()?
    };
    let chosen = files
        .map(|files| {
            let find =
                |key| Output::from_key(key).ok_or(format!("{key} cannot be made.\n\n{HELP}"));
            files.split(',').map(find).collect::<Result<Vec<_>, _>>()
        })
        .transpose()?;

    let mut made = 0;
    for target in targets {
        let outputs: Vec<Output> = target
            .outputs()
            .iter()
            .copied()
            .filter(|output| match &chosen {
                Some(chosen) => chosen.contains(output),
                None => output.available_here(target).is_ok(),
            })
            .collect();
        if outputs.is_empty() {
            eprintln!("{target}: nothing of this can be made here");
            continue;
        }
        let last = RefCell::new(String::new());
        let progress = |progress: studio_package::Progress| {
            // A download reports itself many times a second.
            if progress.phase != Phase::Note && *last.borrow() != progress.message {
                let percent = progress.fraction * 100.0;
                eprintln!("{target}: {percent:3.0}% {}", progress.message);
                *last.borrow_mut() = progress.message;
            }
        };
        let built = build_with(
            folder.as_ref(),
            target,
            &outputs,
            &runtimes,
            &out,
            &options,
            &progress,
        )
        .map_err(|error| match error.details() {
            Some(details) => format!("{target}: {error}\n\n{details}"),
            None => format!("{target}: {error}"),
        })?;
        for note in built.notes {
            eprintln!("{target}: note: {note}");
        }
        for file in built.files {
            println!("{}", file.display());
            made += 1;
        }
    }
    if made == 0 {
        return Err("Nothing was made.".into());
    }
    Ok(())
}
