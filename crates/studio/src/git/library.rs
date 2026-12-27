//! Components that several projects share.
//!
//! A library is a folder: one the user chose, for example on a drive the team
//! shares, or a copy of one at a Git address. Every component is a file
//! `components/<id>.json`, and its pictures are in `pictures/<id>/`.
//!
//! A component that is put on a page carries a mark, in the fields of the
//! document that are kept but not understood. With it the uses are found again
//! and can be renewed when the library has something newer.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use silka::core::signals::{Runtime, Signal};
use silka::prelude::*;
use silka::widgets::menu::{item, separator};
use silka::widgets::ToastTone;
use studio_model::document::{Node, NodeId, Page, PageId, Project};
use studio_model::editor::{Edit, Editor};
use studio_model::paths::{is_page_id, page_id_from};
use studio_model::store;
use studio_package::Cancel;

use super::repo::{self, Tree};
use super::run::{Done, Git, GitError, Tool};
use super::versions::free_picture;
use super::words;
use crate::files::{short_path, Pick};
use crate::kit::*;
use crate::settings::{LibraryPlace, Person};
use crate::studio::Studio;

/// The field of a component that says where it comes from.
const MARK: &str = "library";
const FORMAT: u32 = 1;
/// A component with its pictures. More is not a component.
const MAX_FILE: u64 = 8 << 20;

/// One component of a library, as it is in its file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Shared {
    pub format: u32,
    /// Also the name of the file.
    pub id: String,
    pub name: String,
    pub node: Node,
    /// The pictures in it, as the component names them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pictures: Vec<String>,
}

/// A component with the content of its pictures.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub shared: Shared,
    pub pictures: BTreeMap<String, Vec<u8>>,
    /// Changes whenever the component does.
    pub mark: String,
}

/// What a use on a page remembers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Mark {
    component: String,
    /// The [`Part::mark`] it was made from.
    from: String,
    /// The component as it was put on the page, to see whether it was changed
    /// there.
    own: String,
}

