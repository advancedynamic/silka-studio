//! A project as a folder of files.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use sha2::{Digest, Sha256};

use crate::document::{validate, validate_page, Page, Project, FORMAT};
use crate::paths::{is_page_id, path_defect};

/// The file with everything except the pages.
pub const PROJECT_FILE: &str = "project.json";
const PAGES: &str = "pages";
const ASSETS: &str = "assets";
/// What a save is about to do, there only while it does it. See [`save`].
const JOURNAL: &str = ".saving.json";
/// The largest document file that is read.
const MAX_DOCUMENT: u64 = 64 << 20;
/// The largest picture or other file that can be added to a project.
pub const MAX_ASSET: u64 = 64 << 20;

/// Why a project could not be opened or saved, in words for the user.
#[derive(Debug)]
pub enum StoreError {
    /// The folder has no `project.json`.
    NotAProject(PathBuf),
    /// Made by a later version of the Studio.
    TooNew {
        found: u64,
    },
    /// A file is damaged or was edited into something that does not fit.
    Damaged {
        file: String,
        reason: String,
    },
    /// The path of a picture would leave the project, or cannot be used.
    BadPath {
        path: String,
        reason: String,
    },
    Io {
        path: PathBuf,
        error: io::Error,
    },
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotAProject(folder) => {
                write!(
                    f,
                    "There is no Silka Studio project in {}.",
                    folder.display()
                )
            }
            Self::TooNew { found } => write!(
                f,
                "This project was made with a newer version of Silka Studio (format {found}, \
                 this version knows {FORMAT}). Update Silka Studio to open it."
            ),
            Self::Damaged { file, reason } => {
                write!(f, "The file {file} cannot be read: {reason}")
            }
            Self::BadPath { path, reason } => write!(f, "“{path}” cannot be used: {reason}."),
            Self::Io { path, error } => write!(f, "{}: {error}", path.display()),
        }
    }
}

impl std::error::Error for StoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { error, .. } => Some(error),
            _ => None,
        }
    }
}

fn io_error(path: &Path) -> impl FnOnce(io::Error) -> StoreError + '_ {
    move |error| StoreError::Io {
        path: path.to_path_buf(),
        error,
    }
}

fn damaged(file: impl Into<String>, reason: impl ToString) -> StoreError {
    StoreError::Damaged {
        file: file.into(),
        reason: reason.to_string(),
    }
}

/// Opens the project in a folder.
pub fn load(folder: &Path) -> Result<Project, StoreError> {
    let unfinished = unfinished_save(folder);
    if !unfinished.contains_key(PROJECT_FILE) && !folder.join(PROJECT_FILE).is_file() {
        return Err(StoreError::NotAProject(folder.to_path_buf()));
    }
    load_with(&|name| {
        if let Some(content) = unfinished.get(name) {
            return Ok(content.clone());
        }
        let path = folder.join(name);
        match read_limited(&path, MAX_DOCUMENT) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(StoreError::Io { path, error }),
        }
    })
}

/// Reads a project from files held in memory, as [`to_files`] makes them.
pub fn from_files(files: &BTreeMap<String, Vec<u8>>) -> Result<Project, StoreError> {
    load_with(&|name| Ok(files.get(name).cloned()))
}

type ReadFile<'a> = dyn Fn(&str) -> Result<Option<Vec<u8>>, StoreError> + 'a;

