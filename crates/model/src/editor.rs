//! Changing a project, with undo.
//!
//! Every change is an [`Edit`]. It is tried on a copy of the part it touches;
//! only when the result is a valid document does the copy take the place of the
//! original. So a refused edit changes nothing, and undo puts back exactly
//! what was there.

use std::cell::Cell;
use std::collections::{HashMap, HashSet, VecDeque};

use serde::Serialize;
use serde_json::Value as Json;

use crate::action::{Action, Step};
use crate::catalog::{self, Editor as PropEditor};
use crate::document::{
    validate, validate_page, validate_settings, Broken, Edges, Formula, Layout, Navigation, Node,
    NodeId, Page, PageId, Project, Size, ThemeSettings, Value, Variable, WindowSettings,
};
use crate::language::{self, Languages};
use crate::names::{clean_name, free_name, is_name};
use crate::paths::{is_page_id, page_id_from};
use crate::source::{exposed_secrets, value_has_secret, DataSource, SignIn};
use crate::store::clone_head;
use crate::walk;

/// How many steps can be undone.
pub const MAX_HISTORY: usize = 200;

/// One change to a project.
///
/// Places among children are counted before the change: `index` is the child
/// in front of which something goes, and the number of children means the end.
/// A larger index also means the end.
#[derive(Debug, Clone, PartialEq)]
pub enum Edit {
    /// Puts a component, with everything in it, into another one. Ids that are
    /// empty or taken are replaced and names are made unique; formulas and
    /// actions inside follow. This is also how to paste.
    InsertNode {
        page: PageId,
        parent: NodeId,
        index: usize,
        node: Node,
    },
    RemoveNode {
        page: PageId,
        node: NodeId,
    },
    /// Moves a component within its page.
    MoveNode {
        page: PageId,
        node: NodeId,
        parent: NodeId,
        index: usize,
    },
    /// Puts a copy right after the original.
    DuplicateNode {
        page: PageId,
        node: NodeId,
    },
    SetProp {
        page: PageId,
        node: NodeId,
        key: String,
        value: Value,
    },
    /// Goes back to the default of the catalog.
    ClearProp {
        page: PageId,
        node: NodeId,
        key: String,
    },
    SetLayout {
        page: PageId,
        node: NodeId,
        layout: Layout,
    },
    /// Replaces the actions of an event; an empty list removes it.
    SetEvent {
        page: PageId,
        node: NodeId,
        event: String,
        actions: Vec<Action>,
    },
    SetVisibleWhen {
        page: PageId,
        node: NodeId,
        when: Option<Formula>,
    },
    SetEnabledWhen {
        page: PageId,
        node: NodeId,
        when: Option<Formula>,
    },
    /// Gives a component another formula name. The text is cleaned first
    /// (`Full name` → `full_name`), and formulas on the page follow.
    RenameNode {
        page: PageId,
        node: NodeId,
        name: String,
    },
    /// Puts a new container of this kind around a component.
    WrapNode {
        page: PageId,
        node: NodeId,
        kind: String,
    },
    /// Removes a container but keeps what is in it.
    UnwrapNode {
        page: PageId,
        node: NodeId,
    },
    /// Adds a page at `index`, or at the end. An empty id is made from the
    /// name, and a taken one gets a number.
    AddPage {
        page: Page,
        index: Option<usize>,
    },
    RemovePage {
        page: PageId,
    },
    MovePage {
        page: PageId,
        index: usize,
    },
    DuplicatePage {
        page: PageId,
    },
    UpdatePage {
        page: PageId,
        settings: PageSettings,
    },
    UpdateProject {
        settings: Box<ProjectSettings>,
    },
    /// Refused when a start value is a password, a token or a key.
    SetVariables {
        variables: Vec<Variable>,
    },
    /// Refused when it writes out a password, a token or a key, so that none
    /// gets into a file: see [`crate::source::exposed_secrets`].
    SetSources {
        sources: Vec<DataSource>,
    },
    /// Changes which languages there are, or their translations.
    SetLanguages {
        languages: Languages,
    },
    /// Renames a variable everywhere it is used.
    RenameVariable {
        from: String,
        to: String,
    },
    /// Renames a data source everywhere it is used.
    RenameSource {
        from: String,
        to: String,
    },
}

/// What [`Edit::UpdatePage`] can change.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PageSettings {
    pub name: String,
    pub icon: Option<String>,
    pub in_menu: bool,
    pub needs_sign_in: bool,
    pub roles: Vec<String>,
    pub on_open: Vec<Action>,
}

impl PageSettings {
    /// The settings a page has now, to change some of them.
    pub fn of(page: &Page) -> Self {
        Self {
            name: page.name.clone(),
            icon: page.icon.clone(),
            in_menu: page.in_menu,
            needs_sign_in: page.needs_sign_in,
            roles: page.roles.clone(),
            on_open: page.on_open.clone(),
        }
    }
}

/// What [`Edit::UpdateProject`] can change.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ProjectSettings {
    pub id: String,
    pub name: String,
    pub version: String,
    pub icon: Option<String>,
    pub theme: ThemeSettings,
    pub window: WindowSettings,
    pub start_page: PageId,
    pub navigation: Navigation,
    pub currency: String,
    pub sign_in: Option<SignIn>,
}

impl ProjectSettings {
    /// The settings a project has now, to change some of them.
    pub fn of(project: &Project) -> Self {
        Self {
            id: project.id.clone(),
            name: project.name.clone(),
            version: project.version.clone(),
            icon: project.icon.clone(),
            theme: project.theme.clone(),
            window: project.window.clone(),
            start_page: project.start_page.clone(),
            navigation: project.navigation,
            currency: project.currency.clone(),
            sign_in: project.sign_in.clone(),
        }
    }
}

