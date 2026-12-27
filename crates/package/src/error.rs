//! What can go wrong, in words for somebody who does not program.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use studio_model::pack::PackError;
use studio_model::{Problem, StoreError};

use crate::{Output, Target};

/// Why no application was made. The text says what to do next;
/// [`details`](Self::details) has what a developer wants to know.
#[derive(Debug)]
pub enum BuildError {
    /// The user stopped the build.
    Cancelled,
    /// The project cannot be read.
    Project(StoreError),
    /// The project does not fit in one application.
    Pack(PackError),
    /// Mistakes that have to be solved first. Only the errors, no warnings.
    Problems(Vec<Problem>),
    /// No kind of file was chosen.
    NothingToBuild,
    /// For example a `.deb` for Windows.
    WrongOutput { target: Target, output: Output },
    /// This computer cannot make it, for example a `.dmg` on Windows.
    NotOnThisSystem(String),
    /// The picture for the icon cannot be used.
    Icon(String),
    /// The ready-made program for a system is missing or damaged.
    Runtime { message: String, details: String },
    /// A program of the system, for example the one that signs, failed.
    Tool { message: String, details: String },
    /// A file could not be read or written.
    File { path: PathBuf, error: io::Error },
}

impl BuildError {
    /// More about the cause, for a "Details" area or a log.
    pub fn details(&self) -> Option<String> {
        match self {
            Self::Runtime { details, .. } | Self::Tool { details, .. } => {
                (!details.is_empty()).then(|| details.clone())
            }
            Self::File { path, error } => Some(format!("{}: {error}", path.display())),
            _ => None,
        }
    }
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("The build was stopped."),
            Self::Project(error) => error.fmt(f),
            Self::Pack(PackError::Store(error)) => error.fmt(f),
            Self::Pack(PackError::TooLarge(reason)) => write!(
                f,
                "The application is too large: {reason}. Use smaller pictures and build again."
            ),
            Self::Pack(error) => error.fmt(f),
            Self::Problems(problems) => {
                match problems.len() {
                    1 => f.write_str("One problem has to be solved before building:")?,
                    count => write!(f, "{count} problems have to be solved before building:")?,
                }
                for problem in problems.iter().take(3) {
                    write!(f, "\n{} {}", problem.message, problem.fix)?;
                }
                if problems.len() > 3 {
                    f.write_str("\nThe list of problems shows the others.")?;
                }
                Ok(())
            }
            Self::NothingToBuild => f.write_str("Choose at least one kind of file to make."),
            Self::WrongOutput { target, output } => write!(
                f,
                "“{}” cannot be made for {}. Choose another kind of file.",
                output.title(),
                target.title()
            ),
            Self::NotOnThisSystem(message)
            | Self::Icon(message)
            | Self::Runtime { message, .. }
            | Self::Tool { message, .. } => f.write_str(message),
            Self::File { path, error } => {
                let path = path.display();
                match error.kind() {
                    io::ErrorKind::StorageFull => {
                        write!(
                            f,
                            "The disk is full. Make some room and build again. ({path})"
                        )
                    }
                    io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => write!(
                        f,
                        "{path} cannot be changed. Close the application if it is open, or \
                         choose another folder."
                    ),
                    io::ErrorKind::NotFound => {
                        write!(f, "{path} is gone. Check the folder and build again.")
                    }
                    _ => write!(f, "{path} could not be read or written: {error}"),
                }
            }
        }
    }
}

impl std::error::Error for BuildError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Project(error) => Some(error),
            Self::Pack(error) => Some(error),
            Self::File { error, .. } => Some(error),
            _ => None,
        }
    }
}

impl From<PackError> for BuildError {
    fn from(error: PackError) -> Self {
        Self::Pack(error)
    }
}

impl From<StoreError> for BuildError {
    fn from(error: StoreError) -> Self {
        Self::Project(error)
    }
}

/// Adds the path to an error of the disk.
pub(crate) fn at(path: &Path) -> impl FnOnce(io::Error) -> BuildError + '_ {
    move |error| BuildError::File {
        path: path.to_path_buf(),
        error,
    }
}
