//! Everything that changes while an application runs.
//!
//! Each value is a signal of its own, so a change rebuilds only the components
//! that read it. In [`Mode::Design`] none of this is used: the values come
//! straight from the project.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap, VecDeque};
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
    DataSource, DatabaseSource, DatabaseUser, NodeId, Page, PageId, Project, Record, RestSource,
    SignIn, SourceKind, Tone, Value, Variable, VariableKind,
};

use crate::actions::Run;
use crate::data::connect::Shared;
use crate::data::oauth::Token;
use crate::data::request::Private;
use crate::data::table::Database;
use crate::live::{Live, Wanted};
use crate::parts::{Part, Prop, Sheet};
use crate::project::LoadedProject;
use crate::scope::Names;
use crate::services::{FileDialogs, Services};
use crate::view::overlays::Popup;
use crate::watch::{Happening, Trace};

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
    /// The project in the language that is shown.
    project: Signal<Rc<LoadedProject>>,
    /// The project as it was written.
    written: RefCell<Rc<LoadedProject>>,
    /// The language somebody chose, or the best one for this computer.
    language: RefCell<String>,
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
    token: RefCell<Option<Arc<Token>>>,
    /// Whether the person wants to stay signed in.
    stays: Cell<bool>,
    /// A sign-in that waits for the browser.
    pub visit: RefCell<Option<TaskHandle>>,
    pub visit_question: RefCell<Option<Answer>>,
    /// The files a person chose. No other one is ever sent.
    chosen: RefCell<BTreeSet<String>>,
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
    /// What somebody looks at that was not loaded yet.
    wanted: RefCell<VecDeque<Wanted>>,
    /// The connections to databases by the name of their source.
    pub connections: RefCell<HashMap<String, Shared>>,
    /// The tables and lists whose rows a database works out.
    pub live: RefCell<HashMap<InputKey, Rc<Live>>>,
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
    /// How many rows there are in all, when the server said it.
    pub total: Signal<Option<usize>>,
    /// Only the first rows are here, because there are too many.
    pub cut: Signal<bool>,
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
    /// The values its request was made with, to load it again when one of them
    /// changes.
    pub used: RefCell<Option<Vec<(String, Value)>>>,
}

/// A key the person has to enter before the application can work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MissingSecret {
    /// Its name in the project.
    pub name: String,
    pub source: String,
    /// The only place it is sent to.
    pub origin: String,
    /// A user name, which may be seen while it is typed.
    pub is_user: bool,
}

/// What a question does with yes or no. The first answer takes it.
pub(crate) type Answer = Rc<RefCell<Option<Box<dyn FnOnce(bool)>>>>;

