//! What can be filled in for every action.

use std::collections::BTreeMap;
use std::rc::Rc;

use silka::core::view::pad;
use silka::prelude::*;
use silka::widgets::menu::{item, separator, MenuEntry};
use studio_model::catalog;
use studio_model::document::{Node, Project, Value, Variable, VariableKind};
use studio_model::formula::field_path;
use studio_model::language::language_title;
use studio_model::{Action, DataSource, FileFormat, Formula, Purpose, SourceKind, Step, Tone};

use super::cards::At;
use super::{action_at, list_mut, Path};
use crate::data::needs::{inputs_of, typed_value};
use crate::formula_field::{formula_field, link_line, FormulaInput, FormulaKind};
use crate::kit::*;
use crate::studio::{node_title, Studio};

const TONES: [(Tone, &str); 4] = [
    (Tone::Info, "Note"),
    (Tone::Success, "Good"),
    (Tone::Warning, "Careful"),
    (Tone::Error, "Wrong"),
];

/// Changes one action. What is typed in one field is one step to undo.
#[derive(Clone)]
struct Change {
    at: At,
    path: Path,
}

impl Change {
    fn field(&self, what: &str) -> String {
        format!("action:{:?}:{:?}:{what}", self.at.spot, self.path)
    }

    fn edited(&self, change: impl FnOnce(&mut Step)) -> Option<Vec<Action>> {
        let mut all = self.at.all();
        let (index, list) = self.path.split_last()?;
        change(&mut list_mut(&mut all, list)?.get_mut(*index)?.step);
        Some(all)
    }

    fn now(&self, change: impl FnOnce(&mut Step)) {
        if let Some(all) = self.edited(change) {
            self.at.put(all);
        }
    }

    fn typing(&self, what: &str, change: impl FnOnce(&mut Step)) -> Result<(), String> {
        let studio = &self.at.studio;
        let spot = &self.at.spot;
        let edit = self
            .edited(change)
            .and_then(|all| studio.actions_edit(&spot.owner, &spot.event, all));
        studio.edit_typing(
            &self.field(what),
            "Change an action",
            edit.into_iter().collect(),
        )
    }
}

/// Things to choose one of, with their id and name.
type Options = Vec<(String, String)>;

fn pick(
    studio: &Studio,
    label: &str,
    chosen: &str,
    options: Options,
    none: &str,
    choose: impl Fn(&str) + Clone + 'static,
) -> View {
    let name = options.iter().find(|(id, _)| id == chosen);
    let gone = name.is_none() && !chosen.is_empty();
    let shown = match name {
        Some((_, name)) => body(name),
        None if gone => body(format!("{chosen} (is gone)")).text_color(ColorToken::Destructive),
        None => faint(none).size(13.0),
    };
    let value = name.map_or(chosen, |(_, name)| name).to_string();
    popup_button(
        studio,
        label,
        shown,
        &value,
        move || {
            if options.is_empty() {
                return vec![item("", "There is nothing to choose yet")
                    .enabled(false)
                    .into()];
            }
            options
                .iter()
                .map(|(id, name)| item(id, name).into())
                .collect()
        },
        choose,
    )
    .into()
}

fn choice_menu(entries: Vec<MenuEntry>, more: (&str, &str)) -> Vec<MenuEntry> {
    let mut entries = entries;
    if !entries.is_empty() {
        entries.push(separator());
    }
    entries.push(item(more.0, more.1).into());
    entries
}

fn pages(project: &Project) -> Options {
    let pages = project.pages.iter();
    pages.map(|p| (p.id.clone(), p.name.clone())).collect()
}

fn sources(project: &Project, fits: impl Fn(&DataSource) -> bool) -> Options {
    let sources = project.sources.iter().filter(|s| fits(s));
    sources.map(|s| (s.name.clone(), s.name.clone())).collect()
}

/// The components of the page of an event that fit.
fn components(at: &At, project: &Project, fits: impl Fn(&Node) -> bool) -> Options {
    let mut found = Vec::new();
    let page = at.place.page.as_ref().and_then(|id| project.page(id));
    if let Some(page) = page {
        page.root.walk(&mut |node| {
            if node.id != page.root.id && fits(node) {
                found.push((node.id.clone(), node_title(node)));
            }
        });
    }
    found
}

