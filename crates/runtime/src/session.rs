//! Everything that changes while an application runs.
//!
//! Each value is a signal of its own, so a change rebuilds only the components
//! that read it. In [`Mode::Design`] none of this is used: the values come
//! straight from the project.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use silka::core::app::BuildCtx;
use silka::core::signals::{untracked, Runtime, Signal};
use silka::core::task::{TaskHandle, Tasks};
use silka::widgets::ToastState;
use silka::FileChooser;
use studio_model::source::{origin, HeaderValue};
use studio_model::{
    DataSource, NodeId, Page, PageId, Project, Record, SignIn, SourceKind, Tone, Value,
    VariableKind,
};

use crate::actions::Run;
use crate::data::request::Private;
use crate::data::table::Database;
use crate::parts::{Part, Prop, Sheet};
use crate::project::LoadedProject;
use crate::scope::Names;
use crate::services::{FileDialogs, Services};
use crate::view::overlays::Popup;

/// Whether an application is being drawn or used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// On the canvas: nothing is executed, and example rows are shown.
    Design,
    Run,
}

/// The live state of one application. Clones share it.
#[derive(Clone)]
pub struct Session(pub(crate) Rc<Inner>);

pub(crate) struct Inner {
    pub mode: Mode,
    pub rt: Runtime,
    pub services: Services,
    project: Signal<Rc<LoadedProject>>,
    sheets: RefCell<HashMap<PageId, Rc<Sheet>>>,
    /// Pictures by their path in the project; `None` for a broken one.
    pub pictures: RefCell<HashMap<String, Option<Picture>>>,
    variables: RefCell<HashMap<String, Signal<Value>>>,
    remembered: RefCell<Remembered>,
    sources: RefCell<HashMap<String, Rc<Source>>>,
    inputs: RefCell<HashMap<InputKey, InputState>>,
    /// The `selected` of tables and lists without a data source, and the
    /// `value` of menus.
    picks: RefCell<HashMap<InputKey, Signal<Value>>>,
    busy: RefCell<HashMap<(InputKey, String), Signal<Busy>>>,
    /// Inputs whose value is being worked out, to notice circles.
    pub resolving: RefCell<Vec<NodeId>>,
    pub user: Signal<Value>,
    token: RefCell<Option<Token>>,
    secrets: RefCell<HashMap<String, String>>,
    pub missing: Signal<Vec<MissingSecret>>,
    page: Signal<PageId>,
    history: RefCell<Vec<PageId>>,
    /// The page to show after signing in.
    wanted_page: RefCell<Option<PageId>>,
    /// The page whose `on_open` ran last.
    opened: RefCell<Option<PageId>>,
    /// Pages opened since somebody did something, to stop pages that send
    /// people back and forth.
    pub hops: Cell<u32>,
    /// Sources somebody looks at that were not loaded yet.
    wanted: RefCell<VecDeque<String>>,
    pub wanted_signal: Signal<u64>,
    /// Open dialogs, the front one last.
    pub dialogs: Signal<Vec<NodeId>>,
    /// The component the canvas has to show, see [`Session::reveal`].
    pub revealed: Signal<Option<NodeId>>,
    /// Questions of `Confirm`, the oldest first.
    pub questions: Signal<Vec<Question>>,
    pub popup: Signal<Option<Popup>>,
    pub toasts: ToastState,
    host: RefCell<Option<Host>>,
    pub database: Arc<Database>,
}

/// What a running window provides.
#[derive(Clone)]
pub(crate) struct Host {
    pub tasks: Tasks,
    pub files: Option<Rc<dyn FileDialogs>>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Picture {
    pub id: silka::paint::ImageId,
    pub width: f32,
    pub height: f32,
}

/// A component in a certain row of the lists around it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct InputKey {
    pub node: NodeId,
    pub rows: String,
}

#[derive(Clone, Copy)]
pub(crate) struct InputState {
    /// What the person entered; `None` shows the prop.
    pub edited: Signal<Option<Value>>,
    /// Why it is wrong, once it was checked.
    pub wrong: Signal<Option<String>>,
    /// The text of a number while it is typed, such as `1.`.
    pub typed: Signal<Option<String>>,
}

/// Whether the actions of an event are still running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Busy {
    No,
    /// They run, or wait for a person.
    Yes,
    /// They wait for a web service, which can take a while.
    Waiting,
}