fn load_with(read: &ReadFile<'_>) -> Result<Project, StoreError> {
    let json = |name: &str| -> Result<Json, StoreError> {
        let bytes = read(name)?.ok_or_else(|| damaged(name, "the file is missing"))?;
        // Some editors on Windows put an invisible mark at the start.
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
        serde_json::from_slice(bytes).map_err(|error| damaged(name, error))
    };
    let project = json(PROJECT_FILE)?;
    // The version comes first: a newer file may not fit the types below, and
    // "update the Studio" is the only useful message then.
    let format = check_format(&project)?;
    let ids = page_ids(&project)
        .ok_or_else(|| damaged(PROJECT_FILE, "the list of pages is not usable"))?;
    let mut pages = Vec::new();
    for id in &ids {
        if !is_page_id(id) {
            return Err(damaged(
                PROJECT_FILE,
                format!("“{id}” cannot be used as a page id"),
            ));
        }
        let page = json(&page_file(id))?;
        if page.get("id").and_then(Json::as_str) != Some(id) {
            return Err(damaged(
                page_file(id),
                "the id inside does not match the file name",
            ));
        }
        pages.push(page);
    }
    let mut raw = RawProject { project, pages };
    migrate(&mut raw, format, FORMAT, MIGRATIONS)?;

    let mut pages = Vec::new();
    for (id, page) in ids.iter().zip(raw.pages) {
        let page: Page =
            serde_json::from_value(page).map_err(|error| damaged(page_file(id), error))?;
        validate_page(&page).map_err(|error| damaged(page_file(id), error))?;
        pages.push(page);
    }
    if let Some(fields) = raw.project.as_object_mut() {
        fields.insert("pages".into(), Json::Array(Vec::new()));
    }
    let mut project: Project =
        serde_json::from_value(raw.project).map_err(|error| damaged(PROJECT_FILE, error))?;
    project.pages = pages;
    validate(&project).map_err(|error| damaged(PROJECT_FILE, error))?;
    Ok(project)
}

fn check_format(project: &Json) -> Result<u32, StoreError> {
    let format = project
        .get("format")
        .and_then(Json::as_u64)
        .filter(|format| *format > 0)
        .ok_or_else(|| damaged(PROJECT_FILE, "it is not a Silka Studio project"))?;
    match u32::try_from(format) {
        Ok(format) if format <= FORMAT => Ok(format),
        _ => Err(StoreError::TooNew { found: format }),
    }
}

fn page_ids(project: &Json) -> Option<Vec<String>> {
    project
        .get("pages")?
        .as_array()?
        .iter()
        .map(|id| id.as_str().map(str::to_string))
        .collect()
}

fn page_file(id: &str) -> String {
    format!("{PAGES}/{id}.json")
}

/// The files of a project before they are turned into types.
struct RawProject {
    project: Json,
    pages: Vec<Json>,
}

/// Turns the files of one format into the next one. It may not change the
/// number or the ids of the pages.
type Migration = fn(&mut RawProject) -> Result<(), String>;

/// The step at index 0 goes from format 1 to 2, and so on. When [`FORMAT`]
/// goes up, a step is added here.
const MIGRATIONS: &[Migration] = &[];
const _: () = assert!(MIGRATIONS.len() as u32 + 1 == FORMAT);

fn migrate(
    raw: &mut RawProject,
    from: u32,
    to: u32,
    steps: &[Migration],
) -> Result<(), StoreError> {
    for format in from..to {
        let step = steps
            .get(format as usize - 1)
            .ok_or_else(|| damaged(PROJECT_FILE, format!("format {format} is not supported")))?;
        step(raw).map_err(|reason| damaged(PROJECT_FILE, reason))?;
        raw.project["format"] = (format + 1).into();
    }
    Ok(())
}

/// The document files of a project by their path, exactly as [`save`] writes
/// them. Pictures are not part of it.
pub fn to_files(project: &Project) -> Result<BTreeMap<String, Vec<u8>>, StoreError> {
    let mut files = BTreeMap::new();
    for page in &project.pages {
        files.insert(page_file(&page.id), pretty(page)?);
    }
    // Pages are written on their own; copying them only to drop them again
    // would be the most expensive part of saving.
    let mut head = Project {
        pages: Vec::new(),
        ..clone_head(project)
    };
    head.format = FORMAT;
    let mut json = serde_json::to_value(&head).map_err(|error| damaged(PROJECT_FILE, error))?;
    json["pages"] = project.pages.iter().map(|page| page.id.clone()).collect();
    files.insert(PROJECT_FILE.into(), pretty(&json)?);
    Ok(files)
}

