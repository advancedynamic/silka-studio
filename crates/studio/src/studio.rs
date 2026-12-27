//! Everything the Studio knows while it runs: the open project, what is
//! selected, and how the window is arranged.
//!
//! The [`Editor`] is not itself in a signal: it is large, and most of it stays
//! the same after a change. A counter is, and every part of the window that
//! shows the project reads that counter.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::BTreeSet;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use silka::core::signals::{Runtime, Signal};
use silka::core::task::Tasks;
use silka::core::tree::ViewTag;
use silka::widgets::command_palette::PaletteState;
use silka::widgets::design_surface::{Insertion, SurfaceHandle};
use silka::widgets::drag_drop::DragState;
use silka::widgets::{toast, ToastState, ToastTone};
use studio_model::catalog;
use studio_model::check::{check_folder, Problem, Severity};
use studio_model::document::{Node, NodeId, Page, PageId, Project};
use studio_model::editor::{Edit, EditOutcome, Editor};

use crate::actions::ActionsState;
use crate::assistant::AssistantState;
use crate::build_dialog::BuildState;
use crate::canvas::CanvasState;
use crate::data::DataState;
use crate::dialogs::Dialog;
use crate::files::{Disk, Request};
use crate::git::HistoryState;
use crate::languages::LanguagesState;
use crate::popup::Popup;
use crate::preview::PreviewState;
use crate::settings::Settings;

/// The tabs of the left area.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LeftTab {
    #[default]
    Components,
    Layers,
    Pages,
}

/// The tabs of the right area.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RightTab {
    #[default]
    Properties,
    Layout,
    Actions,
}

/// The tabs of the area below the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BottomTab {
    #[default]
    Problems,
    /// What the running application does.
    Preview,
    Data,
    History,
}

/// The size a page is shown at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Device {
    /// As large as the window of the application.
    #[default]
    Window,
    Laptop,
    Smallest,
    Desktop,
}

impl Device {
    pub const ALL: [Self; 4] = [Self::Window, Self::Smallest, Self::Laptop, Self::Desktop];

    pub fn title(self) -> &'static str {
        match self {
            Self::Window => "Window",
            Self::Smallest => "Smallest window",
            Self::Laptop => "Laptop",
            Self::Desktop => "Desktop",
        }
    }

    pub fn size(self, project: &Project) -> (f32, f32) {
        let window = &project.window;
        match self {
            Self::Window => (window.width as f32, window.height as f32),
            Self::Smallest => (window.min_width as f32, window.min_height as f32),
            Self::Laptop => (1280.0, 800.0),
            Self::Desktop => (1920.0, 1080.0),
        }
    }
}

/// What is being dragged.
#[derive(Debug, Clone, PartialEq)]
pub enum Carried {
    New(&'static str),
    Nodes(Vec<NodeId>),
    Page(PageId),
}

/// Text in a field that the model could not take as it is, or that it would
/// write in another way: `1.` while `1.5` is being typed.
#[derive(Debug, Clone, PartialEq)]
pub struct Draft {
    pub field: String,
    pub text: String,
    pub error: Option<String>,
    revision: u64,
}

/// Where the Studio keeps its own files, and where it proposes to put projects.
#[derive(Debug, Clone)]
pub struct Places {
    pub data: PathBuf,
    pub projects: PathBuf,
}

impl Places {
    /// The places of the person using this computer.
    pub fn of_user() -> Self {
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map_or_else(std::env::temp_dir, PathBuf::from);
        let data = silka::platform::FileStore::for_app("Silka Studio");
        let data = data
            .path()
            .parent()
            .map_or_else(|| home.join(".silka-studio"), PathBuf::from);
        Self {
            data,
            projects: home.join("Documents").join("Silka projects"),
        }
    }
}

#[derive(Clone)]
pub struct Studio(Rc<State>);

pub struct State {
    pub(crate) tasks: OnceCell<Tasks>,
    pub(crate) places: Places,
    editor: RefCell<Option<Editor>>,
    /// Goes up with every change of the open project.
    pub revision: Signal<u64>,
    pub folder: Signal<Option<PathBuf>>,
    pub(crate) disk: RefCell<Disk>,
    /// Goes up when another project is opened, so a late task can tell.
    pub(crate) session: Cell<u64>,
    pub(crate) recovery_planned: Cell<bool>,
    /// How long to wait before unsaved work is written to the recovery file.
    pub autosave_after: Cell<Duration>,