/// The live rows of one data source.
pub(crate) struct Source {
    pub rows: Signal<Rc<Vec<Value>>>,
    pub selected: Signal<Value>,
    pub loading: Signal<bool>,
    pub error: Signal<String>,
    pub key_field: String,
    /// Whether loading has begun.
    pub asked: Cell<bool>,
    /// Counts the requests, so that only the newest one counts.
    pub turn: Cell<u64>,
    /// The order of the newest change of a table.
    pub order: Cell<u64>,
    pub task: RefCell<Option<TaskHandle>>,
    #[allow(clippy::type_complexity)]
    pub waiting: RefCell<Vec<Box<dyn FnOnce(Result<(), String>)>>>,
}

struct Token {
    origin: String,
    header: String,
    value: String,
}

/// A key the person has to enter before the application can work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MissingSecret {
    /// Its name in the project.
    pub name: String,
    pub source: String,
    /// The only place it is sent to.
    pub origin: String,
}

#[derive(Clone)]
pub(crate) struct Question {
    pub title: String,
    pub text: String,
    pub confirm: String,
    pub cancel: String,
    pub danger: bool,
    #[allow(clippy::type_complexity)]
    pub answer: Rc<RefCell<Option<Box<dyn FnOnce(bool)>>>>,
}

/// The variables with `remember`, and when they have to be written.
#[derive(Default)]
struct Remembered {
    path: Option<PathBuf>,
    changed: bool,
    writing: bool,
}

/// Where a component is drawn.
#[derive(Clone)]
pub(crate) struct Place {
    pub sheet: Rc<Sheet>,
    /// The rows of the lists around it, from the outside.
    pub rows: Rc<Vec<RowAt>>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RowAt {
    pub list: NodeId,
    pub key: String,
    pub item: Value,
}

impl Place {
    pub fn of(sheet: Rc<Sheet>) -> Self {
        Self {
            sheet,
            rows: Rc::new(Vec::new()),
        }
    }

    pub fn row(&self, list: &NodeId, key: String, item: Value) -> Self {
        let mut rows = self.rows.as_ref().clone();
        rows.push(RowAt {
            list: list.clone(),
            key,
            item,
        });
        Self {
            sheet: self.sheet.clone(),
            rows: Rc::new(rows),
        }
    }

    pub fn item(&self) -> Option<&Value> {
        self.rows.last().map(|row| &row.item)
    }

    /// The same component seen from here. `None` when it is drawn once per row
    /// and this place is in none of them.
    pub fn key(&self, part: &Part) -> Option<InputKey> {
        let mut rows = String::new();
        for (at, list) in part.repeated_by.iter().enumerate() {
            let row = self.rows.get(at).filter(|row| row.list == *list)?;
            rows.push_str(&row.key);
            rows.push('\u{1f}');
        }
        Some(InputKey {
            node: part.id.clone(),
            rows,
        })
    }

    /// This place without the rows that are not around `part`.
    pub fn around(&self, part: &Part) -> Self {
        self.inside(part.repeated_by.len())
    }

    /// This place with only the outer lists.
    pub fn inside(&self, lists: usize) -> Self {
        if self.rows.len() <= lists {
            return self.clone();
        }
        Self {
            sheet: self.sheet.clone(),
            rows: Rc::new(self.rows[..lists].to_vec()),
        }
    }
}

const REMEMBERED: &str = "remembered.json";

/// Nobody signed in.
fn nobody() -> Value {
    Value::record([
        ("signed_in", Value::Bool(false)),
        ("roles", Value::List(Vec::new())),
    ])
}

fn person(user: &Value, roles: &Value) -> Value {
    let mut record = match user {
        Value::Record(fields) => fields.clone(),
        Value::Empty => Record::new(),
        other => Record::from([("name".to_string(), other.clone())]),
    };
    let roles = match roles {
        Value::List(items) => items.clone(),
        Value::Text(text) => text
            .split([',', ' '])
            .filter(|role| !role.is_empty())
            .map(Value::text)
            .collect(),
        _ => Vec::new(),
    };
    record.insert("signed_in".into(), Value::Bool(true));
    record.insert("roles".into(), Value::List(roles));
    Value::Record(record)
}

/// Makes a value fit a variable: a typed number is a text at first.
pub(crate) fn fitted(value: Value, kind: VariableKind) -> Result<Value, String> {
    if value.is_empty() && !matches!(value, Value::List(_) | Value::Record(_)) {
        return Ok(kind.empty_value());
    }
    if kind.accepts(&value) {
        return Ok(value);
    }
    match (kind, value) {
        (VariableKind::Text, value) => Ok(Value::Text(value.to_text())),
        (VariableKind::Number, Value::Text(text)) => text
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|number| number.is_finite())
            .map(Value::Number)
            .ok_or_else(|| "a number".to_string()),
        (VariableKind::Number, Value::Bool(yes)) => Ok(Value::Number(f64::from(u8::from(yes)))),
        (VariableKind::Number, _) => Err("a number".into()),
        (VariableKind::YesNo, value) => Ok(Value::Bool(studio_model::formula::truthy(&value))),
        (VariableKind::Date, _) => Err("a date".into()),
        (VariableKind::List, _) => Err("a list".into()),
        (VariableKind::Record, _) => Err("a record".into()),
    }
}

