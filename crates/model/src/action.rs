//! What happens when something is clicked, changed or opened.
//!
//! An event holds a list of [`Action`]s. They run in order. The first one that
//! fails stops the list and runs its `on_error`; without `on_error` the
//! message of the failure is shown.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value as Json;

use crate::document::{Extra, Formula, NodeId, PageId, Project, Value};

/// The deepest nesting of `then`, `otherwise` and `on_error`.
pub const MAX_ACTION_DEPTH: usize = 8;

/// One thing to do, with what to do when it fails.
///
/// In JSON the step and `on_error` are one object:
/// `{"do": "go_to_page", "page": "home", "on_error": […]}`.
///
/// Texts in an action may embed formulas (`Saved {name.value}`), so the
/// runtime reads every [`Value`] in here with [`crate::formula::resolve_template`].
/// Inside an action list the name `result` is the answer of the action before;
/// inside `on_error` it is the message of the failure.
#[derive(Debug, Clone, PartialEq)]
pub struct Action {
    pub step: Step,
    pub on_error: Vec<Action>,
    pub extra: Extra,
}

/// The kinds of action.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Step {
    /// Shows another page.
    GoToPage { page: PageId },
    /// Shows the page that was open before.
    GoBack,
    /// Gives a variable a new value.
    SetVariable { variable: String, value: Value },
    /// Shows a short message that goes away by itself.
    ShowMessage {
        text: Value,
        #[serde(default)]
        tone: Tone,
    },
    /// Asks a question and waits for the answer.
    Confirm {
        title: Value,
        #[serde(default)]
        text: Value,
        #[serde(default = "ok")]
        confirm_label: String,
        #[serde(default = "cancel")]
        cancel_label: String,
        /// Shows the confirming button as dangerous.
        #[serde(default)]
        danger: bool,
        #[serde(default)]
        then: Vec<Action>,
        #[serde(default)]
        otherwise: Vec<Action>,
    },
    /// Chooses between two lists of actions.
    If {
        when: Formula,
        #[serde(default)]
        then: Vec<Action>,
        #[serde(default)]
        otherwise: Vec<Action>,
    },
    /// Loads a data source again.
    Refresh { source: String },
    /// Runs one operation of a web service. Its answer becomes `result`.
    CallSource {
        source: String,
        operation: String,
        /// Read in the operation as `input.<key>`.
        #[serde(default)]
        input: BTreeMap<String, Value>,
    },
    /// Adds a record. The new record becomes `result`, and the source is
    /// loaded again.
    CreateRecord {
        source: String,
        values: BTreeMap<String, Value>,
    },
    /// Changes the record with this key; other fields keep their value.
    UpdateRecord {
        source: String,
        key: Value,
        values: BTreeMap<String, Value>,
    },
    /// Removes the record with this key.
    DeleteRecord { source: String, key: Value },
    /// Makes a record the `selected` one of its source. An empty record clears
    /// the selection.
    SelectRecord { source: String, record: Value },
    /// Forgets what was typed in the inputs inside a component, so they show
    /// their `value` prop again. Without a component: the whole page.
    ClearForm {
        #[serde(default)]
        form: Option<NodeId>,
    },
    /// Checks the inputs inside a component and marks the wrong ones. Fails
    /// when one is wrong, so the actions after it do not run.
    ValidateForm {
        #[serde(default)]
        form: Option<NodeId>,
    },
    /// Opens a dialog of the current page.
    OpenDialog { dialog: NodeId },
    /// Closes a dialog, or the one in front.
    CloseDialog {
        #[serde(default)]
        dialog: Option<NodeId>,
    },
    /// Opens an address in the browser or the mail program.
    OpenLink { url: Value },
    /// Asks where to save, then writes a file.
    SaveFile {
        /// The suggested file name.
        name: Value,
        content: Value,
        #[serde(default)]
        format: FileFormat,
    },
    /// Signs in through [`Project::sign_in`].
    SignIn {
        /// Read in the operation as `input.<key>`, for example `email`.
        input: BTreeMap<String, Value>,
        /// Whether to stay signed in on this computer.
        #[serde(default)]
        stay: Value,
    },
    /// Forgets the user and shows the sign-in page.
    SignOut,
    /// Shows the application in another of its languages, and remembers it on
    /// this computer. The value is the code of the language, such as `id`.
    SetLanguage {
        #[serde(default)]
        language: Value,
    },
}