/// A place on a page where a component of a library is used.
#[derive(Debug, Clone, PartialEq)]
pub struct Use {
    pub page: PageId,
    pub node: NodeId,
    pub component: String,
    from: String,
    /// It was changed on the page since.
    pub changed: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum Content {
    #[default]
    Loading,
    Parts(Vec<Part>),
    Failed(String),
}

pub struct LibraryState {
    /// Which of the libraries is shown, by its place in the settings.
    pub open: Signal<usize>,
    pub content: Signal<Rc<Content>>,
    pub name: Signal<String>,
    pub address: Signal<String>,
    pub busy: Signal<Option<&'static str>>,
    pub error: Signal<Option<String>>,
    pub(super) cancel: RefCell<Cancel>,
    read_for: RefCell<Option<PathBuf>>,
}

impl LibraryState {
    pub fn new(rt: &Runtime) -> Self {
        Self {
            open: rt.signal(0),
            content: rt.signal(Rc::default()),
            name: rt.signal(String::new()),
            address: rt.signal(String::new()),
            busy: rt.signal(None),
            error: rt.signal(None),
            cancel: RefCell::default(),
            read_for: RefCell::default(),
        }
    }
}

// ---------------------------------------------------------------------------
// Marks
// ---------------------------------------------------------------------------

/// FNV-1a: a short number for a content, the same on every computer. It is not
/// a protection against anybody, only a way to see a difference.
fn short_hash<'a>(parts: impl IntoIterator<Item = &'a [u8]>) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for part in parts {
        for byte in part.iter().chain(&[0xff]) {
            hash = (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    format!("{hash:016x}")
}

/// The component without what belongs to the page it is on.
fn bare(node: &Node) -> Node {
    let mut node = node.clone();
    node.extra.remove(MARK);
    node.walk_mut(&mut |node| node.id.clear());
    node
}

fn hash_of(node: &Node) -> String {
    let json = serde_json::to_vec(&bare(node)).unwrap_or_default();
    short_hash([json.as_slice()])
}

/// What only one part of the project needs: where the size and the name of the
/// use differ from the library that is no change of the component.
fn hash_in_place(node: &Node) -> String {
    let mut node = bare(node);
    node.name.clear();
    node.layout = Node::new("").layout;
    hash_of(&node)
}

impl Part {
    fn new(shared: Shared, pictures: BTreeMap<String, Vec<u8>>) -> Self {
        let node = hash_of(&shared.node);
        let parts = std::iter::once(node.as_bytes()).chain(
            pictures
                .iter()
                .flat_map(|(n, b)| [n.as_bytes(), b.as_slice()]),
        );
        let mark = short_hash(parts);
        Self {
            shared,
            pictures,
            mark,
        }
    }
}

fn mark_of(node: &Node) -> Option<Mark> {
    serde_json::from_value(node.extra.get(MARK)?.clone()).ok()
}

/// Every use in a project. What is inside another use belongs to that one.
pub fn uses(project: &Project) -> Vec<Use> {
    fn collect(page: &Page, node: &Node, out: &mut Vec<Use>) {
        if let Some(mark) = mark_of(node) {
            out.push(Use {
                page: page.id.clone(),
                node: node.id.clone(),
                changed: hash_in_place(node) != mark.own,
                component: mark.component,
                from: mark.from,
            });
            return;
        }
        for child in &node.children {
            collect(page, child, out);
        }
    }
    let mut out = Vec::new();
    for page in &project.pages {
        collect(page, &page.root, &mut out);
    }
    out
}

/// The pictures a component names.
fn pictures_in(node: &Node) -> Vec<String> {
    fn collect(json: &Json, out: &mut Vec<String>) {
        match json {
            Json::String(text) if text.starts_with("assets/") => out.push(text.clone()),
            Json::Array(items) => items.iter().for_each(|item| collect(item, out)),
            Json::Object(fields) => fields.values().for_each(|item| collect(item, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    if let Ok(json) = serde_json::to_value(node) {
        collect(&json, &mut out);
    }
    out.retain(|path| store::asset_defect(path).is_none());
    out.sort();
    out.dedup();
    out
}

fn rename_pictures(node: &Node, names: &BTreeMap<String, String>) -> Node {
    fn follow(json: &mut Json, names: &BTreeMap<String, String>) {
        match json {
            Json::String(text) => {
                if let Some(new) = names.get(text) {
                    text.clone_from(new);
                }
            }
            Json::Array(items) => items.iter_mut().for_each(|item| follow(item, names)),
            Json::Object(fields) => fields.values_mut().for_each(|item| follow(item, names)),
            _ => {}
        }
    }
    let renamed = serde_json::to_value(node).ok().and_then(|mut json| {
        follow(&mut json, names);
        serde_json::from_value(json).ok()
    });
    renamed.unwrap_or_else(|| node.clone())
}

// ---------------------------------------------------------------------------
// Reading and writing
// ---------------------------------------------------------------------------

fn file_of(id: &str) -> String {
    format!("components/{id}.json")
}

fn picture_file(id: &str, picture: &str) -> String {
    format!("pictures/{id}/{}", picture.trim_start_matches("assets/"))
}

/// The files of a library, wherever they are.
enum Files {
    Folder(PathBuf),
    Git(Git, Tree),
}

impl Files {
    fn open(tool: &Tool, place: &LibraryPlace) -> Done<Self> {
        if place.address.is_none() {
            return if place.folder.is_dir() {
                Ok(Self::Folder(place.folder.clone()))
            } else {
                Err(GitError::say(format!(
                    "The folder “{}” is not there now. Connect the drive it is on, or take the \
                     library out of the list.",
                    short_path(&place.folder)
                )))
            };
        }
        let git = Git::new(tool, &place.folder).map_err(|error| match error {
            GitError::Failed(..) => GitError::say(
                "The copy of this library is gone. Take it out of the list and add its \
                     address again.",
            ),
            error => error,
        })?;
        let tree = match repo::head(&git)? {
            Some(head) => repo::tree(&git, &head)?,
            None => Tree::new(),
        };
        Ok(Self::Git(git, tree))
    }

    fn components(&self) -> Vec<String> {
        let name = |path: &str| {
            path.strip_prefix("components/")?
                .strip_suffix(".json")
                .filter(|id| is_page_id(id))
                .map(str::to_string)
        };
        let mut found: Vec<_> = match self {
            Self::Folder(folder) => fs::read_dir(folder.join("components"))
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|e| name(&format!("components/{}", e.file_name().to_string_lossy())))
                .collect(),
            Self::Git(_, tree) => tree.keys().filter_map(|path| name(path)).collect(),
        };
        found.sort();
        found
    }

    fn read(&self, path: &str) -> Option<Vec<u8>> {
        if !repo::is_plain(path) {
            return None;
        }
        match self {
            // Somebody else writes in it too, and a link would bring a file
            // of this user into the project.
            Self::Folder(folder) => {
                store::no_link(folder, path).ok()?;
                let file = folder.join(path);
                let small = fs::metadata(&file).is_ok_and(|i| i.is_file() && i.len() <= MAX_FILE);
                small.then(|| fs::read(file).ok()).flatten()
            }
            Self::Git(git, tree) => {
                let id = tree.get(path)?.id.as_str();
                let bytes = repo::contents(git, &[id]).ok()?.pop()?;
                (bytes.len() as u64 <= MAX_FILE).then_some(bytes)
            }
        }
    }

    /// One that cannot be read is left out: the others still work.
    fn part(&self, id: &str) -> Option<Part> {
        let shared: Shared = serde_json::from_slice(&self.read(&file_of(id))?).ok()?;
        if shared.format > FORMAT || shared.id != id || shared.node.kind == "page" {
            return None;
        }
        let pictures = shared
            .pictures
            .iter()
            .filter(|path| store::asset_defect(path).is_none())
            .filter_map(|path| Some((path.clone(), self.read(&picture_file(id, path))?)))
            .collect();
        Some(Part::new(shared, pictures))
    }
}

fn read_library(tool: &Tool, place: &LibraryPlace) -> Done<Vec<Part>> {
    let files = Files::open(tool, place)?;
    let mut parts: Vec<_> = files
        .components()
        .iter()
        .filter_map(|id| files.part(id))
        .collect();
    parts.sort_by_key(|part| part.shared.name.to_lowercase());
    Ok(parts)
}

fn write_part(tool: &Tool, place: &LibraryPlace, part: &Part, who: &Person) -> Done<()> {
    let shared = &part.shared;
    let mut json = serde_json::to_vec_pretty(shared).map_err(|error| {
        GitError::Failed("The component cannot be saved.".into(), error.to_string())
    })?;
    json.push(b'\n');
    let mut files = vec![(file_of(&shared.id), json)];
    files.extend(
        part.pictures
            .iter()
            .map(|(path, bytes)| (picture_file(&shared.id, path), bytes.clone())),
    );
    if place.address.is_some() {
        let git = Git::new(tool, &place.folder)?;
        let note = format!("{}: a new version", shared.name);
        return repo::put_files(&git, &files, &note, who);
    }
    for (path, bytes) in files {
        let failed =
            |error: String| GitError::say(format!("The library cannot be written: {error}"));
        store::no_link(&place.folder, &path).map_err(|error| failed(error.to_string()))?;
        let file = place.folder.join(path);
        fs::create_dir_all(file.parent().unwrap_or(&place.folder))
            .map_err(|error| failed(error.to_string()))?;
        store::write_atomic(&file, &bytes).map_err(|error| failed(error.to_string()))?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// In the Studio
// ---------------------------------------------------------------------------

impl Studio {
    pub fn open_library(&self) {
        let own = &self.history.library;
        own.error.set_if_changed(None);
        own.name.set_if_changed(String::new());
        if let [node] = self.selected_roots().as_slice() {
            let name = self.peek_page(|_, page| {
                let node = page.root.find(node)?;
                // A use keeps the name it has in the library.
                let known = mark_of(node).and_then(|mark| self.part_name(&mark.component));
                known.or_else(|| Some(words::title(node).replace(['“', '”'], "")))
            });
            own.name.set(name.flatten().unwrap_or_default());
        }
        self.read_library();
        self.open_panel("Component library", 520.0, library);
    }

    fn part_name(&self, id: &str) -> Option<String> {
        self.history
            .library
            .content
            .peek_with(|content| match &**content {
                Content::Parts(parts) => parts
                    .iter()
                    .find(|part| part.shared.id == id)
                    .map(|part| part.shared.name.clone()),
                _ => None,
            })
    }

    /// The library that is shown.
    pub fn library_place(&self) -> Option<LibraryPlace> {
        let at = self.history.library.open.peek();
        self.settings.peek_with(|s| s.libraries.get(at).cloned())
    }

    fn library_work<T: Send + 'static>(
        &self,
        doing: &'static str,
        work: impl FnOnce(&Tool) -> Done<T> + Send + 'static,
        then: impl FnOnce(&Studio, T) + 'static,
    ) {
        let Some(tasks) = self.tasks.get() else {
            return;
        };
        if self.history.library.busy.peek_with(Option::is_some) {
            return;
        }
        self.history.library.busy.set(Some(doing));
        self.history.library.error.set_if_changed(None);
        let (mut tool, studio) = (self.history.tool.borrow().clone(), self.clone());
        tool.cancel = Cancel::default();
        *self.history.library.cancel.borrow_mut() = tool.cancel.clone();
        tasks.spawn_blocking(
            move |_| work(&tool),
            move |done| {
                studio.history.library.busy.set(None);
                match done {
                    Ok(value) => then(&studio, value),
                    Err(error) => {
                        studio.history.library.error.set(Some(error.to_string()));
                    }
                }
            },
        );
    }

    /// Reads the library that is shown again.
    pub fn read_library(&self) {
        let own = &self.history.library;
        let (Some(place), Some(tasks)) = (self.library_place(), self.tasks.get()) else {
            own.content.set(Rc::new(Content::Parts(Vec::new())));
            return;
        };
        if own.read_for.replace(Some(place.folder.clone())).as_ref() != Some(&place.folder) {
            own.content.set(Rc::default());
        }
        let (tool, studio) = (self.history.tool.borrow().clone(), self.clone());
        let folder = place.folder.clone();
        tasks.spawn_blocking(
            move |_| read_library(&tool, &place),
            move |done| {
                if studio.library_place().is_some_and(|p| p.folder == folder) {
                    studio.history.library.content.set(Rc::new(match done {
                        Ok(parts) => Content::Parts(parts),
                        Err(error) => Content::Failed(error.to_string()),
                    }));
                }
            },
        );
    }

    /// Adds a folder to the list, or shows it when it is there already.
    pub fn add_library(&self, folder: PathBuf, address: Option<String>) {
        let folder = dunce::canonicalize(&folder).unwrap_or(folder);
        let name = match &address {
            Some(address) => address
                .trim_end_matches(['/', '\\'])
                .rsplit(['/', ':', '\\'])
                .next()
                .unwrap_or("Library")
                .trim_end_matches(".git")
                .to_string(),
            None => folder
                .file_name()
                .map_or("Library".into(), |n| n.to_string_lossy().into_owned()),
        };
        let known = self
            .settings
            .peek_with(|s| s.libraries.iter().position(|l| l.folder == folder));
        let at = known.unwrap_or_else(|| {
            self.change_settings(|s| {
                s.libraries.push(LibraryPlace {
                    name,
                    folder,
                    address,
                });
            });
            self.settings.peek_with(|s| s.libraries.len() - 1)
        });
        self.history.library.open.set(at);
        self.read_library();
    }

    /// Makes a copy of a library that is shared with Git and adds it.
    pub fn add_library_address(&self) {
        let address = self.history.library.address.peek();
        let address = match repo::check_address(&address) {
            Ok(address) => address,
            Err(why) => {
                self.history.library.error.set(Some(why));
                return;
            }
        };
        let around = self.places.data.join("libraries");
        let name = short_hash([address.as_bytes()]);
        let folder = around.join(&name);
        let known = address.clone();
        self.library_work(
            "Fetching the library…",
            move |tool| {
                store::private_folder(&around)
                    .map_err(|error| GitError::say(format!("There is no room for it: {error}")))?;
                if !folder.exists() {
                    repo::copy_shared(&Git::new(tool, &around)?, &address, &name)?;
                }
                Ok(folder)
            },
            move |studio, folder| {
                studio.history.library.address.set(String::new());
                studio.add_library(folder, Some(known));
            },
        );
    }

    /// Takes a library out of the list. Its files stay.
    pub fn forget_library(&self) {
        let at = self.history.library.open.peek();
        self.change_settings(|s| {
            if at < s.libraries.len() {
                s.libraries.remove(at);
            }
        });
        self.history.library.open.set(0);
        self.read_library();
    }

    /// Gets what others put in a library with a Git address.
    pub fn renew_library(&self) {
        let Some(place) = self.library_place() else {
            return;
        };
        self.library_work(
            "Getting the newest…",
            move |tool| repo::catch_up(&Git::new(tool, &place.folder)?),
            |studio, ()| studio.read_library(),
        );
    }

    /// Puts the selected component in the library under the name that was
    /// typed. One with the same name is replaced.
    pub fn share_selection(&self) {
        let own = &self.history.library;
        let name = own.name.peek().trim().to_string();
        let (Some(place), Some(folder)) = (self.library_place(), self.folder.peek()) else {
            return;
        };
        let selected = self.selected_roots();
        let [node] = selected.as_slice() else {
            own.error
                .set(Some("Select one component on the page first.".into()));
            return;
        };
        if name.is_empty() {
            own.error.set(Some("Type a name for the component.".into()));
            return;
        }
        let page = self.page.peek();
        let Some(node) = self
            .peek_page(|_, page| page.root.find(node).cloned())
            .flatten()
        else {
            return;
        };
        let id = self.part_id(&name);
        let mut pictures = BTreeMap::new();
        for path in pictures_in(&node) {
            match store::read_asset(&folder, &path) {
                Ok(bytes) => {
                    pictures.insert(path, bytes);
                }
                Err(error) => {
                    own.error.set(Some(error.to_string()));
                    return;
                }
            }
        }
        let shared = Shared {
            format: FORMAT,
            id,
            name: name.clone(),
            node: bare(&node),
            pictures: pictures.keys().cloned().collect(),
        };
        let part = Part::new(shared, pictures);
        let (written, who) = (part.clone(), self.version_person());
        self.library_work(
            "Saving the component…",
            move |tool| write_part(tool, &place, &written, &who),
            move |studio, ()| {
                studio.mark_use(&page, &node, &part);
                studio.say(ToastTone::Success, format!("“{name}” is in the library."));
                studio.read_library();
            },
        );
    }

    /// The id for a component with this name: the one it has, or a new one.
    fn part_id(&self, name: &str) -> String {
        self.history.library.content.peek_with(|content| {
            let Content::Parts(parts) = &**content else {
                return page_id_from(name);
            };
            if let Some(part) = parts.iter().find(|part| part.shared.name == name) {
                return part.shared.id.clone();
            }
            let stem = page_id_from(name);
            let taken = |id: &str| parts.iter().any(|part| part.shared.id == id);
            std::iter::once(stem.clone())
                .chain((2..).map(|n| format!("{stem}-{n}")))
                .find(|id| !taken(id))
                .unwrap_or(stem)
        })
    }

    /// The component that was saved is a use of the library from now on.
    fn mark_use(&self, page: &PageId, node: &Node, part: &Part) {
        let still = self.peek(|p| p.node(&node.id).map(|(_, now)| now == node));
        if still.flatten() != Some(true) {
            return;
        }
        let mut new = node.clone();
        set_mark(&mut new, part);
        let edits = self.peek(|p| replace(p, page, &node.id, new)).flatten();
        if let Some(edits) = edits {
            self.edit_all("Connect with the library", edits);
        }
    }

    /// Puts a component of the library on the page.
    pub fn insert_part(&self, part: &Part) {
        let Some((parent, index)) = self.place_for(&part.shared.node.kind, true) else {
            self.history.library.error.set(Some(
                "It does not fit here. Select another place on the page first.".into(),
            ));
            return;
        };
        let Some(node) = self.adopted_part(part) else {
            return;
        };
        let edit = Edit::InsertNode {
            page: self.page.peek(),
            parent,
            index,
            node,
        };
        let label = format!("Add “{}”", part.shared.name);
        let Some(project) = self.peek(Clone::clone) else {
            return;
        };
        // Names that are taken change while it is put in, so the mark is made
        // from what it became, tried out on a copy.
        let mut trial = Editor::new(project);
        let tried = trial.apply(edit.clone()).ok().and_then(|outcome| {
            let (_, node) = trial.project().node(&outcome.node?)?;
            Some(node.clone())
        });
        let edit = match (edit, tried) {
            (
                Edit::InsertNode {
                    page,
                    parent,
                    index,
                    ..
                },
                Some(mut node),
            ) => {
                set_mark(&mut node, part);
                Edit::InsertNode {
                    page,
                    parent,
                    index,
                    node,
                }
            }
            (edit, _) => edit,
        };
        if self.edit_all(label, [edit]).is_some_and(|o| o.changed) {
            self.close_dialog();
        }
    }

    /// The component with its pictures in the folder of the project.
    fn adopted_part(&self, part: &Part) -> Option<Node> {
        let folder = self.folder.peek()?;
        let mut names = BTreeMap::new();
        for (path, bytes) in &part.pictures {
            match free_picture(&folder, path, bytes) {
                Ok(new) => {
                    names.insert(path.clone(), new);
                }
                Err(why) => {
                    self.history.library.error.set(Some(why));
                    return None;
                }
            }
        }
        Some(rename_pictures(&part.shared.node, &names))
    }

    /// Makes every use of a component what it is in the library now. Its name,
    /// its place and its size on the page stay.
    pub fn renew_uses(&self, part: &Part) {
        let Some(node) = self.adopted_part(part) else {
            return;
        };
        let Some(project) = self.peek(Clone::clone) else {
            return;
        };
        let mut trial = Editor::new(project.clone());
        let mut all = Vec::new();
        for found in uses(&project)
            .into_iter()
            .filter(|u| u.component == part.shared.id && (u.from != part.mark || u.changed))
        {
            let Some((_, old)) = project.node(&found.node) else {
                continue;
            };
            let mut new = node.clone();
            new.id.clone_from(&old.id);
            new.name.clone_from(&old.name);
            new.layout.width = old.layout.width;
            new.layout.height = old.layout.height;
            // Twice: the first time to see what its parts are called here.
            let named = replace(trial.project(), &found.page, &found.node, new).and_then(|edits| {
                let mut look = Editor::new(trial.project().clone());
                look.apply_all("", edits).ok()?;
                look.project().node(&found.node).map(|(_, n)| n.clone())
            });
            let Some(mut named) = named else { continue };
            set_mark(&mut named, part);
            let Some(edits) = replace(trial.project(), &found.page, &found.node, named) else {
                continue;
            };
            if trial.apply_all("", edits.clone()).is_ok() {
                all.extend(edits);
            }
        }
        if all.is_empty() {
            return;
        }
        let label = format!("Renew “{}”", part.shared.name);
        if self.edit_all(label, all).is_some_and(|o| o.changed) {
            self.say(
                ToastTone::Success,
                format!(
                    "“{}” is renewed everywhere. You can undo this.",
                    part.shared.name
                ),
            );
        }
    }
}

fn set_mark(node: &mut Node, part: &Part) {
    let mark = Mark {
        component: part.shared.id.clone(),
        from: part.mark.clone(),
        own: hash_in_place(node),
    };
    if let Ok(json) = serde_json::to_value(mark) {
        node.extra.insert(MARK.into(), json);
    }
}

/// The changes that put `new` where a component is now.
fn replace(project: &Project, page: &PageId, node: &NodeId, new: Node) -> Option<Vec<Edit>> {
    let (parent, index) = project.page(page)?.root.parent_of(node)?;
    Some(vec![
        Edit::RemoveNode {
            page: page.clone(),
            node: node.clone(),
        },
        Edit::InsertNode {
            page: page.clone(),
            parent: parent.id.clone(),
            index,
            node: new,
        },
    ])
}

// ---------------------------------------------------------------------------
// The dialog
// ---------------------------------------------------------------------------

/// What the dialog shows. A component of its own.
pub fn library(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let own = &studio.history.library;
    let places = studio.settings.with(|s| s.libraries.clone());
    let at = own.open.get().min(places.len().saturating_sub(1));
    let mut parts = Vec::new();
    if let Some(place) = places.get(at) {
        parts.push(chooser(&studio, &places, at, place));
        parts.push(content(&studio));
        parts.push(named("Selection", share_row(&studio)));
    } else {
        parts.push(
            small(
                "Keep components in a folder to use them again in other projects, and share the \
                 folder with others. When a component gets better, you renew all its uses at \
                 once.",
            )
            .size(12.0)
            .into(),
        );
    }
    parts.push(add_row(&studio));
    if let Some(busy) = own.busy.get() {
        let stop = studio.clone();
        parts.push(
            row([
                cut(faint(busy)),
                push("Stop", true)
                    .on_press(move |_| stop.history.library.cancel.borrow().cancel())
                    .into(),
            ])
            .spacing(6.0)
            .cross(CrossAlign::Center)
            .into(),
        );
    }
    if let Some(error) = own.error.get() {
        parts.push(problem_text(error).size(12.0).into());
    }
    column(parts).spacing(9.0).cross(CrossAlign::Stretch).into()
}

fn chooser(studio: &Studio, places: &[LibraryPlace], at: usize, place: &LibraryPlace) -> View {
    let (names, pick) = (
        places.iter().map(|p| p.name.clone()).collect::<Vec<_>>(),
        studio.clone(),
    );
    let shown = place.name.clone();
    let popup = popup_button(
        studio,
        "Library",
        body(&shown),
        &shown,
        move || {
            names
                .iter()
                .enumerate()
                .map(|(i, name)| item(i.to_string(), name.as_str()).radio(i == at).into())
                .chain([
                    separator(),
                    item("forget", "Take this library out of the list").into(),
                ])
                .collect()
        },
        move |id| match id.parse() {
            Ok(at) => {
                pick.history.library.open.set(at);
                pick.read_library();
            }
            Err(_) => pick.forget_library(),
        },
    );
    let mut parts = vec![View::from(expanded(popup))];
    let free = studio.history.library.busy.get().is_none();
    if place.address.is_some() {
        let renew = studio.clone();
        parts.push(
            push("Get the newest", free)
                .on_press(move |_| renew.renew_library())
                .into(),
        );
    }
    let from = place
        .address
        .clone()
        .unwrap_or_else(|| short_path(&place.folder));
    named(
        "Library",
        stretched([
            row(parts).spacing(6.0).cross(CrossAlign::Center).into(),
            silka::core::view::pad(edges(3.0, 0.0, 0.0, 0.0), small(from)).into(),
        ]),
    )
}

fn content(studio: &Studio) -> View {
    let found = studio.history.library.content.get();
    let used = studio.read(uses).unwrap_or_default();
    let rows = match &*found {
        Content::Loading => return faint("Reading the library…").into(),
        Content::Failed(why) => return problem_text(why).size(12.0).into(),
        Content::Parts(parts) if parts.is_empty() => {
            return small(
                "Nothing is in this library yet. Select a component on a page and save it.",
            )
            .size(12.0)
            .into()
        }
        Content::Parts(parts) => parts,
    };
    let count = rows.len();
    let rows = rows.iter().map(|part| {
        let own: Vec<_> = used
            .iter()
            .filter(|u| u.component == part.shared.id)
            .collect();
        let old = own.iter().filter(|u| u.from != part.mark).count();
        let changed = own.iter().filter(|u| u.changed).count();
        let times = match own.len() {
            0 => "not used here".to_string(),
            1 => "used once".into(),
            n => format!("used {n} times"),
        };
        let more = match (old, changed) {
            (0, 0) => times,
            (0, 1) => format!("{times}, changed on the page"),
            (0, n) => format!("{times}, {n} changed on the page"),
            (_, 0) => format!("{times}, there is a newer version"),
            (_, _) => format!("{times}, renewing drops the changes made on the page"),
        };
        let (put, renew, a, b) = (studio.clone(), studio.clone(), part.clone(), part.clone());
        let mut parts = vec![wide(150.0, cut_text(&part.shared.name)), cut(faint(more))];
        if old + changed > 0 {
            parts.push(
                push("Renew", true)
                    .key(format!("renew {}", part.shared.id))
                    .on_press(move |_| renew.renew_uses(&b))
                    .into(),
            );
        }
        parts.push(
            push("Add", true)
                .on_press(move |_| put.insert_part(&a))
                .into(),
        );
        View::from(
            silka::core::view::pad(edges(1.0, 6.0, 1.0, 8.0), line(ROW + 2.0, 8.0, parts))
                .key(part.shared.id.as_str()),
        )
    });
    let t = active_theme();
    let height = (count as f32 * (ROW + 4.0) + 8.0).min(230.0);
    stack([sized(
        f32::INFINITY,
        height,
        scroll_view(silka::core::view::pad(
            edges(3.0, 0.0, 3.0, 0.0),
            stretched(rows),
        ))
        .focusable(false),
    )])
    .border(1.0, line_color(&t))
    .corners(t.corners(6.0))
    .clip()
    .into()
}

fn cut_text(words: &str) -> View {
    row([cut(body(words))]).cross(CrossAlign::Center).into()
}

fn share_row(studio: &Studio) -> View {
    let own = &studio.history.library;
    studio.selection.get();
    let one = studio.selected_roots().len() == 1;
    let name = own.name.get();
    let there = own.content.with(|content| {
        matches!(&**content, Content::Parts(parts) if parts.iter().any(|p| p.shared.name == name.trim()))
    });
    let (typing, save) = (studio.clone(), studio.clone());
    let free = own.busy.get().is_none();
    if !one {
        return silka::core::view::pad(
            edges(4.0, 0.0, 4.0, 0.0),
            small("Select one component on the page to save it here.").size(12.0),
        )
        .into();
    }
    row([
        View::from(expanded(
            input(name, "Name in the library")
                .placeholder("Name")
                .on_change(move |text| typing.history.library.name.set(text.to_string())),
        )),
        push(
            if there {
                "Replace in the library"
            } else {
                "Save in the library"
            },
            free,
        )
        .on_press(move |_| save.share_selection())
        .into(),
    ])
    .spacing(6.0)
    .cross(CrossAlign::Center)
    .into()
}

fn add_row(studio: &Studio) -> View {
    let own = &studio.history.library;
    let (typing, enter, get, choose) = (
        studio.clone(),
        studio.clone(),
        studio.clone(),
        studio.clone(),
    );
    let address = own.address.get();
    let free = own.busy.get().is_none();
    let typed = !address.trim().is_empty();
    named(
        if studio.settings.with(|s| s.libraries.is_empty()) {
            "Add one"
        } else {
            "Add another"
        },
        row([
            push("Folder…", free)
                .on_press(move |_| {
                    let studio = choose.clone();
                    choose.ask(
                        Pick::Folder,
                        "Choose the folder of a library",
                        choose.default_place(),
                        move |folder| studio.add_library(folder, None),
                    );
                })
                .into(),
            View::from(expanded(
                input(address, "Address of a shared library")
                    .placeholder("or a Git address: https://…")
                    .on_change(move |text| typing.history.library.address.set(text.to_string()))
                    .on_submit(move |_| enter.add_library_address()),
            )),
            push("Fetch", free && typed)
                .on_press(move |_| get.add_library_address())
                .into(),
        ])
        .spacing(6.0)
        .cross(CrossAlign::Center),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use studio_model::document::Value;

    fn card(label: &str) -> Node {
        let mut button = Node::new("button");
        button.id = "b1".into();
        button.name = "save".into();
        button.props.insert("label".into(), Value::text(label));
        let mut card = Node::new("card");
        card.id = "c1".into();
        card.children.push(button);
        card
    }

    #[test]
    fn a_mark_follows_the_content_and_not_the_ids() {
        let mut other = card("Save");
        other.id = "zz".into();
        assert_eq!(hash_of(&card("Save")), hash_of(&other));
        assert_ne!(hash_of(&card("Save")), hash_of(&card("Send")));
        other.layout.width = studio_model::document::Size::Fixed(3.0);
        assert_eq!(hash_in_place(&card("Save")), hash_in_place(&other));
        assert_ne!(hash_of(&card("Save")), hash_of(&other));
    }

    #[test]
    fn a_folder_keeps_a_component_with_its_pictures() {
        let base = std::env::temp_dir().join(format!("studio-library-{}", std::process::id()));
        fs::create_dir_all(&base).unwrap();
        let place = LibraryPlace {
            name: "Team".into(),
            folder: base.clone(),
            address: None,
        };
        let mut node = card("Save");
        let mut picture = Node::new("image");
        picture
            .props
            .insert("source".into(), Value::text("assets/logo.png"));
        node.children.push(picture);
        assert_eq!(pictures_in(&node), ["assets/logo.png"]);
        let part = Part::new(
            Shared {
                format: FORMAT,
                id: "save-card".into(),
                name: "Save card".into(),
                node: bare(&node),
                pictures: pictures_in(&node),
            },
            BTreeMap::from([("assets/logo.png".to_string(), b"png".to_vec())]),
        );
        let tool = Tool::default();
        write_part(&tool, &place, &part, &Person::default()).unwrap();
        fs::write(base.join("components/broken.json"), "{").unwrap();
        assert_eq!(read_library(&tool, &place).unwrap(), [part]);
    }

    #[cfg(unix)]
    #[test]
    fn a_library_does_not_reach_files_outside_of_it() {
        let base = std::env::temp_dir().join(format!("studio-library-{}", std::process::id()));
        let (own, folder) = (base.join("own"), base.join("library"));
        fs::create_dir_all(&own).unwrap();
        fs::create_dir_all(&folder).unwrap();
        let place = LibraryPlace {
            name: "Team".into(),
            folder: folder.clone(),
            address: None,
        };
        let picture = "assets/a.png".to_string();
        let shared = Shared {
            format: FORMAT,
            id: "card".into(),
            name: "Card".into(),
            node: card("Save"),
            pictures: vec![picture.clone()],
        };
        let part = Part::new(shared, BTreeMap::from([(picture, b"picture".to_vec())]));
        let write = || write_part(&Tool::default(), &place, &part, &Person::default());
        let read = || read_library(&Tool::default(), &place).unwrap();
        write().unwrap();
        assert_eq!(read(), std::slice::from_ref(&part));

        // The picture is a private file of whoever uses the library.
        fs::write(own.join("key"), "secret").unwrap();
        let there = folder.join("pictures/card/a.png");
        fs::remove_file(&there).unwrap();
        std::os::unix::fs::symlink(own.join("key"), &there).unwrap();
        assert!(read().iter().all(|part| part.pictures.is_empty()));

        // The folder leads to one of theirs.
        for inside in ["components", "pictures"] {
            fs::remove_dir_all(folder.join(inside)).unwrap();
            std::os::unix::fs::symlink(&own, folder.join(inside)).unwrap();
            assert!(write().is_err(), "{inside}");
            fs::remove_file(folder.join(inside)).unwrap();
            fs::create_dir_all(folder.join(inside)).unwrap();
        }
        assert_eq!(fs::read_dir(&own).unwrap().count(), 1);
        fs::remove_dir_all(&base).unwrap();
    }
}
