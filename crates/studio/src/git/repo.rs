//! The versions of one project: reading them, saving one, and sharing them.
//!
//! A version is made straight from the files of the project, without the
//! staging area of Git: what a developer prepared there with another program
//! stays as it is, and so does everything in the folder that is not part of the
//! project.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use studio_model::document::Project;
use studio_model::paths::path_defect;
use studio_model::store;

use super::run::{Done, Git, GitError};
use crate::settings::Person;

const MOST: &str = "200";

/// A file in a version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blob {
    pub mode: String,
    pub id: String,
}

/// All files of a version by their path.
pub type Tree = BTreeMap<String, Blob>;

#[derive(Debug, Clone, PartialEq)]
pub struct Version {
    pub id: String,
    pub parents: Vec<String>,
    pub who: String,
    /// "3 days ago"
    pub when: String,
    /// "28 Dec 2026, 14:05"
    pub date: String,
    pub what: String,
}

/// Where the versions are shared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remote {
    pub name: String,
    pub address: String,
    /// The branch there.
    pub branch: String,
}

/// What is known about the versions of a project.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Overview {
    pub versions: Vec<Version>,
    /// The outer folder, when the project is only a part of what Git keeps.
    pub inside: Option<PathBuf>,
    /// Why no version can be saved now.
    pub blocked: Option<String>,
    /// The saved files differ from the last version.
    pub changed: bool,
    pub remote: Option<Remote>,
    /// Versions the others do not have yet, and the other way round, as far as
    /// is known without asking the other computer.
    pub to_send: usize,
    pub to_get: usize,
    /// The name and address Git knows for this person.
    pub person: Person,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum History {
    #[default]
    Loading,
    /// Git is not on this computer.
    NoGit,
    /// No versions are kept yet. The name Git knows for this person.
    None(Person),
    Kept(Overview),
    Failed(String),
}

/// A project as it was in one version.
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub project: Project,
    pub tree: Tree,
}

/// Whether the Studio looks after this file.
pub fn is_project_file(path: &str) -> bool {
    is_document(path) || is_picture(path)
}

pub fn is_document(path: &str) -> bool {
    store::is_document_file(path)
}

pub fn is_picture(path: &str) -> bool {
    path.starts_with("assets/") && is_plain(path)
}

/// A path that cannot leave the folder or change how Git behaves, on any
/// system.
pub fn is_plain(path: &str) -> bool {
    path_defect(path).is_none() && !path.split('/').any(|part| part.starts_with('.'))
}

/// The files of the project as they are on disk.
fn files_on_disk(folder: &Path) -> Done<Vec<String>> {
    let mut found = store::document_files(folder);
    found.extend(store::list_assets(folder).map_err(|error| GitError::say(error.to_string()))?);
    Ok(found)
}

/// What the files on disk are to Git. With `keep` they are stored as well.
fn hash_files(git: &Git, files: &[String], keep: bool) -> Done<Tree> {
    if files.is_empty() {
        return Ok(Tree::new());
    }
    let mut arguments = vec!["hash-object", "--no-filters", "--stdin-paths"];
    if keep {
        arguments.push("-w");
    }
    // Git counts these from the outer folder, also when it is run further in.
    let prefix = place(git)?.map(|place| place.prefix).unwrap_or_default();
    let list = files
        .iter()
        .map(|f| format!("{prefix}{f}\n"))
        .collect::<String>();
    let ids = git.give(&arguments, list.into_bytes())?;
    let ids = String::from_utf8_lossy(&ids).into_owned();
    let tree: Tree = files
        .iter()
        .cloned()
        .zip(ids.lines().map(|id| Blob {
            mode: "100644".into(),
            id: id.into(),
        }))
        .collect();
    if tree.len() == files.len() {
        Ok(tree)
    } else {
        Err(GitError::say(
            "A file changed while it was being read. Try again.",
        ))
    }
}

/// The project files on disk, as Git would keep them.
pub fn disk_tree(git: &Git, keep: bool) -> Done<Tree> {
    hash_files(git, &files_on_disk(git.folder())?, keep)
}

/// Whether what is on disk and what is in a version is the same project.
pub fn same_project(a: &Tree, b: &Tree) -> bool {
    let own = |tree: &Tree| -> BTreeMap<String, String> {
        tree.iter()
            .filter(|(path, _)| is_project_file(path))
            .map(|(path, blob)| (path.clone(), blob.id.clone()))
            .collect()
    };
    own(a) == own(b)
}

/// How the folder relates to what Git keeps.
struct Place {
    /// Inside the outer folder, with a slash at the end, or empty.
    prefix: String,
    top: PathBuf,
    git_folder: PathBuf,
}