    pub page: Signal<PageId>,
    /// In the order in which they were chosen; the last is the main one.
    pub selection: Signal<Vec<NodeId>>,
    pub hovered: Signal<Option<NodeId>>,
    pub target: Signal<Option<Insertion>>,
    pub draft: Signal<Option<Draft>>,
    /// The key of the last change to several components at once, with the
    /// revision it gave.
    typing: RefCell<Option<(String, u64)>>,

    pub left_tab: Signal<LeftTab>,
    pub right_tab: Signal<RightTab>,
    pub bottom_tab: Signal<BottomTab>,
    pub zoom: Signal<f32>,
    /// The zoom follows the room there is for the page.
    pub fit: Signal<bool>,
    pub device: Signal<Device>,
    pub settings: Signal<Settings>,
    /// Closed branches of the layers.
    pub closed: Signal<BTreeSet<NodeId>>,
    /// Closed sections of the inspector, by name.
    pub folded: Signal<BTreeSet<String>>,
    /// The component or page whose name is being typed, and the text.
    pub renaming: Signal<Option<(String, String)>>,
    /// What the palette is searched for.
    pub search: Signal<String>,
    /// The property the pointer is on: its title and what it does.
    pub help: Signal<Option<(String, String)>>,

    /// The tooltip that is open: its words and what it belongs to.
    pub(crate) tip: Signal<Option<(String, silka::paint::Rect)>>,

    pub dialog: Signal<Option<Dialog>>,
    pub popup: Signal<Popup>,
    pub palette: PaletteState,
    pub toasts: ToastState,
    pub drag: DragState,
    pub surface: SurfaceHandle,
    pub(crate) requests: RefCell<Vec<Request>>,
    pub(crate) focus: RefCell<Option<ViewTag>>,
    pub(crate) text_command: Cell<Option<TextCommand>>,
    /// A text field has the keyboard, so copy and paste are about its text.
    pub(crate) typing_text: Cell<bool>,
    clipboard: RefCell<Vec<Node>>,
    problems: RefCell<Option<(u64, Rc<Vec<Problem>>)>>,
    /// What the window shows of the problems. It is worked out away from the
    /// window and can be a moment behind.
    pub found: Signal<Rc<Vec<Problem>>>,
    checking: Cell<Checking>,

    // What the parts of the window that have a module of their own remember.
    pub actions: ActionsState,
    pub assistant: AssistantState,
    pub build: BuildState,
    pub canvas: CanvasState,
    pub data: DataState,
    pub history: HistoryState,
    pub languages: LanguagesState,
    pub preview: PreviewState,
    pub(crate) exit: RefCell<Rc<dyn Fn()>>,
}

/// Whether the project is being looked through for problems.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Checking {
    #[default]
    Idle,
    Busy,
    /// It changed again meanwhile.
    Again,
}

/// Copy, cut or paste in the text field that has the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextCommand {
    Copy,
    Cut,
    Paste,
}

impl Deref for Studio {
    type Target = State;

    fn deref(&self) -> &State {
        &self.0
    }
}

impl Studio {
    pub fn new(rt: &Runtime, places: Places) -> Self {
        let settings = Settings::load(&places.data);
        let assistant = AssistantState::new(rt, &places.data);
        Self(Rc::new(State {
            tasks: OnceCell::new(),
            places,
            editor: RefCell::new(None),
            revision: rt.signal(0),
            folder: rt.signal(None),
            disk: RefCell::default(),
            session: Cell::new(0),
            recovery_planned: Cell::new(false),
            autosave_after: Cell::new(Duration::from_secs(3)),
            page: rt.signal(PageId::new()),
            selection: rt.signal(Vec::new()),
            hovered: rt.signal(None),
            target: rt.signal(None),
            draft: rt.signal(None),
            typing: RefCell::new(None),
            left_tab: rt.signal(LeftTab::default()),
            right_tab: rt.signal(RightTab::default()),
            bottom_tab: rt.signal(BottomTab::default()),
            zoom: rt.signal(1.0),
            fit: rt.signal(true),
            device: rt.signal(Device::default()),
            settings: rt.signal(settings),
            closed: rt.signal(BTreeSet::new()),
            folded: rt.signal(BTreeSet::new()),
            renaming: rt.signal(None),
            search: rt.signal(String::new()),
            help: rt.signal(None),
            tip: rt.signal(None),
            dialog: rt.signal(None),
            popup: rt.signal(Popup::default()),
            palette: PaletteState::new(rt),
            toasts: ToastState::new(rt),
            drag: DragState::new(rt),
            surface: SurfaceHandle::new(),
            requests: RefCell::default(),
            focus: RefCell::new(None),
            text_command: Cell::new(None),
            typing_text: Cell::new(false),
            clipboard: RefCell::default(),
            problems: RefCell::new(None),
            found: rt.signal(Rc::default()),
            checking: Cell::default(),
            actions: ActionsState::new(rt),
            assistant,
            build: BuildState::new(rt),
            canvas: CanvasState::new(rt),
            data: DataState::new(rt),
            languages: LanguagesState::new(rt),
            history: HistoryState::new(rt),
            preview: PreviewState::new(rt),
            exit: RefCell::new(Rc::new(|| {})),
        }))
    }

