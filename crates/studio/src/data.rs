//! The data of the application: where its rows come from, and the variables
//! that remember something while it runs. Shown below the page.
//!
//! The list with names, start values and removing works. Web services, the
//! fields of a table, example rows and signing in need editors of their own;
//! those open from here with [`Studio::open_panel`].

use std::collections::BTreeSet;

use silka::core::signals::Runtime;
use silka::core::view::pad;
use silka::prelude::*;
use silka::widgets::menu::{item, separator, MenuEntry};
use silka::widgets::Icon;
use studio_model::document::{Record, Variable, VariableKind};
use studio_model::editor::Edit;
use studio_model::names::free_name;
use studio_model::{DataSource, Field, SampleSource, SourceKind, TableSource, Value};

use crate::commands::Command;
use crate::icons::{kind_icon, tool_icon, Tool};
use crate::kit::*;
use crate::studio::Studio;

/// The commands of this panel, shown in every menu.
pub const COMMANDS: &[Command] = &[];

/// What the data panel remembers between frames, reached as `studio.data`. Nothing yet:
/// signals and caches of this module go here, not in [`crate::studio`].
pub struct DataState {}

impl DataState {
    pub fn new(_rt: &Runtime) -> Self {
        Self {}
    }
}

impl Studio {
    fn free_data_name(&self, wanted: &str) -> String {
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
        match id.split_once(':').unwrap_or((id, "")) {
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
        SourceKind::Sample(sample) => (
            "Rows in the project",
            "list",
            format!("{}, {fields}", count(sample.rows.len(), "row", "rows")),
        ),
    }
}

/// One line of the list: a name to change, what it is, and more about it.
fn entry(picture: Icon, name: View, kind: &str, more: View, remove: View) -> View {
    pad(
        edges(1.0, EDGE, 1.0, EDGE),
        row([
            sized(
                20.0,
                FIELD,
                align_start(picture.color_raw(soft_ink(&active_theme()))),
            ),
            wide(180.0, name),
            wide(150.0, pad(edges(4.0, 0.0, 0.0, 0.0), faint(kind))),
            expanded(more).into(),
            remove,
        ])
        .spacing(8.0)
        .cross(CrossAlign::Start),
    )
    .into()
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
        parts.push(keyed(
            entry(
                kind_icon(picture),
                renamed(format!("source:{i}"), &source.name, |from, to| {
                    Edit::RenameSource { from, to }
                }),
                kind,
                pad(edges(4.0, 0.0, 0.0, 0.0), faint(more)).into(),
                remove.into(),
            ),
            format!("source {i}"),
        ));
    }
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
                        let value = start_value(kind, text)?;
                        s.change_variables(Some(&key), |list| list[i].initial = value)
                    },
                )
            }
        };
        parts.push(keyed(
            entry(
                tool_icon(Tool::Formula),
                renamed(format!("variable:{i}"), &variable.name, |from, to| {
                    Edit::RenameVariable { from, to }
                }),
                variable.kind.title(),
                more,
                remove.into(),
            ),
            format!("variable {i}"),
        ));
    }
    if parts.is_empty() {
        parts.push(nothing(
            "No data yet",
            "Lists and charts show rows from here. A variable remembers one thing, such as a \
             choice or a total, while the application runs.",
        ));
    }
    let s = studio.clone();
    let add = popup_button(
        &studio,
        "Add data",
        body("Add"),
        "",
        || {
            let mut entries: Vec<MenuEntry> = vec![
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
            row([wide(96.0, add)]).cross(CrossAlign::Center),
        )
        .into(),
        expanded(scroll_view(pad(edges(0.0, 0.0, 8.0, 0.0), stretched(parts))).focusable(false))
            .into(),
    ])
}

fn start_value(kind: VariableKind, text: &str) -> Result<Value, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(kind.empty_value());
    }
    if text.starts_with('=') {
        return Ok(Value::from_typed(text));
    }
    match kind {
        VariableKind::Number => text
            .replace(',', ".")
            .parse()
            .map(Value::Number)
            .map_err(|_| "Type a number.".into()),
        VariableKind::YesNo => match text.to_lowercase().as_str() {
            "yes" | "true" => Ok(true.into()),
            "no" | "false" => Ok(false.into()),
            _ => Err("Type yes or no.".into()),
        },
        _ => Ok(Value::text(text)),
    }
}
