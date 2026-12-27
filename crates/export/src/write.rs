//! Puts the files into the folder of the export without losing the work of a
//! developer.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use studio_model::store::write_atomic;

use crate::{ExportError, ExportReport};

/// Holds what the last export wrote.
pub const MANIFEST: &str = ".silka-export";

const HEAD: &str = "\
# Written by the export of Silka Studio. It tells which files were changed
# since, so that they are not replaced. Keep it next to the project.
";

/// Files that may be in a folder that counts as empty.
const IGNORED: &[&str] = &[".git", ".DS_Store", "Thumbs.db", "desktop.ini"];

/// Writes the files. `once` are the ones that belong to the developer after
/// they were made.
pub fn write(
    out: &Path,
    files: &BTreeMap<String, Vec<u8>>,
    once: &[&str],
    overwrite_changed: bool,
    report: &mut ExportReport,
) -> Result<(), ExportError> {
    let before = match read(&out.join(MANIFEST))? {
        Some(bytes) => parse(&String::from_utf8_lossy(&bytes)),
        None if is_empty(out)? => BTreeMap::new(),
        None => return Err(ExportError::NotEmpty(out.to_path_buf())),
    };
    let mut after = BTreeMap::new();
    for (path, content) in files {
        let place = out.join(path);
        let there = read(&place)?;
        let new = fingerprint(path, content);
        if once.contains(&path.as_str()) {
            if there.is_none() {
                store(&place, content)?;
                report.written.push(path.into());
            }
            continue;
        }
        let known = before.get(path);
        match there {
            Some(old) if old == *content => report.unchanged.push(path.into()),
            Some(old) if !overwrite_changed && known != Some(&fingerprint(path, &old)) => {
                report.kept.push(path.into());
                // What the last export wrote still tells the change apart.
                after.extend(known.map(|known| (path.clone(), known.clone())));
                continue;
            }
            _ => {
                store(&place, content)?;
                report.written.push(path.into());
            }
        }
        after.insert(path.clone(), new);
    }
    for (path, fingerprint) in before {
        if !files.contains_key(&path) && out.join(&path).exists() {
            report.obsolete.push(PathBuf::from(&path));
            after.insert(path, fingerprint);
        }
    }
    let lines: String = after
        .iter()
        .map(|(path, hash)| format!("{hash} {path}\n"))
        .collect();
    let manifest = format!("{HEAD}{lines}");
    if read(&out.join(MANIFEST))?.as_deref() != Some(manifest.as_bytes()) {
        store(&out.join(MANIFEST), manifest.as_bytes())?;
    }
    Ok(())
}

fn parse(manifest: &str) -> BTreeMap<String, String> {
    manifest
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once(' '))
        .map(|(hash, path)| (path.to_string(), hash.to_string()))
        .collect()
}

fn read(path: &Path) -> Result<Option<Vec<u8>>, ExportError> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(ExportError::Io {
            path: path.to_path_buf(),
            error,
        }),
    }
}

fn is_empty(folder: &Path) -> Result<bool, ExportError> {
    let failed = |error| ExportError::Io {
        path: folder.to_path_buf(),
        error,
    };
    match std::fs::read_dir(folder) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(true),
        Err(error) => Err(failed(error)),
        Ok(entries) => {
            for entry in entries {
                let name = entry.map_err(failed)?.file_name();
                if !IGNORED.iter().any(|ignored| name == *ignored) {
                    return Ok(false);
                }
            }
            Ok(true)
        }
    }
}

fn store(path: &Path, content: &[u8]) -> Result<(), ExportError> {
    let folder = path.parent().unwrap_or(path);
    std::fs::create_dir_all(folder).map_err(|error| ExportError::Io {
        path: folder.to_path_buf(),
        error,
    })?;
    write_atomic(path, content).map_err(ExportError::Store)
}

/// Tells one content from another (FNV-1a). It protects against mistakes, not
/// against anybody. In Rust code spaces and line ends do not count, so another
/// version of rustfmt changes nothing.
fn fingerprint(path: &str, content: &[u8]) -> String {
    let code = path.ends_with(".rs");
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in content
        .iter()
        .filter(|byte| !code || !byte.is_ascii_whitespace())
    {
        hash = (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}