    /// What to do when the window has to close because the user said so.
    pub fn on_exit(&self, f: impl Fn() + 'static) {
        *self.exit.borrow_mut() = Rc::new(f);
    }

    // -- the project --------------------------------------------------------

    /// Whether a project is open. Read in a view, that view follows it.
    pub fn is_open(&self) -> bool {
        self.revision.get();
        self.editor.borrow().is_some()
    }

    /// Reads the open project; the view this is called in follows its changes.
    pub fn read<R>(&self, f: impl FnOnce(&Project) -> R) -> Option<R> {
        self.revision.get();
        self.peek(f)
    }

    /// Reads the open project without following it.
    pub fn peek<R>(&self, f: impl FnOnce(&Project) -> R) -> Option<R> {
        self.editor.borrow().as_ref().map(|e| f(e.project()))
    }

    /// Reads the page that is shown.
    pub fn read_page<R>(&self, f: impl FnOnce(&Project, &Page) -> R) -> Option<R> {
        let id = self.page.get();
        self.read(|project| project.page(&id).map(|page| f(project, page)))
            .flatten()
    }

    pub fn peek_page<R>(&self, f: impl FnOnce(&Project, &Page) -> R) -> Option<R> {
        let id = self.page.peek();
        self.peek(|project| project.page(&id).map(|page| f(project, page)))
            .flatten()
    }

    pub(crate) fn with_editor<R>(&self, f: impl FnOnce(&mut Editor) -> R) -> Option<R> {
        self.editor.borrow_mut().as_mut().map(f)
    }

    pub fn is_dirty(&self) -> bool {
        self.revision.get();
        self.peek_dirty()
    }

    pub(crate) fn peek_dirty(&self) -> bool {
        self.editor.borrow().as_ref().is_some_and(Editor::is_dirty)
    }

    pub fn undo_label(&self) -> Option<String> {
        self.with_editor(|e| e.undo_label().map(str::to_string))?
    }

    pub fn redo_label(&self) -> Option<String> {
        self.with_editor(|e| e.redo_label().map(str::to_string))?
    }

    /// Puts another project in the window, or none.
    pub(crate) fn show(&self, editor: Option<Editor>, folder: Option<PathBuf>) {
        let page = editor.as_ref().map(|e| e.project().start_page.clone());
        *self.editor.borrow_mut() = editor;
        *self.problems.borrow_mut() = None;
        *self.typing.borrow_mut() = None;
        self.session.set(self.session.get() + 1);
        self.folder.set(folder);
        self.page.set(page.unwrap_or_default());
        self.selection.set(Vec::new());
        self.hovered.set(None);
        self.target.set(None);
        self.draft.set(None);
        self.renaming.set(None);
        self.help.set(None);
        self.search.set(String::new());
        self.closed.set(BTreeSet::new());
        self.popup.set(Popup::default());
        self.assistant_starts_over();
        self.bump();
        self.focus_on(if self.editor.borrow().is_some() {
            "canvas"
        } else {
            "start"
        });
    }

    fn bump(&self) {
        self.revision.update(|n| *n += 1);
        self.look_for_problems();
    }

    /// Looking through a large project takes longer than a key press may, so it
    /// happens on another thread, and once for changes that follow each other
    /// quickly.
    fn look_for_problems(&self) {
        let (Some(project), Some(folder)) = (self.peek(Project::clone), self.folder.peek()) else {
            self.found.set(Rc::default());
            if self.checking.get() != Checking::Idle {
                // What is on its way belongs to a project that was closed.
                self.checking.set(Checking::Again);
            }
            return;
        };
        let Some(tasks) = self.tasks.get() else {
            self.found.set(Rc::new(notable(&project, &folder)));
            return;
        };
        if self.checking.get() != Checking::Idle {
            self.checking.set(Checking::Again);
            return;
        }
        self.checking.set(Checking::Busy);
        let studio = self.clone();
        tasks.spawn_blocking(
            move |_| notable(&project, &folder),
            move |found| {
                let again = studio.checking.replace(Checking::Idle) == Checking::Again;
                if again {
                    studio.look_for_problems();
                } else {
                    studio.found.set_if_changed(Rc::new(found));
                }
            },
        );
    }

