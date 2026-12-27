//! The data of the application: where its rows come from, and the variables
//! that remember something while it runs. Shown below the page as a list; each
//! source and signing in open an editor in a large dialog.
//!
//! The Studio reaches a service, a server or the keychain only when somebody
//! presses a button for it, see [`Studio::away`].

mod answer;
mod database;
pub(crate) mod editor;
mod grid;
mod import;
mod measure;
pub(crate) mod needs;
mod secrets;
mod server;
mod service;
pub mod sheet;
mod sign_in;
mod trial;

pub use secrets::{OpenStore, Store};
pub use server::{Connect, Server};

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use silka::core::signals::{Runtime, Signal};
use silka::core::view::pad;
use silka::prelude::*;
use silka::widgets::menu::{item, separator, MenuEntry};
use silka::widgets::Icon;
use studio_model::document::{Record, Variable, VariableKind};
use studio_model::editor::Edit;
use studio_model::names::free_name;
use studio_model::{DataSource, Field, RestSource, SampleSource, SourceKind, TableSource, Value};
use studio_runtime::Limits;

use crate::canvas::DataItem;
use crate::commands::{command, is_open, Command, Section};
use crate::icons::{kind_icon, tool_icon, Tool};
use crate::kit::*;
use crate::studio::{BottomTab, Studio};

/// The commands of this panel, shown in every menu.
pub const COMMANDS: &[Command] = &[
    command(
        Section::Data,
        "data.database",
        "Add a database…",
        None,
        is_open,
        |s| s.add_data("database"),
    ),
    command(
        Section::Data,
        "data.service",
        "Add a web service…",
        None,
        is_open,
        |s| s.add_data("service"),
    ),
    command(
        Section::Data,
        "data.import",
        "Add a web service from a description…",
        None,
        is_open,
        |s| s.add_data("import"),
    ),
    command(
        Section::Data,
        "data.table",
        "Add a table on the computer of the user",
        None,
        is_open,
        |s| s.add_data("table"),
    ),
    command(
        Section::Data,
        "data.rows",
        "Add rows in the project",
        None,
        is_open,
        |s| s.add_data("rows"),
    ),
    command(
        Section::Data,
        "data.variable",
        "Add a variable",
        None,
        is_open,
        |s| s.add_data("variable"),
    )
    .first(),
    command(
        Section::Data,
        "data.sign_in",
        "Signing in…",
        None,
        is_open,
        Studio::edit_sign_in,
    ),
];

/// The parts of the editor of a source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tab {
    Settings,
    Tables,
    Requests,
    Fields,
    Rows,
}

/// How an answer is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Look {
    Parts,
    Table,
    Text,
}

/// The form for a CSV file.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct SheetForm {
    pub typed: String,
    pub text: String,
    pub error: Option<String>,
    /// What the user said about the first line, when it was wrong.
    pub titled: Option<bool>,
    pub replace: bool,
}

/// What the data panel remembers between frames, reached as `studio.data`.
pub struct DataState {
    pub(crate) window: Signal<silka::paint::Size>,
    /// The source in the large dialog.
    pub(crate) editing: Signal<Option<String>>,
    pub(crate) tab: Signal<Tab>,
    pub(crate) cursor: Signal<grid::Cursor>,
    pub(crate) sheet: Signal<Option<SheetForm>>,
    pub(crate) import: Signal<import::ImportForm>,
    /// The request or the query that is shown, by its place.
    pub(crate) request: Signal<usize>,
    /// What is typed for trying a request, by the name of the value.
    pub(crate) inputs: Signal<BTreeMap<String, String>>,
    pub(crate) look: Signal<Look>,
    pub(crate) new_field: Signal<String>,
    /// Where a certificate file is.
    pub(crate) place: Signal<String>,
    pub(crate) found: Signal<database::Found>,
    /// Secrets that are typed now, by name. Never part of the project.
    pub(crate) typed: Signal<BTreeMap<String, String>>,
    pub(crate) trials: trial::Trials,
    pub(crate) limits: Cell<Limits>,
    pub(crate) store: RefCell<OpenStore>,
    pub(crate) connect: RefCell<Connect>,
    /// Stops what is asked now.
    stopped: RefCell<Arc<AtomicBool>>,
}