impl Session {
    pub fn new(rt: &Runtime, project: LoadedProject, mode: Mode) -> Self {
        let services = match mode {
            Mode::Design => Services::in_memory(),
            Mode::Run => Services::system(&project.project.id),
        };
        Self::with_services(rt, project, mode, services)
    }

    /// The same with other services: for tests, and for a preview that keeps
    /// its data apart.
    pub fn with_services(
        rt: &Runtime,
        project: LoadedProject,
        mode: Mode,
        services: Services,
    ) -> Self {
        let start = project.project.start_page.clone();
        let session = Self(Rc::new(Inner {
            mode,
            rt: rt.clone(),
            project: rt.signal(Rc::new(project)),
            sheets: RefCell::default(),
            pictures: RefCell::default(),
            variables: RefCell::default(),
            remembered: RefCell::default(),
            sources: RefCell::default(),
            inputs: RefCell::default(),
            picks: RefCell::default(),
            busy: RefCell::default(),
            resolving: RefCell::default(),
            user: rt.signal(nobody()),
            token: RefCell::default(),
            secrets: RefCell::default(),
            missing: rt.signal(Vec::new()),
            page: rt.signal(start),
            history: RefCell::default(),
            wanted_page: RefCell::default(),
            opened: RefCell::default(),
            hops: Cell::new(0),
            wanted: RefCell::default(),
            wanted_signal: rt.signal(0),
            dialogs: rt.signal(Vec::new()),
            revealed: rt.signal(None),
            questions: rt.signal(Vec::new()),
            popup: rt.signal(None),
            toasts: ToastState::new(rt),
            host: RefCell::default(),
            database: Arc::new(Database::new(services.data.clone())),
            services,
        }));
        if mode == Mode::Run {
            session.start();
        }
        session
    }

    fn start(&self) {
        let loaded = self.0.project.peek();
        let project = &loaded.project;
        let rt = &self.0.rt;

        let path = self
            .0
            .services
            .data
            .as_ref()
            .map(|folder| folder.join(REMEMBERED));
        let kept = path
            .as_ref()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .map(Value::from_json)
            .unwrap_or_default();
        self.0.remembered.borrow_mut().path = path;

        // First what is written in the project, so that a start value can use
        // another variable.
        for variable in &project.variables {
            let old = variable
                .remember
                .then(|| kept.field(&variable.name).cloned())
                .flatten()
                .filter(|value| variable.kind.accepts(value));
            let value = old.unwrap_or_else(|| match &variable.initial {
                Value::Formula(_) | Value::Empty => variable.kind.empty_value(),
                value => value.clone(),
            });
            self.0
                .variables
                .borrow_mut()
                .insert(variable.name.to_lowercase(), rt.signal(value));
        }
        for source in &project.sources {
            let rows: Vec<Value> = match &source.kind {
                SourceKind::Sample(sample) => {
                    sample.rows.iter().cloned().map(Value::Record).collect()
                }
                _ => Vec::new(),
            };
            let outside = !matches!(source.kind, SourceKind::Sample(_));
            self.0.sources.borrow_mut().insert(
                source.name.to_lowercase(),
                Rc::new(Source {
                    rows: rt.signal(Rc::new(rows)),
                    selected: rt.signal(Value::Empty),
                    loading: rt.signal(outside),
                    error: rt.signal(String::new()),
                    key_field: source.key_field.clone(),
                    asked: Cell::new(!outside),
                    turn: Cell::new(0),
                    order: Cell::new(0),
                    task: RefCell::default(),
                    waiting: RefCell::default(),
                }),
            );
        }
        let sheet = project
            .page(&project.start_page)
            .map(|page| self.sheet(page));
        if let Some(sheet) = sheet {
            let place = Place::of(sheet);
            for variable in &project.variables {
                let kept = variable.remember && kept.field(&variable.name).is_some();
                if let (Value::Formula(_), false) = (&variable.initial, kept) {
                    let value = Prop::of(&variable.initial, false).get(&Names::at(self, &place));
                    if let Ok(value) = value
                        .map_err(|_| ())
                        .and_then(|v| fitted(v, variable.kind).map_err(|_| ()))
                    {
                        if let Some(signal) = self.variable(&variable.name) {
                            signal.set(value);
                        }
                    }
                }
            }
        }
        self.read_secrets(project);
        self.sign_in_again(project);
    }