fn has_inputs(node: &Node) -> bool {
    let is_input = |n: &Node| catalog::component(&n.kind).is_some_and(|s| s.is_input());
    let mut any = false;
    node.walk(&mut |inner| any |= inner.id != node.id && is_input(inner));
    any
}

/// Whether a source can do what the record actions want of it.
fn can(source: &DataSource, purpose: Purpose) -> bool {
    match &source.kind {
        SourceKind::Rest(rest) => rest.operation_for(purpose).is_some(),
        SourceKind::Database(base) => {
            !base.read_only
                && !base.table.is_empty()
                && (purpose == Purpose::Create || !source.key_field.is_empty())
        }
        SourceKind::Table(_) | SourceKind::Sample(_) => true,
    }
}

fn operations(source: &DataSource) -> Options {
    let names: Vec<&String> = match &source.kind {
        SourceKind::Rest(rest) => rest.operations.iter().map(|op| &op.name).collect(),
        SourceKind::Database(base) => base.queries.iter().map(|q| &q.name).collect(),
        _ => Vec::new(),
    };
    names.into_iter().map(|n| (n.clone(), n.clone())).collect()
}

/// What to fill in by itself: whatever there is only one of, and the record
/// that is selected.
pub(super) fn filled(at: &At, mut step: Step) -> Step {
    let only = |options: Options| match options.as_slice() {
        [(id, _)] => id.clone(),
        _ => String::new(),
    };
    let own = at.place.page.clone().unwrap_or_default();
    at.studio.peek(|project| match &mut step {
        Step::GoToPage { page } => {
            let mut others = pages(project);
            others.retain(|(id, _)| *id != own);
            *page = only(others);
        }
        Step::OpenDialog { dialog } => {
            *dialog = only(components(at, project, |n| n.kind == "dialog"));
        }
        Step::SetVariable { variable, value } => {
            let variables = project.variables.iter();
            *variable = only(variables.map(|v| (v.name.clone(), String::new())).collect());
            if let Some(known) = project.variable(variable) {
                *value = known.kind.empty_value();
            }
        }
        Step::Refresh { source } => *source = only(sources(project, |_| true)),
        Step::CallSource {
            source, operation, ..
        } => {
            *source = only(sources(project, |s| !operations(s).is_empty()));
            if let Some(known) = project.source(source) {
                *operation = only(operations(known));
            }
        }
        Step::CreateRecord { source, values } => {
            *source = only(sources(project, |s| can(s, Purpose::Create)));
            *values = from_inputs(at, project, source);
        }
        Step::UpdateRecord {
            source,
            key,
            values,
        } => {
            *source = only(sources(project, |s| can(s, Purpose::Update)));
            *key = key_of(at, project, source);
            *values = from_inputs(at, project, source);
        }
        Step::DeleteRecord { source, key } => {
            *source = only(sources(project, |s| can(s, Purpose::Delete)));
            *key = key_of(at, project, source);
        }
        Step::SelectRecord { source, record } => {
            *source = only(sources(project, |_| true));
            if at.place.per_row {
                *record = Value::formula("item");
            }
        }
        Step::SignIn { input, .. } => {
            for name in sign_in_inputs(project) {
                let value = input_for(at, project, &name, &name);
                input.insert(name, value.unwrap_or_else(|| Value::text("")));
            }
        }
        _ => {}
    });
    step
}

/// The record that is meant most often: the row it happened to, or the
/// selected one.
fn key_of(at: &At, project: &Project, source: &str) -> Value {
    let Some(source) = project.source(source) else {
        return Value::Empty;
    };
    if source.key_field.is_empty() {
        return Value::Empty;
    }
    let row = if at.place.per_row {
        "item".to_string()
    } else {
        format!("{}.selected", source.name)
    };
    Value::formula(field_path(&row, &source.key_field))
}