impl DataState {
    pub fn new(rt: &Runtime) -> Self {
        // Somebody waits in front of the window for these.
        let limits = Limits {
            total: std::time::Duration::from_secs(40),
            bytes: 5 << 20,
            rows: 1000,
            ..Limits::default()
        };
        Self {
            window: rt.signal(silka::paint::Size::new(1280.0, 800.0)),
            editing: rt.signal(None),
            tab: rt.signal(Tab::Settings),
            cursor: rt.signal(grid::Cursor::default()),
            sheet: rt.signal(None),
            import: rt.signal(import::ImportForm::default()),
            request: rt.signal(0),
            inputs: rt.signal(BTreeMap::new()),
            look: rt.signal(Look::Parts),
            new_field: rt.signal(String::new()),
            place: rt.signal(String::new()),
            found: rt.signal(database::Found::default()),
            typed: rt.signal(BTreeMap::new()),
            trials: trial::Trials::new(rt),
            limits: Cell::new(limits),
            store: RefCell::new(secrets::keychain()),
            connect: RefCell::new(server::real()),
            stopped: RefCell::default(),
        }
    }

    /// Keeps the secrets for trying somewhere else than in the keychain, for
    /// tests.
    pub fn keep_secrets_in(&self, store: OpenStore) {
        *self.store.borrow_mut() = store;
    }

    /// Reaches databases another way, for tests.
    pub fn connect_with(&self, connect: Connect) {
        *self.connect.borrow_mut() = connect;
    }

    /// Nothing that was asked before matters any more.
    pub(crate) fn stop(&self) {
        self.stopped.borrow().store(true, Ordering::Relaxed);
    }

    /// For another source: what was typed and found belongs to the last one.
    pub(crate) fn start_over(&self) {
        self.stop();
        self.trials.stop();
        self.cursor.set(grid::Cursor::default());
        self.sheet.set(None);
        self.request.set(0);
        self.inputs.set(BTreeMap::new());
        self.look.set(Look::Parts);
        self.new_field.set(String::new());
        self.place.set(String::new());
        self.found.set(database::Found::default());
        self.typed.set(BTreeMap::new());
    }
}

impl Studio {
    pub(crate) fn free_data_name(&self, wanted: &str) -> String {
        let taken: BTreeSet<String> = self
            .peek(|p| {
                let sources = p.sources.iter().map(|s| s.name.clone());
                sources
                    .chain(p.variables.iter().map(|v| v.name.clone()))
                    .collect()
            })
            .unwrap_or_default();
        free_name(wanted, &|name| taken.contains(name))
    }

    pub fn add_source(&self, source: DataSource) {
        self.finish_typing();
        let sources = self.peek(|p| p.sources.iter().cloned().chain([source]).collect());
        if let Some(sources) = sources {
            self.edit(Edit::SetSources { sources });
        }
    }

    /// Adds a page to work with the rows of a source, and shows it.
    pub fn make_page(&self, name: &str) {
        self.finish_typing();
        let made = self.peek(|p| studio_model::pages::page_for(p, name));
        let edits = match made {
            Some(Ok(edits)) => edits,
            Some(Err(why)) => {
                self.tell(Err(why));
                return;
            }
            None => return,
        };
        let page = edits.iter().find_map(|edit| match edit {
            Edit::AddPage { page, .. } => Some(page.id.clone()),
            _ => None,
        });
        if self.edit_all("Make a page", edits).is_none() {
            return;
        }
        self.close_dialog();
        if let Some(page) = page {
            self.open_page(&page);
        }
        self.say(
            silka::widgets::ToastTone::Success,
            "The page is made. Change it like any other.",
        );
    }

    pub fn remove_source(&self, name: &str) {
        self.finish_typing();
        let sources = self.peek(|p| {
            let left = p.sources.iter().filter(|s| s.name != name);
            left.cloned().collect()
        });
        if let Some(sources) = sources {
            self.edit(Edit::SetSources { sources });
        }
    }