/// What an edit did.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EditOutcome {
    /// The project is different now.
    pub changed: bool,
    /// The component to select: the new, moved or changed one. After removing
    /// one, its neighbour or parent.
    pub node: Option<NodeId>,
    /// The page to show.
    pub page: Option<PageId>,
}

/// Why an edit was refused, in words for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditError {
    NoPage(PageId),
    NoNode(NodeId),
    /// The result would not be a valid document.
    NotAllowed(String),
    LastPage,
    NameTaken(String),
    /// Not one letter or digit, or a name with a meaning of its own.
    BadName(String),
    /// The component has no such prop or event, or the value does not fit.
    BadValue(String),
    /// There is no variable or data source with this name.
    NotFound(String),
}

impl std::fmt::Display for EditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoPage(_) => f.write_str("This page no longer exists."),
            Self::NoNode(_) => f.write_str("This component no longer exists."),
            Self::NotAllowed(reason) | Self::BadValue(reason) => f.write_str(reason),
            Self::LastPage => f.write_str("An application needs at least one page."),
            Self::NameTaken(name) => {
                write!(f, "“{name}” is already in use. Choose another name.")
            }
            Self::BadName(name) => write!(f, "“{name}” cannot be used as a name."),
            Self::NotFound(name) => write!(f, "There is nothing called “{name}”."),
        }
    }
}

impl std::error::Error for EditError {}

impl From<Broken> for EditError {
    fn from(broken: Broken) -> Self {
        Self::NotAllowed(broken.0)
    }
}

/// A part of the project that is kept to go back to.
enum Part {
    Page(usize, Box<Page>),
    /// Everything but the pages.
    Head(Box<Project>),
    Whole(Box<Project>),
}

impl Part {
    /// Exchanges the kept part with the one in the project. Doing it twice
    /// changes nothing, which is why undo and redo are the same work.
    fn swap(&mut self, project: &mut Project) {
        match self {
            Self::Page(index, page) => std::mem::swap(&mut project.pages[*index], page),
            Self::Head(head) => {
                let pages = std::mem::take(&mut project.pages);
                std::mem::swap(project, head);
                project.pages = pages;
            }
            Self::Whole(whole) => std::mem::swap(project, whole),
        }
    }

    /// Whether the project has exactly this part already.
    fn is_in(&self, project: &Project) -> bool {
        match self {
            Self::Page(index, page) => project.pages[*index] == **page,
            Self::Head(head) => clone_head(project) == **head,
            Self::Whole(whole) => *project == **whole,
        }
    }
}

struct Entry {
    part: Part,
    label: String,
    /// Names the state on the other side of this entry.
    state: u64,
    /// What was typed in, when typing on can join this step.
    typing: Option<String>,
}

/// A change that is ready to take place.
struct Ready {
    part: Part,
    label: String,
    typing: Option<Typing>,
    outcome: EditOutcome,
}

/// Which field changed, and whether it looks like typing.
struct Typing {
    field: String,
    continues: bool,
    /// Only numbers came out of it.
    numbers: bool,
}

/// A project that is being edited.
///
/// The project must be valid, as [`crate::store::load`] and the templates
/// guarantee. Otherwise every edit is refused with the reason.
pub struct Editor {
    project: Project,
    past: VecDeque<Entry>,
    future: Vec<Entry>,
    state: u64,
    saved: u64,
    last_state: u64,
    revision: u64,
    /// Typing may join the last step.
    open: bool,
    /// Where the ids of new components come from.
    seed: Cell<u64>,
}

impl Editor {
    /// Starts with a project as it was opened or saved. Ids of new components
    /// are random, so two people who work on copies do not choose the same.
    pub fn new(project: Project) -> Self {
        use std::hash::{BuildHasher, Hasher};
        // The standard library seeds its hash maps from the system.
        let seed = std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish();
        Self::with_seed(project, seed)
    }

    /// Like [`Editor::new`] with ids that are the same in every run.
    pub fn with_seed(project: Project, seed: u64) -> Self {
        Self {
            project,
            past: VecDeque::new(),
            future: Vec::new(),
            state: 0,
            saved: 0,
            last_state: 0,
            revision: 0,
            open: false,
            seed: Cell::new(seed),
        }
    }

    pub fn project(&self) -> &Project {
        &self.project
    }

    /// Makes a change, or refuses it and changes nothing.
    ///
    /// Typing in one field becomes one step to undo: an edit that only adds or
    /// removes characters in the field of the edit before, or changes the
    /// number in it, joins that step.
    pub fn apply(&mut self, edit: Edit) -> Result<EditOutcome, EditError> {
        let Some(mut ready) = self.prepare(edit)? else {
            return Ok(EditOutcome::default());
        };
        ready.part.swap(&mut self.project);
        self.future.clear();
        self.revision += 1;
        self.last_state += 1;
        let before = std::mem::replace(&mut self.state, self.last_state);

        let joins = self.open
            && ready.typing.as_ref().is_some_and(|typing| {
                typing.continues
                    && self.past.back().and_then(|entry| entry.typing.as_ref())
                        == Some(&typing.field)
            });
        if joins {
            // Typing back to where it began leaves nothing to undo.
            let back = self
                .past
                .back()
                .map(|entry| entry.part.is_in(&self.project));
            if back == Some(true) {
                if let Some(entry) = self.past.pop_back() {
                    self.state = entry.state;
                }
                self.open = false;
                ready.outcome.changed = true;
                return Ok(ready.outcome);
            }
        } else {
            self.past.push_back(Entry {
                part: ready.part,
                label: ready.label,
                state: before,
                typing: ready.typing.map(|typing| typing.field),
            });
            if self.past.len() > MAX_HISTORY {
                self.past.pop_front();
            }
        }
        self.open = true;
        ready.outcome.changed = true;
        Ok(ready.outcome)
    }