/// The input of the page that is about a field, by its name or its label.
fn input_for(at: &At, project: &Project, field: &str, title: &str) -> Option<Value> {
    let page = project.page(at.place.page.as_ref()?)?;
    let same = |a: &str, b: &str| {
        let plain = |t: &str| {
            t.chars()
                .filter(|c| c.is_alphanumeric())
                .collect::<String>()
                .to_lowercase()
        };
        !a.is_empty() && plain(a) == plain(b)
    };
    let mut found = None;
    page.root.walk(&mut |node| {
        let Some(spec) = catalog::component(&node.kind) else {
            return;
        };
        let (true, Some(value)) = (spec.is_input(), spec.value_prop) else {
            return;
        };
        let label = node.prop("label").to_text();
        let fits = [node.name.as_str(), label.as_str()]
            .into_iter()
            .any(|own| same(own, field) || same(own, title));
        if found.is_none() && fits && !node.name.is_empty() {
            found = Some(Value::formula(format!("{}.{value}", node.name)));
        }
    });
    found
}

fn from_inputs(at: &At, project: &Project, source: &str) -> BTreeMap<String, Value> {
    let Some(source) = project.source(source) else {
        return BTreeMap::new();
    };
    record_fields(source, false)
        .into_iter()
        .filter_map(|field| {
            let value = input_for(at, project, &field.name, &field.title)?;
            Some((field.name, value))
        })
        .collect()
}

fn sign_in_inputs(project: &Project) -> Vec<String> {
    let Some(sign_in) = &project.sign_in else {
        return Vec::new();
    };
    if sign_in.oauth.is_some() {
        return Vec::new();
    }
    project
        .source(&sign_in.source)
        .map(|source| inputs_of(source, &sign_in.operation))
        .unwrap_or_default()
}

struct FieldLine {
    name: String,
    title: String,
    kind: VariableKind,
    required: bool,
}

/// The fields somebody fills in for a record.
fn record_fields(source: &DataSource, with_key: bool) -> Vec<FieldLine> {
    source
        .known_fields()
        .into_iter()
        .filter_map(|name| {
            let listed = source.fields.iter().find(|f| f.name == name);
            if listed.is_some_and(|f| f.automatic) {
                return None;
            }
            // A key that nobody listed is given by the source itself.
            if name == source.key_field && listed.is_none() && !with_key {
                return None;
            }
            Some(FieldLine {
                title: listed
                    .map(|f| f.title.clone())
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| name.clone()),
                kind: listed.map_or(VariableKind::Text, |f| f.kind),
                required: listed.is_some_and(|f| f.required),
                name,
            })
        })
        .collect()
}

pub(super) fn can_fail(step: &Step) -> bool {
    !matches!(
        step,
        Step::GoBack
            | Step::ShowMessage { .. }
            | Step::ClearForm { .. }
            | Step::CloseDialog { .. }
            | Step::SignOut
            | Step::SetLanguage { .. }
    )
}

/// What still has to be chosen before the action can work.
pub(super) fn missing(project: &Project, action: &Action) -> Option<&'static str> {
    let no_source = |name: &str| project.source(name).is_none();
    match &action.step {
        Step::GoToPage { page } if project.page(page).is_none() => Some("Choose a page."),
        Step::SetLanguage {
            language: Value::Empty,
        } => Some("Choose a language."),
        Step::SetVariable { variable, .. } if project.variable(variable).is_none() => {
            Some("Choose a variable.")
        }
        Step::If { when, .. } if when.source().trim().is_empty() => Some("Choose a condition."),
        Step::OpenDialog { dialog } if project.node(dialog).is_none() => Some("Choose a dialog."),
        Step::Refresh { source }
        | Step::CallSource { source, .. }
        | Step::CreateRecord { source, .. }
        | Step::UpdateRecord { source, .. }
        | Step::DeleteRecord { source, .. }
        | Step::SelectRecord { source, .. }
            if no_source(source) =>
        {
            Some("Choose which data.")
        }
        Step::CallSource {
            source, operation, ..
        } => {
            let known = project.source(source).map(operations).unwrap_or_default();
            (!known.iter().any(|(id, _)| id == operation)).then_some("Choose what to run.")
        }
        Step::UpdateRecord { key, .. } | Step::DeleteRecord { key, .. } if key.is_empty() => {
            Some("Say which record.")
        }
        Step::OpenLink { url } if matches!(url.as_text(), Some("" | "https://")) => {
            Some("Enter the address.")
        }
        Step::SignIn { .. } if project.sign_in.is_none() => {
            Some("Set up signing in first: Data, then Signing in.")
        }
        _ => None,
    }
}