    // -- the project --------------------------------------------------------

    /// The project as it is shown.
    pub fn project(&self) -> Rc<LoadedProject> {
        self.0.project.get()
    }

    /// Shows a changed project on the canvas. Only for [`Mode::Design`]: a
    /// running application keeps the project it started with.
    pub fn set_project(&self, project: LoadedProject) {
        if self.0.mode == Mode::Design && *self.0.project.peek() != project {
            if self.0.project.peek_with(|old| old.folder != project.folder) {
                self.0.pictures.borrow_mut().clear();
            }
            self.0.project.set(Rc::new(project));
        }
    }

    /// Reads a picture again after its file changed.
    pub fn forget_pictures(&self) {
        self.0.pictures.borrow_mut().clear();
        self.0.project.update(|_| {});
    }

    pub fn mode(&self) -> Mode {
        self.0.mode
    }

    pub(crate) fn is_design(&self) -> bool {
        self.0.mode == Mode::Design
    }

    /// The parsed page, from the last time when it did not change.
    pub(crate) fn sheet(&self, page: &Page) -> Rc<Sheet> {
        let mut sheets = self.0.sheets.borrow_mut();
        if let Some(sheet) = sheets.get(&page.id).filter(|sheet| sheet.page == *page) {
            return sheet.clone();
        }
        let sheet = Rc::new(Sheet::read(page));
        sheets.insert(page.id.clone(), sheet.clone());
        sheet
    }

    // -- the window ---------------------------------------------------------

    /// Remembers the window this runs in, for tasks and file dialogs.
    pub(crate) fn attach(&self, cx: &BuildCtx) {
        if self.0.host.borrow().is_some() {
            return;
        }
        let own = self.0.services.files.clone();
        let files = own.or_else(|| {
            cx.env::<FileChooser>()
                .map(|files| Rc::new(files) as Rc<dyn FileDialogs>)
        });
        *self.0.host.borrow_mut() = Some(Host {
            tasks: cx.tasks(),
            files,
        });
    }

    /// Nothing on the canvas: whatever is clicked there, no thread is started
    /// and no file dialog opens.
    pub(crate) fn host(&self) -> Option<Host> {
        self.0.host.borrow().clone().filter(|_| !self.is_design())
    }

    pub(crate) fn say(&self, text: impl Into<String>, tone: Tone) {
        use silka::widgets::{toast, ToastTone};
        let text = text.into();
        if text.is_empty() {
            return;
        }
        let tone = match tone {
            Tone::Info => ToastTone::Info,
            Tone::Success => ToastTone::Success,
            Tone::Warning => ToastTone::Warning,
            Tone::Error => ToastTone::Error,
        };
        untracked(|| self.0.toasts.push(toast(text).tone(tone)));
    }

    // -- pages --------------------------------------------------------------

    pub(crate) fn signed_in(&self) -> bool {
        self.0
            .user
            .with(|user| user.field("signed_in") == Some(&Value::Bool(true)))
    }

    /// Whether the person has one of the roles of a page.
    pub(crate) fn has_role(&self, page: &Page) -> bool {
        page.roles.is_empty()
            || self.0.user.with(|user| {
                let roles = user.field("roles").and_then(Value::as_list).unwrap_or(&[]);
                page.roles
                    .iter()
                    .any(|wanted| roles.iter().any(|role| role.as_text() == Some(wanted)))
            })
    }

    /// Whether a page is kept from the person until they sign in.
    fn is_closed(&self, page: &Page) -> bool {
        (page.needs_sign_in || !page.roles.is_empty()) && !self.signed_in()
    }

    /// Whether a page belongs in the menu of this person.
    pub(crate) fn in_menu(&self, page: &Page) -> bool {
        page.in_menu
            && !self.is_closed(page)
            && self.has_role(page)
            && !(self.signed_in() && self.sign_in_page().as_ref() == Some(&page.id))
    }