    /// Makes several changes as one step to undo, or none of them.
    pub fn apply_all(
        &mut self,
        label: impl Into<String>,
        edits: impl IntoIterator<Item = Edit>,
    ) -> Result<EditOutcome, EditError> {
        let before = self.project.clone();
        let mut last = EditOutcome::default();
        for edit in edits {
            match self.prepare(edit) {
                Ok(Some(mut ready)) => {
                    ready.part.swap(&mut self.project);
                    last = ready.outcome;
                }
                Ok(None) => {}
                Err(error) => {
                    self.project = before;
                    return Err(error);
                }
            }
        }
        if self.project == before {
            return Ok(EditOutcome::default());
        }
        self.future.clear();
        self.revision += 1;
        self.last_state += 1;
        let state = std::mem::replace(&mut self.state, self.last_state);
        self.past.push_back(Entry {
            part: Part::Whole(Box::new(before)),
            label: label.into(),
            state,
            typing: None,
        });
        if self.past.len() > MAX_HISTORY {
            self.past.pop_front();
        }
        last.changed = true;
        Ok(last)
    }

    /// Whether an edit would be accepted, for example while dragging.
    pub fn can_apply(&self, edit: Edit) -> Result<(), EditError> {
        self.prepare(edit).map(|_| ())
    }

    /// Ends the current step: what is typed next is a new one. Call it when a
    /// field loses the focus or a drag ends.
    pub fn finish_typing(&mut self) {
        self.open = false;
    }

    pub fn undo(&mut self) -> bool {
        let Some(mut entry) = self.past.pop_back() else {
            return false;
        };
        self.exchange(&mut entry);
        self.future.push(entry);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(mut entry) = self.future.pop() else {
            return false;
        };
        self.exchange(&mut entry);
        self.past.push_back(entry);
        true
    }