    /// Something about the project changed that is not an edit, such as saving.
    pub(crate) fn refresh(&self) {
        self.bump();
    }

    // -- changes ------------------------------------------------------------

    /// Every change of the project comes through here or [`Studio::edit_all`].
    pub fn edit(&self, edit: Edit) -> Option<EditOutcome> {
        let result = self.with_editor(|e| e.apply(edit))?;
        self.finish(result.map_err(|error| error.to_string()))
    }

    /// Several changes that are undone together.
    pub fn edit_all(
        &self,
        label: impl Into<String>,
        edits: impl IntoIterator<Item = Edit>,
    ) -> Option<EditOutcome> {
        self.finish_typing();
        let result = self.with_editor(|e| e.apply_all(label, edits))?;
        self.finish(result.map_err(|error| error.to_string()))
    }

    /// The same as [`Studio::edit_all`] for a field with the name `field` that
    /// is still being typed in: the whole word becomes one step to undo.
    pub fn edit_typing(
        &self,
        field: &str,
        label: &str,
        mut edits: Vec<Edit>,
    ) -> Result<(), String> {
        if edits.len() < 2 {
            let Some(edit) = edits.pop() else {
                return Ok(());
            };
            let result = self.with_editor(|e| e.apply(edit));
            return self.finish_quietly(result);
        }
        let result = self.with_editor(|e| {
            let last = self.typing.borrow_mut().take();
            let continues = last == Some((field.to_string(), e.revision()));
            if continues {
                e.undo();
            }
            let result = e.apply_all(label, edits);
            if result.is_ok() {
                *self.typing.borrow_mut() = Some((field.to_string(), e.revision()));
            } else if continues {
                e.redo();
            }
            result
        });
        self.finish_quietly(result)
    }

    fn finish_quietly(
        &self,
        result: Option<Result<EditOutcome, studio_model::editor::EditError>>,
    ) -> Result<(), String> {
        match result {
            Some(Ok(_)) => {
                self.changed();
                Ok(())
            }
            Some(Err(error)) => Err(error.to_string()),
            None => Ok(()),
        }
    }

    fn finish(&self, result: Result<EditOutcome, String>) -> Option<EditOutcome> {
        match result {
            Ok(outcome) => {
                if outcome.changed {
                    if let Some(page) = &outcome.page {
                        self.page.set_if_changed(page.clone());
                    }
                    if let Some(node) = &outcome.node {
                        self.selection.set_if_changed(vec![node.clone()]);
                    }
                    self.changed();
                }
                Some(outcome)
            }
            Err(error) => {
                self.say(ToastTone::Warning, error);
                None
            }
        }
    }

    fn changed(&self) {
        self.prune();
        self.bump();
        self.plan_recovery();
    }

    /// Forgets what is no longer there.
    fn prune(&self) {
        let (page, gone) = {
            let editor = self.editor.borrow();
            let Some(project) = editor.as_ref().map(Editor::project) else {
                return;
            };
            let id = self.page.peek();
            let page = project
                .page(&id)
                .or_else(|| project.page(&project.start_page))
                .or(project.pages.first());
            let Some(page) = page else { return };
            let gone = |id: &NodeId| page.root.find(id).is_none();
            let selection: Vec<_> = self.selection.peek();
            (
                page.id.clone(),
                selection.into_iter().filter(gone).collect::<Vec<_>>(),
            )
        };
        self.page.set_if_changed(page);
        if !gone.is_empty() {
            self.selection
                .update(|list| list.retain(|id| !gone.contains(id)));
        }
    }

    pub fn finish_typing(&self) {
        *self.typing.borrow_mut() = None;
        self.with_editor(Editor::finish_typing);
    }

    pub fn undo(&self) {
        self.step_back(Editor::undo);
    }

    pub fn redo(&self) {
        self.step_back(Editor::redo);
    }