fn place(git: &Git) -> Done<Option<Place>> {
    let answer = git.ask(&[
        "rev-parse",
        "--show-prefix",
        "--show-toplevel",
        "--absolute-git-dir",
    ])?;
    if !answer.ok {
        if answer.errors.contains("dubious ownership") {
            return Err(GitError::Failed(
                "This folder belongs to another user of this computer, so Git does not open its \
                 versions. Copy the project into a folder of your own with “Save a copy as…”."
                    .into(),
                answer.errors,
            ));
        }
        return Ok(None);
    }
    let text = answer.text();
    let mut lines = text.lines();
    let (Some(prefix), Some(top), Some(git_folder)) = (lines.next(), lines.next(), lines.next())
    else {
        return Ok(None);
    };
    Ok(Some(Place {
        prefix: prefix.into(),
        top: PathBuf::from(top),
        git_folder: PathBuf::from(git_folder),
    }))
}

/// Something another program started here and did not finish.
fn unfinished(git_folder: &Path) -> bool {
    [
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "rebase-merge",
        "rebase-apply",
        "BISECT_LOG",
    ]
    .iter()
    .any(|name| git_folder.join(name).exists())
}

pub fn head(git: &Git) -> Done<Option<String>> {
    let answer = git.ask(&["rev-parse", "--verify", "--quiet", "HEAD^{commit}"])?;
    Ok(answer.ok.then(|| answer.text()))
}

fn branch(git: &Git) -> Done<Option<String>> {
    let answer = git.ask(&["symbolic-ref", "--quiet", "--short", "HEAD"])?;
    Ok(answer.ok.then(|| answer.text()))
}

fn setting(git: &Git, key: &str) -> Done<Option<String>> {
    let answer = git.ask(&["config", "--get", key])?;
    Ok(Some(answer.text()).filter(|text| answer.ok && !text.is_empty()))
}

fn known_person(git: &Git) -> Done<Person> {
    Ok(Person {
        name: setting(git, "user.name")?.unwrap_or_default(),
        email: setting(git, "user.email")?.unwrap_or_default(),
    })
}

pub fn remote(git: &Git) -> Done<Option<Remote>> {
    let Some(branch) = branch(git)? else {
        return Ok(None);
    };
    let names = git.get(&["remote"])?;
    let names: Vec<_> = names.lines().collect();
    let wanted = setting(git, &format!("branch.{branch}.remote"))?;
    let name = names
        .iter()
        .find(|name| Some(**name) == wanted.as_deref())
        .or_else(|| names.iter().find(|name| **name == "origin"))
        .or(names.first());
    let Some(name) = name else {
        return Ok(None);
    };
    let there = setting(git, &format!("branch.{branch}.merge"))?
        .and_then(|name| name.strip_prefix("refs/heads/").map(str::to_string));
    Ok(Some(Remote {
        name: (*name).to_string(),
        address: git.get(&["remote", "get-url", "--", name])?,
        branch: there.unwrap_or(branch),
    }))
}

impl Remote {
    /// Where Git remembers what the others have.
    fn mark(&self) -> String {
        format!("refs/remotes/{}/{}", self.name, self.branch)
    }
}

/// Reads everything about the versions of the project.
pub fn read(git: &Git) -> Done<History> {
    let person = known_person(git)?;
    let Some(place) = place(git)? else {
        return Ok(History::None(person));
    };
    let inside = !place.prefix.is_empty();
    let head = head(git)?;
    let branch = branch(git)?;
    let blocked = if inside {
        Some(format!(
            "The folder of this project is a part of the larger folder “{}”, which is kept with \
             Git as a whole. Versions of it are saved with the program that is used for that \
             folder.",
            crate::files::short_path(&place.top)
        ))
    } else if unfinished(&place.git_folder) {
        Some(
            "Another Git program started something in this folder that is not finished. Finish \
             or stop it there first."
                .into(),
        )
    } else if branch.is_none() {
        Some(
            "Another Git program put an old version in this folder. Go back to the newest one \
             there first."
                .into(),
        )
    } else {
        None
    };
    let mut overview = Overview {
        inside: inside.then_some(place.top),
        blocked,
        person,
        ..Overview::default()
    };
    if let Some(head) = &head {
        overview.versions = versions(git, inside)?;
        let last = tree(git, head)?;
        overview.changed = !same_project(&disk_tree(git, false)?, &last);
    } else {
        overview.changed = true;
    }
    if !inside {
        overview.remote = remote(git)?;
        if let (Some(remote), Some(_)) = (&overview.remote, &head) {
            (overview.to_send, overview.to_get) = distance(git, remote)?;
        }
    }
    Ok(History::Kept(overview))
}

