//! What an application needs from the computer it runs on. Tests and the
//! Studio put their own in place of these.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use silka::platform::credential::{credential, CredentialError};
use silka::platform::{file_dialog, share};
use silka::FileChooser;

use crate::data::Limits;
use crate::watch::Watch;

/// Keeps passwords and keys.
pub trait SecretStore {
    fn read(&self, name: &str) -> Result<Option<String>, String>;
    fn write(&self, name: &str, secret: &str) -> Result<(), String>;
    fn forget(&self, name: &str) -> Result<(), String>;
}

/// The keychain of the system, under the id of the project.
pub struct Keychain {
    service: String,
}

impl Keychain {
    pub fn new(project_id: impl Into<String>) -> Self {
        Self {
            service: project_id.into(),
        }
    }
}

/// The reason without anything of the secret; the system's own text could have
/// the name of the account in it, which is fine.
fn keychain_error(error: CredentialError) -> String {
    format!("The keychain of this computer cannot be used: {error}.")
}

impl SecretStore for Keychain {
    fn read(&self, name: &str) -> Result<Option<String>, String> {
        match credential(&self.service, name).password() {
            Ok(secret) => Ok(Some(secret)),
            Err(CredentialError::NotFound) => Ok(None),
            Err(error) => Err(keychain_error(error)),
        }
    }

    fn write(&self, name: &str, secret: &str) -> Result<(), String> {
        credential(&self.service, name)
            .set_password(secret)
            .map_err(keychain_error)
    }

    fn forget(&self, name: &str) -> Result<(), String> {
        match credential(&self.service, name).delete() {
            Ok(()) | Err(CredentialError::NotFound) => Ok(()),
            Err(error) => Err(keychain_error(error)),
        }
    }
}

/// Keeps secrets only until the program ends.
#[derive(Default)]
pub struct MemorySecrets(RefCell<HashMap<String, String>>);

impl MemorySecrets {
    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.0.borrow().keys().cloned().collect();
        names.sort();
        names
    }
}

impl SecretStore for MemorySecrets {
    fn read(&self, name: &str) -> Result<Option<String>, String> {
        Ok(self.0.borrow().get(name).cloned())
    }

    fn write(&self, name: &str, secret: &str) -> Result<(), String> {
        self.0.borrow_mut().insert(name.into(), secret.into());
        Ok(())
    }

    fn forget(&self, name: &str) -> Result<(), String> {
        self.0.borrow_mut().remove(name);
        Ok(())
    }
}

/// The secrets of a preview. What was entered in the Studio to try the data is
/// used, so that nobody has to enter it again. What the preview itself keeps or
/// forgets stays with the preview.
struct PreviewSecrets<S> {
    own: S,
    of_studio: S,
    forgotten: RefCell<HashSet<String>>,
}

impl<S> PreviewSecrets<S> {
    fn new(own: S, of_studio: S) -> Self {
        Self {
            own,
            of_studio,
            forgotten: RefCell::default(),
        }
    }
}

impl<S: SecretStore> SecretStore for PreviewSecrets<S> {
    fn read(&self, name: &str) -> Result<Option<String>, String> {
        if let Some(own) = self.own.read(name)? {
            return Ok(Some(own));
        }
        // Not who is signed in: that belongs to the finished application.
        let entered = name.starts_with("secret ") || name.starts_with("user ");
        if !entered || self.forgotten.borrow().contains(name) {
            return Ok(None);
        }
        self.of_studio.read(name)
    }

    fn write(&self, name: &str, secret: &str) -> Result<(), String> {
        self.own.write(name, secret)
    }

    fn forget(&self, name: &str) -> Result<(), String> {
        self.forgotten.borrow_mut().insert(name.into());
        self.own.forget(name)
    }
}

/// The question for a file to open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenAsk {
    pub title: String,
    /// Endings such as `pdf`; empty for every file.
    pub extensions: Vec<String>,
}

/// The question where to save.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveAsk {
    pub file_name: String,
}

/// Called with the chosen path. Dropped without a call when the person
/// cancels.
pub type Answered = Box<dyn FnOnce(PathBuf)>;

/// Asks for files.
pub trait FileDialogs {
    fn open(&self, ask: OpenAsk, then: Answered);
    fn save(&self, ask: SaveAsk, then: Answered);
}

impl FileDialogs for FileChooser {
    fn open(&self, ask: OpenAsk, then: Answered) {
        let mut dialog = file_dialog().title(ask.title);
        if !ask.extensions.is_empty() {
            let endings: Vec<&str> = ask.extensions.iter().map(String::as_str).collect();
            dialog = dialog.filter(endings.join(", "), &endings);
        }
        self.pick_file(dialog, then);
    }

    fn save(&self, ask: SaveAsk, then: Answered) {
        self.save_file(file_dialog().file_name(ask.file_name), then);
    }
}

/// Opens an address in the browser or the mail program.
pub type OpenLink = Rc<dyn Fn(&str) -> Result<(), String>>;

/// Everything outside the application that a [`Session`](crate::Session)
/// touches.
#[derive(Clone)]
pub struct Services {
    pub secrets: Rc<dyn SecretStore>,
    /// Where tables and remembered variables are kept. `None` keeps them only
    /// until the program ends.
    pub data: Option<PathBuf>,
    pub open_link: OpenLink,
    /// `None` uses the dialogs of the system.
    pub files: Option<Rc<dyn FileDialogs>>,
    pub limits: Limits,
    /// What the computer is set to, such as `id-ID`; empty when it is unknown.
    pub language: String,
    /// Hears of everything that happens.
    pub watch: Option<Watch>,
}

