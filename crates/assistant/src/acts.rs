//! Actions as the model writes them. They are read last, when every page and
//! dialog they can go to exists.

use std::collections::{BTreeMap, HashSet};

use serde_json::{json, Map, Value as Json};
use studio_model::names::clean_name;
use studio_model::{
    component, Action, FileFormat, Formula, Node, NodeId, Step, Tone, Value, VariableKind,
};

use crate::build::{listed, record, short, Site, Values};
use crate::formulas;
use crate::work::{text_in, Pending, Work};

/// The words of the actions, in the order they are explained to the model.
pub(crate) const ACTIONS: [&str; 21] = [
    "go_to_page",
    "go_back",
    "open_dialog",
    "close_dialog",
    "show_message",
    "confirm",
    "if",
    "set_variable",
    "validate_form",
    "clear_form",
    "create_record",
    "update_record",
    "delete_record",
    "select_record",
    "refresh",
    "call_source",
    "open_link",
    "save_file",
    "sign_in",
    "sign_out",
    "set_language",
];

/// Where actions belong, with what can be named there.
struct Scene {
    page: String,
    names: HashSet<String>,
}

impl Work {
    pub(crate) fn finish_events(&mut self) {
        for one in std::mem::take(&mut self.pending) {
            let Pending {
                page,
                node,
                event,
                json,
            } = one;
            let project = self.project();
            let Some(found) = project.page(&page) else {
                continue;
            };
            let name = match &node {
                None => format!("page `{page}`"),
                Some(id) => match found.root.find(id) {
                    Some(node) => format!("`{}`", node.name),
                    None => continue,
                },
            };
            let mut names = HashSet::new();
            found.root.walk(&mut |node| {
                names.insert(node.name.clone());
            });
            names.extend(project.variables.iter().map(|one| one.name.clone()));
            names.extend(project.sources.iter().map(|one| one.name.clone()));
            names.extend(["item", "user", "result"].map(String::from));
            let scene = Scene {
                page: page.clone(),
                names,
            };
            self.at = format!("{name}, on_{event}");
            let mut actions = self.actions(&scene, &json);
            if let Some(id) = &node {
                self.check_first(&page, id, &mut actions);
            }
            let edit = match node {
                Some(node) => studio_model::Edit::SetEvent {
                    page,
                    node,
                    event,
                    actions,
                },
                None => {
                    let Some(page) = self.project().page(&page) else {
                        continue;
                    };
                    let mut settings = studio_model::PageSettings::of(page);
                    settings.on_open = actions;
                    studio_model::Edit::UpdatePage {
                        page: page.id.clone(),
                        settings,
                    }
                }
            };
            if let Err(why) = self.apply("Set actions", vec![edit]) {
                self.fix(why);
            }
        }
        self.at.clear();
    }

    /// Saving without looking whether everything is filled in is always an
    /// oversight when there are inputs that have to be.
    fn check_first(&self, page: &str, button: &str, actions: &mut Vec<Action>) {
        let mut saves = false;
        let mut checks = false;
        for action in actions.iter() {
            action.walk(&mut |action| {
                saves |= matches!(
                    action.step,
                    Step::CreateRecord { .. } | Step::UpdateRecord { .. }
                );
                checks |= matches!(action.step, Step::ValidateForm { .. });
            });
        }
        let Some(page) = self.project().page(page).filter(|_| saves && !checks) else {
            return;
        };
        let ruled = |node: &Node| {
            let mut found = false;
            node.walk(&mut |node| {
                found |= node.prop("required").as_bool() == Some(true)
                    || node.props.contains_key("valid_when");
            });
            found
        };
        // The nearest box around the button that has such inputs.
        let path = page.root.path_to(button);
        if let Some(form) = path.iter().rev().find(|node| ruled(node)) {
            let form = (form.kind != "page").then(|| form.id.clone());
            actions.insert(0, Action::new(Step::ValidateForm { form }));
        }
    }