fn versions(git: &Git, inside: bool) -> Done<Vec<Version>> {
    let mut arguments = vec![
        "log",
        "-n",
        MOST,
        "-z",
        "--no-ext-diff",
        "--no-color",
        "--date=format-local:%e %b %Y, %H:%M",
        "--format=%H%x1f%P%x1f%an%x1f%ar%x1f%ad%x1f%s",
        "HEAD",
    ];
    if inside {
        arguments.extend(["--", "."]);
    }
    Ok(parse_log(&git.get(&arguments)?))
}

fn parse_log(log: &str) -> Vec<Version> {
    log.split('\0')
        .filter_map(|line| {
            let mut parts = line.trim_start_matches('\n').splitn(6, '\u{1f}');
            Some(Version {
                id: parts.next().filter(|id| !id.is_empty())?.into(),
                parents: parts.next()?.split_whitespace().map(Into::into).collect(),
                who: parts.next()?.into(),
                when: match parts.next()? {
                    now if now.contains(" second") => "just now".into(),
                    when => when.into(),
                },
                date: parts.next()?.trim().into(),
                what: parts.next()?.into(),
            })
        })
        .collect()
}

/// How many versions only this computer has, and only the others have.
fn distance(git: &Git, remote: &Remote) -> Done<(usize, usize)> {
    let mark = remote.mark();
    if !git.ask(&["rev-parse", "--verify", "--quiet", &mark])?.ok {
        let all = git.get(&["rev-list", "--count", "HEAD"])?;
        return Ok((all.parse().unwrap_or(0), 0));
    }
    let both = git.get(&[
        "rev-list",
        "--left-right",
        "--count",
        &format!("HEAD...{mark}"),
    ])?;
    let mut counts = both.split_whitespace().map(|n| n.parse().unwrap_or(0));
    Ok((counts.next().unwrap_or(0), counts.next().unwrap_or(0)))
}

// ---------------------------------------------------------------------------
// Reading one version
// ---------------------------------------------------------------------------

/// The files of a version, counted from the folder of the project.
pub fn tree(git: &Git, version: &str) -> Done<Tree> {
    let prefix = place(git)?.map(|place| place.prefix).unwrap_or_default();
    let what = format!("{version}:{}", prefix.trim_end_matches('/'));
    let answer = git.ask(&["ls-tree", "-r", "-z", "--full-tree", &what])?;
    if !answer.ok {
        // The outer folder is older than the project in it.
        return Ok(Tree::new());
    }
    let list = String::from_utf8_lossy(&answer.out).into_owned();
    Ok(list
        .split('\0')
        .filter_map(|line| {
            let (about, path) = line.split_once('\t')?;
            let mut about = about.split(' ');
            let mode = about.next()?.to_string();
            let id = about.nth(1)?.to_string();
            Some((path.to_string(), Blob { mode, id }))
        })
        .collect())
}

/// The content of these files, in the same order.
pub fn contents(git: &Git, ids: &[&str]) -> Done<Vec<Vec<u8>>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let list = ids.iter().map(|id| format!("{id}\n")).collect::<String>();
    let out = git.give(&["cat-file", "--batch"], list.into_bytes())?;
    let broken = || GitError::say("The versions of this project are damaged.");
    let (mut found, mut at) = (Vec::new(), 0);
    for _ in ids {
        let rest = out.get(at..).ok_or_else(broken)?;
        let end = rest.iter().position(|b| *b == b'\n').ok_or_else(broken)?;
        let line = String::from_utf8_lossy(&rest[..end]).into_owned();
        // "<id> blob <size>", or "<id> missing"
        let size: usize = line
            .rsplit(' ')
            .next()
            .and_then(|size| size.parse().ok())
            .ok_or_else(broken)?;
        at += end + 1;
        let after = at.checked_add(size).ok_or_else(broken)?;
        found.push(out.get(at..after).ok_or_else(broken)?.to_vec());
        at = after + 1;
    }
    Ok(found)
}

pub fn snapshot(git: &Git, version: &str) -> Done<Snapshot> {
    let tree = tree(git, version)?;
    let paths: Vec<_> = tree.keys().filter(|path| is_document(path)).collect();
    if paths.is_empty() {
        return Err(GitError::say(
            "The project was not there yet in this version.",
        ));
    }
    let ids: Vec<_> = paths.iter().map(|path| tree[*path].id.as_str()).collect();
    let files = paths
        .iter()
        .map(|path| (*path).clone())
        .zip(contents(git, &ids)?)
        .collect();
    let project = store::from_files(&files).map_err(|error| {
        GitError::Failed(
            "The project in this version cannot be read.".into(),
            error.to_string(),
        )
    })?;
    Ok(Snapshot { project, tree })
}