    /// Undoes or redoes, and shows what that changed: on the page it is on and
    /// selected. Otherwise something changes that nobody sees.
    fn step_back(&self, step: fn(&mut Editor) -> bool) {
        self.finish_typing();
        let Some(before) = self.peek(Project::clone) else {
            return;
        };
        if self.with_editor(step) != Some(true) {
            return;
        }
        let shown = self.page.peek();
        let place = self.peek(|after| {
            let mut changed = after
                .pages
                .iter()
                .filter(|page| before.page(&page.id) != Some(page));
            let own = changed.clone().find(|page| page.id == shown);
            let page = own.or_else(|| changed.next())?;
            let old = before.page(&page.id).map(|old| &old.root);
            Some((page.id.clone(), changed_nodes(old, &page.root)))
        });
        if let Some((page, nodes)) = place.flatten() {
            self.open_page(&page);
            if !nodes.is_empty() {
                self.select(nodes);
            }
        }
        self.draft.set(None);
        self.changed();
    }

    /// Text typed in the field `field`. `apply` changes the project, or says
    /// what is wrong with the text; either way the field shows what was typed.
    pub fn typed(&self, field: &str, text: &str, apply: impl FnOnce() -> Result<(), String>) {
        if self
            .draft
            .peek_with(|d| d.as_ref().is_some_and(|d| d.field != field))
        {
            self.finish_typing();
        }
        let error = apply().err();
        self.draft.set(Some(Draft {
            field: field.to_string(),
            text: text.to_string(),
            error,
            revision: self.revision.peek(),
        }));
    }

    /// The text a field shows, and what is wrong with it.
    pub fn draft_of(&self, field: &str, saved: String) -> (String, Option<String>) {
        let revision = self.revision.get();
        self.draft.with(|draft| match draft {
            Some(d) if d.field == field && d.revision == revision => {
                (d.text.clone(), d.error.clone())
            }
            _ => (saved, None),
        })
    }

    // -- selection ----------------------------------------------------------

    pub fn select(&self, nodes: Vec<NodeId>) {
        if self.selection.peek_with(|old| *old != nodes) {
            self.finish_typing();
            self.draft.set(None);
            self.selection.set(nodes);
        }
    }

    /// Adds a component to the selection, or takes it out.
    pub fn toggle_selected(&self, node: &NodeId) {
        let mut nodes = self.selection.peek();
        match nodes.iter().position(|id| id == node) {
            Some(at) => {
                nodes.remove(at);
            }
            None => nodes.push(node.clone()),
        }
        self.select(nodes);
    }

    pub fn open_page(&self, page: &PageId) {
        if self.page.peek_with(|p| p != page) {
            self.select(Vec::new());
            self.hovered.set(None);
            self.page.set(page.clone());
        }
    }

    /// Shows a component, wherever it is.
    pub fn go_to(&self, page: Option<&PageId>, node: Option<&NodeId>) {
        if let Some(page) = page {
            self.open_page(page);
        }
        if let Some(node) = node {
            let path = self.peek_page(|_, page| {
                page.root
                    .path_to(node)
                    .iter()
                    .map(|n| n.id.clone())
                    .collect::<Vec<_>>()
            });
            self.closed
                .update(|closed| closed.retain(|id| !path.iter().flatten().any(|p| p == id)));
            self.select(vec![node.clone()]);
        }
    }

    /// The selected components in the order of the page, without the page
    /// itself and without what is inside another selected component.
    pub fn selected_roots(&self) -> Vec<NodeId> {
        let selection = self.selection.peek();
        fn collect(node: &Node, selection: &[NodeId], out: &mut Vec<NodeId>) {
            for child in &node.children {
                if selection.contains(&child.id) {
                    out.push(child.id.clone());
                } else {
                    collect(child, selection, out);
                }
            }
        }
        self.peek_page(|_, page| {
            let mut out = Vec::new();
            collect(&page.root, &selection, &mut out);
            out
        })
        .unwrap_or_default()
    }

    /// Selects everything next to the selected component.
    pub fn select_all(&self) {
        let main = self.selection.peek().last().cloned();
        let nodes = self.peek_page(|_, page| {
            let parent = main
                .and_then(|id| page.root.parent_of(&id))
                .map_or(&page.root, |(parent, _)| parent);
            parent.children.iter().map(|c| c.id.clone()).collect()
        });
        self.select(nodes.unwrap_or_default());
    }

    // -- components ---------------------------------------------------------

    /// Whether `kind` may be added to `parent`.
    pub(crate) fn takes(parent: &Node, kind: &str) -> bool {
        let full = catalog::component(&parent.kind)
            .and_then(|spec| spec.max_children)
            .is_some_and(|max| parent.children.len() >= max);
        !full && catalog::fits(&parent.kind, kind).is_ok()
    }