    fn actions(&mut self, scene: &Scene, json: &Json) -> Vec<Action> {
        let one;
        let list = match json {
            Json::Array(list) => &list[..],
            Json::Null => return Vec::new(),
            other => {
                one = [other.clone()];
                &one[..]
            }
        };
        list.iter()
            .filter_map(|json| match self.action(scene, json) {
                Ok(action) => Some(action),
                Err(why) => {
                    self.fix(why);
                    None
                }
            })
            .collect()
    }

    fn action(&mut self, scene: &Scene, json: &Json) -> Result<Action, String> {
        let empty = Map::new();
        let (word, map) = match json {
            Json::String(word) => (word.as_str(), &empty),
            Json::Object(map) => {
                let word = ["do", "action", "type", "is"]
                    .iter()
                    .find_map(|key| map.get(*key)?.as_str());
                (word.unwrap_or_default(), map)
            }
            _ => ("", &empty),
        };
        let text = |keys: &[&str]| keys.iter().find_map(|key| map.get(*key)?.as_str());
        let any = |keys: &[&str]| keys.iter().find_map(|key| map.get(*key)).cloned();
        let word = clean_name(word);
        let step = match word.as_str() {
            "go_to_page" | "go_to" | "navigate" | "open_page" => {
                let page = text(&["page", "to", "target"]).unwrap_or_default();
                Step::GoToPage {
                    page: self.page_named(page)?,
                }
            }
            "go_back" | "back" => Step::GoBack,
            "open_dialog" | "close_dialog" => {
                let name = text(&["dialog", "name", "target"]).unwrap_or_default();
                match word == "open_dialog" {
                    true => Step::OpenDialog {
                        dialog: self.part(scene, name, true)?,
                    },
                    false if name.is_empty() => Step::CloseDialog { dialog: None },
                    false => Step::CloseDialog {
                        dialog: Some(self.part(scene, name, true)?),
                    },
                }
            }
            "validate_form" | "validate" | "clear_form" | "clear" => {
                let name = text(&["form", "name", "target"]).unwrap_or_default();
                let form = match name {
                    "" | "page" => None,
                    name => Some(self.part(scene, name, false)?),
                };
                match word.starts_with("validate") {
                    true => Step::ValidateForm { form },
                    false => Step::ClearForm { form },
                }
            }
            "show_message" | "message" | "toast" => Step::ShowMessage {
                text: self.words(text(&["text", "message", "title"]).unwrap_or_default())?,
                tone: match text(&["tone", "variant"]) {
                    Some("success") => Tone::Success,
                    Some("warning") => Tone::Warning,
                    Some("error" | "danger") => Tone::Error,
                    _ => Tone::Info,
                },
            },
            "confirm" => {
                let label = |keys: &[&str], usual: &str| text(keys).unwrap_or(usual).to_string();
                Step::Confirm {
                    title: self.words(text(&["title", "question"]).unwrap_or("Are you sure?"))?,
                    text: self.words(text(&["text", "message"]).unwrap_or_default())?,
                    confirm_label: label(&["confirm_label", "yes_label"], "OK"),
                    cancel_label: label(&["cancel_label", "no_label"], "Cancel"),
                    danger: map.get("danger").and_then(Json::as_bool).unwrap_or(false),
                    then: self.inner(scene, map, &["then", "on_confirm"]),
                    otherwise: self.inner(scene, map, &["otherwise", "else", "on_cancel"]),
                }
            }
            "if" => {
                let when = any(&["when", "condition", "if"]).unwrap_or_default();
                let when = self.when(&when)?.unwrap_or("yes".into());
                Step::If {
                    when: Formula::new(when),
                    then: self.inner(scene, map, &["then", "actions"]),
                    otherwise: self.inner(scene, map, &["otherwise", "else"]),
                }
            }
            "set_variable" | "set" => {
                let name = text(&["variable", "name"]).unwrap_or_default();
                let variable = clean_name(name);
                if self.project().variable(&variable).is_none() {
                    if scene.names.contains(&variable) {
                        return Err(format!(
                            "`{variable}` is a component and not a variable. What was entered can \
                             only be emptied, with clear_form."
                        ));
                    }
                    return Err(format!(
                        "there is no variable “{name}”. Add it with add_variable first."
                    ));
                }
                let value = any(&["value", "to"]).unwrap_or_default();
                Step::SetVariable {
                    value: self.given(scene, &value)?,
                    variable,
                }
            }
            "refresh" | "reload" => Step::Refresh {
                source: self.table_of(map)?,
            },
            "create_record" | "add_record" | "save_record" | "insert_record" => {
                let source = self.table_of(map)?;
                let values = any(&["values", "record", "data", "fields"]);
                Step::CreateRecord {
                    values: self.values(scene, &source, values, true)?,
                    source,
                }
            }
            "update_record" | "edit_record" => {
                let source = self.table_of(map)?;
                let values = any(&["values", "record", "data", "fields"]);
                Step::UpdateRecord {
                    key: self.key(scene, &source, any(&["key", "id"]))?,
                    values: self.values(scene, &source, values, false)?,
                    source,
                }
            }
            "delete_record" | "remove_record" => {
                let source = self.table_of(map)?;
                Step::DeleteRecord {
                    key: self.key(scene, &source, any(&["key", "id"]))?,
                    source,
                }
            }
            "select_record" => {
                let source = self.table_of(map)?;
                let record = any(&["record", "value"]).unwrap_or_default();
                Step::SelectRecord {
                    source,
                    record: self.given(scene, &record)?,
                }
            }
            "call_source" | "run_query" => {
                let source = self.table_of(map)?;
                let operation = text(&["operation", "query"])
                    .unwrap_or_default()
                    .to_string();
                let input = any(&["input", "values"]).unwrap_or_default();
                Step::CallSource {
                    source,
                    operation,
                    input: self.inputs(scene, &input)?,
                }
            }
            "open_link" | "open_url" => {
                let url = text(&["url", "link", "href"]).unwrap_or_default();
                let url = self.given(scene, &Json::String(url.into()))?;
                Step::OpenLink { url }
            }
            "save_file" | "export" | "download" => {
                let content = any(&["content", "value", "table"]).unwrap_or_default();
                let table = content.as_str().and_then(|name| self.source_named(name));
                let content = match table {
                    Some(name) => Value::formula(format!("{name}.rows")),
                    None => self.given(scene, &content)?,
                };
                let name = text(&["name", "file"]).unwrap_or("file.csv");
                Step::SaveFile {
                    format: match (text(&["format"]), name.rsplit_once('.')) {
                        (Some("csv"), _) | (None, Some((_, "csv"))) => FileFormat::Csv,
                        (Some("json"), _) | (None, Some((_, "json"))) => FileFormat::Json,
                        _ => FileFormat::Text,
                    },
                    name: self.words(name)?,
                    content,
                }
            }
            "sign_in" => {
                let input = any(&["input", "values"]).unwrap_or_default();
                Step::SignIn {
                    input: self.inputs(scene, &input)?,
                    stay: match any(&["stay"]) {
                        Some(stay) => self.given(scene, &stay)?,
                        None => Value::Bool(false),
                    },
                }
            }
            "sign_out" => Step::SignOut,
            "set_language" => {
                let code = text(&["language", "code"]).unwrap_or_default();
                Step::SetLanguage {
                    language: self.given(scene, &Json::String(code.into()))?,
                }
            }
            other => {
                return Err(format!(
                    "there is no action “{other}” ({}). Use one of: {}.",
                    short(json),
                    ACTIONS.join(", ")
                ))
            }
        };
        Ok(Action::new(step).or_else(self.inner(scene, map, &["on_error"])))
    }