// ---------------------------------------------------------------------------
// Saving a version
// ---------------------------------------------------------------------------

/// Begins to keep versions in this folder. Nothing in it changes.
pub fn start(git: &Git) -> Done<()> {
    if place(git)?.is_some() {
        return Err(GitError::say("Versions of this folder are kept already."));
    }
    // No template: it could bring hooks along.
    git.get(&["init", "--quiet", "--template=", "--initial-branch=main"])?;
    let info = git.folder().join(".git").join("info");
    drop(fs::create_dir_all(&info));
    // For other Git programs: a file that only exists while saving.
    drop(fs::write(info.join("exclude"), ".saving.json\n"));
    Ok(())
}

/// The project has a repository of its own that is ready for a new version.
/// Gives its Git folder.
fn ready(git: &Git) -> Done<PathBuf> {
    let place =
        place(git)?.ok_or_else(|| GitError::say("No versions are kept in this folder yet."))?;
    if !place.prefix.is_empty() {
        return Err(GitError::say(
            "This project is a part of a larger folder that is kept with Git as a whole.",
        ));
    }
    if unfinished(&place.git_folder) {
        return Err(GitError::say(
            "Another Git program started something in this folder that is not finished. Finish \
             or stop it there first.",
        ));
    }
    if branch(git)?.is_none() {
        return Err(GitError::say(
            "Another Git program put an old version in this folder. Go back to the newest one \
             there first.",
        ));
    }
    Ok(place.git_folder)
}

fn tidy(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() && !"<>".contains(*c))
        .collect::<String>()
        .trim()
        .to_string()
}

/// Lines for `update-index` that turn one tree into the other.
fn difference(old: &Tree, new: &Tree) -> Vec<u8> {
    let none = "0".repeat(new.values().next().map_or(40, |blob| blob.id.len()));
    let gone = old
        .keys()
        .filter(|path| !new.contains_key(*path))
        .map(|path| format!("0 {none}\t{path}\0"));
    let added = new
        .iter()
        .filter(|(path, blob)| old.get(*path) != Some(blob))
        .map(|(path, blob)| format!("{} {}\t{path}\0", blob.mode, blob.id));
    gone.chain(added).collect::<String>().into_bytes()
}

/// Makes a version of exactly these files and makes it the newest one.
fn commit(git: &Git, tree: &Tree, parents: &[String], note: &str, who: &Person) -> Done<String> {
    let git_folder = ready(git)?;
    let name = tidy(&who.name);
    if name.is_empty() {
        return Err(GitError::say(
            "Fill in your name in the history, under “Sharing”, so that others see who it is from.",
        ));
    }
    let email = Some(tidy(&who.email))
        .filter(|email| !email.is_empty())
        .unwrap_or_else(|| "studio@localhost".into());
    let old = head(git)?;
    if old.as_ref() != parents.first() {
        return Err(GitError::say(
            "Another program saved a version just now. Look at it first, then try again.",
        ));
    }
    let index = git_folder.join(format!("silka-studio-{}.index", std::process::id()));
    drop(fs::remove_file(&index));
    let own = git.with("GIT_INDEX_FILE", index.as_os_str());
    let written = own
        .give(
            &["update-index", "-z", "--index-info"],
            difference(&Tree::new(), tree),
        )
        .and_then(|_| own.get(&["write-tree"]));
    drop(fs::remove_file(&index));
    let id = written?;
    let mut arguments = vec!["commit-tree", id.as_str(), "--no-gpg-sign"];
    for parent in parents {
        arguments.extend(["-p", parent.as_str()]);
    }
    let signed = git
        .with("GIT_AUTHOR_NAME", &name)
        .with("GIT_AUTHOR_EMAIL", &email)
        .with("GIT_COMMITTER_NAME", &name)
        .with("GIT_COMMITTER_EMAIL", &email);
    let made = signed.give(&arguments, format!("{}\n", note.trim()).into_bytes())?;
    let made = String::from_utf8_lossy(&made).trim().to_string();
    advance(&signed, old.as_deref(), &made)?;
    Ok(made)
}