fn ok() -> String {
    "OK".into()
}

fn cancel() -> String {
    "Cancel".into()
}

/// The mood of a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    #[default]
    Info,
    Success,
    Warning,
    Error,
}

/// How [`Step::SaveFile`] writes its content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileFormat {
    /// The content as text.
    #[default]
    Text,
    /// A list of records as a table for a spreadsheet.
    Csv,
    Json,
}

impl From<Step> for Action {
    fn from(step: Step) -> Self {
        Self::new(step)
    }
}

impl Serialize for Action {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut json = serde_json::to_value(&self.step).map_err(serde::ser::Error::custom)?;
        if let Json::Object(map) = &mut json {
            if !self.on_error.is_empty() {
                let list =
                    serde_json::to_value(&self.on_error).map_err(serde::ser::Error::custom)?;
                map.insert("on_error".into(), list);
            }
            for (key, value) in &self.extra {
                map.entry(key).or_insert_with(|| value.clone());
            }
        }
        json.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Action {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let mut extra = Extra::deserialize(deserializer)?;
        let on_error = match extra.remove("on_error") {
            Some(list) => serde_json::from_value(list).map_err(D::Error::custom)?,
            None => Vec::new(),
        };
        let step: Step =
            serde_json::from_value(Json::Object(extra.clone())).map_err(D::Error::custom)?;
        // A step always writes all of its fields, so what it does not write
        // is a field of a later version.
        if let Json::Object(known) = serde_json::to_value(&step).map_err(D::Error::custom)? {
            extra.retain(|key, _| !known.contains_key(key));
        }
        Ok(Self {
            step,
            on_error,
            extra,
        })
    }
}

impl Action {
    pub fn new(step: Step) -> Self {
        Self {
            step,
            on_error: Vec::new(),
            extra: Extra::new(),
        }
    }

    /// The same action with something to do when it fails.
    pub fn or_else(mut self, on_error: Vec<Action>) -> Self {
        self.on_error = on_error;
        self
    }

    /// Visits this action and every one inside it.
    pub fn walk<'a>(&'a self, visit: &mut dyn FnMut(&'a Action)) {
        visit(self);
        for list in self.step.lists() {
            for action in list {
                action.walk(visit);
            }
        }
        for action in &self.on_error {
            action.walk(visit);
        }
    }

    pub fn walk_mut(&mut self, visit: &mut dyn FnMut(&mut Action)) {
        visit(self);
        for list in self.step.lists_mut() {
            for action in list {
                action.walk_mut(visit);
            }
        }
        for action in &mut self.on_error {
            action.walk_mut(visit);
        }
    }
}