/// Everything of a project except its pages.
pub(crate) fn clone_head(project: &Project) -> Project {
    Project {
        format: project.format,
        id: project.id.clone(),
        name: project.name.clone(),
        version: project.version.clone(),
        icon: project.icon.clone(),
        theme: project.theme.clone(),
        window: project.window.clone(),
        start_page: project.start_page.clone(),
        navigation: project.navigation,
        currency: project.currency.clone(),
        variables: project.variables.clone(),
        sources: project.sources.clone(),
        sign_in: project.sign_in.clone(),
        pages: Vec::new(),
        extra: project.extra.clone(),
    }
}

fn pretty(value: &impl serde::Serialize) -> Result<Vec<u8>, StoreError> {
    let mut bytes =
        serde_json::to_vec_pretty(value).map_err(|error| damaged(PROJECT_FILE, error))?;
    bytes.push(b'\n');
    // It could be written, but never be opened again.
    if bytes.len() as u64 > MAX_DOCUMENT {
        return Err(damaged(
            PROJECT_FILE,
            format!(
                "a page or the data of the project is larger than {} MB; use fewer example rows",
                MAX_DOCUMENT >> 20
            ),
        ));
    }
    Ok(bytes)
}

#[derive(Serialize, Deserialize)]
struct Journal {
    changes: Vec<Change>,
}

/// One file of a save.
#[derive(Serialize, Deserialize)]
struct Change {
    file: String,
    /// The hash of the file before the save, if there was one.
    before: Option<String>,
    /// The new content; without one the file is removed.
    after: Option<String>,
}

/// What a save that was cut off still had to do, by file; `None` for a file to
/// remove. Empty when the last save was finished, or when somebody changed one
/// of its files since, because then their work counts.
fn unfinished_save(folder: &Path) -> BTreeMap<String, Option<Vec<u8>>> {
    let mut files = BTreeMap::new();
    let Ok(bytes) = read_limited(&folder.join(JOURNAL), 4 * MAX_DOCUMENT) else {
        return files;
    };
    let Ok(journal) = serde_json::from_slice::<Journal>(&bytes) else {
        return files;
    };
    for change in journal.changes {
        if !is_document_file(&change.file) {
            return BTreeMap::new();
        }
        let now = match read_limited(&folder.join(&change.file), MAX_DOCUMENT) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(_) => return BTreeMap::new(),
        };
        let after = change.after.map(String::into_bytes);
        let untouched = now.as_deref().map(hash) == change.before;
        if !untouched && now != after {
            return BTreeMap::new();
        }
        files.insert(change.file, after);
    }
    files
}

fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The page id in `pages/<id>.json`.
fn page_id_of(file: &str) -> Option<&str> {
    let id = file.strip_prefix("pages/")?.strip_suffix(".json")?;
    is_page_id(id).then_some(id)
}

fn is_document_file(file: &str) -> bool {
    file == PROJECT_FILE || page_id_of(file).is_some()
}