    fn inner(&mut self, scene: &Scene, map: &Map<String, Json>, keys: &[&str]) -> Vec<Action> {
        match keys.iter().find_map(|key| map.get(*key)) {
            Some(list) => self.actions(scene, list),
            None => Vec::new(),
        }
    }

    fn words(&self, text: &str) -> Result<Value, String> {
        formulas::template(self.project(), text)
    }

    /// A value an action passes on. A text that is the name of an input means
    /// what was typed into that input.
    fn given(&self, scene: &Scene, json: &Json) -> Result<Value, String> {
        let known = |name: &str| scene.names.contains(name);
        match json {
            Json::String(text) => {
                let node = self
                    .project()
                    .page(&scene.page)
                    .and_then(|page| named(&page.root, text));
                let input = node.and_then(|node| component(&node.kind)?.value_prop);
                if let (Some(value), true) = (input, text.contains('_')) {
                    return Ok(Value::formula(format!("{text}.{value}")));
                }
                formulas::value(self.project(), &known, text)
            }
            other => Ok(Value::from_json(other.clone())),
        }
    }

    fn inputs(&self, scene: &Scene, json: &Json) -> Result<BTreeMap<String, Value>, String> {
        let mut values = BTreeMap::new();
        for (key, value) in json.as_object().into_iter().flatten() {
            values.insert(key.clone(), self.given(scene, value)?);
        }
        Ok(values)
    }