    /// Changes the variables. `field` is the one being typed in, if any.
    pub fn change_variables(
        &self,
        field: Option<&str>,
        change: impl FnOnce(&mut Vec<Variable>),
    ) -> Result<(), String> {
        let Some(mut variables) = self.peek(|p| p.variables.clone()) else {
            return Ok(());
        };
        change(&mut variables);
        if field.is_none() {
            self.finish_typing();
        }
        self.edit_typing(
            field.unwrap_or("variables"),
            "Change the variables",
            vec![Edit::SetVariables { variables }],
        )
    }

    fn add_data(&self, id: &str) {
        // What was added has to be seen.
        if self.bottom_tab.peek() != BottomTab::Data || !self.settings.peek_with(|s| s.bottom) {
            self.open_bottom(BottomTab::Data);
        }
        match id.split_once(':').unwrap_or((id, "")) {
            ("service", _) => {
                let name = self.free_data_name("service");
                let new = DataSource::new(name.clone(), SourceKind::Rest(RestSource::default()));
                self.add_source(new);
                self.edit_source(&name);
            }
            ("import", _) => self.import_service(),
            ("database", _) => {
                let name = self.free_data_name(database::NEW);
                self.add_source(database::new_source(name.clone()));
                self.edit_source(&name);
            }
            ("rows", _) => {
                let row = Record::from([
                    ("id".to_string(), Value::Number(1.0)),
                    ("name".to_string(), Value::text("First")),
                ]);
                let mut rows = SampleSource::default();
                rows.rows.push(row);
                let name = self.free_data_name("rows");
                self.add_source(DataSource::new(name, SourceKind::Sample(rows)));
            }
            ("table", _) => {
                let name = self.free_data_name("records");
                let table = TableSource {
                    table: name.clone(),
                    ..TableSource::default()
                };
                let mut source = DataSource::new(name, SourceKind::Table(table));
                source
                    .fields
                    .push(Field::new("name", "Name", VariableKind::Text));
                self.add_source(source);
            }
            ("variable", kind) => {
                let kind = VariableKind::ALL
                    .into_iter()
                    .find(|k| k.title() == kind)
                    .unwrap_or(VariableKind::Text);
                let name = self.free_data_name("variable");
                let done = self.change_variables(None, |list| list.push(Variable::new(name, kind)));
                self.tell(done);
            }
            _ => {}
        }
    }
}

fn about(source: &DataSource) -> (&'static str, &'static str, String) {
    let count = |n: usize, one: &str, many: &str| {
        if n == 1 {
            format!("1 {one}")
        } else {
            format!("{n} {many}")
        }
    };
    let fields = count(source.known_fields().len(), "field", "fields");
    match &source.kind {
        SourceKind::Rest(rest) => (
            "Web service",
            "link",
            if rest.base_url.is_empty() {
                "No address yet".into()
            } else {
                rest.base_url.clone()
            },
        ),
        SourceKind::Table(_) => ("Table on the computer", "table", fields),
        SourceKind::Database(base) => ("Database", "table", base.address()),
        SourceKind::Sample(sample) => (
            "Rows in the project",
            "list",
            format!("{}, {fields}", count(sample.rows.len(), "row", "rows")),
        ),
    }
}

/// One line of the list: a name to change, what it is, and more about it.
fn entry(picture: View, name: View, kind: View, more: View, remove: View) -> View {
    pad(
        edges(1.0, EDGE, 1.0, EDGE),
        row([
            sized(20.0, FIELD, picture),
            wide(180.0, name),
            wide(150.0, kind),
            expanded(more).into(),
            remove,
        ])
        .spacing(8.0)
        .cross(CrossAlign::Start),
    )
    .into()
}

fn soft(picture: Icon) -> View {
    align_start(picture.color_raw(soft_ink(&active_theme())))
}