#[derive(Clone)]
pub(crate) struct Question {
    pub title: String,
    pub text: String,
    pub confirm: String,
    pub cancel: String,
    pub danger: bool,
    #[allow(clippy::type_complexity)]
    pub answer: Answer,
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
/// Next to the variables. None of them can have this name.
const REMEMBERED_LANGUAGE: &str = "chosen language";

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

/// What a variable starts with before formulas are worked out, so that a start
/// value can use another variable.
fn first_value(variable: &Variable) -> Value {
    match &variable.initial {
        Value::Formula(_) | Value::Empty => variable.kind.empty_value(),
        value => value.clone(),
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
        let project = Rc::new(project);
        let session = Self(Rc::new(Inner {
            mode,
            rt: rt.clone(),
            project: rt.signal(project.clone()),
            language: RefCell::new(project.project.languages.main.clone()),
            written: RefCell::new(project),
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
            stays: Cell::new(false),
            visit: RefCell::default(),
            visit_question: RefCell::default(),
            chosen: RefCell::default(),
            secrets: RefCell::default(),
            missing: rt.signal(Vec::new()),
            page: rt.signal(start),
            history: RefCell::default(),
            wanted_page: RefCell::default(),
            opened: RefCell::default(),
            hops: Cell::new(0),
            wanted: RefCell::default(),
            connections: RefCell::default(),
            live: RefCell::default(),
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

        let loaded = self.0.written.borrow().clone();
        let languages = &loaded.project.languages;
        let best = match kept.field(REMEMBERED_LANGUAGE).and_then(Value::as_text) {
            Some(code) if languages.has(code) => code,
            _ => languages.best_for(&self.0.services.language),
        };
        self.show_in(best);
        let loaded = self.0.project.peek();
        let project = &loaded.project;

        // First what is written in the project, so that a start value can use
        // another variable.
        for variable in &project.variables {
            let old = variable
                .remember
                .then(|| kept.field(&variable.name).cloned())
                .flatten()
                .filter(|value| variable.kind.accepts(value));
            let value = old.unwrap_or_else(|| first_value(variable));
            self.0
                .variables
                .borrow_mut()
                .insert(variable.name.to_lowercase(), self.0.rt.signal(value));
        }
        for source in &project.sources {
            self.add_source(source);
        }
        self.work_out_starts(project, &|variable| {
            !(variable.remember && kept.field(&variable.name).is_some())
        });
        self.read_secrets(project);
        self.sign_in_again(project);
    }

    fn add_source(&self, source: &DataSource) {
        let rt = &self.0.rt;
        let rows: Vec<Value> = match &source.kind {
            SourceKind::Sample(sample) => sample.rows.iter().cloned().map(Value::Record).collect(),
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
                total: rt.signal(None),
                cut: rt.signal(false),
                key_field: source.key_field.clone(),
                asked: Cell::new(!outside),
                turn: Cell::new(0),
                order: Cell::new(0),
                task: RefCell::default(),
                waiting: RefCell::default(),
                used: RefCell::default(),
            }),
        );
    }

    /// Works out the start values that are formulas, for the variables `which`
    /// says yes to.
    fn work_out_starts(&self, project: &Project, which: &dyn Fn(&Variable) -> bool) {
        let Some(page) = project.page(&project.start_page) else {
            return;
        };
        let place = Place::of(self.sheet(page));
        for variable in project.variables.iter().filter(|variable| which(variable)) {
            if !matches!(variable.initial, Value::Formula(_)) {
                continue;
            }
            let value = Prop::of(&variable.initial, false).get(&Names::at(self, &place));
            let value = value
                .ok()
                .and_then(|value| fitted(value, variable.kind).ok());
            if let (Some(value), Some(signal)) =
                (value, self.variable(&variable.name.to_lowercase()))
            {
                signal.set(value);
            }
        }
    }

    // -- the project --------------------------------------------------------

    /// The project as it is shown.
    pub fn project(&self) -> Rc<LoadedProject> {
        self.0.project.get()
    }

    /// Takes over a changed project. An application that runs keeps what
    /// people did in it, wherever that still fits: the page, what was entered,
    /// variables, and the rows of data that did not change.
    pub fn set_project(&self, project: LoadedProject) {
        let old = self.0.written.borrow().clone();
        if *old == project {
            return;
        }
        let new = Rc::new(project);
        self.0.rt.clone().batch(|| {
            untracked(|| {
                if !self.is_design() || old.folder != new.folder {
                    self.0.pictures.borrow_mut().clear();
                }
                *self.0.written.borrow_mut() = new.clone();
                let language = self.0.language.borrow().clone();
                self.show_in(if new.project.languages.has(&language) {
                    &language
                } else {
                    &new.project.languages.main
                });
                if !self.is_design() {
                    self.take_over(&old.project, &new.project);
                }
            });
        });
    }

    fn take_over(&self, old: &Project, new: &Project) {
        let started = |variable: &Variable| {
            let before = old.variables.iter().find(|v| v.name == variable.name);
            before.is_none_or(|before| {
                before.kind != variable.kind || before.initial != variable.initial
            })
        };
        let names: BTreeSet<String> = new
            .variables
            .iter()
            .map(|variable| variable.name.to_lowercase())
            .collect();
        self.0
            .variables
            .borrow_mut()
            .retain(|name, _| names.contains(name));
        for variable in new.variables.iter().filter(|variable| started(variable)) {
            let name = variable.name.to_lowercase();
            let value = first_value(variable);
            match self.variable(&name) {
                Some(signal) => put(signal, value),
                None => {
                    let signal = self.0.rt.signal(value);
                    self.0.variables.borrow_mut().insert(name, signal);
                }
            }
        }

        let mut gone = BTreeSet::new();
        for source in &old.sources {
            if new.source(&source.name) != Some(source) {
                gone.insert(source.name.to_lowercase());
            }
        }
        for name in &gone {
            if let Some(source) = self.0.sources.borrow_mut().remove(name) {
                if let Some(task) = source.task.borrow_mut().take() {
                    task.cancel();
                }
            }
        }
        self.0
            .connections
            .borrow_mut()
            .retain(|name, _| !gone.contains(&name.to_lowercase()));
        self.0
            .live
            .borrow_mut()
            .retain(|_, live| !gone.contains(&live.source.to_lowercase()));
        for source in &new.sources {
            if self.source(&source.name).is_none() {
                self.add_source(source);
            }
        }
        self.work_out_starts(new, &started);

        let kind = |project: &Project, node: &NodeId| {
            project.node(node).map(|(_, node)| node.kind.clone())
        };
        let same = |key: &InputKey| {
            let now = kind(new, &key.node);
            now.is_some() && now == kind(old, &key.node)
        };
        self.0.inputs.borrow_mut().retain(|key, _| same(key));
        self.0.picks.borrow_mut().retain(|key, _| same(key));

        self.0
            .history
            .borrow_mut()
            .retain(|page| new.page(page).is_some());
        if new.page(&self.0.page.peek()).is_none() {
            self.0.page.set(new.start_page.clone());
        }
        let mut dialogs = self.0.dialogs.peek();
        dialogs.retain(|dialog| new.node(dialog).is_some());
        put(self.0.dialogs, dialogs);
        self.0.popup.set(None);

        let place = |project: &Project| Self::token_origin(project).map(|(_, origin)| origin);
        if old.sign_in != new.sign_in || place(old) != place(new) {
            *self.0.token.borrow_mut() = None;
            self.0.user.set(nobody());
            self.sign_in_again(new);
        }
        self.read_secrets(new);
    }

    /// Shows the application in one of its languages and remembers it.
    pub fn speak(&self, code: &str) -> Result<(), String> {
        if !self.0.written.borrow().project.languages.has(code) {
            return Err(format!(
                "This application does not speak {}.",
                studio_model::language::language_title(code)
            ));
        }
        if *self.0.language.borrow() != code {
            self.show_in(code);
            if !self.is_design() {
                self.0.remembered.borrow_mut().changed = true;
                self.write_remembered();
            }
        }
        Ok(())
    }

    /// The code of the language that is shown.
    pub fn language(&self) -> String {
        self.project().project.languages.main.clone()
    }

    fn show_in(&self, code: &str) {
        let written = self.0.written.borrow().clone();
        *self.0.language.borrow_mut() = code.into();
        let shown = if code == written.project.languages.main {
            written
        } else {
            Rc::new(LoadedProject {
                project: written.project.in_language(code),
                folder: written.folder.clone(),
            })
        };
        self.0.project.set(shown);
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

    /// Tells somebody who watches what happens.
    pub(crate) fn tell(&self, happening: impl FnOnce() -> Happening) {
        if let Some(watch) = &self.0.services.watch {
            watch(&happening());
        }
    }

    /// Tells about the requests that `trace` has.
    pub(crate) fn tell_requests(&self, source: &str, trace: &Trace) {
        for sent in trace.take() {
            self.tell(|| Happening::Request {
                source: source.into(),
                method: sent.method.into(),
                address: sent.address,
                status: sent.status,
                ms: sent.ms,
                error: sent.error,
            });
        }
    }

    pub(crate) fn say(&self, text: impl Into<String>, tone: Tone) {
        let text = text.into();
        if !text.is_empty() {
            self.tell(|| Happening::Message {
                text: text.clone(),
                tone,
            });
            self.show(text, tone);
        }
    }

    /// Shows a message without telling who watches, who knows it already.
    pub(crate) fn show(&self, text: String, tone: Tone) {
        use silka::widgets::{toast, ToastTone};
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
        self.tell(|| Happening::Page { id: id.clone() });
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
        host.work(
            move |_| {
                write_file(&path, &bytes);
                Ok(())
            },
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
            self.want(Wanted::Source(name.to_lowercase()));
        }
        Some(source)
    }

    /// Notes what has to be loaded. It happens right after the page is built.
    pub(crate) fn want(&self, wanted: Wanted) {
        self.0.wanted.borrow_mut().push_back(wanted);
        self.wake_loader();
    }

    pub(crate) fn wake_loader(&self) {
        let count = self.0.wanted_signal.peek();
        self.0.wanted_signal.set(count + 1);
    }

    pub(crate) fn next_wanted(&self) -> Option<Wanted> {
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
        for one in secrets_of(project) {
            let key = one.key();
            // Reading the keychain again could ask the person again.
            if self.0.secrets.borrow().contains_key(&key) {
                continue;
            }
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
            secrets: rest_secrets(rest)
                .into_iter()
                .filter_map(|secret| {
                    let value = secrets.get(&secret_key(&origin, &secret))?;
                    Some((secret, value.clone()))
                })
                .collect(),
            token: self
                .0
                .token
                .borrow()
                .clone()
                .filter(|token| token.origin == origin),
            files: self.0.chosen.borrow().clone(),
        }
    }

    /// Notes that a person chose this file, so that it may be sent.
    pub(crate) fn chose_file(&self, path: &str) {
        self.0.chosen.borrow_mut().insert(path.into());
    }

    /// The user and the password of a database.
    pub(crate) fn login(&self, base: &DatabaseSource) -> Option<(String, String)> {
        let secrets = self.0.secrets.borrow();
        let address = base.address();
        let password = secrets.get(&secret_key(&address, &base.password))?;
        let user = match &base.user {
            DatabaseUser::Fixed(user) => user.clone(),
            DatabaseUser::AskEachPerson => secrets.get(&user_key(&address))?.clone(),
        };
        Some((user, password.clone()))
    }

    /// Asks for the password of a database once more.
    pub(crate) fn forget_login(&self, definition: &DataSource) {
        let mut project = Project::new("");
        project.sources.push(definition.clone());
        let mut missing = self.0.missing.peek();
        for one in secrets_of(&project) {
            let _ = self.0.services.secrets.forget(&one.key());
            self.0.secrets.borrow_mut().remove(&one.key());
            if !missing.iter().any(|other| other.key() == one.key()) {
                missing.push(one);
            }
        }
        self.0.missing.set(missing);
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
        let token = match answer.at_path(&sign_in.token_path) {
            Some(Value::Text(text)) if !text.trim().is_empty() => text,
            _ => {
                return Err(
                    "The service answered without a token. Check the settings for signing in."
                        .into(),
                )
            }
        };
        let token = Token::new(origin, &sign_in.header, &sign_in.prefix, None).with(token);
        self.take_person(Arc::new(token), answer, stay)
    }

    /// Takes a token and what the service says about its person.
    pub(crate) fn take_person(
        &self,
        token: Arc<Token>,
        answer: &Value,
        stay: bool,
    ) -> Result<(), String> {
        let loaded = self.0.project.peek();
        let Some(sign_in) = &loaded.project.sign_in else {
            return Err("This application has no service for signing in.".into());
        };
        let at = |path: &str| answer.at_path(path).cloned().unwrap_or_default();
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
        self.0.stays.set(stay);
        if stay {
            if let Err(error) = self.keep_token(&token, &user) {
                self.say(
                    format!("{error} You will have to sign in again next time."),
                    Tone::Warning,
                );
            }
        } else {
            let _ = self.0.services.secrets.forget(&token_key(&token.origin));
        }
        self.0.rt.clone().batch(|| {
            *self.0.token.borrow_mut() = Some(token);
            self.0.user.set(user);
            self.forget_rows();
            // The page somebody wanted before; an action may choose another.
            if let Some(page) = self.0.wanted_page.borrow_mut().take() {
                let _ = self.go(&page, false);
            }
        });
        Ok(())
    }

    fn keep_token(&self, token: &Token, user: &Value) -> Result<(), String> {
        let mut kept = Record::from([("user".to_string(), user.clone())]);
        kept.extend(
            token
                .kept()
                .into_iter()
                .filter(|(_, value)| !value.is_empty())
                .map(|(name, value)| (name.to_string(), value)),
        );
        let text = Value::Record(kept).to_json().to_string();
        self.0
            .services
            .secrets
            .write(&token_key(&token.origin), &text)
    }

    /// Whether this is still the token of the person who is signed in.
    pub(crate) fn is_current(&self, token: &Arc<Token>) -> bool {
        let now = self.0.token.borrow();
        now.as_ref().is_some_and(|now| Arc::ptr_eq(now, token))
    }

    /// Keeps a token that a request renewed: the old one may not work again.
    pub(crate) fn keep_renewed(&self, token: &Arc<Token>) {
        if self.0.stays.get() && self.is_current(token) && token.was_renewed() {
            let user = self.0.user.peek();
            let _ = self.keep_token(token, &user);
        }
    }

    fn sign_in_again(&self, project: &Project) {
        let Some((sign_in, origin)) = Self::token_origin(project) else {
            return;
        };
        let Ok(Some(kept)) = self.0.services.secrets.read(&token_key(&origin)) else {
            return;
        };
        let kept = serde_json::from_str(&kept).map_or(Value::Empty, Value::from_json);
        let oauth = sign_in.oauth.as_ref();
        let token = Token::new(origin, &sign_in.header, &sign_in.prefix, oauth).with_kept(&kept);
        if let (Some(token), Some(user)) = (token, kept.field("user")) {
            *self.0.token.borrow_mut() = Some(Arc::new(token));
            self.0.stays.set(true);
            self.0.user.set(user.clone());
        }
    }

    pub(crate) fn sign_out(&self) {
        let loaded = self.0.project.peek();
        if let Some((_, origin)) = Self::token_origin(&loaded.project) {
            let _ = self.0.services.secrets.forget(&token_key(&origin));
        }
        self.stop_visit();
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
            put(source.total, None);
            put(source.cut, false);
            *source.used.borrow_mut() = None;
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
            .from(part.id.clone())
            .item(item)
            .busy(busy)
            .go();
    }
}

impl Inner {
    fn remembered_bytes(&self) -> Vec<u8> {
        let loaded = self.project.peek();
        let variables = self.variables.borrow();
        let mut record: Record = loaded
            .project
            .variables
            .iter()
            .filter(|variable| variable.remember)
            .filter_map(|variable| {
                let signal = variables.get(&variable.name.to_lowercase())?;
                Some((variable.name.clone(), signal.peek()))
            })
            .collect();
        if !loaded.project.languages.others.is_empty() {
            let code = self.language.borrow().clone();
            record.insert(REMEMBERED_LANGUAGE.into(), Value::Text(code));
        }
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
        let _ = studio_model::store::private_folder(folder);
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

fn user_key(address: &str) -> String {
    format!("user {address}")
}

fn token_key(origin: &str) -> String {
    format!("sign-in {origin}")
}

impl MissingSecret {
    fn key(&self) -> String {
        if self.is_user {
            user_key(&self.origin)
        } else {
            secret_key(&self.origin, &self.name)
        }
    }
}

/// The names of the keys in the headers and the query of a web service.
fn rest_secrets(rest: &RestSource) -> Vec<String> {
    let headers = rest
        .headers
        .iter()
        .filter_map(|header| match &header.value {
            HeaderValue::Secret { secret, .. } => Some(secret.clone()),
            HeaderValue::Text(_) => None,
        });
    let query = rest
        .operations
        .iter()
        .flat_map(|operation| &operation.query)
        .filter_map(|item| item.secret.clone());
    headers.chain(query).collect()
}

/// Everything a project asks the person for.
fn secrets_of(project: &Project) -> Vec<MissingSecret> {
    let mut found = Vec::new();
    for source in &project.sources {
        let mut add = |name: &str, origin: &str, is_user| {
            found.push(MissingSecret {
                name: name.into(),
                source: source.name.clone(),
                origin: origin.into(),
                is_user,
            });
        };
        match &source.kind {
            SourceKind::Rest(rest) => {
                if let Some(origin) = origin(&rest.base_url) {
                    for secret in rest_secrets(rest) {
                        add(&secret, &origin, false);
                    }
                }
            }
            SourceKind::Database(base) => {
                let address = base.address();
                if base.user == DatabaseUser::AskEachPerson {
                    add("User name", &address, true);
                }
                add(&base.password, &address, false);
            }
            SourceKind::Table(_) | SourceKind::Sample(_) => {}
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