// -- the fields ---------------------------------------------------------------

/// A value that can be typed or worked out.
struct ValueField<'a> {
    what: &'a str,
    label: &'a str,
    value: &'a Value,
    kind: VariableKind,
    hint: &'a str,
    long: bool,
}

fn value_field(
    change: &Change,
    field: ValueField<'_>,
    set: impl Fn(&mut Step, Value) + 'static,
) -> View {
    let ValueField {
        what,
        label,
        value,
        kind,
        hint,
        long,
    } = field;
    let (own, key) = (change.clone(), what.to_string());
    let is_text = kind == VariableKind::Text;
    formula_field(
        &change.at.studio,
        FormulaInput {
            field: change.field(what),
            label: label.into(),
            saved: match value {
                Value::Bool(true) => "yes".into(),
                Value::Bool(false) => "no".into(),
                Value::List(_) | Value::Record(_) => value.to_json().to_string(),
                other => other.to_typed(),
            },
            placeholder: hint.into(),
            kind: if long {
                FormulaKind::LongText
            } else {
                FormulaKind::Text
            },
            place: change.at.place.clone(),
        },
        Rc::new(move |text| {
            // A text may have formulas in braces, whatever the field is.
            let value = if is_text || (text.contains('{') && !text.starts_with('{')) {
                Value::from_typed(text)
            } else {
                typed_value(kind, text)?
            };
            own.typing(&key, |step| set(step, value))
        }),
    )
}

fn words(change: &Change, what: &str, label: &str, value: &Value, hint: &str) -> View {
    let key = what.to_string();
    value_field(
        change,
        ValueField {
            what,
            label,
            value,
            kind: VariableKind::Text,
            hint,
            long: false,
        },
        move |step, new| match (step, key.as_str()) {
            (Step::Confirm { title, .. }, "title") => *title = new,
            (Step::Confirm { text, .. }, "text") => *text = new,
            (Step::OpenLink { url }, _) => *url = new,
            (Step::SaveFile { name, .. }, "name") => *name = new,
            (Step::SaveFile { content, .. }, "content") => *content = new,
            (Step::UpdateRecord { key, .. } | Step::DeleteRecord { key, .. }, _) => *key = new,
            (Step::SelectRecord { record, .. }, _) => *record = new,
            (Step::SignIn { stay, .. }, _) => *stay = new,
            (Step::SetLanguage { language }, _) => *language = new,
            _ => {}
        },
    )
}