    fn sign_in_page(&self) -> Option<PageId> {
        self.project()
            .project
            .sign_in
            .as_ref()
            .map(|sign_in| sign_in.page.clone())
    }

    /// The id of the page on the screen: the page for signing in when the
    /// chosen one is only for people who did.
    pub fn current_page(&self) -> PageId {
        let id = self.0.page.get();
        let loaded = self.project();
        match loaded.project.page(&id) {
            Some(page) if self.is_closed(page) => self.sign_in_page().unwrap_or(id),
            _ => id,
        }
    }

    /// Shows a page. Fails when it is not for this person.
    pub fn open_page(&self, id: &str) -> Result<(), String> {
        self.go(id, true)
    }

    pub(crate) fn go(&self, id: &str, remember: bool) -> Result<(), String> {
        untracked(|| {
            let loaded = self.project();
            let Some(page) = loaded.project.page(id) else {
                return Err("This page does not exist.".to_string());
            };
            if self.is_closed(page) {
                *self.0.wanted_page.borrow_mut() = Some(page.id.clone());
                if self.sign_in_page().is_none() {
                    return Err(format!("“{}” is only for people who signed in.", page.name));
                }
            } else if !self.has_role(page) {
                return Err(format!(
                    "“{}” is not open to you. Ask the person who manages this application.",
                    page.name
                ));
            }
            let old = self.current_page();
            if old != page.id {
                self.forget_passwords(&old);
                if remember {
                    self.0.history.borrow_mut().push(old);
                }
                self.0.dialogs.set(Vec::new());
                self.0.popup.set(None);
                self.0.page.set(page.id.clone());
            }
            Ok(())
        })
    }

    /// Everything else that was typed is still there when somebody comes back.
    fn forget_passwords(&self, page: &PageId) {
        let loaded = self.project();
        let Some(page) = loaded.project.page(page) else {
            return;
        };
        let sheet = self.sheet(page);
        self.clear_inputs(&|key| {
            sheet.part(&key.node).is_some_and(|part| {
                part.prop("mode") == Some(&Prop::Fixed(Value::text("password")))
            })
        });
    }

    pub(crate) fn go_back(&self) {
        loop {
            let Some(id) = self.0.history.borrow_mut().pop() else {
                return;
            };
            let sign_in = untracked(|| self.sign_in_page());
            // The page for signing in is no place to go back to.
            if Some(&id) != sign_in.as_ref() && self.go(&id, false).is_ok() {
                return;
            }
        }
    }

    /// The page that was just opened, once.
    pub(crate) fn newly_opened(&self) -> Option<PageId> {
        let id = self.current_page();
        let mut opened = self.0.opened.borrow_mut();
        if opened.as_ref() == Some(&id) {
            return None;
        }
        *opened = Some(id.clone());
        Some(id)
    }

    // -- values -------------------------------------------------------------

    pub(crate) fn variable(&self, name: &str) -> Option<Signal<Value>> {
        self.0.variables.borrow().get(name).copied()
    }

    /// The value of a variable, for the Studio and for tests.
    pub fn read_variable(&self, name: &str) -> Option<Value> {
        self.variable(name).map(|signal| signal.get())
    }

    pub(crate) fn set_variable(&self, name: &str, value: Value) -> Result<(), String> {
        let loaded = self.0.project.peek();
        let known = loaded.project.variables.iter().find(|v| v.name == name);
        let (Some(variable), Some(signal)) = (known, self.variable(&name.to_lowercase())) else {
            return Err(format!("There is no variable “{name}”."));
        };
        let value = fitted(value, variable.kind)
            .map_err(|wanted| format!("The variable “{name}” holds {wanted}."))?;
        if signal.peek_with(|old| *old == value) {
            return Ok(());
        }
        signal.set(value);
        if variable.remember {
            self.0.remembered.borrow_mut().changed = true;
            self.write_remembered();
        }
        Ok(())
    }

    /// Writes the remembered variables away from the thread that draws. What
    /// changes meanwhile is written right after.
    fn write_remembered(&self) {
        let Some(host) = self.host() else { return };
        let (path, bytes) = {
            let mut state = self.0.remembered.borrow_mut();
            if state.writing || !state.changed {
                return;
            }
            let Some(path) = state.path.clone() else {
                return;
            };
            state.writing = true;
            state.changed = false;
            (path, self.0.remembered_bytes())
        };
        let session = self.clone();
        host.tasks.spawn_blocking(
            move |_| write_file(&path, &bytes),
            move |_| {
                session.0.remembered.borrow_mut().writing = false;
                session.write_remembered();
            },
        );
    }