impl Step {
    /// Every kind with its title and an empty example, for a menu of actions.
    pub fn choices() -> Vec<(&'static str, Step)> {
        let empty = String::new;
        vec![
            ("Go to a page", Step::GoToPage { page: empty() }),
            ("Go back", Step::GoBack),
            (
                "Show a message",
                Step::ShowMessage {
                    text: Value::text("Done"),
                    tone: Tone::Success,
                },
            ),
            (
                "Ask for confirmation",
                Step::Confirm {
                    title: Value::text("Are you sure?"),
                    text: Value::text(""),
                    confirm_label: ok(),
                    cancel_label: cancel(),
                    danger: false,
                    then: Vec::new(),
                    otherwise: Vec::new(),
                },
            ),
            (
                "Only if",
                Step::If {
                    when: Formula::default(),
                    then: Vec::new(),
                    otherwise: Vec::new(),
                },
            ),
            (
                "Set a variable",
                Step::SetVariable {
                    variable: empty(),
                    value: Value::text(""),
                },
            ),
            ("Open a dialog", Step::OpenDialog { dialog: empty() }),
            ("Close the dialog", Step::CloseDialog { dialog: None }),
            ("Check the inputs", Step::ValidateForm { form: None }),
            ("Clear the inputs", Step::ClearForm { form: None }),
            (
                "Add a record",
                Step::CreateRecord {
                    source: empty(),
                    values: BTreeMap::new(),
                },
            ),
            (
                "Change a record",
                Step::UpdateRecord {
                    source: empty(),
                    key: Value::Empty,
                    values: BTreeMap::new(),
                },
            ),
            (
                "Delete a record",
                Step::DeleteRecord {
                    source: empty(),
                    key: Value::Empty,
                },
            ),
            (
                "Select a record",
                Step::SelectRecord {
                    source: empty(),
                    record: Value::Empty,
                },
            ),
            ("Load data again", Step::Refresh { source: empty() }),
            (
                "Run a request or query",
                Step::CallSource {
                    source: empty(),
                    operation: empty(),
                    input: BTreeMap::new(),
                },
            ),
            (
                "Open a link",
                Step::OpenLink {
                    url: Value::text("https://"),
                },
            ),
            (
                "Save a file",
                Step::SaveFile {
                    name: Value::text("file.txt"),
                    content: Value::text(""),
                    format: FileFormat::Text,
                },
            ),
            (
                "Sign in",
                Step::SignIn {
                    input: BTreeMap::new(),
                    stay: Value::Bool(false),
                },
            ),
            ("Sign out", Step::SignOut),
            (
                "Change the language",
                Step::SetLanguage {
                    language: Value::Empty,
                },
            ),
        ]
    }

    /// The name shown in the menu of actions.
    pub fn title(&self) -> &'static str {
        match self {
            Step::GoToPage { .. } => "Go to a page",
            Step::GoBack => "Go back",
            Step::SetVariable { .. } => "Set a variable",
            Step::ShowMessage { .. } => "Show a message",
            Step::Confirm { .. } => "Ask for confirmation",
            Step::If { .. } => "Only if",
            Step::Refresh { .. } => "Load data again",
            Step::CallSource { .. } => "Run a request or query",
            Step::CreateRecord { .. } => "Add a record",
            Step::UpdateRecord { .. } => "Change a record",
            Step::DeleteRecord { .. } => "Delete a record",
            Step::SelectRecord { .. } => "Select a record",
            Step::ClearForm { .. } => "Clear the inputs",
            Step::ValidateForm { .. } => "Check the inputs",
            Step::OpenDialog { .. } => "Open a dialog",
            Step::CloseDialog { .. } => "Close the dialog",
            Step::OpenLink { .. } => "Open a link",
            Step::SaveFile { .. } => "Save a file",
            Step::SignIn { .. } => "Sign in",
            Step::SignOut => "Sign out",
            Step::SetLanguage { .. } => "Change the language",
        }
    }

    /// The lists of actions inside this one, without `on_error`.
    pub fn lists(&self) -> Vec<&Vec<Action>> {
        match self {
            Step::Confirm {
                then, otherwise, ..
            }
            | Step::If {
                then, otherwise, ..
            } => vec![then, otherwise],
            _ => Vec::new(),
        }
    }

    pub fn lists_mut(&mut self) -> Vec<&mut Vec<Action>> {
        match self {
            Step::Confirm {
                then, otherwise, ..
            }
            | Step::If {
                then, otherwise, ..
            } => vec![then, otherwise],
            _ => Vec::new(),
        }
    }

    /// The data source this step uses.
    pub fn source(&self) -> Option<&str> {
        match self {
            Step::Refresh { source }
            | Step::CallSource { source, .. }
            | Step::CreateRecord { source, .. }
            | Step::UpdateRecord { source, .. }
            | Step::DeleteRecord { source, .. }
            | Step::SelectRecord { source, .. } => Some(source),
            _ => None,
        }
    }

    pub fn source_mut(&mut self) -> Option<&mut String> {
        match self {
            Step::Refresh { source }
            | Step::CallSource { source, .. }
            | Step::CreateRecord { source, .. }
            | Step::UpdateRecord { source, .. }
            | Step::DeleteRecord { source, .. }
            | Step::SelectRecord { source, .. } => Some(source),
            _ => None,
        }
    }

    /// The component this step names by id.
    pub fn node_mut(&mut self) -> Option<&mut NodeId> {
        match self {
            Step::OpenDialog { dialog } => Some(dialog),
            Step::CloseDialog { dialog } => dialog.as_mut(),
            Step::ClearForm { form } | Step::ValidateForm { form } => form.as_mut(),
            _ => None,
        }
    }

    pub fn node(&self) -> Option<&NodeId> {
        match self {
            Step::OpenDialog { dialog } => Some(dialog),
            Step::CloseDialog { dialog } => dialog.as_ref(),
            Step::ClearForm { form } | Step::ValidateForm { form } => form.as_ref(),
            _ => None,
        }
    }

    /// Every value of this step; texts among them may embed formulas. The
    /// condition of [`Step::If`] is not a value and is not in here.
    pub fn values(&self) -> Vec<&Value> {
        match self {
            Step::SetVariable { value, .. } => vec![value],
            Step::ShowMessage { text, .. } => vec![text],
            Step::Confirm { title, text, .. } => vec![title, text],
            Step::CallSource { input, .. } => input.values().collect(),
            Step::CreateRecord { values, .. } => values.values().collect(),
            Step::UpdateRecord { key, values, .. } => {
                std::iter::once(key).chain(values.values()).collect()
            }
            Step::DeleteRecord { key, .. } => vec![key],
            Step::SelectRecord { record, .. } => vec![record],
            Step::OpenLink { url } => vec![url],
            Step::SaveFile { name, content, .. } => vec![name, content],
            Step::SignIn { input, stay } => input.values().chain([stay]).collect(),
            Step::SetLanguage { language } => vec![language],
            _ => Vec::new(),
        }
    }

    pub fn values_mut(&mut self) -> Vec<&mut Value> {
        match self {
            Step::SetVariable { value, .. } => vec![value],
            Step::ShowMessage { text, .. } => vec![text],
            Step::Confirm { title, text, .. } => vec![title, text],
            Step::CallSource { input, .. } => input.values_mut().collect(),
            Step::CreateRecord { values, .. } => values.values_mut().collect(),
            Step::UpdateRecord { key, values, .. } => {
                std::iter::once(key).chain(values.values_mut()).collect()
            }
            Step::DeleteRecord { key, .. } => vec![key],
            Step::SelectRecord { record, .. } => vec![record],
            Step::OpenLink { url } => vec![url],
            Step::SaveFile { name, content, .. } => vec![name, content],
            Step::SignIn { input, stay } => input.values_mut().chain([stay]).collect(),
            Step::SetLanguage { language } => vec![language],
            _ => Vec::new(),
        }
    }
}