/// The fields of an open card.
pub(super) fn fields(at: &At, path: &Path, action: &Action) -> Vec<View> {
    let change = Change {
        at: at.clone(),
        path: path.clone(),
    };
    if action_at(&at.all(), path).is_none() {
        return Vec::new();
    }
    let studio = &at.studio;
    let project = |f: &dyn Fn(&Project) -> Options| studio.peek(|p| f(p)).unwrap_or_default();
    let c = || change.clone();
    match &action.step {
        Step::GoBack => vec![small("There is nothing to set.").into()],
        Step::SignOut => vec![small("There is nothing to set.").into()],
        Step::SetLanguage { language } => {
            let field = |options: Vec<(String, String)>, chosen: &str| {
                let own = c();
                pick(
                    studio,
                    "Language",
                    chosen,
                    options,
                    "Choose a language",
                    move |id| {
                        own.now(|step| {
                            *step = Step::SetLanguage {
                                language: Value::text(id),
                            };
                        });
                    },
                )
            };
            let options = project(&|p| {
                let codes = p.languages.codes().into_iter();
                codes
                    .map(|code| (code.to_string(), language_title(code).to_string()))
                    .collect()
            });
            let mut parts = Vec::new();
            match language {
                // A formula, such as the value of a menu with languages.
                Value::Formula(_) => parts.push(named(
                    "Language",
                    words(&change, "language", "Language", language, "id"),
                )),
                other => {
                    let few = options.len() < 2;
                    parts.push(named(
                        "Language",
                        field(options, other.as_text().unwrap_or_default()),
                    ));
                    if few {
                        parts.push(
                            small("Add a language in the File menu, under “Languages and translations”.")
                                .into(),
                        );
                    }
                }
            }
            parts
        }
        Step::GoToPage { page } => {
            let own = c();
            vec![named(
                "Page",
                pick(
                    studio,
                    "Page",
                    page,
                    project(&pages),
                    "Choose a page",
                    move |id| own.now(|step| *step = Step::GoToPage { page: id.into() }),
                ),
            )]
        }
        Step::SetVariable { variable, value } => variable_fields(&change, variable, value),
        Step::ShowMessage { text, tone } => {
            let own = c();
            vec![
                named(
                    "Words",
                    value_field(
                        &change,
                        ValueField {
                            what: "text",
                            label: "Words of the message",
                            value: text,
                            kind: VariableKind::Text,
                            hint: "Saved",
                            long: false,
                        },
                        |step, new| {
                            if let Step::ShowMessage { text, .. } = step {
                                *text = new;
                            }
                        },
                    ),
                ),
                named(
                    "Tone",
                    // Four words side by side do not fit here.
                    pick(
                        studio,
                        "Tone",
                        TONES
                            .iter()
                            .find(|(is, _)| is == tone)
                            .map_or("", |(_, title)| title),
                        TONES
                            .iter()
                            .map(|(_, title)| (title.to_string(), title.to_string()))
                            .collect(),
                        "",
                        move |id| {
                            let Some((new, _)) = TONES.iter().find(|(_, title)| *title == id)
                            else {
                                return;
                            };
                            own.now(|step| {
                                if let Step::ShowMessage { tone, .. } = step {
                                    *tone = *new;
                                }
                            });
                        },
                    ),
                ),
            ]
        }
        Step::Confirm {
            title,
            text,
            confirm_label,
            cancel_label,
            danger,
            ..
        } => {
            let button = |what: &'static str, label: &str, saved: &str| {
                let own = c();
                let field = change.field(what);
                bound_input(studio, &field, label, saved.into(), "", move |text| {
                    if text.trim().is_empty() {
                        return Err("The button needs a word.".into());
                    }
                    own.typing(what, |step| {
                        if let Step::Confirm {
                            confirm_label,
                            cancel_label,
                            ..
                        } = step
                        {
                            if what == "yes" {
                                *confirm_label = text.into();
                            } else {
                                *cancel_label = text.into();
                            }
                        }
                    })
                })
            };
            let own = c();
            vec![
                named(
                    "Question",
                    words(&change, "title", "Question", title, "Are you sure?"),
                ),
                named(
                    "Explanation",
                    words(&change, "text", "Explanation", text, "Optional"),
                ),
                named("Yes button", button("yes", "Yes button", confirm_label)),
                named("No button", button("no", "No button", cancel_label)),
                named(
                    "Dangerous",
                    small_switch("Dangerous", *danger, move |on| {
                        own.now(|step| {
                            if let Step::Confirm { danger, .. } = step {
                                *danger = on;
                            }
                        });
                    }),
                ),
            ]
        }
        Step::If { when, .. } => {
            let own = c();
            vec![formula_field(
                studio,
                FormulaInput {
                    field: format!("condition:{}", change.field("when")),
                    label: "Condition".into(),
                    saved: when.source().to_string(),
                    placeholder: "For example: total > 100".into(),
                    kind: FormulaKind::Formula,
                    place: at.place.clone(),
                },
                Rc::new(move |text| {
                    own.typing("when", |step| {
                        if let Step::If { when, .. } = step {
                            *when = Formula::new(text);
                        }
                    })
                }),
            )]
        }
        Step::Refresh { source } => vec![source_field(&change, source, |_| true)],
        Step::CallSource {
            source,
            operation,
            input,
        } => {
            let mut parts = vec![source_field(&change, source, |s| {
                !matches!(s.kind, SourceKind::Table(_) | SourceKind::Sample(_))
            })];
            let known = studio.peek(|p| p.source(source).cloned()).flatten();
            let Some(known) = known else { return parts };
            let own = c();
            parts.push(named(
                "Run",
                pick(
                    studio,
                    "What to run",
                    operation,
                    operations(&known),
                    "Choose one",
                    move |id| {
                        own.now(|step| {
                            if let Step::CallSource { operation, .. } = step {
                                *operation = id.into();
                            }
                        });
                    },
                ),
            ));
            let lines = named_lines(inputs_of(&known, operation), &known, input);
            parts.extend(value_lines(&change, "Values", lines, input));
            parts
        }
        Step::CreateRecord { source, values } => {
            let mut parts = vec![source_field(&change, source, |s| can(s, Purpose::Create))];
            parts.extend(record_lines(&change, source, values));
            parts
        }
        Step::UpdateRecord {
            source,
            key,
            values,
        } => {
            let mut parts = vec![
                source_field(&change, source, |s| can(s, Purpose::Update)),
                named(
                    "Which one",
                    words(&change, "key", "Which record", key, "The key of the record"),
                ),
            ];
            parts.extend(record_lines(&change, source, values));
            parts
        }
        Step::DeleteRecord { source, key } => vec![
            source_field(&change, source, |s| can(s, Purpose::Delete)),
            named(
                "Which one",
                words(&change, "key", "Which record", key, "The key of the record"),
            ),
        ],
        Step::SelectRecord { source, record } => vec![
            source_field(&change, source, |_| true),
            named(
                "Record",
                words(&change, "record", "Record", record, "Empty: none"),
            ),
        ],
        Step::ClearForm { form } | Step::ValidateForm { form } => {
            let options = studio
                .peek(|p| components(at, p, has_inputs))
                .unwrap_or_default();
            vec![named(
                "Where",
                optional(&change, "Where", form.as_ref(), options, "The whole page"),
            )]
        }
        Step::OpenDialog { dialog } => {
            let own = c();
            let options = studio
                .peek(|p| components(at, p, |n| n.kind == "dialog"))
                .unwrap_or_default();
            let mut parts = vec![named(
                "Dialog",
                pick(
                    studio,
                    "Dialog",
                    dialog,
                    options.clone(),
                    "Choose a dialog",
                    move |id| own.now(|step| *step = Step::OpenDialog { dialog: id.into() }),
                ),
            )];
            if options.is_empty() {
                parts.push(
                    small("This page has no dialog yet. Add one from the components first.").into(),
                );
            }
            parts
        }
        Step::CloseDialog { dialog } => {
            let options = studio
                .peek(|p| components(at, p, |n| n.kind == "dialog"))
                .unwrap_or_default();
            vec![named(
                "Dialog",
                optional(
                    &change,
                    "Dialog",
                    dialog.as_ref(),
                    options,
                    "The one in front",
                ),
            )]
        }
        Step::OpenLink { url } => vec![named(
            "Address",
            words(&change, "url", "Address", url, "https://"),
        )],
        Step::SaveFile {
            name,
            content,
            format,
        } => {
            let own = c();
            vec![
                named(
                    "File name",
                    words(&change, "name", "File name", name, "report.csv"),
                ),
                named(
                    "Kind",
                    choices(
                        "Kind of file",
                        &[
                            (FileFormat::Text, "Text"),
                            (FileFormat::Csv, "Table"),
                            (FileFormat::Json, "JSON"),
                        ],
                        *format,
                        move |new| {
                            own.now(|step| {
                                if let Step::SaveFile { format, .. } = step {
                                    *format = new;
                                }
                            });
                        },
                    ),
                ),
                named(
                    "Content",
                    words(
                        &change,
                        "content",
                        "Content",
                        content,
                        if *format == FileFormat::Text {
                            "Words or =…"
                        } else {
                            "For example: =customers.rows"
                        },
                    ),
                ),
            ]
        }
        Step::SignIn { input, stay } => {
            let mut parts = Vec::new();
            let known = studio
                .peek(|p| {
                    let source = p.source(&p.sign_in.as_ref()?.source)?.clone();
                    Some((source, sign_in_inputs(p)))
                })
                .flatten();
            if let Some((source, names)) = known {
                let lines = named_lines(names, &source, input);
                parts.extend(value_lines(&change, "What is sent", lines, input));
            }
            parts.push(named(
                "Stay signed in",
                value_field(
                    &change,
                    ValueField {
                        what: "stay",
                        label: "Stay signed in",
                        value: stay,
                        kind: VariableKind::YesNo,
                        hint: "yes, no or =…",
                        long: false,
                    },
                    |step, new| {
                        if let Step::SignIn { stay, .. } = step {
                            *stay = new;
                        }
                    },
                ),
            ));
            parts
        }
    }
}