    pub(crate) fn input(&self, key: &InputKey) -> InputState {
        *self
            .0
            .inputs
            .borrow_mut()
            .entry(key.clone())
            .or_insert_with(|| InputState {
                edited: self.0.rt.signal(None),
                wrong: self.0.rt.signal(None),
                typed: self.0.rt.signal(None),
            })
    }

    pub(crate) fn pick(&self, key: &InputKey) -> Signal<Value> {
        *self
            .0
            .picks
            .borrow_mut()
            .entry(key.clone())
            .or_insert_with(|| self.0.rt.signal(Value::Empty))
    }

    pub(crate) fn busy(&self, key: &InputKey, event: &str) -> Signal<Busy> {
        *self
            .0
            .busy
            .borrow_mut()
            .entry((key.clone(), event.to_string()))
            .or_insert_with(|| self.0.rt.signal(Busy::No))
    }

    /// Forgets what was entered in the components for which `matches` is yes.
    pub(crate) fn clear_inputs(&self, matches: &dyn Fn(&InputKey) -> bool) {
        let states: Vec<InputState> = self
            .0
            .inputs
            .borrow()
            .iter()
            .filter(|(key, _)| matches(key))
            .map(|(_, state)| *state)
            .collect();
        for state in states {
            put(state.edited, None);
            put(state.wrong, None);
            put(state.typed, None);
        }
    }

    // -- data ---------------------------------------------------------------

    pub(crate) fn source(&self, name: &str) -> Option<Rc<Source>> {
        self.0.sources.borrow().get(&name.to_lowercase()).cloned()
    }

    /// The source, which is loaded soon when nobody did it yet. For the ones
    /// who show its rows.
    pub(crate) fn source_on_screen(&self, name: &str) -> Option<Rc<Source>> {
        let source = self.source(name)?;
        if !source.asked.replace(true) {
            self.0.wanted.borrow_mut().push_back(name.to_lowercase());
            let count = self.0.wanted_signal.peek();
            self.0.wanted_signal.set(count + 1);
        }
        Some(source)
    }

    pub(crate) fn next_wanted(&self) -> Option<String> {
        self.0.wanted.borrow_mut().pop_front()
    }

    /// The rows of a source, for tests.
    pub fn rows(&self, source: &str) -> Vec<Value> {
        self.source(source)
            .map(|source| source.rows.get().as_ref().clone())
            .unwrap_or_default()
    }

    // -- signing in ---------------------------------------------------------

    fn read_secrets(&self, project: &Project) {
        let mut missing: Vec<MissingSecret> = Vec::new();
        for (source, origin, name) in secrets_of(project) {
            let one = MissingSecret {
                name,
                source,
                origin,
            };
            let key = one.key();
            if missing.iter().any(|other| other.key() == key) {
                continue;
            }
            match self.0.services.secrets.read(&key) {
                Ok(Some(value)) => {
                    self.0.secrets.borrow_mut().insert(key, value);
                }
                _ => missing.push(one),
            }
        }
        self.0.missing.set(missing);
    }

    /// Keeps a key that was entered. When the keychain does not take it, it is
    /// used until the application closes.
    pub(crate) fn keep_secret(&self, secret: &MissingSecret, value: String) {
        if let Err(error) = self.0.services.secrets.write(&secret.key(), &value) {
            self.say(
                format!("{error} You will be asked again next time."),
                Tone::Warning,
            );
        }
        self.0.secrets.borrow_mut().insert(secret.key(), value);
    }

    /// The keys and the token a source may use.
    pub(crate) fn private(&self, source: &DataSource) -> Private {
        let SourceKind::Rest(rest) = &source.kind else {
            return Private::default();
        };
        let Some(origin) = origin(&rest.base_url) else {
            return Private::default();
        };
        let secrets = self.0.secrets.borrow();
        Private {
            secrets: rest
                .headers
                .iter()
                .filter_map(|header| match &header.value {
                    HeaderValue::Secret { secret, .. } => {
                        let value = secrets.get(&secret_key(&origin, secret))?;
                        Some((secret.clone(), value.clone()))
                    }
                    HeaderValue::Text(_) => None,
                })
                .collect(),
            token: self
                .0
                .token
                .borrow()
                .as_ref()
                .filter(|token| token.origin == origin)
                .map(|token| (token.header.clone(), token.value.clone())),
        }
    }