/// Why a document cannot hold these actions, if it cannot.
pub(crate) fn defect(actions: &[Action]) -> Option<&'static str> {
    fn walk(actions: &[Action], depth: usize) -> Option<&'static str> {
        if actions.is_empty() {
            return None;
        }
        if depth > MAX_ACTION_DEPTH {
            return Some("actions are nested too deeply");
        }
        actions.iter().find_map(|action| {
            action
                .step
                .values()
                .into_iter()
                .find_map(Value::defect)
                .or_else(|| {
                    action
                        .step
                        .lists()
                        .into_iter()
                        .find_map(|list| walk(list, depth + 1))
                })
                .or_else(|| walk(&action.on_error, depth + 1))
        })
    }
    walk(actions, 1)
}

/// An action as a sentence: `Go to Customers`.
pub fn describe(action: &Action, project: &Project) -> String {
    let mut text = describe_step(&action.step, project);
    if !action.on_error.is_empty() {
        text.push_str("; if that fails, ");
        text.push_str(&describe_list(&action.on_error, project));
    }
    text
}

/// An event with its actions as a sentence:
/// `When clicked: go to Customers, then show “Hello”`.
pub fn describe_event(event_title: &str, actions: &[Action], project: &Project) -> String {
    if actions.is_empty() {
        return format!("{event_title}: do nothing");
    }
    format!("{event_title}: {}", describe_list(actions, project))
}