/// Saves a project into a folder, which is created when needed.
///
/// The folder holds the old project or the new one, never a mix, whenever the
/// computer stops: a component that was moved to another page would otherwise
/// be on both pages or on none. When more than one file changes, the changes
/// are first written into one file of their own, `.saving.json`. As long as it
/// is there [`load`] reads through it, and the next save cleans up. Every file
/// is written next to its place and then renamed.
///
/// Files that did not change are not touched. The files of deleted pages are
/// removed, but only when the project had listed them.
pub fn save(project: &Project, folder: &Path) -> Result<(), StoreError> {
    validate(project).map_err(|error| damaged(PROJECT_FILE, error))?;
    let files = to_files(project)?;
    let journal = folder.join(JOURNAL);
    let unfinished = unfinished_save(folder);
    let listed = fs::read(folder.join(PROJECT_FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Json>(&bytes).ok())
        .and_then(|json| page_ids(&json))
        .unwrap_or_default();
    let removed = listed
        .iter()
        .filter(|id| is_page_id(id))
        .map(|id| page_file(id))
        .chain(unfinished.into_keys())
        .filter(|name| !files.contains_key(name))
        .collect::<std::collections::BTreeSet<_>>();

    let mut changes = Vec::new();
    // Pages go before `project.json`, which lists them.
    let (head, pages): (Vec<_>, Vec<_>) = files.iter().partition(|(name, _)| *name == PROJECT_FILE);
    let wanted = pages
        .into_iter()
        .chain(head)
        .map(|(name, bytes)| (name.clone(), Some(bytes)));
    for (file, bytes) in wanted.chain(removed.into_iter().map(|name| (name, None))) {
        let path = folder.join(&file);
        let old = match fs::read(&path) {
            Ok(old) => Some(old),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(StoreError::Io { path, error }),
        };
        if old.as_ref() != bytes {
            let after = bytes
                .map(|bytes| String::from_utf8(bytes.clone()))
                .transpose()
                .map_err(|error| damaged(&file, error))?;
            changes.push(Change {
                file,
                before: old.as_deref().map(hash),
                after,
            });
        }
    }

    let folder_of_pages = folder.join(PAGES);
    fs::create_dir_all(&folder_of_pages).map_err(io_error(&folder_of_pages))?;
    let has_journal = changes.len() > 1 || journal.exists();
    let plan = Journal { changes };
    if has_journal {
        let bytes = serde_json::to_vec(&plan).map_err(|error| damaged(JOURNAL, error))?;
        write_atomic(&journal, &bytes)?;
    }
    for change in &plan.changes {
        let path = folder.join(&change.file);
        match &change.after {
            Some(text) => write_atomic(&path, text.as_bytes())?,
            None => remove_file(&path)?,
        }
    }
    if has_journal {
        remove_file(&journal)?;
    }
    Ok(())
}

fn remove_file(path: &Path) -> Result<(), StoreError> {
    let remove = || {
        #[cfg(test)]
        tests::power_cut()?;
        fs::remove_file(path)
    };
    match remove() {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(StoreError::Io {
            path: path.to_path_buf(),
            error,
        }),
        _ => Ok(()),
    }
}

/// Writes a file so that it is either the old or the new one, never a half.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    if fs::read(path).is_ok_and(|old| old == bytes) {
        return Ok(());
    }
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let next = path.with_file_name(format!(
        ".{name}.{}-{}.tmp",
        std::process::id(),
        COUNT.fetch_add(1, Ordering::Relaxed)
    ));
    let write = || -> io::Result<()> {
        let mut file = fs::File::create(&next)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        #[cfg(test)]
        tests::power_cut()?;
        fs::rename(&next, path)?;
        // The new name is only safe on the disk once the folder is. Not every
        // system and disk can do this, and the file itself is whole anyway.
        #[cfg(unix)]
        if let Some(Ok(folder)) = path.parent().map(fs::File::open) {
            let _ = folder.sync_all();
        }
        Ok(())
    };
    write().map_err(|error| {
        let _ = fs::remove_file(&next);
        StoreError::Io {
            path: path.to_path_buf(),
            error,
        }
    })
}

pub(crate) fn read_limited(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("the file is larger than {} MB", limit >> 20),
        ));
    }
    Ok(bytes)
}

fn bad_path(path: &str, reason: &str) -> StoreError {
    StoreError::BadPath {
        path: path.into(),
        reason: reason.into(),
    }
}

/// The file behind an asset path such as `assets/logo.png`.
///
/// The path must stay inside the project, also when a folder or file in it is
/// a link to somewhere else. A file that does not exist is an error.
pub fn asset_path(folder: &Path, asset: &str) -> Result<PathBuf, StoreError> {
    if let Some(reason) = asset_defect(asset) {
        return Err(bad_path(asset, reason));
    }
    let root = folder.canonicalize().map_err(io_error(folder))?;
    let path = folder.join(asset);
    let real = path.canonicalize().map_err(io_error(&path))?;
    if !real.starts_with(&root) {
        return Err(bad_path(
            asset,
            "it is a link to a place outside the project",
        ));
    }
    if !real.is_file() {
        return Err(bad_path(asset, "it is not a file"));
    }
    Ok(real)
}