    /// Where the token of the project belongs.
    fn token_origin(project: &Project) -> Option<(&SignIn, String)> {
        let sign_in = project.sign_in.as_ref()?;
        match &project.source(&sign_in.source)?.kind {
            SourceKind::Rest(rest) => Some((sign_in, origin(&rest.base_url)?)),
            _ => None,
        }
    }

    /// Takes the answer of the service for signing in.
    pub(crate) fn signed_in_with(&self, answer: &Value, stay: bool) -> Result<(), String> {
        let loaded = self.0.project.peek();
        let Some((sign_in, origin)) = Self::token_origin(&loaded.project) else {
            return Err("This application has no service for signing in.".into());
        };
        let at = |path: &str| answer.at_path(path).cloned().unwrap_or_default();
        let token = match at(&sign_in.token_path) {
            Value::Text(text) if !text.trim().is_empty() => text,
            _ => {
                return Err(
                    "The service answered without a token. Check the settings for signing in."
                        .into(),
                )
            }
        };
        let user = if sign_in.user_path.is_empty() {
            Value::Empty
        } else {
            at(&sign_in.user_path)
        };
        let roles = if sign_in.roles_path.is_empty() {
            Value::Empty
        } else {
            at(&sign_in.roles_path)
        };
        let user = person(&user, &roles);
        let account = token_key(&origin);
        let secrets = &self.0.services.secrets;
        if stay {
            let kept = Value::record([
                ("token", Value::Text(token.clone())),
                ("user", user.clone()),
            ]);
            if let Err(error) = secrets.write(&account, &kept.to_json().to_string()) {
                self.say(
                    format!("{error} You will have to sign in again next time."),
                    Tone::Warning,
                );
            }
        } else {
            let _ = secrets.forget(&account);
        }
        self.0.rt.clone().batch(|| {
            self.take_token(sign_in, origin, &token);
            self.0.user.set(user);
            self.forget_rows();
            // The page somebody wanted before; an action may choose another.
            if let Some(page) = self.0.wanted_page.borrow_mut().take() {
                let _ = self.go(&page, false);
            }
        });
        Ok(())
    }

    fn take_token(&self, sign_in: &SignIn, origin: String, token: &str) {
        *self.0.token.borrow_mut() = Some(Token {
            origin,
            header: sign_in.header.clone(),
            value: format!("{}{token}", sign_in.prefix),
        });
    }

    fn sign_in_again(&self, project: &Project) {
        let Some((sign_in, origin)) = Self::token_origin(project) else {
            return;
        };
        let Ok(Some(kept)) = self.0.services.secrets.read(&token_key(&origin)) else {
            return;
        };
        let kept = serde_json::from_str(&kept).map_or(Value::Empty, Value::from_json);
        if let (Some(Value::Text(token)), Some(user)) = (kept.field("token"), kept.field("user")) {
            self.take_token(sign_in, origin, token);
            self.0.user.set(user.clone());
        }
    }

    pub(crate) fn sign_out(&self) {
        let loaded = self.0.project.peek();
        if let Some((_, origin)) = Self::token_origin(&loaded.project) {
            let _ = self.0.services.secrets.forget(&token_key(&origin));
        }
        self.0.rt.clone().batch(|| {
            *self.0.token.borrow_mut() = None;
            *self.0.wanted_page.borrow_mut() = None;
            self.0.history.borrow_mut().clear();
            self.0.user.set(nobody());
            self.0.dialogs.set(Vec::new());
            self.0.questions.set(Vec::new());
            self.0.popup.set(None);
            // The next person must not see what this one looked at.
            self.forget_rows();
            self.clear_inputs(&|_| true);
            let picks: Vec<_> = self.0.picks.borrow().values().copied().collect();
            for pick in picks {
                put(pick, Value::Empty);
            }
            if let Some(page) = &loaded.project.sign_in {
                self.0.page.set(page.page.clone());
            }
        });
    }

    /// The service does not know the token any more.
    pub(crate) fn sign_in_expired(&self) {
        if !untracked(|| self.signed_in()) {
            return;
        }
        let page = untracked(|| self.current_page());
        self.sign_out();
        *self.0.wanted_page.borrow_mut() = Some(page);
        self.say(
            "Your sign-in has expired. Sign in again to continue.",
            Tone::Warning,
        );
    }