/// Makes `new` the newest version, if `old` still is, and tells the staging
/// area, so that other Git programs do not see changes that are not there.
fn advance(git: &Git, old: Option<&str>, new: &str) -> Done<()> {
    let before = match old {
        Some(old) => tree(git, old)?,
        None => Tree::new(),
    };
    git.get(&[
        "update-ref",
        "-m",
        "Silka Studio",
        "HEAD",
        new,
        old.unwrap_or(""),
    ])?;
    let change = difference(&before, &tree(git, new)?);
    for _ in 0..5 {
        let done = git.give(&["update-index", "-z", "--index-info"], change.clone());
        if done.is_ok() {
            break;
        }
        // Another program looks at the folder; it is quick.
        std::thread::sleep(std::time::Duration::from_millis(60));
    }
    Ok(())
}

/// Saves what is on disk as a version. `None` when nothing changed since the
/// last one.
pub fn save(git: &Git, note: &str, who: &Person) -> Done<Option<String>> {
    ready(git)?;
    let last = head(git)?;
    let before = match &last {
        Some(last) => tree(git, last)?,
        None => Tree::new(),
    };
    let disk = disk_tree(git, true)?;
    if last.is_some() && same_project(&before, &disk) {
        return Ok(None);
    }
    let mut all: Tree = before
        .into_iter()
        .filter(|(path, _)| !is_project_file(path))
        .collect();
    all.extend(disk);
    let note = match note.trim() {
        "" => "A new version",
        note => note,
    };
    commit(git, &all, last.as_slice(), note, who).map(Some)
}

// ---------------------------------------------------------------------------
// Sharing
// ---------------------------------------------------------------------------

/// Whether this can be the address of a shared project, or what to change.
pub fn check_address(address: &str) -> Result<String, String> {
    let address = address.trim();
    if address.is_empty() {
        return Err("Paste the address here.".into());
    }
    if address.starts_with('-') || address.contains(char::is_whitespace) && !is_folder(address) {
        return Err("This is not an address.".into());
    }
    if is_folder(address) {
        return Ok(address.into());
    }
    if let Some((scheme, rest)) = address.split_once("://") {
        let user = rest
            .split('/')
            .next()
            .and_then(|host| host.rsplit_once('@'))
            .map(|(user, _)| user);
        return match (scheme, user) {
            ("https" | "ssh", Some(user)) if user.contains(':') => Err(
                "Take the password out of the address. Git asks for it, or has it already.".into(),
            ),
            ("https" | "ssh" | "file", _) if !rest.is_empty() => Ok(address.into()),
            ("http", _) => Err(
                "This address starts with http:// and everybody on the way could read along. \
                 Use the one with https://."
                    .into(),
            ),
            _ => Err("Use an address that starts with https:// or ssh://.".into()),
        };
    }
    // git@example.com:team/project.git
    let short = address.split_once(':').is_some_and(|(host, path)| {
        host.contains('@') && !host.contains('/') && !path.is_empty() && !path.starts_with(':')
    });
    if short {
        Ok(address.into())
    } else {
        Err("Use an address that starts with https:// or ssh://.".into())
    }
}

fn is_folder(address: &str) -> bool {
    Path::new(address).is_absolute()
}

/// The user's own words for what the other computer answered.
fn refusal(errors: &str) -> GitError {
    let small = errors.to_lowercase();
    let any = |words: &[&str]| words.iter().any(|word| small.contains(word));
    if any(&[
        "fetch first",
        "non-fast-forward",
        "[rejected]",
        "stale info",
    ]) {
        // Nothing went wrong, so what Git says about it would only worry.
        return GitError::say(
            "Others sent new versions in the meantime. Choose “Get” first, then send again.",
        );
    }
    let text = if any(&[
        "could not read username",
        "authentication failed",
        "permission denied",
        "terminal prompts disabled",
        "host key verification",
        // Not the number alone: an address or a folder can have it too.
        "error: 403",
        "error: 401",
    ]) {
        "The other computer did not let you in. Sign in there once with the program of your \
         provider, such as GitHub Desktop, or ask whether you may use this project."
    } else if any(&[
        "not found",
        "does not appear to be a git repository",
        "does not exist",
    ]) {
        "There is no shared project at this address. Check the address, and whether you may see \
         the project."
    } else if any(&[
        "could not resolve",
        "unable to access",
        "connection",
        "network",
        "timed out",
    ]) {
        "The other computer does not answer. Check the internet connection and try again."
    } else {
        "The other computer refused this."
    };
    GitError::Failed(text.into(), errors.trim().into())
}

/// Before anything goes over the network.
fn careful(git: &Git) -> Done<()> {
    let risky = git.risky_settings()?;
    if risky.is_empty() {
        return Ok(());
    }
    Err(GitError::Failed(
        "The Git settings that came with this folder start other programs or change addresses. \
         The Studio does not send or get anything with them. If you trust them, use another Git \
         program for this."
            .into(),
        risky.join(", "),
    ))
}