/// A component to choose, or none.
fn optional(
    change: &Change,
    label: &str,
    chosen: Option<&String>,
    mut options: Options,
    none: &str,
) -> View {
    options.insert(0, (String::new(), none.to_string()));
    let own = change.clone();
    pick(
        &change.at.studio,
        label,
        chosen.map_or("", String::as_str),
        options,
        none,
        move |id| {
            let id = Some(id.to_string()).filter(|id| !id.is_empty());
            own.now(|step| {
                if let Step::ClearForm { form }
                | Step::ValidateForm { form }
                | Step::CloseDialog { dialog: form } = step
                {
                    *form = id;
                }
            });
        },
    )
}

fn source_field(change: &Change, chosen: &str, fits: impl Fn(&DataSource) -> bool) -> View {
    let studio = &change.at.studio;
    let options = studio.peek(|p| sources(p, &fits)).unwrap_or_default();
    let is_empty = options.is_empty();
    let own = change.clone();
    let control = pick(
        studio,
        "Data",
        chosen,
        options,
        "Choose the data",
        move |id| {
            let studio = own.at.studio.clone();
            let id = id.to_string();
            own.now(|step| {
                if let Some(source) = step.source_mut() {
                    source.clone_from(&id);
                }
                // The key and the fields of the other source mean nothing here.
                studio.peek(|p| match step {
                    Step::UpdateRecord { key, values, .. } => {
                        *key = key_of(&own.at, p, &id);
                        *values = from_inputs(&own.at, p, &id);
                    }
                    Step::CreateRecord { values, .. } => {
                        *values = from_inputs(&own.at, p, &id);
                    }
                    Step::DeleteRecord { key, .. } => *key = key_of(&own.at, p, &id),
                    Step::CallSource {
                        operation, input, ..
                    } => {
                        input.clear();
                        *operation = match p.source(&id).map(operations).as_deref() {
                            Some([(one, _)]) => one.clone(),
                            _ => String::new(),
                        };
                    }
                    _ => {}
                });
            });
        },
    );
    if is_empty {
        let open = studio.clone();
        return stretched([
            named("Data", control),
            link_line("There is no data for this yet. Add some…", move || {
                open.run("view.data");
            }),
        ]);
    }
    named("Data", control)
}