    fn key(&self, scene: &Scene, source: &str, json: Option<Json>) -> Result<Value, String> {
        let known = self.project().source(source);
        let field = known.map_or("id", |source| source.key_field.as_str());
        match json {
            Some(Json::String(text)) if !matches!(text.as_str(), "" | "id") => {
                self.given(scene, &Json::String(text))
            }
            _ => Ok(Value::formula(format!("{source}.selected.{field}"))),
        }
    }

    fn table_of(&self, map: &Map<String, Json>) -> Result<String, String> {
        let name = ["source", "table", "data"]
            .iter()
            .find_map(|key| map.get(*key)?.as_str())
            .unwrap_or_default();
        self.source_named(name).ok_or_else(|| self.no_source(name))
    }

    /// The values of a record. Without any, the inputs of the page that are
    /// called after the fields are meant.
    fn values(
        &mut self,
        scene: &Scene,
        source: &str,
        json: Option<Json>,
        new: bool,
    ) -> Result<Values, String> {
        let mut values = Values::new();
        let given = match json {
            Some(Json::Object(map)) => map,
            _ => Map::new(),
        };
        let place = Value::text(source);
        for (key, value) in &given {
            let key = self.field(&place, key)?;
            values.insert(key, self.given(scene, value)?);
        }
        let Some(table) = self.project().source(source).cloned() else {
            return Ok(values);
        };
        let Some(page) = self.project().page(&scene.page).cloned() else {
            return Ok(values);
        };
        if given.is_empty() || new {
            for field in &table.fields {
                if values.contains_key(&field.name) || !(given.is_empty() || field.required) {
                    continue;
                }
                let input = [
                    field.name.clone(),
                    format!("{}_input", field.name),
                    format!("{}_field", field.name),
                    format!("{}_text_field", field.name),
                    format!("{}_number_field", field.name),
                    format!("{}_select", field.name),
                ]
                .iter()
                .find_map(|name| named(&page.root, name))
                .and_then(|node| Some((node, component(&node.kind)?.value_prop?)));
                if let Some((node, value)) = input {
                    let formula = format!("{}.{value}", node.name);
                    values.insert(field.name.clone(), Value::formula(formula));
                }
            }
        }
        // What is worked out from the other fields is worked out from what is
        // stored with them.
        for field in &table.fields {
            if values.contains_key(&field.name) {
                continue;
            }
            let Some(formula) = self.facts(source, &field.name).formula else {
                continue;
            };
            let parts: BTreeMap<&str, &Value> = values
                .iter()
                .map(|(name, value)| (name.as_str(), value))
                .collect();
            if let Some(formula) = with_values(&formula, &parts) {
                values.insert(field.name.clone(), Value::formula(formula));
            }
        }
        if values.is_empty() {
            return Err(format!(
                "say what to store in “{source}”: \"values\": {{field: \"=input_name.value\"}}."
            ));
        }
        Ok(values)
    }