    /// Where a new component goes when it is not dropped somewhere: into the
    /// selected container, else after the selected component, else at the end
    /// of the page.
    pub fn place_for(&self, kind: &str, inside: bool) -> Option<(NodeId, usize)> {
        let main = self.selection.peek().last().cloned();
        self.peek_page(|_, page| {
            let path = main.map(|id| page.root.path_to(&id)).unwrap_or_default();
            if let Some(own) = path.last().filter(|n| inside && Self::takes(n, kind)) {
                return Some((own.id.clone(), own.children.len()));
            }
            for pair in path.windows(2).rev() {
                let (parent, child) = (pair[0], pair[1]);
                if Self::takes(parent, kind) {
                    let at = parent.children.iter().position(|c| c.id == child.id)?;
                    return Some((parent.id.clone(), at + 1));
                }
            }
            Self::takes(&page.root, kind).then(|| (page.root.id.clone(), page.root.children.len()))
        })
        .flatten()
    }

    /// Adds a component from the palette by itself.
    pub fn insert_kind(&self, kind: &str) {
        match self.place_for(kind, true) {
            Some((parent, index)) => self.insert_kind_at(kind, parent, index),
            None => {
                let why = self
                    .peek_page(|_, page| catalog::fits(&page.root.kind, kind).err())
                    .flatten();
                self.say(
                    ToastTone::Warning,
                    why.unwrap_or_else(|| "There is no room for it here.".into()),
                );
            }
        }
    }

    pub fn insert_kind_at(&self, kind: &str, parent: NodeId, index: usize) {
        let Some(spec) = catalog::component(kind) else {
            return;
        };
        self.finish_typing();
        self.edit(Edit::InsertNode {
            page: self.page.peek(),
            parent,
            index,
            node: spec.sample(),
        });
    }

    /// Moves components to a place that was pointed at. `index` counts the
    /// components as they are now, also the ones that move.
    pub fn move_nodes(&self, nodes: &[NodeId], parent: &NodeId, index: usize) {
        let page = self.page.peek();
        let Some(project) = self.peek(Project::clone) else {
            return;
        };
        // Tried out on a copy, because where the second one goes depends on
        // where the first one ended up.
        let mut trial = Editor::new(project);
        let (mut edits, mut parent, mut index) = (Vec::new(), parent.clone(), index);
        for node in nodes {
            let edit = Edit::MoveNode {
                page: page.clone(),
                node: node.clone(),
                parent: parent.clone(),
                index,
            };
            if let Err(error) = trial.apply(edit.clone()) {
                self.say(ToastTone::Warning, error.to_string());
                return;
            }
            edits.push(edit);
            let next = trial
                .project()
                .page(&page)
                .and_then(|p| p.root.parent_of(node))
                .map(|(parent, at)| (parent.id.clone(), at + 1));
            if let Some(next) = next {
                (parent, index) = next;
            }
        }
        let kept = nodes.to_vec();
        let label = if nodes.len() == 1 {
            "Move component".to_string()
        } else {
            format!("Move {} components", nodes.len())
        };
        self.edit_all(label, edits);
        self.select(kept);
    }

    /// One place up or down among its neighbours.
    pub fn nudge(&self, down: bool) {
        if let Some((nodes, parent, to)) = self.nudge_place(down) {
            self.move_nodes(&nodes, &parent, to);
        }
    }

    fn nudge_place(&self, down: bool) -> Option<(Vec<NodeId>, NodeId, usize)> {
        let nodes = self.selected_roots();
        let end = if down { nodes.last() } else { nodes.first() }?;
        let (parent, to) = self
            .peek_page(|_, page| {
                let (parent, at) = page.root.parent_of(end)?;
                let to = if down {
                    // Counted with the component still in its place.
                    (at + 1 < parent.children.len()).then_some(at + 2)
                } else {
                    at.checked_sub(1)
                }?;
                Some((parent.id.clone(), to))
            })
            .flatten()?;
        Some((nodes, parent, to))
    }

    fn copies(&self) -> Vec<Node> {
        let nodes = self.selected_roots();
        self.peek_page(|_, page| {
            nodes
                .iter()
                .filter_map(|id| page.root.find(id).cloned())
                .collect()
        })
        .unwrap_or_default()
    }

    pub fn copy(&self) {
        let nodes = self.copies();
        if !nodes.is_empty() {
            *self.clipboard.borrow_mut() = nodes;
        }
    }

    pub fn can_paste(&self) -> bool {
        !self.clipboard.borrow().is_empty()
    }

    pub fn cut(&self) {
        self.copy();
        self.delete("Cut");
    }