/// Something of the data that can be dragged to the page. Enter and a double
/// click do what is useful without a pointer: a source opens, and a field is
/// copied as it is written in a formula.
fn draggable(studio: &Studio, item: DataItem, label: &str, shown: View) -> View {
    let (s, own) = (studio.clone(), item.clone());
    drag_source(&studio.drag, DragItem::new(item).label(label), shown)
        .on_activate(move || match &own {
            DataItem::Source(name) => s.edit_source(name),
            DataItem::Field { source, field } => {
                let row = format!("{source}.selected");
                let path = studio_model::formula::field_path(&row, field);
                silka::core::clipboard::write_text(&path);
                s.say(
                    silka::widgets::ToastTone::Success,
                    format!("{path} is copied, for a formula"),
                );
            }
        })
        .into()
}

/// The fields of a source, to drag them to the page.
fn chips(studio: &Studio, source: &DataSource) -> Option<View> {
    let t = active_theme();
    let fields = source.known_fields();
    if fields.is_empty() {
        return None;
    }
    let all = fields.into_iter().map(|field| {
        let shown = crate::area::area(
            format!("Field {field} of {}", source.name),
            pad(
                edges(0.0, 7.0, 0.0, 7.0),
                high(18.0, align_start(small(&field).size(11.0))),
            ),
        )
        .focusable(false)
        .border(line_color(&t))
        .radius(9.0);
        let item = DataItem::Field {
            source: source.name.clone(),
            field: field.clone(),
        };
        draggable(studio, item, &field, shown.into())
    });
    Some(
        pad(
            edges(2.0, EDGE, 4.0, EDGE + 28.0),
            row(all).wrap().spacing(4.0),
        )
        .into(),
    )
}

fn keyed(view: View, key: String) -> View {
    pad(edges(0.0, 0.0, 0.0, 0.0), view).key(key).into()
}