fn variable_fields(change: &Change, chosen: &str, value: &Value) -> Vec<View> {
    let studio = &change.at.studio;
    let known = studio.peek(|p| p.variable(chosen).cloned()).flatten();
    let shown = match &known {
        Some(variable) => body(&variable.name),
        None if chosen.is_empty() => faint("Choose a variable").size(13.0),
        None => body(format!("{chosen} (is gone)")).text_color(ColorToken::Destructive),
    };
    let (menu, own) = (studio.clone(), change.clone());
    let button = popup_button(
        studio,
        "Variable",
        shown,
        chosen,
        move || {
            let entries = menu
                .peek(|p| {
                    p.variables
                        .iter()
                        .map(|v| item(format!("own:{}", v.name), &v.name).into())
                        .collect()
                })
                .unwrap_or_default();
            choice_menu(entries, ("new", "A new variable"))
        },
        move |id: &str| {
            let name = match id.strip_prefix("own:") {
                Some(name) => name.to_string(),
                None => {
                    let studio = &own.at.studio;
                    let name = studio.free_data_name("variable");
                    let new = Variable::new(name.clone(), VariableKind::Text);
                    let done = studio.change_variables(None, |list| list.push(new));
                    if done.is_err() {
                        studio.tell(done);
                        return;
                    }
                    name
                }
            };
            let kind = own.at.studio.peek(|p| p.variable(&name).map(|v| v.kind));
            let empty = kind.flatten().map(VariableKind::empty_value);
            own.now(|step| {
                *step = Step::SetVariable {
                    variable: name,
                    value: empty.unwrap_or_default(),
                }
            });
        },
    );
    let mut parts = vec![named("Variable", button)];
    if let Some(variable) = known {
        parts.push(named(
            "New value",
            value_field(
                change,
                ValueField {
                    what: "value",
                    label: "New value",
                    value,
                    kind: variable.kind,
                    hint: hint_for(variable.kind),
                    long: false,
                },
                |step, new| {
                    if let Step::SetVariable { value, .. } = step {
                        *value = new;
                    }
                },
            ),
        ));
        if variable.kind == VariableKind::YesNo {
            let (own, name) = (change.clone(), variable.name.clone());
            parts.push(link_line("Turn yes into no, and no into yes", move || {
                own.now(|step| {
                    if let Step::SetVariable { value, .. } = step {
                        *value = Value::formula(format!("NOT({name})"));
                    }
                });
            }));
        }
    }
    parts
}