    pub fn paste(&self) {
        let nodes = self.clipboard.borrow().clone();
        // A copy of the selected container goes next to it, not into it.
        let own = nodes
            .iter()
            .any(|n| self.selection.peek_with(|s| s.contains(&n.id)));
        self.insert_copies("Paste", nodes, !own);
    }

    pub fn duplicate(&self) {
        let nodes = self.copies();
        self.insert_copies("Duplicate", nodes, false);
    }

    fn insert_copies(&self, label: &str, nodes: Vec<Node>, inside: bool) {
        let Some(first) = nodes.first() else { return };
        let Some((parent, mut index)) = self.place_for(&first.kind, inside) else {
            self.say(
                ToastTone::Warning,
                "It does not fit here. Select another place first.",
            );
            return;
        };
        let page = self.page.peek();
        if !inside {
            // After the last of the selected ones, which is where a person
            // looks for the copies.
            let roots = self.selected_roots();
            let last = self.peek_page(|_, page| {
                let (own, at) = page.root.parent_of(roots.last()?)?;
                (own.id == parent).then_some(at + 1)
            });
            index = last.flatten().unwrap_or(index);
        }
        let count = nodes.len();
        let edits = nodes
            .into_iter()
            .enumerate()
            .map(|(i, node)| Edit::InsertNode {
                page: page.clone(),
                parent: parent.clone(),
                index: index + i,
                node,
            });
        if self.edit_all(label, edits).is_some_and(|o| o.changed) {
            let new = self.peek_page(|_, page| {
                let parent = page.root.find(&parent)?;
                let nodes = parent.children.get(index..index + count)?;
                Some(nodes.iter().map(|n| n.id.clone()).collect::<Vec<_>>())
            });
            if let Some(new) = new.flatten() {
                self.select(new);
            }
        }
    }

    pub fn delete(&self, label: &str) {
        let nodes = self.selected_roots();
        let Some(first) = nodes.first() else { return };
        // The next one takes its place, so Delete can be pressed again.
        let next = self
            .peek_page(|_, page| {
                let (parent, at) = page.root.parent_of(first)?;
                let left: Vec<_> = parent
                    .children
                    .iter()
                    .filter(|c| !nodes.contains(&c.id))
                    .collect();
                let next = left.get(at.min(left.len().saturating_sub(1)));
                Some(next.map_or(parent.id.clone(), |n| n.id.clone()))
            })
            .flatten();
        let page = self.page.peek();
        let edits = nodes.iter().map(|node| Edit::RemoveNode {
            page: page.clone(),
            node: node.clone(),
        });
        if self.edit_all(label, edits).is_some_and(|o| o.changed) {
            self.select(next.into_iter().collect());
        }
    }

    /// Puts the selected components together in a new container.
    pub fn wrap(&self, kind: &str) {
        let nodes = self.selected_roots();
        let page = self.page.peek();
        let Some(first) = nodes.first().cloned() else {
            return;
        };
        let wrap = Edit::WrapNode {
            page: page.clone(),
            node: first.clone(),
            kind: kind.into(),
        };
        if nodes.len() == 1 {
            self.finish_typing();
            self.edit(wrap);
            return;
        }
        let Some(project) = self.peek(Project::clone) else {
            return;
        };
        // The id of the new container is only known once it is there, so the
        // whole page is worked out first and then put in as one change.
        let mut trial = Editor::new(project);
        let tried = trial.apply(wrap).and_then(|outcome| {
            let own = outcome.node.unwrap_or_default();
            for (i, node) in nodes.iter().enumerate().skip(1) {
                trial.apply(Edit::MoveNode {
                    page: page.clone(),
                    node: node.clone(),
                    parent: own.clone(),
                    index: i,
                })?;
            }
            Ok(own)
        });
        match tried {
            Ok(own) => {
                let Some(node) = trial
                    .project()
                    .page(&page)
                    .and_then(|p| p.root.find(&own))
                    .cloned()
                else {
                    return;
                };
                let place = self.peek_page(|_, p| {
                    let (parent, at) = p.root.parent_of(&first)?;
                    Some((parent.id.clone(), at))
                });
                let Some((parent, index)) = place.flatten() else {
                    return;
                };
                let removed = nodes.iter().map(|node| Edit::RemoveNode {
                    page: page.clone(),
                    node: node.clone(),
                });
                let insert = Edit::InsertNode {
                    page: page.clone(),
                    parent,
                    index,
                    node,
                };
                self.edit_all("Wrap components", removed.chain([insert]));
            }
            Err(error) => self.say(ToastTone::Warning, error.to_string()),
        }
    }