/// Why a text cannot be the path of an asset, if it cannot. This looks only at
/// the text; [`asset_path`] also looks at the disk.
pub fn asset_defect(asset: &str) -> Option<&'static str> {
    path_defect(asset).or_else(|| {
        (!asset.starts_with("assets/")).then_some("pictures are in the folder “assets”")
    })
}

/// The contents of an asset.
pub fn read_asset(folder: &Path, asset: &str) -> Result<Vec<u8>, StoreError> {
    let path = asset_path(folder, asset)?;
    read_limited(&path, MAX_ASSET).map_err(io_error(&path))
}

/// Copies a file into the project and gives its asset path. A file with the
/// same content is used again; another file with the same name gets a number.
pub fn import_asset(folder: &Path, file: &Path) -> Result<String, StoreError> {
    let bytes = read_limited(file, MAX_ASSET).map_err(io_error(file))?;
    let stem = file.file_stem().unwrap_or_default().to_string_lossy();
    let ending = file.extension().unwrap_or_default().to_string_lossy();
    let clean = |text: &str| -> String {
        let text: String = text
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .take(60)
            .collect();
        text.trim_matches('-').to_string()
    };
    let stem = match clean(&stem) {
        stem if stem.is_empty() || path_defect(&stem).is_some() => "file".to_string(),
        stem => stem,
    };
    let ending = match clean(&ending) {
        ending if ending.is_empty() => ending,
        ending => format!(".{ending}"),
    };
    let assets = folder.join(ASSETS);
    fs::create_dir_all(&assets).map_err(io_error(&assets))?;
    for number in 1_u32.. {
        let name = if number == 1 {
            format!("{ASSETS}/{stem}{ending}")
        } else {
            format!("{ASSETS}/{stem}-{number}{ending}")
        };
        let path = folder.join(&name);
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                write_atomic(&path, &bytes)?;
                return Ok(name);
            }
            Err(error) => return Err(StoreError::Io { path, error }),
            Ok(info) => {
                let same = info.is_file()
                    && info.len() == bytes.len() as u64
                    && fs::read(&path).is_ok_and(|old| old == bytes);
                if same {
                    return Ok(name);
                }
            }
        }
    }
    Err(bad_path(&stem, "there are too many files with this name"))
}