/// The other side of sending to a folder also runs here, with the hooks and
/// settings of that folder. It may have come together with the project.
const RECEIVE_WITHOUT_HOOKS: &str = "--receive-pack=git -c core.hooksPath=/dev/null \
     -c core.fsmonitor=false -c receive.denyCurrentBranch=refuse -c receive.autogc=false \
     receive-pack";

/// Whether Git takes the address for a folder, as it decides that itself.
fn is_on_this_computer(address: &str) -> bool {
    match address.split_once("://") {
        Some((scheme, _)) => scheme == "file",
        None => {
            is_folder(address)
                || address
                    .split_once(':')
                    .is_none_or(|(host, _)| host.contains('/'))
        }
    }
}

fn careful_there(git: &Git, address: &str) -> Done<()> {
    let refused = |why: &str| {
        GitError::Failed(
            "The Studio does not send to this folder, because it cannot be sure that no other \
             program is started there. Share the project at another address."
                .into(),
            why.into(),
        )
    };
    let path = address.strip_prefix("file://").unwrap_or(address);
    if path.contains('%') && path != address {
        return Err(refused("a percent sign in the address"));
    }
    let there = git.at(&git.folder().join(path))?;
    // Git also looks in folders with similar names; only this one was checked.
    let own = there.get(&["rev-parse", "--git-dir"])?;
    if own != "." && own != ".git" {
        return Err(refused("not a repository of its own"));
    }
    let risky = there.risky_settings()?;
    if there.has_hooks() || !risky.is_empty() {
        return Err(refused(&risky.join(", ")));
    }
    Ok(())
}

/// Remembers where the versions are shared, after looking whether something is
/// there.
pub fn connect(git: &Git, address: &str) -> Done<()> {
    ready(git)?;
    careful(git)?;
    let address = check_address(address).map_err(GitError::say)?;
    let answer = git.far(&[
        "ls-remote",
        "--symref",
        "--",
        &address,
        "HEAD",
        "refs/heads/*",
    ])?;
    if !answer.ok {
        return Err(refusal(&answer.errors));
    }
    let own = branch(git)?.unwrap_or_else(|| "main".into());
    let text = answer.text();
    let heads: Vec<_> = text
        .lines()
        .filter_map(|line| line.split_once("\trefs/heads/").map(|(_, name)| name))
        .collect();
    let main = text.lines().find_map(|line| {
        line.strip_prefix("ref: refs/heads/")?
            .strip_suffix("\tHEAD")
    });
    let there = if heads.is_empty() || heads.contains(&own.as_str()) {
        own.clone()
    } else {
        main.unwrap_or(heads[0]).to_string()
    };
    let name = match remote(git)? {
        Some(old) => {
            git.get(&["remote", "set-url", "--", &old.name, &address])?;
            old.name
        }
        None => {
            git.get(&["remote", "add", "--", "origin", &address])?;
            "origin".into()
        }
    };
    git.get(&["config", &format!("branch.{own}.remote"), &name])?;
    git.get(&[
        "config",
        &format!("branch.{own}.merge"),
        &format!("refs/heads/{there}"),
    ])?;
    Ok(())
}

/// Asks what the others have. Changes nothing in the project.
pub fn fetch(git: &Git) -> Done<Option<Remote>> {
    careful(git)?;
    let Some(remote) = remote(git)? else {
        return Ok(None);
    };
    let what = format!("+refs/heads/{}:{}", remote.branch, remote.mark());
    let answer = git.far(&[
        "fetch",
        "--no-tags",
        "--no-recurse-submodules",
        "--quiet",
        "--",
        &remote.name,
        &what,
    ])?;
    // Nobody sent anything yet.
    if !answer.ok && !answer.errors.contains("couldn't find remote ref") {
        return Err(refusal(&answer.errors));
    }
    Ok(Some(remote))
}

/// Gives the others the versions of this computer.
pub fn send(git: &Git) -> Done<()> {
    ready(git)?;
    careful(git)?;
    let remote = remote(git)?.ok_or_else(|| GitError::say("This project is not shared yet."))?;
    let what = format!("HEAD:refs/heads/{}", remote.branch);
    let mut arguments = vec!["push", "--no-verify", "--recurse-submodules=no", "--quiet"];
    if is_on_this_computer(&remote.address) {
        careful_there(git, &remote.address)?;
        arguments.push(RECEIVE_WITHOUT_HOOKS);
    }
    arguments.extend(["--", &remote.name, &what]);
    let answer = git.far(&arguments)?;
    if !answer.ok {
        return Err(refusal(&answer.errors));
    }
    // An unusual setup does not remember by itself what was sent.
    drop(git.ask(&["update-ref", &remote.mark(), "HEAD"]));
    Ok(())
}