    pub fn unwrap(&self) {
        if let Some(node) = self.selected_roots().last().cloned() {
            self.finish_typing();
            self.edit(Edit::UnwrapNode {
                page: self.page.peek(),
                node,
            });
        }
    }

    // -- the rest -----------------------------------------------------------

    /// Everything that is wrong now, also what only matters for a build. The
    /// window shows [`State::found`].
    pub fn problems(&self) -> Rc<Vec<Problem>> {
        let revision = self.revision.peek();
        if let Some((at, problems)) = &*self.problems.borrow() {
            if *at == revision {
                return problems.clone();
            }
        }
        let folder = self.folder.peek().unwrap_or_default();
        let found = self
            .peek(|project| sorted_problems(project, &folder))
            .unwrap_or_default();
        let found = Rc::new(found);
        *self.problems.borrow_mut() = Some((revision, found.clone()));
        found
    }

    /// A short message in the corner of the window.
    pub fn say(&self, tone: ToastTone, text: impl Into<String>) {
        self.toasts.push(toast(text).tone(tone));
    }

    /// Gives the keyboard to the part of the window with this tag, as soon as
    /// it is there.
    pub fn focus_on(&self, tag: impl Into<ViewTag>) {
        *self.focus.borrow_mut() = Some(tag.into());
        // Focus moves after a frame, so there has to be one.
        self.settings.update(|_| ());
    }

    pub fn change_settings(&self, change: impl FnOnce(&mut Settings)) {
        self.settings.update(change);
        if let Err(error) = self.settings.peek_with(|s| s.save(&self.places.data)) {
            eprintln!("Silka Studio: the settings were not kept: {error}");
        }
    }

    pub fn set_zoom(&self, zoom: f32) {
        self.fit.set_if_changed(false);
        self.zoom.set_if_changed(zoom.clamp(MIN_ZOOM, MAX_ZOOM));
    }

    /// Whether the selected components can go one place up or down.
    pub fn can_nudge(&self, down: bool) -> bool {
        self.nudge_place(down).is_some()
    }

    /// Says what went wrong with a change that has no field to show it at.
    pub fn tell(&self, done: Result<(), String>) {
        if let Err(error) = done {
            self.say(ToastTone::Warning, error);
        }
    }
}

pub const MIN_ZOOM: f32 = 0.25;
pub const MAX_ZOOM: f32 = 2.0;

fn sorted_problems(project: &Project, folder: &Path) -> Vec<Problem> {
    let mut found = check_folder(project, folder);
    found.sort_by_key(|p| p.severity != Severity::Error);
    found
}

/// The problems to show while somebody is working. A new project has an
/// example as its identifier; that only matters when it is built, and a
/// warning before anything is made is discouraging.
fn notable(project: &Project, folder: &Path) -> Vec<Problem> {
    let found = sorted_problems(project, folder);
    if found.is_empty() || !project.id.starts_with("com.example.") {
        return found;
    }
    let mut other = project.clone();
    other.id = "com.own.application".into();
    sorted_problems(&other, folder)
}

/// The components that are new or different, without the ones around them.
fn changed_nodes(old: Option<&Node>, new: &Node) -> Vec<NodeId> {
    fn same_alone(a: &Node, b: &Node) -> bool {
        a.kind == b.kind
            && a.name == b.name
            && a.props == b.props
            && a.layout == b.layout
            && a.events == b.events
            && a.visible_when == b.visible_when
            && a.enabled_when == b.enabled_when
    }
    fn collect(old: &Node, new: &Node, is_root: bool, out: &mut Vec<NodeId>) {
        match old.find(&new.id) {
            // Something that was put back; what is in it came with it.
            None => {
                out.push(new.id.clone());
                return;
            }
            Some(before) if !is_root && !same_alone(before, new) => out.push(new.id.clone()),
            Some(before) if before == new => return,
            Some(_) => {}
        }
        for child in &new.children {
            collect(old, child, false, out);
        }
    }
    let mut out = Vec::new();
    if let Some(old) = old {
        collect(old, new, true, &mut out);
    }
    out
}

/// What a component is called in lists: its own name, or what it is.
pub fn node_title(node: &Node) -> String {
    let spec = catalog::component(&node.kind);
    let kind = spec.map_or(node.kind.as_str(), |spec| spec.title);
    if node.name.is_empty() {
        kind.to_string()
    } else {
        node.name.clone()
    }
}