pub(super) fn hint_for(kind: VariableKind) -> &'static str {
    match kind {
        VariableKind::Text => "Words or =…",
        VariableKind::Number => "12 or =…",
        VariableKind::YesNo => "yes, no or =…",
        VariableKind::Date => "2026-05-31 or =TODAY()",
        VariableKind::List => "=customers.rows",
        VariableKind::Record => "=customers.selected",
    }
}

fn record_lines(change: &Change, source: &str, values: &BTreeMap<String, Value>) -> Vec<View> {
    let studio = &change.at.studio;
    let Some(known) = studio.peek(|p| p.source(source).cloned()).flatten() else {
        return Vec::new();
    };
    let mut lines = record_fields(&known, false);
    // A value for a field that is not there any more has to be seen to be
    // removed.
    for name in values.keys() {
        if !lines.iter().any(|line| line.name == *name) {
            lines.push(FieldLine {
                name: name.clone(),
                title: name.clone(),
                kind: VariableKind::Text,
                required: false,
            });
        }
    }
    let mut parts = value_lines(change, "Values", lines, values);
    let fitting = studio
        .peek(|p| from_inputs(&change.at, p, source))
        .unwrap_or_default();
    if fitting
        .iter()
        .any(|(name, value)| values.get(name) != Some(value))
    {
        let own = change.clone();
        parts.push(link_line(
            "Take the values from the inputs of the page",
            move || {
                own.now(|step| {
                    if let Step::CreateRecord { values, .. } | Step::UpdateRecord { values, .. } =
                        step
                    {
                        values.extend(fitting.clone());
                    }
                });
            },
        ));
    }
    parts
}

fn named_lines(
    names: Vec<String>,
    source: &DataSource,
    given: &BTreeMap<String, Value>,
) -> Vec<FieldLine> {
    let mut names = names;
    for name in given.keys() {
        if !names.contains(name) {
            names.push(name.clone());
        }
    }
    let known = record_fields(source, true);
    names
        .into_iter()
        .map(|name| {
            let field = known.iter().find(|f| f.name == name);
            FieldLine {
                title: field.map_or_else(|| name.clone(), |f| f.title.clone()),
                kind: field.map_or(VariableKind::Text, |f| f.kind),
                required: field.is_some_and(|f| f.required),
                name,
            }
        })
        .collect()
}

/// A value for every field; an empty one is left out.
fn value_lines(
    change: &Change,
    title: &str,
    lines: Vec<FieldLine>,
    values: &BTreeMap<String, Value>,
) -> Vec<View> {
    if lines.is_empty() {
        return Vec::new();
    }
    let mut parts: Vec<View> =
        vec![pad(edges(4.0, 0.0, 0.0, 0.0), small(title).font_semibold()).into()];
    for line in lines {
        let key = line.name.clone();
        let hint = if line.required {
            "Has to be filled in"
        } else {
            "Left as it is"
        };
        parts.push(named(
            &line.title,
            value_field(
                change,
                ValueField {
                    what: &format!("value:{}", line.name),
                    label: &line.title,
                    value: values.get(&line.name).unwrap_or(&Value::Empty),
                    kind: line.kind,
                    hint,
                    long: false,
                },
                move |step, new| {
                    let (Step::CallSource { input: values, .. }
                    | Step::CreateRecord { values, .. }
                    | Step::UpdateRecord { values, .. }
                    | Step::SignIn { input: values, .. }) = step
                    else {
                        return;
                    };
                    if new.is_empty() {
                        values.remove(&key);
                    } else {
                        values.insert(key.clone(), new);
                    }
                },
            ),
        ));
    }
    parts
}