/// The newest version here, the newest of the others and the last one both
/// have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Meeting {
    pub mine: String,
    pub theirs: String,
    pub base: Option<String>,
}

/// `None` when the others have nothing new.
pub fn meeting(git: &Git, remote: &Remote) -> Done<Option<Meeting>> {
    let theirs = git.ask(&["rev-parse", "--verify", "--quiet", &remote.mark()])?;
    let (Some(mine), true) = (head(git)?, theirs.ok) else {
        return Ok(None);
    };
    let theirs = theirs.text();
    let base = git.ask(&["merge-base", &mine, &theirs])?;
    let base = base.ok.then(|| base.text());
    Ok((base.as_deref() != Some(theirs.as_str())).then_some(Meeting { mine, theirs, base }))
}

/// Puts the outcome of a meeting on disk and makes it the newest version. The
/// project on disk has to be exactly the newest version of this computer: then
/// nothing can be lost.
pub fn settle(
    git: &Git,
    meeting: &Meeting,
    project: &Project,
    files: &Tree,
    who: &Person,
) -> Done<()> {
    ready(git)?;
    let folder = git.folder().to_path_buf();
    let mine = tree(git, &meeting.mine)?;
    if head(git)?.as_ref() != Some(&meeting.mine) || !same_project(&mine, &disk_tree(git, false)?) {
        return Err(GitError::say(
            "The project changed in the meantime. Save a version of it and try again.",
        ));
    }
    // Everything that is not a page: pictures, and files of a developer.
    let old: Vec<_> = mine
        .iter()
        .filter(|(path, blob)| !is_document(path) && files.get(*path) != Some(blob))
        .map(|(path, _)| path.clone())
        .collect();
    let touched = |path: &str| old.iter().any(|p| p == path);
    let new: Vec<_> = files
        .iter()
        .filter(|(path, blob)| {
            !is_document(path) && mine.get(*path) != Some(blob) && blob.mode.starts_with("100")
        })
        .collect();
    let ids: Vec<_> = new.iter().map(|(_, blob)| blob.id.as_str()).collect();
    let bytes = contents(git, &ids)?;
    // A file somebody else is changing in this folder is left alone.
    let on_disk: Vec<String> = old
        .iter()
        .filter(|path| is_plain(path) && is_file_inside(&folder, path))
        .cloned()
        .collect();
    let on_disk = hash_files(git, &on_disk, false)?;
    let untouched =
        |path: &str| on_disk.get(path).map(|blob| &blob.id) == mine.get(path).map(|blob| &blob.id);
    let failed = |error: &dyn std::fmt::Display| {
        GitError::Failed(
            "Not everything could be written. Nothing is lost: your last version is in the \
             history."
                .into(),
            error.to_string(),
        )
    };
    for ((path, _), bytes) in new.iter().zip(&bytes) {
        let there = folder.join(path);
        let free = fs::symlink_metadata(&there).is_err();
        let ours = touched(path) && untouched(path);
        if !is_plain(path) || has_link(&folder, path) || !(free || ours) {
            continue;
        }
        if let Some(parent) = there.parent() {
            fs::create_dir_all(parent).map_err(|error| failed(&error))?;
        }
        store::write_atomic(&there, bytes).map_err(|error| failed(&error))?;
    }
    store::save(project, &folder).map_err(|error| failed(&error))?;
    for path in old.iter().filter(|path| !files.contains_key(*path)) {
        if is_plain(path) && untouched(path) {
            drop(fs::remove_file(folder.join(path)));
        }
    }
    if meeting.base.as_ref() == Some(&meeting.mine) {
        // Only the others have something new: their version is the newest.
        return advance(git, Some(&meeting.mine), &meeting.theirs);
    }
    let mut all: Tree = files
        .iter()
        .filter(|(path, _)| !is_document(path))
        .map(|(path, blob)| (path.clone(), blob.clone()))
        .collect();
    let documents: Vec<_> = store::to_files(project)
        .map_err(|error| failed(&error))?
        .into_keys()
        .collect();
    all.extend(hash_files(git, &documents, true)?);
    commit(
        git,
        &all,
        &[meeting.mine.clone(), meeting.theirs.clone()],
        "Put together with the versions of others",
        who,
    )?;
    Ok(())
}

fn is_file_inside(folder: &Path, path: &str) -> bool {
    !has_link(folder, path) && folder.join(path).is_file()
}