    /// The id of a component of the page by its name.
    fn part(&self, scene: &Scene, name: &str, dialog: bool) -> Result<NodeId, String> {
        let page = self
            .project()
            .page(&scene.page)
            .ok_or("the page is gone.")?;
        let clean = clean_name(name);
        let mut dialogs = Vec::new();
        page.root.walk(&mut |node| {
            if node.kind == "dialog" {
                dialogs.push(node);
            }
        });
        if dialog {
            let titled = |node: &&Node| {
                let title = node.prop("title");
                clean_name(title.as_text().unwrap_or_default()) == clean
            };
            let found = dialogs
                .iter()
                .find(|node| node.name == clean)
                .or_else(|| {
                    dialogs
                        .iter()
                        .find(|node| node.name == format!("{clean}_dialog"))
                })
                .or_else(|| dialogs.iter().find(|node| titled(node)))
                .or_else(|| {
                    dialogs
                        .first()
                        .filter(|_| dialogs.len() == 1 && clean.is_empty())
                });
            if let Some(node) = found {
                return Ok(node.id.clone());
            }
            let names: Vec<&str> = dialogs.iter().map(|node| node.name.as_str()).collect();
            return Err(format!(
                "there is no dialog “{name}” on page `{}`. Dialogs there: {}.",
                scene.page,
                listed(&names)
            ));
        }
        if let Some(node) = named(&page.root, &clean) {
            return Ok(node.id.clone());
        }
        Err(format!(
            "there is no component “{name}” on page `{}`.",
            scene.page
        ))
    }

    /// `{"is": "form", "source": ..}`: a card with an input for every field
    /// and a button that saves.
    pub(crate) fn form(
        &mut self,
        site: &mut Site,
        map: &Map<String, Json>,
        parent: &str,
    ) -> Option<Node> {
        let source = match self.table_of(map) {
            Ok(source) => source,
            Err(why) => {
                self.fix(format!("a form needs the table it saves to: {why}"));
                return None;
            }
        };
        let table = self.project().source(&source)?.clone();
        let wanted: Vec<String> = map
            .get("fields")
            .and_then(Json::as_array)
            .into_iter()
            .flatten()
            .filter_map(|field| {
                field
                    .as_str()
                    .or_else(|| text_in(field, &["name", "field"]))
            })
            .filter_map(|field| self.field(&Value::text(&source), field).ok())
            .collect();
        let mut children = Vec::new();
        let mut values = Map::new();
        // An empty form of a name that is taken on the page still has to
        // store what is in its own inputs.
        for field in &table.fields {
            let asked = wanted.is_empty() || wanted.contains(&field.name) || field.required;
            let facts = self.facts(&source, &field.name);
            if field.automatic || !asked || facts.formula.is_some() {
                continue;
            }
            if matches!(field.kind, VariableKind::List | VariableKind::Record) {
                continue;
            }
            let name = studio_model::names::free_name(&format!("{}_input", field.name), &|name| {
                site.taken.contains(name)
            });
            values.insert(field.name.clone(), json!(format!("={name}.value")));
            let mut input = self.input_for(&source, field);
            input["name"] = name.into();
            children.push(input);
        }
        let words = self.words.clone();
        let label = text_in_map(map, &["save_label", "button", "submit_label"]);
        let message = text_in_map(map, &["message", "success_message"]);
        let form = match text_in_map(map, &["name"]) {
            Some(name) => clean_name(name),
            None => format!("{}_form", self.one(&source)),
        };
        let form = studio_model::names::free_name(&form, &|name| site.taken.contains(name));
        let mut actions = vec![
            json!({"do": "validate_form", "form": form}),
            json!({"do": "create_record", "source": source, "values": values}),
            json!({"do": "clear_form", "form": form}),
            json!({
                "do": "show_message",
                "text": message.map_or(words.saved(&self.one_title(&source)), str::to_string),
                "tone": "success"
            }),
        ];
        if let Some(page) = text_in_map(map, &["go_to", "then_page"]) {
            actions.push(json!({"do": "go_to_page", "page": page}));
        }
        children.push(json!({
            "is": "button",
            "name": format!("save_{}", self.one(&source)),
            "label": label.unwrap_or(&words.save),
            "on_click": actions
        }));
        let mut card = Map::new();
        card.insert("is".into(), "card".into());
        card.insert("name".into(), form.into());
        for key in ["title", "subtitle", "width", "max_width"] {
            if let Some(value) = map.get(key) {
                card.insert(key.into(), value.clone());
            }
        }
        card.insert("children".into(), children.into());
        self.components(site, &Json::Object(card), parent).pop()
    }