/// The panel. A component of its own, so it can keep state.
pub fn data(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let Some((sources, variables)) = studio.read(|p| (p.sources.clone(), p.variables.clone()))
    else {
        return gap(0.0, 0.0);
    };
    // The field is known by its place: its name is what changes.
    let renamed = |place: String, old: &str, edit: fn(String, String) -> Edit| {
        let (s, from) = (studio.clone(), old.to_string());
        bound_input(
            &studio,
            &place.clone(),
            &format!("Name of {old}"),
            old.to_string(),
            "",
            move |to| s.edit_typing(&place, "Rename", vec![edit(from.clone(), to.into())]),
        )
    };
    let mut parts: Vec<View> = Vec::new();
    let title = |words: &str| {
        View::from(pad(
            edges(6.0, EDGE, 3.0, EDGE),
            small(words).font_semibold(),
        ))
    };
    // One line each, so they do not push the data out of sight.
    if !variables.is_empty() {
        parts.push(title("Variables"));
    }
    for (i, variable) in variables.iter().enumerate() {
        let s = studio.clone();
        let remove = icon_tool(
            small_icon(IconName::Minus).size_raw(12.0),
            &format!("Remove {}", variable.name),
            true,
        )
        .on_press(move |_| {
            let done = s.change_variables(None, |list| {
                list.remove(i);
            });
            s.tell(done);
        });
        let (r, own_kind) = (studio.clone(), studio.clone());
        let kind = popup_button(
            &studio,
            &format!("Kind of {}", variable.name),
            body(variable.kind.title()),
            variable.kind.title(),
            || {
                VariableKind::ALL
                    .iter()
                    .map(|k| item(k.title(), k.title()).into())
                    .collect()
            },
            move |title: &str| {
                let Some(kind) = VariableKind::ALL.into_iter().find(|k| k.title() == title) else {
                    return;
                };
                let done = own_kind.change_variables(None, |list| {
                    let variable = &mut list[i];
                    variable.kind = kind;
                    // What does not fit the new kind would never be used.
                    let text = variable.initial.to_typed();
                    variable.initial =
                        needs::typed_value(kind, &text).unwrap_or_else(|_| kind.empty_value());
                });
                own_kind.tell(done);
            },
        );
        let remember = small_switch(
            &format!("Remember {} until the next time", variable.name),
            variable.remember,
            move |on| {
                let done = r.change_variables(None, |list| list[i].remember = on);
                r.tell(done);
            },
        );
        let field = format!("start:{i}");
        let more: View = match variable.kind {
            VariableKind::List | VariableKind::Record => {
                pad(edges(4.0, 0.0, 0.0, 0.0), faint("Starts empty")).into()
            }
            kind => {
                let (s, key) = (studio.clone(), field.clone());
                bound_input(
                    &studio,
                    &field,
                    &format!("Start value of {}", variable.name),
                    variable.initial.to_typed(),
                    "Start value",
                    move |text| {
                        let value = needs::typed_value(kind, text)?;
                        s.change_variables(Some(&key), |list| list[i].initial = value)
                    },
                )
            }
        };
        parts.push(keyed(
            entry(
                soft(tool_icon(Tool::Formula)),
                renamed(format!("variable:{i}"), &variable.name, |from, to| {
                    Edit::RenameVariable { from, to }
                }),
                wide(140.0, kind),
                row([
                    expanded(more).into(),
                    remember,
                    pad(edges(4.0, 0.0, 0.0, 0.0), small("remember")).into(),
                ])
                .spacing(6.0)
                .cross(CrossAlign::Start)
                .into(),
                remove.into(),
            ),
            format!("variable {i}"),
        ));
    }
    if !sources.is_empty() {
        parts.push(title("Data"));
    }
    for (i, source) in sources.iter().enumerate() {
        let (kind, picture, more) = about(source);
        let (s, name) = (studio.clone(), source.name.clone());
        let remove = icon_tool(
            small_icon(IconName::Minus).size_raw(12.0),
            &format!("Remove {name}"),
            true,
        )
        .on_press(move |_| s.remove_source(&name));
        let (s, name) = (studio.clone(), source.name.clone());
        let edit = push("Edit…", true)
            .key("edit")
            .on_press(move |_| s.edit_source(&name));
        let more = row([
            expanded(pad(edges(4.0, 0.0, 0.0, 0.0), faint(more))).into(),
            wide(64.0, edit),
        ])
        .spacing(8.0);
        parts.push(keyed(
            entry(
                draggable(
                    &studio,
                    DataItem::Source(source.name.clone()),
                    &source.name,
                    soft(kind_icon(picture)),
                ),
                renamed(format!("source:{i}"), &source.name, |from, to| {
                    Edit::RenameSource { from, to }
                }),
                pad(edges(4.0, 0.0, 0.0, 0.0), faint(kind)).into(),
                more.into(),
                remove.into(),
            ),
            format!("source {i}"),
        ));
        if let Some(chips) = chips(&studio, source) {
            parts.push(keyed(chips, format!("fields {i}")));
        }
    }
    if parts.is_empty() {
        parts.push(nothing(
            "No data yet",
            "Lists and charts show rows from here. A variable remembers one thing, such as a \
             choice or a total, while the application runs.",
        ));
    }
    let s = studio.clone();
    let sign_in = push("Signing in…", true).on_press(move |_| s.edit_sign_in());
    let s = studio.clone();
    let add = popup_button(
        &studio,
        "Add data",
        body("Add"),
        "",
        || {
            let mut entries: Vec<MenuEntry> = vec![
                item("service", "Web service…").into(),
                item("import", "Web service from a description or an answer…").into(),
                item("database", "Database…").into(),
                item("table", "Table on the computer of the user").into(),
                item("rows", "Rows in the project").into(),
                separator(),
            ];
            entries.extend(VariableKind::ALL.iter().map(|k| {
                item(
                    format!("variable:{}", k.title()),
                    format!("Variable: {}", k.title()),
                )
                .into()
            }));
            entries
        },
        move |id| s.add_data(id),
    );
    stretched([
        pad(
            edges(2.0, EDGE, 4.0, EDGE),
            row([wide(96.0, add), sign_in.into()])
                .spacing(6.0)
                .cross(CrossAlign::Center),
        )
        .into(),
        expanded(scroll_view(pad(edges(0.0, 0.0, 8.0, 0.0), stretched(parts))).focusable(false))
            .into(),
    ])
}