fn describe_list(actions: &[Action], project: &Project) -> String {
    if actions.is_empty() {
        return "do nothing".into();
    }
    actions
        .iter()
        .map(|action| lower_first(&describe(action, project)))
        .collect::<Vec<_>>()
        .join(", then ")
}

fn lower_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn quoted(text: &str) -> String {
    const MOST: usize = 48;
    if text.chars().count() > MOST {
        let short: String = text.chars().take(MOST).collect();
        format!("“{}…”", short.trim_end())
    } else {
        format!("“{text}”")
    }
}

fn describe_value(value: &Value) -> String {
    match value {
        Value::Formula(formula) if formula.0.trim().is_empty() => "(choose a value)".into(),
        Value::Formula(formula) => formula.0.trim().to_string(),
        Value::Text(text) => quoted(text),
        Value::Empty => "nothing".into(),
        Value::List(items) => match items.len() {
            1 => "a list with 1 item".into(),
            count => format!("a list with {count} items"),
        },
        Value::Record(_) => "a record".into(),
        other => other.to_text(),
    }
}

fn describe_fields(values: &BTreeMap<String, Value>) -> String {
    let names: Vec<&str> = values.keys().map(String::as_str).collect();
    match names.as_slice() {
        [] => String::new(),
        [only] => format!(" with {only}"),
        [most @ .., last] => format!(" with {} and {last}", most.join(", ")),
    }
}

fn chosen<'a>(name: &'a str, hint: &'a str) -> &'a str {
    if name.is_empty() {
        hint
    } else {
        name
    }
}