/// Whether the path leads out of the folder through a link.
fn has_link(folder: &Path, path: &str) -> bool {
    let mut at = folder.to_path_buf();
    path.split('/').any(|part| {
        at.push(part);
        fs::symlink_metadata(&at).is_ok_and(|info| info.is_symlink())
    })
}

/// Takes over what the others have, in a copy that never has anything of its
/// own.
pub fn catch_up(git: &Git) -> Done<()> {
    let Some(remote) = fetch(git)? else {
        return Ok(());
    };
    let theirs = git.ask(&["rev-parse", "--verify", "--quiet", &remote.mark()])?;
    let (theirs, mine) = (theirs.ok.then(|| theirs.text()), head(git)?);
    if theirs.is_some() && theirs != mine {
        let new = theirs.unwrap_or_default();
        git.get(&["update-ref", "HEAD", &new, mine.as_deref().unwrap_or("")])?;
    }
    Ok(())
}

/// Adds or replaces files in such a copy and sends them. When that fails the
/// copy is what it was before.
pub fn put_files(git: &Git, files: &[(String, Vec<u8>)], note: &str, who: &Person) -> Done<()> {
    let known;
    let who = if who.name.trim().is_empty() {
        known = known_person(git)?;
        &known
    } else {
        who
    };
    catch_up(git)?;
    let old = head(git)?;
    let mut all = match &old {
        Some(old) => tree(git, old)?,
        None => Tree::new(),
    };
    for (path, bytes) in files {
        let id = git.give(&["hash-object", "-w", "--stdin"], bytes.clone())?;
        all.insert(
            path.clone(),
            Blob {
                mode: "100644".into(),
                id: String::from_utf8_lossy(&id).trim().into(),
            },
        );
    }
    let new = commit(git, &all, old.as_slice(), note, who)?;
    send(git).inspect_err(|_| {
        let back = match &old {
            Some(old) => git.ask(&["update-ref", "HEAD", old, &new]),
            None => git.ask(&["update-ref", "-d", "HEAD", &new]),
        };
        drop(back);
    })
}

/// Fetches a shared folder for the first time.
pub fn copy_shared(git: &Git, address: &str, into: &str) -> Done<()> {
    let address = check_address(address).map_err(GitError::say)?;
    let answer = git.far(&[
        "clone",
        "--quiet",
        "--no-checkout",
        "--no-tags",
        "--template=",
        "--no-recurse-submodules",
        "--",
        &address,
        into,
    ])?;
    if answer.ok {
        Ok(())
    } else {
        Err(refusal(&answer.errors))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_in_an_address_is_not_a_refusal() {
        let words = |errors: &str| refusal(errors).to_string();
        let gone = "fatal: '/work/2401403/shop' does not appear to be a git repository";
        assert!(words(gone).contains("no shared project"));
        let refused = "fatal: unable to access: The requested URL returned error: 403";
        assert!(words(refused).contains("did not let you in"));
    }

    #[test]
    fn the_lines_of_git_become_versions() {
        let log =
            "a1\u{1f}b1 c1\u{1f}Ann\u{1f}2 days ago\u{1f} 3 Dec 2026, 14:05\u{1f}Add a page\0\
                   broken\0";
        let found = parse_log(log);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].what, "Add a page");
        assert_eq!(found[0].parents, ["b1", "c1"]);
        assert_eq!(found[0].date, "3 Dec 2026, 14:05");
        assert!(parse_log("").is_empty());
    }

    #[test]
    fn an_address_cannot_start_a_program_or_hold_a_password() {
        for good in [
            "https://example.com/team/app.git",
            "ssh://git@example.com/app.git",
            "git@example.com:team/app.git",
            " https://example.com/app ",
        ] {
            assert!(check_address(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "ext::sh -c touch% /tmp/x",
            "ext::sh",
            "--upload-pack=touch",
            "-oProxyCommand=x",
            "https://ann:pass@example.com/app",
            "http://example.com/app",
            "app",
            "https://",
        ] {
            assert!(check_address(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn only_plain_paths_are_written() {
        assert!(is_project_file("project.json") && is_project_file("assets/a/b.png"));
        assert!(is_project_file("pages/home.json"));
        for other in [
            "README.md",
            "pages/a/b.json",
            "pages/.x.json",
            "assets/../x",
            "assets/.git/config",
        ] {
            assert!(!is_project_file(other), "{other}");
        }
        for bad in [".git/config", "../x", "/x", "a/.hidden", "a\\b"] {
            assert!(!is_plain(bad), "{bad}");
        }
    }
}