    /// Forgets the rows of web services: they can differ from person to person.
    fn forget_rows(&self) {
        let loaded = self.0.project.peek();
        for definition in &loaded.project.sources {
            let Some(source) = self.source(&definition.name) else {
                continue;
            };
            put(source.selected, Value::Empty);
            if !matches!(definition.kind, SourceKind::Rest(_)) {
                continue;
            }
            source.turn.set(source.turn.get() + 1);
            if let Some(task) = source.task.borrow_mut().take() {
                task.cancel();
            }
            source.waiting.borrow_mut().clear();
            source.asked.set(false);
            source.rows.set(Rc::default());
            source.loading.set(true);
            put(source.error, String::new());
        }
    }

    // -- the canvas ---------------------------------------------------------

    /// Makes a component visible on the canvas: opens the dialog or the tab it
    /// is in, or that it is. Only for [`Mode::Design`], where no action and no
    /// click can do that.
    pub fn reveal(&self, node: Option<NodeId>) {
        if self.is_design() {
            put(self.0.revealed, node);
        }
    }

    // -- events -------------------------------------------------------------

    /// Runs what the project says for something a person did.
    pub(crate) fn fire(&self, part: &Part, place: &Place, event: &str, item: Option<Value>) {
        self.0.hops.set(0);
        self.run_event(part, place, event, item);
    }

    /// Runs what the project says for an event, whoever caused it.
    pub(crate) fn run_event(&self, part: &Part, place: &Place, event: &str, item: Option<Value>) {
        if self.is_design() {
            return;
        }
        let Some(actions) = part.events.get(event) else {
            return;
        };
        let Some(key) = place.key(part) else { return };
        let busy = self.busy(&key, event);
        // The same event again, while the first one waits for a service.
        if busy.peek() != Busy::No {
            return;
        }
        Run::new(self, place.clone(), actions.clone())
            .item(item)
            .busy(busy)
            .go();
    }
}

impl Inner {
    fn remembered_bytes(&self) -> Vec<u8> {
        let loaded = self.project.peek();
        let variables = self.variables.borrow();
        let record: Record = loaded
            .project
            .variables
            .iter()
            .filter(|variable| variable.remember)
            .filter_map(|variable| {
                let signal = variables.get(&variable.name.to_lowercase())?;
                Some((variable.name.clone(), signal.peek()))
            })
            .collect();
        Value::Record(record).to_json().to_string().into_bytes()
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        let state = self.remembered.borrow();
        // The thread that writes may not get to it before the program ends.
        if (state.changed || state.writing) && self.project.is_alive() {
            if let Some(path) = &state.path {
                write_file(path, &self.remembered_bytes());
            }
        }
    }
}

/// Losing a remembered filter is no reason to disturb anybody.
fn write_file(path: &std::path::Path, bytes: &[u8]) {
    if let Some(folder) = path.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    let _ = studio_model::store::write_atomic(path, bytes);
}

/// Changes a signal only when the value is another one.
pub(crate) fn put<T: PartialEq + 'static>(signal: Signal<T>, value: T) {
    if signal.peek_with(|old| *old != value) {
        signal.set(value);
    }
}

fn secret_key(origin: &str, name: &str) -> String {
    format!("secret {origin} {name}")
}

fn token_key(origin: &str) -> String {
    format!("sign-in {origin}")
}

impl MissingSecret {
    fn key(&self) -> String {
        secret_key(&self.origin, &self.name)
    }
}

/// Every key a project asks for: the source, its origin and the name.
fn secrets_of(project: &Project) -> Vec<(String, String, String)> {
    let mut found = Vec::new();
    for source in &project.sources {
        let SourceKind::Rest(rest) = &source.kind else {
            continue;
        };
        let Some(origin) = origin(&rest.base_url) else {
            continue;
        };
        for header in &rest.headers {
            if let HeaderValue::Secret { secret, .. } = &header.value {
                found.push((source.name.clone(), origin.clone(), secret.clone()));
            }
        }
    }
    found
}

/// Who is signed in on the canvas: somebody with every role, so that every
/// part of the application can be seen.
pub(crate) fn example_user(project: &Project) -> Value {
    let mut roles: Vec<Value> = Vec::new();
    for role in project.pages.iter().flat_map(|page| &page.roles) {
        let role = Value::text(role);
        if !roles.contains(&role) {
            roles.push(role);
        }
    }
    Value::record([
        ("signed_in", Value::Bool(true)),
        ("name", Value::text("Ana Putri")),
        ("email", Value::text("ana@example.com")),
        ("roles", Value::List(roles)),
    ])
}