    fn exchange(&mut self, entry: &mut Entry) {
        entry.part.swap(&mut self.project);
        std::mem::swap(&mut self.state, &mut entry.state);
        self.revision += 1;
        self.open = false;
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    /// What undo would take back, for example `Move Button`.
    pub fn undo_label(&self) -> Option<&str> {
        self.past.back().map(|entry| entry.label.as_str())
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.future.last().map(|entry| entry.label.as_str())
    }

    /// Whether the project differs from the saved one. Undoing back to the
    /// saved state makes it clean again.
    pub fn is_dirty(&self) -> bool {
        self.state != self.saved
    }

    pub fn mark_saved(&mut self) {
        self.saved = self.state;
        self.open = false;
    }

    /// Marks the project as different from the saved one, for one that was
    /// restored after a crash.
    pub fn mark_unsaved(&mut self) {
        // No state ever gets this number.
        self.saved = u64::MAX;
    }

    /// Goes up with every change, also with undo and redo.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Works out a change without making it. `None` when it changes nothing.
    fn prepare(&self, edit: Edit) -> Result<Option<Ready>, EditError> {
        let renamed = match &edit {
            _ if self.project.languages.others.is_empty() => None,
            Edit::SetProp { .. }
            | Edit::SetEvent { .. }
            | Edit::UpdatePage { .. }
            | Edit::UpdateProject { .. } => Some(HashMap::new()),
            Edit::RenameVariable { from, to } | Edit::RenameSource { from, to } => {
                Some(HashMap::from([(from.clone(), clean_name(to))]))
            }
            Edit::RenameNode { page, node, name } => {
                let old = self.node(page, node)?.name.clone();
                Some(HashMap::from([(old, clean_name(name))]))
            }
            _ => None,
        };
        let ready = self.prepare_edit(edit)?;
        Ok(match (ready, renamed) {
            (Some(ready), Some(renamed)) => Some(self.with_translations(ready, &renamed)),
            (ready, _) => ready,
        })
    }

    /// Makes the translations follow a change of the texts.
    fn with_translations(&self, mut ready: Ready, renamed: &HashMap<String, String>) -> Ready {
        let mut after = self.project.clone();
        // Swapping twice puts the part back as it was.
        ready.part.swap(&mut after);
        let languages = after.languages.clone();
        language::follow(&self.project, &mut after, renamed);
        if after.languages == languages {
            ready.part.swap(&mut after);
        } else {
            ready.part = Part::Whole(Box::new(after));
        }
        ready
    }

    fn prepare_edit(&self, edit: Edit) -> Result<Option<Ready>, EditError> {
        match edit {
            Edit::InsertNode {
                page,
                parent,
                index,
                node,
            } => {
                let label = format!("Add {}", title(&node.kind));
                let node = self.adopted(node, &page)?;
                self.on_page(&page, label, None, |root| {
                    let id = node.id.clone();
                    insert(root, &parent, index, node)?;
                    Ok(Some(id))
                })
            }
            Edit::RemoveNode { page, node } => {
                let label = format!("Remove {}", self.title_of(&page, &node)?);
                self.on_page(&page, label, None, |root| {
                    let (_, next) = remove(root, &node)?;
                    Ok(Some(next))
                })
            }
            Edit::MoveNode {
                page,
                node,
                parent,
                index,
            } => {
                let label = format!("Move {}", self.title_of(&page, &node)?);
                self.on_page(&page, label, None, |root| {
                    let (from, at) = root.parent_of(&node).ok_or_else(|| {
                        EditError::NotAllowed("The page itself cannot be moved.".into())
                    })?;
                    let same_parent = from.id == parent;
                    let moving = &from.children[at];
                    if moving.find(&parent).is_some() {
                        return Err(EditError::NotAllowed(
                            "A component cannot be put inside itself.".into(),
                        ));
                    }
                    let index = index - usize::from(same_parent && index > at);
                    let (moved, _) = remove(root, &node)?;
                    insert(root, &parent, index, moved)?;
                    Ok(Some(node.clone()))
                })
            }
            Edit::DuplicateNode { page, node } => {
                let label = format!("Duplicate {}", self.title_of(&page, &node)?);
                let root = &self.page(&page)?.root;
                let (parent, index) = root.parent_of(&node).ok_or_else(|| {
                    EditError::NotAllowed("Duplicate the page in the list of pages.".into())
                })?;
                let (parent, copy) = (parent.id.clone(), parent.children[index].clone());
                let copy = self.adopted(copy, &page)?;
                self.on_page(&page, label, None, |root| {
                    let id = copy.id.clone();
                    insert(root, &parent, index + 1, copy)?;
                    Ok(Some(id))
                })
            }
            Edit::SetProp {
                page,
                node,
                key,
                value,
            } => {
                let old = self.node(&page, &node)?;
                if let Some(spec) = catalog::component(&old.kind) {
                    let prop = spec.prop(&key).ok_or_else(|| {
                        EditError::BadValue(format!("“{}” has no setting “{key}”.", spec.title))
                    })?;
                    if !prop.accepts(&value) {
                        return Err(EditError::BadValue(format!(
                            "This value does not fit “{}”.",
                            prop.title
                        )));
                    }
                }
                let typing = typing(
                    &format!("prop {page} {node} {key}"),
                    &old.prop(&key),
                    &value,
                );
                let label = format!("Change {}", title(&old.kind));
                self.on_node(&page, &node, label, typing, |node| {
                    node.props.insert(key, value);
                    Ok(())
                })
            }
            Edit::ClearProp { page, node, key } => {
                let label = format!("Reset {}", self.title_of(&page, &node)?);
                self.on_node(&page, &node, label, None, |node| {
                    node.props.remove(&key);
                    Ok(())
                })
            }
            Edit::SetLayout { page, node, layout } => {
                let old = self.node(&page, &node)?;
                let mut typing = typing(&format!("layout {page} {node}"), &old.layout, &layout);
                if let Some(typing) = &mut typing {
                    // A corner that is dragged often moves in one direction
                    // only; that is still the same drag.
                    if typing.field.ends_with("/width") || typing.field.ends_with("/height") {
                        typing.field = format!("size {page} {node}");
                        typing.continues = typing.numbers;
                    }
                }
                let label = format!("Lay out {}", title(&old.kind));
                self.on_node(&page, &node, label, typing, |node| {
                    node.layout = layout;
                    Ok(())
                })
            }
            Edit::SetEvent {
                page,
                node,
                event,
                actions,
            } => {
                let old = self.node(&page, &node)?;
                if let Some(spec) = catalog::component(&old.kind) {
                    if spec.event(&event).is_none() {
                        return Err(EditError::BadValue(format!(
                            "“{}” has no event “{event}”.",
                            spec.title
                        )));
                    }
                }
                let none = Vec::new();
                let before = old.events.get(&event).unwrap_or(&none);
                let typing = typing(&format!("event {page} {node} {event}"), before, &actions);
                let label = format!("Change the actions of {}", title(&old.kind));
                self.on_node(&page, &node, label, typing, |node| {
                    if actions.is_empty() {
                        node.events.remove(&event);
                    } else {
                        node.events.insert(event, actions);
                    }
                    Ok(())
                })
            }
            Edit::SetVisibleWhen { page, node, when } => {
                let old = self.node(&page, &node)?;
                let typing = typing(&format!("visible {page} {node}"), &old.visible_when, &when);
                let label = format!("Change when {} is visible", title(&old.kind));
                self.on_node(&page, &node, label, typing, |node| {
                    node.visible_when = when;
                    Ok(())
                })
            }
            Edit::SetEnabledWhen { page, node, when } => {
                let old = self.node(&page, &node)?;
                let typing = typing(&format!("enabled {page} {node}"), &old.enabled_when, &when);
                let label = format!("Change when {} can be used", title(&old.kind));
                self.on_node(&page, &node, label, typing, |node| {
                    node.enabled_when = when;
                    Ok(())
                })
            }
            Edit::RenameNode { page, node, name } => self.rename_node(&page, &node, &name),
            Edit::WrapNode { page, node, kind } => {
                let old = self.node(&page, &node)?;
                let mut wrapper = Node::new(&kind);
                wrapper.layout.width = old.layout.width;
                wrapper.layout.gap = 3.0;
                if kind == "card" {
                    wrapper.layout.padding = Edges::all(4.0);
                    wrapper.layout.width = Size::Fill;
                }
                let label = format!("Put {} in a {}", title(&old.kind), title(&kind));
                let mut wrapper = self.adopted(wrapper, &page)?;
                self.on_page(&page, label, None, |root| {
                    let (parent, index) = root.parent_of(&node).ok_or_else(|| {
                        EditError::NotAllowed("The page itself cannot be put in a box.".into())
                    })?;
                    let parent = parent.id.clone();
                    let (inner, _) = remove(root, &node)?;
                    let id = wrapper.id.clone();
                    allowed(&kind, &inner.kind)?;
                    wrapper.children = vec![inner];
                    insert(root, &parent, index, wrapper)?;
                    Ok(Some(id))
                })
            }
            Edit::UnwrapNode { page, node } => {
                let label = format!("Remove {} around its content", self.title_of(&page, &node)?);
                self.on_page(&page, label, None, |root| {
                    let (parent, index) = root.parent_of(&node).ok_or_else(|| {
                        EditError::NotAllowed("The page itself cannot be removed.".into())
                    })?;
                    let parent = parent.id.clone();
                    let (outer, next) = remove(root, &node)?;
                    let first = outer.children.first().map(|child| child.id.clone());
                    for (offset, child) in outer.children.into_iter().enumerate() {
                        insert(root, &parent, index + offset, child)?;
                    }
                    Ok(Some(first.unwrap_or(next)))
                })
            }
            Edit::AddPage { page, index } => self.add_page(page, index, "Add page"),
            Edit::DuplicatePage { page } => {
                let index = self.page_index(&page)?;
                let mut copy = self.project.pages[index].clone();
                copy.name = format!("{} copy", copy.name);
                self.add_page(copy, Some(index + 1), "Duplicate page")
            }
            Edit::RemovePage { page } => {
                let index = self.page_index(&page)?;
                if self.project.pages.len() == 1 {
                    return Err(EditError::LastPage);
                }
                let label = format!("Remove page {}", self.project.pages[index].name);
                self.on_whole(label, |project| {
                    project.pages.remove(index);
                    let next = project.pages[index.min(project.pages.len() - 1)].id.clone();
                    if project.start_page == page {
                        project.start_page = project.pages[0].id.clone();
                    }
                    Ok(Some(next))
                })
            }
            Edit::MovePage { page, index } => {
                let from = self.page_index(&page)?;
                let label = format!("Move page {}", self.project.pages[from].name);
                self.on_whole(label, |project| {
                    let moved = project.pages.remove(from);
                    let index = index - usize::from(index > from);
                    let index = index.min(project.pages.len());
                    project.pages.insert(index, moved);
                    Ok(Some(page))
                })
            }
            Edit::UpdatePage { page, settings } => {
                let index = self.page_index(&page)?;
                let old = &self.project.pages[index];
                let typing = typing(&format!("page {page}"), &PageSettings::of(old), &settings);
                let mut new = old.clone();
                let label = format!("Change page {}", old.name);
                new.name = settings.name;
                new.icon = settings.icon;
                new.in_menu = settings.in_menu;
                new.needs_sign_in = settings.needs_sign_in;
                new.roles = settings.roles;
                new.on_open = settings.on_open;
                self.page_ready(index, new, label, typing, None)
            }
            Edit::UpdateProject { settings } => {
                let old = ProjectSettings::of(&self.project);
                let typing = typing("project", &old, &settings);
                self.on_head("Change the application".into(), typing, |head| {
                    let settings = *settings;
                    head.id = settings.id;
                    head.name = settings.name;
                    head.version = settings.version;
                    head.icon = settings.icon;
                    head.theme = settings.theme;
                    head.window = settings.window;
                    head.start_page = settings.start_page;
                    head.navigation = settings.navigation;
                    head.currency = settings.currency;
                    head.sign_in = settings.sign_in;
                })
            }
            Edit::SetVariables { variables } => {
                let old = &self.project.variables;
                let secret = variables.iter().find(|variable| {
                    value_has_secret(&variable.name, &variable.initial) && !old.contains(variable)
                });
                if let Some(variable) = secret {
                    return Err(EditError::BadValue(format!(
                        "The start value of “{}” is a secret that everybody who gets the \
                         application can read. Leave it empty, and let the person enter it in an \
                         input.",
                        variable.name
                    )));
                }
                let typing = typing("variables", &self.project.variables, &variables);
                self.on_head("Change variables".into(), typing, |head| {
                    head.variables = variables;
                })
            }
            Edit::SetSources { sources } => {
                // Those a hand-edited file came with must not block other
                // changes; the checker tells about them.
                let old: Vec<_> = self
                    .project
                    .sources
                    .iter()
                    .flat_map(exposed_secrets)
                    .collect();
                let new = sources.iter().flat_map(exposed_secrets);
                if let Some(secret) = new.into_iter().find(|secret| !old.contains(secret)) {
                    return Err(EditError::BadValue(format!(
                        "{} {}",
                        secret.message, secret.fix
                    )));
                }
                let typing = typing("sources", &self.project.sources, &sources);
                self.on_head("Change data".into(), typing, |head| {
                    head.sources = sources;
                })
            }
            Edit::SetLanguages { languages } => {
                let typing = typing("languages", &self.project.languages, &languages);
                self.on_head("Change the languages".into(), typing, |head| {
                    head.languages = languages;
                })
            }
            Edit::RenameVariable { from, to } => {
                if self.project.variable(&from).is_none() {
                    return Err(EditError::NotFound(from));
                }
                let to = self.free_global_name(&from, &to)?;
                self.on_whole(format!("Rename {from}"), |project| {
                    rename_everywhere(
                        project,
                        &from,
                        &to,
                        PropEditor::Variable,
                        &|step| match step {
                            Step::SetVariable { variable, .. } => Some(variable),
                            _ => None,
                        },
                    );
                    for variable in &mut project.variables {
                        if variable.name == from {
                            variable.name.clone_from(&to);
                        }
                    }
                    Ok(None)
                })
            }
            Edit::RenameSource { from, to } => {
                if self.project.source(&from).is_none() {
                    return Err(EditError::NotFound(from));
                }
                let to = self.free_global_name(&from, &to)?;
                self.on_whole(format!("Rename {from}"), |project| {
                    rename_everywhere(project, &from, &to, PropEditor::Source, &Step::source_mut);
                    for source in &mut project.sources {
                        if source.name == from {
                            source.name.clone_from(&to);
                        }
                    }
                    if let Some(sign_in) = &mut project.sign_in {
                        if sign_in.source == from {
                            sign_in.source.clone_from(&to);
                        }
                    }
                    Ok(None)
                })
            }
        }
    }

    fn page_index(&self, id: &str) -> Result<usize, EditError> {
        self.project
            .pages
            .iter()
            .position(|page| page.id == id)
            .ok_or_else(|| EditError::NoPage(id.into()))
    }

    fn page(&self, id: &str) -> Result<&Page, EditError> {
        self.page_index(id).map(|index| &self.project.pages[index])
    }

    fn node(&self, page: &str, id: &str) -> Result<&Node, EditError> {
        self.page(page)?
            .root
            .find(id)
            .ok_or_else(|| EditError::NoNode(id.into()))
    }

    fn title_of(&self, page: &str, id: &str) -> Result<String, EditError> {
        self.node(page, id).map(|node| title(&node.kind))
    }

    /// Changes the components of one page. The function gives the component to
    /// select.
    fn on_page(
        &self,
        id: &str,
        label: String,
        typing: Option<Typing>,
        change: impl FnOnce(&mut Node) -> Result<Option<NodeId>, EditError>,
    ) -> Result<Option<Ready>, EditError> {
        let index = self.page_index(id)?;
        let mut page = self.project.pages[index].clone();
        let node = change(&mut page.root)?;
        self.page_ready(index, page, label, typing, node)
    }

    fn page_ready(
        &self,
        index: usize,
        page: Page,
        label: String,
        typing: Option<Typing>,
        node: Option<NodeId>,
    ) -> Result<Option<Ready>, EditError> {
        validate_page(&page)?;
        if page == self.project.pages[index] {
            return Ok(None);
        }
        let outcome = EditOutcome {
            changed: false,
            node,
            page: Some(page.id.clone()),
        };
        Ok(Some(Ready {
            part: Part::Page(index, Box::new(page)),
            label,
            typing,
            outcome,
        }))
    }

    fn on_node(
        &self,
        page: &str,
        id: &str,
        label: String,
        typing: Option<Typing>,
        change: impl FnOnce(&mut Node) -> Result<(), EditError>,
    ) -> Result<Option<Ready>, EditError> {
        self.on_page(page, label, typing, |root| {
            let node = root
                .find_mut(id)
                .ok_or_else(|| EditError::NoNode(id.into()))?;
            change(node)?;
            Ok(Some(id.into()))
        })
    }

    fn on_head(
        &self,
        label: String,
        typing: Option<Typing>,
        change: impl FnOnce(&mut Project),
    ) -> Result<Option<Ready>, EditError> {
        let before = clone_head(&self.project);
        let mut head = clone_head(&self.project);
        change(&mut head);
        validate_settings(&head)?;
        if self.project.page(&head.start_page).is_none() {
            return Err(EditError::NoPage(head.start_page));
        }
        if head == before {
            return Ok(None);
        }
        Ok(Some(Ready {
            part: Part::Head(Box::new(head)),
            label,
            typing,
            outcome: EditOutcome::default(),
        }))
    }

    /// Changes anything. The function gives the page to show.
    fn on_whole(
        &self,
        label: String,
        change: impl FnOnce(&mut Project) -> Result<Option<PageId>, EditError>,
    ) -> Result<Option<Ready>, EditError> {
        let mut project = self.project.clone();
        let page = change(&mut project)?;
        validate(&project)?;
        if project == self.project {
            return Ok(None);
        }
        Ok(Some(Ready {
            part: Part::Whole(Box::new(project)),
            label,
            typing: None,
            outcome: EditOutcome {
                changed: false,
                node: None,
                page,
            },
        }))
    }

    fn add_page(
        &self,
        mut page: Page,
        index: Option<usize>,
        verb: &str,
    ) -> Result<Option<Ready>, EditError> {
        if page.id.is_empty() {
            page.id = page_id_from(&page.name);
        }
        if !is_page_id(&page.id) {
            return Err(EditError::BadName(page.id));
        }
        if self.project.page(&page.id).is_some() {
            let stem: String = page.id.chars().take(50).collect();
            page.id = (2_u64..)
                .map(|number| format!("{stem}-{number}"))
                .find(|id| self.project.page(id).is_none())
                .unwrap_or(stem);
        }
        let mut names = self.global_names();
        let mut ids = self.all_ids();
        let (new_ids, new_names) = self.adopt(&mut page.root, &mut ids, &mut names);
        for action in &mut page.on_open {
            action.walk_mut(&mut |action| follow_id(&mut action.step, &new_ids));
        }
        walk::on_open_texts(&mut page, &mut walk::renamer(&new_names));
        let label = format!("{verb} {}", page.name);
        self.on_whole(label, |project| {
            let index = index.unwrap_or(usize::MAX).min(project.pages.len());
            let id = page.id.clone();
            project.pages.insert(index, page);
            Ok(Some(id))
        })
    }

    fn all_ids(&self) -> HashSet<String> {
        let mut ids = HashSet::new();
        for page in &self.project.pages {
            page.root.walk(&mut |node| {
                ids.insert(node.id.clone());
            });
        }
        ids
    }

    /// The names of variables and data sources; no component may have one.
    fn global_names(&self) -> HashSet<String> {
        let variables = self.project.variables.iter().map(|v| v.name.clone());
        let sources = self.project.sources.iter().map(|s| s.name.clone());
        variables.chain(sources).collect()
    }

    fn page_names(&self, page: &str) -> Result<HashSet<String>, EditError> {
        let mut names = self.global_names();
        self.page(page)?.root.walk(&mut |node| {
            names.insert(node.name.clone());
        });
        Ok(names)
    }

    /// Prepares components from the palette or the clipboard for a page.
    fn adopted(&self, mut node: Node, page: &str) -> Result<Node, EditError> {
        let mut names = self.page_names(page)?;
        let mut ids = self.all_ids();
        self.adopt(&mut node, &mut ids, &mut names);
        Ok(node)
    }

    /// Gives components free ids and names, and makes the formulas and actions
    /// among them follow. Returns the ids and the names that changed, old to
    /// new.
    fn adopt(
        &self,
        root: &mut Node,
        ids: &mut HashSet<String>,
        names: &mut HashSet<String>,
    ) -> (HashMap<String, String>, HashMap<String, String>) {
        // What each id and name became. When something hand-made has one twice,
        // the first one is meant, also when it could keep it.
        let mut new_ids = HashMap::new();
        let mut new_names = HashMap::new();
        root.walk_mut(&mut |node| {
            let old = node.id.clone();
            if old.is_empty() || ids.contains(&old) {
                node.id = self.new_id(ids);
            }
            new_ids.entry(old).or_insert_with(|| node.id.clone());
            ids.insert(node.id.clone());
            let wanted = if node.name.is_empty() {
                &node.kind
            } else {
                &node.name
            };
            let name = free_name(wanted, &|name| names.contains(name));
            let old = std::mem::replace(&mut node.name, name);
            new_names.entry(old).or_insert_with(|| node.name.clone());
            names.insert(node.name.clone());
        });
        for changed in [&mut new_ids, &mut new_names] {
            changed.retain(|old, new| !old.is_empty() && old != new);
        }
        if !new_names.is_empty() {
            walk::node_texts(root, &mut walk::renamer(&new_names));
        }
        if !new_ids.is_empty() {
            root.walk_mut(&mut |node| {
                for action in node.events.values_mut().flatten() {
                    action.walk_mut(&mut |action| follow_id(&mut action.step, &new_ids));
                }
            });
        }
        (new_ids, new_names)
    }

    /// Six letters and digits, enough that two copies of a project that are
    /// merged later hardly ever clash.
    fn new_id(&self, taken: &HashSet<String>) -> String {
        const SIGNS: &[u8] = b"abcdefghijkmnpqrstuvwxyz23456789";
        loop {
            // SplitMix64: small, and good enough for names.
            let mut bits = self.seed.get().wrapping_add(0x9E37_79B9_7F4A_7C15);
            self.seed.set(bits);
            bits = (bits ^ (bits >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            bits = (bits ^ (bits >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            bits ^= bits >> 31;
            let id: String = (0..6)
                .map(|place| SIGNS[(bits >> (place * 5)) as usize & 31] as char)
                .collect();
            if !taken.contains(&id) {
                return id;
            }
        }
    }

    fn rename_node(&self, page: &str, id: &str, typed: &str) -> Result<Option<Ready>, EditError> {
        let old = self.node(page, id)?.name.clone();
        let name = clean_name(typed);
        if name == old {
            return Ok(None);
        }
        if !is_name(&name) {
            return Err(EditError::BadName(typed.trim().into()));
        }
        if self.page_names(page)?.contains(&name) {
            return Err(EditError::NameTaken(name));
        }
        let index = self.page_index(page)?;
        let mut new = self.project.pages[index].clone();
        // With two components of the same name, which only a hand-edited file
        // has, it is not clear which one a formula means; leave those alone.
        let mut count = 0;
        new.root
            .walk(&mut |node| count += usize::from(node.name == old));
        if count == 1 && !old.is_empty() {
            let names = HashMap::from([(old.clone(), name.clone())]);
            walk::page_texts(&mut new, &mut walk::renamer(&names));
        }
        let typing = typing(&format!("name {page} {id}"), &old, &name);
        let label = format!("Rename {old}");
        if let Some(node) = new.root.find_mut(id) {
            node.name = name;
        }
        self.page_ready(index, new, label, typing, Some(id.into()))
    }

    /// Checks a new name for a variable or data source.
    fn free_global_name(&self, from: &str, typed: &str) -> Result<String, EditError> {
        let name = clean_name(typed);
        if name == from {
            return Ok(name);
        }
        if !is_name(&name) {
            return Err(EditError::BadName(typed.trim().into()));
        }
        let mut taken = self.global_names();
        for page in &self.project.pages {
            page.root.walk(&mut |node| {
                taken.insert(node.name.clone());
            });
        }
        if taken.contains(&name) {
            return Err(EditError::NameTaken(name));
        }
        Ok(name)
    }
}

fn title(kind: &str) -> String {
    catalog::component(kind).map_or_else(|| kind.to_string(), |spec| spec.title.to_string())
}

fn allowed(parent: &str, child: &str) -> Result<(), EditError> {
    catalog::fits(parent, child).map_err(EditError::NotAllowed)
}

fn insert(root: &mut Node, parent: &str, index: usize, node: Node) -> Result<(), EditError> {
    let parent = root
        .find_mut(parent)
        .ok_or_else(|| EditError::NoNode(parent.into()))?;
    allowed(&parent.kind, &node.kind)?;
    let index = index.min(parent.children.len());
    parent.children.insert(index, node);
    Ok(())
}

/// Takes a component out. Also gives the one to select instead: the next, the
/// previous, or the parent.
fn remove(root: &mut Node, id: &str) -> Result<(Node, NodeId), EditError> {
    if root.id == id {
        return Err(EditError::NotAllowed(
            "The page itself cannot be removed here.".into(),
        ));
    }
    let (parent, index) = root
        .parent_of(id)
        .map(|(parent, index)| (parent.id.clone(), index))
        .ok_or_else(|| EditError::NoNode(id.into()))?;
    let parent = root
        .find_mut(&parent)
        .ok_or_else(|| EditError::NoNode(id.into()))?;
    let node = parent.children.remove(index);
    let last = parent.children.len().saturating_sub(1);
    let next = parent
        .children
        .get(index.min(last))
        .map_or_else(|| parent.id.clone(), |next| next.id.clone());
    Ok((node, next))
}

fn follow_id(step: &mut Step, new_ids: &HashMap<String, String>) {
    if let Some(id) = step.node_mut() {
        if let Some(new) = new_ids.get(id) {
            id.clone_from(new);
        }
    }
}

/// Renames in formulas, in props that hold such a name, and in actions.
fn rename_everywhere(
    project: &mut Project,
    from: &str,
    to: &str,
    editor: PropEditor,
    in_step: &dyn Fn(&mut Step) -> Option<&mut String>,
) {
    let names = HashMap::from([(from.to_string(), to.to_string())]);
    let mut renamer = walk::renamer(&names);
    for source in &mut project.sources {
        walk::source_texts(source, &mut renamer);
    }
    for variable in &mut project.variables {
        let place = walk::TextPlace {
            node: None,
            spot: walk::Spot::Variable(variable.name.clone()),
            per_row: false,
            in_action: false,
        };
        walk::value_texts(&mut variable.initial, false, &place, &mut renamer);
    }
    let rename = |action: &mut Action| {
        if let Some(name) = in_step(&mut action.step) {
            if name == from {
                *name = to.to_string();
            }
        }
    };
    for page in &mut project.pages {
        walk::page_texts(page, &mut renamer);
        for action in &mut page.on_open {
            action.walk_mut(&mut |action| rename(action));
        }
        page.root.walk_mut(&mut |node| {
            for action in node.events.values_mut().flatten() {
                action.walk_mut(&mut |action| rename(action));
            }
            let Some(spec) = catalog::component(&node.kind) else {
                return;
            };
            for (key, value) in &mut node.props {
                let holds_name = spec.prop(key).is_some_and(|prop| prop.editor == editor);
                if holds_name && value.as_text() == Some(from) {
                    *value = Value::text(to);
                }
            }
        });
    }
}

/// Compares the old and new form of something that is being edited. `None`
/// when more than one field changed, unless all of them are numbers, as when
/// a corner is dragged.
fn typing<T: Serialize + ?Sized>(what: &str, old: &T, new: &T) -> Option<Typing> {
    let old = serde_json::to_value(old).ok()?;
    let new = serde_json::to_value(new).ok()?;
    let mut changes = Vec::new();
    differences(&old, &new, &mut String::new(), &mut changes);
    let numbers = changes.iter().all(|change| change.number);
    if changes.is_empty() || (changes.len() > 1 && !numbers) {
        return None;
    }
    let fields: Vec<&str> = changes.iter().map(|change| change.path.as_str()).collect();
    Some(Typing {
        field: format!("{what} {}", fields.join(" ")),
        continues: changes.iter().all(|change| change.continues),
        numbers,
    })
}

struct Change {
    path: String,
    number: bool,
    continues: bool,
}

fn differences(old: &Json, new: &Json, path: &mut String, found: &mut Vec<Change>) {
    if old == new {
        return;
    }
    let length = path.len();
    match (old, new) {
        (Json::Object(a), Json::Object(b)) => {
            // Defaults are left out of the JSON, so a missing field is one that
            // starts or stops being different.
            let added = b.keys().filter(|key| !a.contains_key(*key));
            for key in a.keys().chain(added) {
                path.push('/');
                path.push_str(key);
                let side = |fields: &serde_json::Map<String, Json>| {
                    fields.get(key).cloned().unwrap_or(Json::Null)
                };
                differences(&side(a), &side(b), path, found);
                path.truncate(length);
            }
            return;
        }
        (Json::Array(a), Json::Array(b)) if a.len() == b.len() => {
            for (index, (a, b)) in a.iter().zip(b).enumerate() {
                path.push('/');
                path.push_str(&index.to_string());
                differences(a, b, path, found);
                path.truncate(length);
            }
            return;
        }
        _ => {}
    }
    let number = old.is_number() && new.is_number();
    let continues = match (old, new) {
        (Json::String(a), Json::String(b)) => is_typed(a, b),
        _ => number,
    };
    found.push(Change {
        path: path.clone(),
        number: new.is_number(),
        continues,
    });
}

/// Whether one text becomes the other by only adding or only removing
/// characters in one place. Choosing another option hardly ever looks so.
fn is_typed(old: &str, new: &str) -> bool {
    let start = old
        .bytes()
        .zip(new.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    let most = old.len().min(new.len()) - start;
    let end = old
        .bytes()
        .rev()
        .zip(new.bytes().rev())
        .take(most)
        .take_while(|(a, b)| a == b)
        .count();
    start + end == old.len().min(new.len())
}

#[cfg(test)]
mod tests;