/// The asset paths of every file in the `assets` folder, sorted. Links, hidden
/// files and names that some systems do not allow are left out.
pub fn list_assets(folder: &Path) -> Result<Vec<String>, StoreError> {
    fn collect(folder: &Path, name: &str, found: &mut Vec<String>) -> Result<(), StoreError> {
        let path = folder.join(name);
        let entries = match fs::read_dir(&path) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(StoreError::Io { path, error }),
        };
        for entry in entries {
            let entry = entry.map_err(io_error(&path))?;
            // `file_type` does not follow links, so this cannot walk out of
            // the project or in circles.
            let kind = entry.file_type().map_err(io_error(&path))?;
            let Some(file) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            let inner = format!("{name}/{file}");
            if file.starts_with('.') || path_defect(&inner).is_some() {
                continue;
            }
            if kind.is_dir() {
                collect(folder, &inner, found)?;
            } else if kind.is_file() {
                found.push(inner);
            }
        }
        Ok(())
    }
    let mut found = Vec::new();
    if fs::symlink_metadata(folder.join(ASSETS)).is_ok_and(|info| info.is_dir()) {
        collect(folder, ASSETS, &mut found)?;
    }
    found.sort();
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempFolder;
    use std::cell::Cell;

    thread_local! {
        /// How many more changes to the disk work before the power goes.
        static POWER: Cell<usize> = const { Cell::new(usize::MAX) };
    }

    /// Called before every change to the disk.
    pub(super) fn power_cut() -> io::Result<()> {
        let left = POWER.get();
        if left == 0 {
            return Err(io::Error::other("the power is gone"));
        }
        POWER.set(left - 1);
        Ok(())
    }

    /// Moves a component between pages, deletes a page, adds one and renames
    /// the project, so that every kind of file changes.
    fn two_versions() -> (Project, Project) {
        let mut old = Project::new("Old");
        for id in ["b", "c"] {
            old.pages.push(Page::new(id, id.to_uppercase()));
        }
        let mut node = crate::document::Node::new("text");
        node.id = "moved".into();
        node.name = "moved".into();
        old.pages[1].root.children.push(node);
        let mut new = old.clone();
        let node = new.pages[1].root.children.remove(0);
        new.pages[0].root.children.push(node);
        new.pages.remove(2);
        new.pages.push(Page::new("d", "D"));
        new.name = "New".into();
        (old, new)
    }

    #[test]
    fn a_save_that_is_cut_off_leaves_one_whole_project() {
        let (old, new) = two_versions();
        let mut seen = [0, 0];
        for power in 0.. {
            let folder = TempFolder::new("crash");
            save(&old, folder.path()).unwrap();
            POWER.set(power);
            let result = save(&new, folder.path());
            POWER.set(usize::MAX);
            let found = load(folder.path()).unwrap();
            assert!(found == old || found == new, "a mix after {power} changes");
            seen[usize::from(found == new)] += 1;

            // Whatever is saved next, nothing of the cut-off one stays behind.
            let next = if power % 2 == 0 { &old } else { &new };
            save(next, folder.path()).unwrap();
            assert_eq!(&load(folder.path()).unwrap(), next);
            let wanted: Vec<String> = to_files(next).unwrap().into_keys().collect();
            assert_eq!(files_in(folder.path()), wanted, "after {power} changes");
            if result.is_ok() {
                break;
            }
        }
        assert!(seen[0] >= 1 && seen[1] >= 5, "{seen:?}");
    }

    #[test]
    fn the_first_save_can_be_cut_off_too() {
        let (project, _) = two_versions();
        for power in 0..7 {
            let folder = TempFolder::new("first");
            POWER.set(power);
            let result = save(&project, folder.path());
            POWER.set(usize::MAX);
            match load(folder.path()) {
                Ok(found) => assert_eq!(found, project),
                Err(error) => {
                    assert!(power == 0 && matches!(error, StoreError::NotAProject(_)));
                }
            }
            assert_eq!(result.is_ok(), power >= 6, "{power}");
        }
    }

    #[test]
    fn work_done_after_a_cut_off_save_is_not_lost() {
        let (old, new) = two_versions();
        let folder = TempFolder::new("later");
        save(&old, folder.path()).unwrap();
        POWER.set(1);
        assert!(save(&new, folder.path()).is_err());
        POWER.set(usize::MAX);
        assert_eq!(load(folder.path()).unwrap(), new);
        // Somebody edits a page by hand, or gets it from Git.
        let mut page = old.pages[1].clone();
        page.name = "By hand".into();
        fs::write(folder.path().join("pages/b.json"), pretty(&page).unwrap()).unwrap();
        let found = load(folder.path()).unwrap();
        assert_eq!(found.page("b"), Some(&page));
        assert_eq!(found.name, "Old");

        // A journal cannot reach other files, and nonsense in it is ignored.
        for text in [
            r#"{"changes":[{"file":"../../x","before":null,"after":"a"}]}"#,
            r#"{"changes":[{"file":"notes.txt","before":null,"after":"a"}]}"#,
            "{",
            "",
        ] {
            fs::write(folder.path().join(JOURNAL), text).unwrap();
            assert_eq!(load(folder.path()).unwrap(), found);
        }
        save(&found, folder.path()).unwrap();
        assert!(!folder.path().join(JOURNAL).exists());
        assert!(!folder.path().join("notes.txt").exists());
    }

    /// Every file of the folder by its path, sorted.
    fn files_in(folder: &Path) -> Vec<String> {
        let names = |path: &Path| -> Vec<(String, bool)> {
            fs::read_dir(path)
                .unwrap()
                .map(|entry| {
                    let entry = entry.unwrap();
                    let is_folder = entry.file_type().unwrap().is_dir();
                    (entry.file_name().into_string().unwrap(), is_folder)
                })
                .collect()
        };
        let mut found = Vec::new();
        for (name, is_folder) in names(folder) {
            if is_folder {
                let inner = names(&folder.join(&name));
                found.extend(inner.into_iter().map(|(file, _)| format!("{name}/{file}")));
            } else {
                found.push(name);
            }
        }
        found.sort();
        found
    }

    #[test]
    fn migrations_run_in_order() {
        let mut raw = RawProject {
            project: serde_json::json!({"format": 1, "log": ""}),
            pages: vec![],
        };
        let steps: &[Migration] = &[
            |raw| {
                raw.project["log"] = "a".into();
                Ok(())
            },
            |raw| {
                let log = raw.project["log"].as_str().unwrap().to_string();
                raw.project["log"] = (log + "b").into();
                Ok(())
            },
        ];
        migrate(&mut raw, 1, 3, steps).unwrap();
        assert_eq!(raw.project, serde_json::json!({"format": 3, "log": "ab"}));
        assert!(migrate(&mut raw, 3, 4, steps).is_err());
    }

    #[test]
    fn a_newer_format_is_refused_before_anything_else() {
        let folder = TempFolder::new("newer");
        fs::write(
            folder.path().join(PROJECT_FILE),
            r#"{"format": 2, "pages": {"now": "a map"}}"#,
        )
        .unwrap();
        let error = load(folder.path()).unwrap_err();
        assert!(matches!(error, StoreError::TooNew { found: 2 }));
        assert!(error.to_string().contains("Update Silka Studio"));
    }

    #[test]
    fn damaged_projects_say_which_file() {
        let folder = TempFolder::new("damaged");
        assert!(matches!(
            load(folder.path()),
            Err(StoreError::NotAProject(_))
        ));
        let write = |name: &str, text: &str| {
            let path = folder.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        for (project, page, file) in [
            ("{", "{}", "project.json"),
            ("[]", "{}", "project.json"),
            (r#"{"format": "1"}"#, "{}", "project.json"),
            (r#"{"format": 1, "pages": ["../x"]}"#, "{}", "project.json"),
            (
                r#"{"format": 1, "pages": ["home"]}"#,
                "{",
                "pages/home.json",
            ),
            (
                r#"{"format": 1, "pages": ["home"]}"#,
                r#"{"id": "a"}"#,
                "pages/home.json",
            ),
            (
                r#"{"format": 1, "pages": ["home"]}"#,
                r#"{"id": "home"}"#,
                "pages/home.json",
            ),
            (
                r#"{"format": 1, "pages": ["gone"]}"#,
                "{}",
                "pages/gone.json",
            ),
        ] {
            write("project.json", project);
            write("pages/home.json", page);
            match load(folder.path()) {
                Err(StoreError::Damaged { file: found, .. }) => assert_eq!(found, file),
                other => panic!("{project}: {other:?}"),
            }
        }
    }

    #[test]
    fn deleted_pages_go_and_other_files_stay() {
        let folder = TempFolder::new("pages");
        let mut project = Project::new("Shop");
        project.pages.push(Page::new("orders", "Orders"));
        save(&project, folder.path()).unwrap();
        fs::write(folder.path().join("pages/notes.json"), "mine").unwrap();
        project.pages.pop();
        save(&project, folder.path()).unwrap();
        assert!(!folder.path().join("pages/orders.json").exists());
        assert!(folder.path().join("pages/notes.json").exists());
        assert_eq!(load(folder.path()).unwrap(), project);
        let left: Vec<_> = fs::read_dir(folder.path().join("pages"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(left.len(), 2, "no temporary files stay behind: {left:?}");
    }

    #[test]
    fn a_failed_save_leaves_the_old_project() {
        let folder = TempFolder::new("failed");
        let project = Project::new("Shop");
        save(&project, folder.path()).unwrap();
        let mut broken = project.clone();
        broken.start_page = "nowhere".into();
        assert!(save(&broken, folder.path()).is_err());
        assert_eq!(load(folder.path()).unwrap(), project);
    }

    #[test]
    fn the_deepest_allowed_project_opens_again() {
        use crate::action::{Action, Step, MAX_ACTION_DEPTH};
        use crate::document::{Node, Record, Value, MAX_NODE_DEPTH};
        let mut value = Value::text("x");
        for _ in 0..crate::value::MAX_VALUE_DEPTH {
            // The `$` makes each level take two in JSON, the worst case.
            value = Value::Record(Record::from([("$a".to_string(), value)]));
        }
        let mut action = Action::new(Step::SignIn {
            input: BTreeMap::from([("a".into(), value.clone())]),
            stay: Value::Empty,
        });
        for _ in 1..MAX_ACTION_DEPTH {
            action = Action::new(Step::GoBack).or_else(vec![action]);
        }
        let mut project = Project::new("Deep");
        let mut node = Node::new("column");
        node.id = "last".into();
        node.events.insert("click".into(), vec![action]);
        node.props.insert("text".into(), value);
        for level in 2..MAX_NODE_DEPTH {
            let mut outer = Node::new("column");
            outer.id = format!("n{level}");
            outer.children = vec![node];
            node = outer;
        }
        project.pages[0].root.children = vec![node];
        let files = to_files(&project).unwrap();
        assert_eq!(from_files(&files).unwrap(), project);

        let folder = TempFolder::new("deep");
        save(&project, folder.path()).unwrap();
        let mut deeper = Node::new("column");
        deeper.id = "more".into();
        let last = project.pages[0].root.find_mut("last").unwrap();
        last.children = vec![deeper];
        assert!(save(&project, folder.path()).is_err());
    }

    #[test]
    fn asset_paths_cannot_leave_the_folder() {
        let outer = TempFolder::new("assets");
        let folder = outer.path().join("project");
        fs::create_dir_all(folder.join("assets/inner")).unwrap();
        fs::write(outer.path().join("secret.txt"), "secret").unwrap();
        fs::write(folder.join("assets/a.png"), "a").unwrap();
        fs::write(folder.join("project.json"), "{}").unwrap();
        for bad in [
            "",
            "../secret.txt",
            "assets/../../secret.txt",
            "assets/inner/../../../secret.txt",
            "/etc/passwd",
            "assets\\..\\..\\secret.txt",
            "C:/secret.txt",
            "project.json",
            "assets",
            "assets/",
        ] {
            assert!(
                matches!(asset_path(&folder, bad), Err(StoreError::BadPath { .. })),
                "{bad}"
            );
        }
        assert!(matches!(
            asset_path(&folder, "assets/inner"),
            Err(StoreError::BadPath { .. })
        ));
        assert!(asset_path(&folder, "assets/none.png").is_err());
        assert_eq!(read_asset(&folder, "assets/a.png").unwrap(), b"a");

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink(outer.path().join("secret.txt"), folder.join("assets/link")).unwrap();
            symlink(outer.path(), folder.join("assets/up")).unwrap();
            assert!(read_asset(&folder, "assets/link").is_err());
            assert!(read_asset(&folder, "assets/up/secret.txt").is_err());
        }
        assert_eq!(list_assets(&folder).unwrap(), ["assets/a.png"]);
    }

    #[test]
    fn imported_files_get_safe_free_names() {
        let folder = TempFolder::new("import");
        let project = folder.path().join("project");
        let file = folder.path().join("My Photo (1).PNG");
        fs::write(&file, "one").unwrap();
        assert_eq!(
            import_asset(&project, &file).unwrap(),
            "assets/my-photo--1.png"
        );
        assert_eq!(
            import_asset(&project, &file).unwrap(),
            "assets/my-photo--1.png"
        );
        fs::write(&file, "two").unwrap();
        let second = import_asset(&project, &file).unwrap();
        assert_eq!(second, "assets/my-photo--1-2.png");
        assert_eq!(read_asset(&project, &second).unwrap(), b"two");
        // On Windows this name is a device, so such a file only comes from
        // another system.
        #[cfg(not(windows))]
        {
            let odd = folder.path().join("con.png");
            fs::write(&odd, "three").unwrap();
            assert_eq!(import_asset(&project, &odd).unwrap(), "assets/file.png");
        }
    }
}