fn describe_step(step: &Step, project: &Project) -> String {
    let source_name = |name: &str| chosen(name, "(choose a data source)").to_string();
    let node_name = |id: &str| -> String {
        if id.is_empty() {
            return "(choose a component)".into();
        }
        match project.node(id) {
            Some((_, node)) => match node.prop("title") {
                Value::Text(title) if !title.is_empty() => quoted(&title),
                _ => quoted(&node.name),
            },
            None => "a component that no longer exists".into(),
        }
    };
    match step {
        Step::GoToPage { page } if page.is_empty() => "Go to (choose a page)".into(),
        Step::GoToPage { page } => match project.page(page) {
            Some(page) => format!("Go to {}", page.name),
            None => "Go to a page that no longer exists".into(),
        },
        Step::GoBack => "Go back".into(),
        Step::SetVariable { variable, value } => format!(
            "Set {} to {}",
            chosen(variable, "(choose a variable)"),
            describe_value(value)
        ),
        Step::ShowMessage { text, .. } => format!("Show {}", describe_value(text)),
        Step::Confirm {
            title,
            then,
            otherwise,
            ..
        } => {
            let mut text = format!(
                "Ask {}; if confirmed, {}",
                describe_value(title),
                describe_list(then, project)
            );
            if !otherwise.is_empty() {
                text.push_str("; otherwise ");
                text.push_str(&describe_list(otherwise, project));
            }
            text
        }
        Step::If {
            when,
            then,
            otherwise,
        } => {
            let mut text = format!(
                "If {}, {}",
                chosen(when.0.trim(), "(choose a condition)"),
                describe_list(then, project)
            );
            if !otherwise.is_empty() {
                text.push_str("; otherwise ");
                text.push_str(&describe_list(otherwise, project));
            }
            text
        }
        Step::Refresh { source } => format!("Load {} again", source_name(source)),
        Step::CallSource {
            source, operation, ..
        } => format!(
            "Run “{}” of {}",
            chosen(operation, "(choose an operation)"),
            source_name(source)
        ),
        Step::CreateRecord { source, values } => format!(
            "Add a record to {}{}",
            source_name(source),
            describe_fields(values)
        ),
        Step::UpdateRecord { source, values, .. } => format!(
            "Change a record in {}{}",
            source_name(source),
            describe_fields(values)
        ),
        Step::DeleteRecord { source, .. } => {
            format!("Delete a record from {}", source_name(source))
        }
        Step::SelectRecord { source, record } if record.is_empty() => {
            format!("Clear the selection of {}", source_name(source))
        }
        Step::SelectRecord { source, record } => format!(
            "Select {} in {}",
            describe_value(record),
            source_name(source)
        ),
        Step::ClearForm { form: None } => "Clear the inputs on this page".into(),
        Step::ClearForm { form: Some(id) } => format!("Clear the inputs in {}", node_name(id)),
        Step::ValidateForm { form: None } => "Check the inputs on this page".into(),
        Step::ValidateForm { form: Some(id) } => format!("Check the inputs in {}", node_name(id)),
        Step::OpenDialog { dialog } => format!("Open the dialog {}", node_name(dialog)),
        Step::CloseDialog { dialog: None } => "Close the dialog".into(),
        Step::CloseDialog { dialog: Some(id) } => format!("Close the dialog {}", node_name(id)),
        Step::OpenLink { url } => format!("Open the link {}", describe_value(url)),
        Step::SaveFile { name, .. } => format!("Save the file {}", describe_value(name)),
        Step::SignIn { .. } => "Sign in".into(),
        Step::SignOut => "Sign out".into(),
        Step::SetLanguage { language } => match language {
            Value::Text(code) if !code.is_empty() => {
                format!("Show it in {}", crate::language::language_title(code))
            }
            Value::Empty | Value::Text(_) => "Show it in (choose a language)".into(),
            other => format!("Show it in the language {}", describe_value(other)),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_is_one_object_and_keeps_unknown_fields() {
        let json = serde_json::json!({
            "do": "show_message", "text": "Hi", "tone": "success",
            "on_error": [{"do": "go_back"}], "sound": "ping"
        });
        let action: Action = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(action.on_error, vec![Step::GoBack.into()]);
        assert_eq!(action.extra.len(), 1);
        assert_eq!(serde_json::to_value(&action).unwrap(), json);
        // A field left out gets its default and does not turn up as unknown.
        let short: Action = serde_json::from_str(r#"{"do":"clear_form"}"#).unwrap();
        assert!(short.extra.is_empty());
        assert!(serde_json::from_str::<Action>(r#"{"do":"explode"}"#).is_err());
    }

    #[test]
    fn every_step_round_trips_and_has_a_title_and_sentence() {
        let project = Project::new("Shop");
        for (title, step) in Step::choices() {
            assert_eq!(step.title(), title);
            assert_eq!(step.values().len(), step.clone().values_mut().len());
            let action = Action::new(step).or_else(vec![Step::SignOut.into()]);
            let json = serde_json::to_string(&action).unwrap();
            assert_eq!(serde_json::from_str::<Action>(&json).unwrap(), action);
            assert!(describe(&action, &project).ends_with("if that fails, sign out"));
        }
    }

    #[test]
    fn sentences() {
        let project = Project::new("Shop");
        let actions = vec![
            Step::GoToPage {
                page: "home".into(),
            }
            .into(),
            Step::ShowMessage {
                text: "Hello".into(),
                tone: Tone::Info,
            }
            .into(),
        ];
        assert_eq!(
            describe_event("When clicked", &actions, &project),
            "When clicked: go to Home, then show “Hello”"
        );
        let ask = Action::new(Step::Confirm {
            title: "Delete Ana?".into(),
            text: Value::Empty,
            confirm_label: "Delete".into(),
            cancel_label: "Keep".into(),
            danger: true,
            then: vec![Step::DeleteRecord {
                source: "customers".into(),
                key: 1.into(),
            }
            .into()],
            otherwise: vec![],
        });
        assert_eq!(
            describe(&ask, &project),
            "Ask “Delete Ana?”; if confirmed, delete a record from customers"
        );
        assert_eq!(
            describe(&Step::GoToPage { page: "x".into() }.into(), &project),
            "Go to a page that no longer exists"
        );
    }

    #[test]
    fn deep_nesting_is_seen() {
        let mut action = Action::new(Step::GoBack);
        for _ in 1..MAX_ACTION_DEPTH {
            action = Action::new(Step::GoBack).or_else(vec![action]);
        }
        assert_eq!(defect(std::slice::from_ref(&action)), None);
        let deeper = Action::new(Step::GoBack).or_else(vec![action]);
        assert!(defect(&[deeper]).is_some());
    }
}