    /// The input for a field, in the language of the model.
    pub(crate) fn input_for(&self, source: &str, field: &studio_model::Field) -> Json {
        let facts = self.facts(source, &field.name);
        let title = match field.title.is_empty() {
            true => crate::build::titled(&field.name),
            false => field.title.clone(),
        };
        let mut input = json!({"label": title});
        let small = field.name.to_lowercase();
        let kind = match (&facts.choices, field.kind) {
            (Some(choices), _) => {
                input["options"] = choices.clone();
                match choices.is_string() {
                    true => "combo_box",
                    false => "select",
                }
            }
            (None, VariableKind::Number) => "number_field",
            (None, VariableKind::YesNo) => "checkbox",
            (None, VariableKind::Date) if !field.with_time => "date_picker",
            _ if facts.long => "text_area",
            _ => "text_field",
        };
        input["is"] = kind.into();
        if field.required && kind != "checkbox" {
            input["required"] = true.into();
        }
        if kind == "text_field" {
            if small.contains("email") {
                input["mode"] = "email".into();
            } else if small.contains("phone") || small.contains("telepon") {
                input["mode"] = "phone".into();
            }
        }
        input
    }
}

/// Puts the values of a record in the place of its fields: `quantity * price`
/// becomes `quantity_input.value * price_input.value`. `None` when one of the
/// fields is not there.
pub(crate) fn with_values(formula: &str, values: &BTreeMap<&str, &Value>) -> Option<String> {
    let expr = studio_model::parse(formula).ok()?;
    let mut places = Vec::new();
    let mut missing = false;
    expr.walk(&mut |part| {
        let path = match &part.kind {
            studio_model::formula::ExprKind::Field { .. } => part.as_path(),
            studio_model::formula::ExprKind::Name(_) => part.as_path(),
            _ => None,
        };
        let field = match path.as_deref() {
            Some(["item", field]) => *field,
            // The `item` inside of `item.field` was seen already.
            _ => return,
        };
        match values
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(field))
        {
            Some((_, Value::Formula(formula))) => {
                let simple = formula
                    .source()
                    .chars()
                    .all(|c| c.is_alphanumeric() || "._".contains(c));
                places.push((
                    part.start,
                    part.end,
                    match simple {
                        true => formula.source().to_string(),
                        false => format!("({formula})", formula = formula.source()),
                    },
                ));
            }
            Some((_, Value::Text(text))) => {
                let text = text.replace('"', "\"\"");
                places.push((part.start, part.end, format!("\"{text}\"")));
            }
            Some((_, value)) => places.push((part.start, part.end, value.to_text())),
            None => missing = true,
        }
    });
    if missing {
        return None;
    }
    let mut text = formula.to_string();
    places.sort_by_key(|(start, ..)| *start);
    for (start, end, value) in places.into_iter().rev() {
        text.replace_range(start..end, &value);
    }
    Some(text)
}

fn text_in_map<'a>(map: &'a Map<String, Json>, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|key| map.get(*key)?.as_str())
}

pub(crate) fn named<'a>(root: &'a Node, name: &str) -> Option<&'a Node> {
    let mut found = None;
    root.walk(&mut |node| {
        if found.is_none() && node.name == name {
            found = Some(node);
        }
    });
    found
}

/// Kept here for the tables, whose example rows are records too.
pub(crate) fn rows(json: &Json) -> Vec<studio_model::Record> {
    json.as_array()
        .into_iter()
        .flatten()
        .filter(|row| row.is_object())
        .map(record)
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    /// A new action of the Studio has to be taught to the assistant too.
    #[test]
    fn every_action_of_the_studio_is_offered() {
        let known: BTreeSet<String> = Step::choices()
            .into_iter()
            .map(|(_, step)| {
                serde_json::to_value(step).unwrap()["do"]
                    .as_str()
                    .unwrap()
                    .into()
            })
            .collect();
        let offered: BTreeSet<String> = ACTIONS.iter().map(|one| one.to_string()).collect();
        assert_eq!(offered, known);
    }
}