impl Services {
    /// The real ones: the keychain, the data folder of the user, the browser.
    pub fn system(project_id: &str) -> Self {
        Self {
            secrets: Rc::new(Keychain::new(project_id)),
            data: data_folder(project_id),
            open_link: Rc::new(|url| {
                share::open_url(url).map_err(|_| "The link cannot be opened.".to_string())
            }),
            files: None,
            limits: Limits::default(),
            language: sys_locale::get_locale().unwrap_or_default(),
            watch: None,
        }
    }

    /// For a project that is tried out. It has data of its own, so that this
    /// never changes the data of the finished application.
    pub fn preview(project_id: &str) -> Self {
        let own = format!("{project_id}.preview");
        Self {
            secrets: Rc::new(PreviewSecrets::new(
                Keychain::new(own.as_str()),
                Keychain::new(project_id),
            )),
            ..Self::system(&own)
        }
    }

    /// Nothing is kept and no program is opened: for the canvas and for tests.
    pub fn in_memory() -> Self {
        Self {
            secrets: Rc::new(MemorySecrets::default()),
            data: None,
            open_link: Rc::new(|_| Ok(())),
            files: None,
            limits: Limits::default(),
            language: String::new(),
            watch: None,
        }
    }
}

/// A project id as one folder name that is safe everywhere.
fn folder_name(project_id: &str) -> String {
    let mut name: String = project_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '.'
            }
        })
        .take(100)
        .collect();
    while name.contains("..") {
        name = name.replace("..", ".");
    }
    let name = name.trim_matches('.');
    if name.is_empty() {
        "silka-application".into()
    } else {
        name.into()
    }
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

/// The folder of the user for the data of this application.
fn data_folder(project_id: &str) -> Option<PathBuf> {
    let base = if cfg!(target_os = "macos") {
        env_path("HOME").map(|home| home.join("Library/Application Support"))
    } else if cfg!(windows) {
        env_path("APPDATA")
    } else {
        env_path("XDG_DATA_HOME").or_else(|| env_path("HOME").map(|home| home.join(".local/share")))
    };
    base.map(|base| base.join(folder_name(project_id)))
}

/// Where pictures of a pack are unpacked.
pub(crate) fn cache_folder(project_id: &str) -> PathBuf {
    let base = if cfg!(target_os = "macos") {
        env_path("HOME").map(|home| home.join("Library/Caches"))
    } else if cfg!(windows) {
        env_path("LOCALAPPDATA")
    } else {
        env_path("XDG_CACHE_HOME").or_else(|| env_path("HOME").map(|home| home.join(".cache")))
    };
    base.unwrap_or_else(std::env::temp_dir)
        .join(folder_name(project_id))
}

/// A suggested file name without anything that could point somewhere else.
pub(crate) fn file_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String = last
        .chars()
        .map(|c| match c {
            ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            c if c.is_control() => '-',
            c => c,
        })
        .take(120)
        .collect();
    let clean = clean.trim().trim_start_matches('.').trim();
    if clean.is_empty() {
        "file".into()
    } else {
        clean.into()
    }
}

/// Whether an address may be opened outside the application.
pub(crate) fn is_link(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    ["http://", "https://", "mailto:"].iter().any(|start| {
        lower
            .strip_prefix(start)
            .is_some_and(|rest| !rest.is_empty())
    }) && !url.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// The name of a path without its folder.
pub(crate) fn name_of(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preview_uses_what_was_entered_in_the_studio() {
        let (own, studio) = (MemorySecrets::default(), MemorySecrets::default());
        studio.write("secret db password", "one").unwrap();
        studio.write("signed in", "token").unwrap();
        let both = PreviewSecrets::new(own, studio);
        let read = |name: &str| both.read(name).unwrap();
        assert_eq!(read("secret db password").as_deref(), Some("one"));
        assert_eq!(read("signed in"), None);
        both.forget("secret db password").unwrap();
        assert_eq!(read("secret db password"), None, "it was refused");
        both.write("secret db password", "two").unwrap();
        assert_eq!(read("secret db password").as_deref(), Some("two"));
        assert_eq!(both.of_studio.names().len(), 2, "the Studio keeps its own");
    }

    #[test]
    fn names_from_a_project_stay_inside_their_folder() {
        assert_eq!(folder_name("com.example.app"), "com.example.app");
        assert_eq!(folder_name("../../etc"), "etc");
        assert_eq!(folder_name(".."), "silka-application");
        assert_eq!(folder_name("a/../b"), "a.b");
        assert_eq!(file_name("../../.ssh/config"), "config");
        assert_eq!(file_name("C:\\Windows\\report?.csv"), "report-.csv");
        assert_eq!(file_name("  "), "file");
        assert_eq!(file_name(".bashrc"), "bashrc");
    }

    #[test]
    fn only_web_and_mail_addresses_are_links() {
        for good in ["https://example.com", "HTTP://a.b/c?d", "mailto:a@b.c"] {
            assert!(is_link(good), "{good}");
        }
        for bad in [
            "",
            "https://",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "tel:123",
            " https://a.b",
            "https://a.b\n--flag",
            "-a Calculator",
        ] {
            assert!(!is_link(bad), "{bad}");
        }
    }
}
