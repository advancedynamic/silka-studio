//! The project as the model gets to see it: in the same words it writes
//! itself, without anything it must not know. Rows, start values, addresses,
//! pictures and folders are never in here.

use serde_json::{json, Map, Value as Json};
use studio_model::{
    component, Action, Column, Field, Navigation, Node, Page, SourceKind, Value, VariableKind,
};

use crate::build::titled;
use crate::safety::{value_is_secret, without_secrets};
use crate::work::Work;

/// A page that is written out in full may be this long, in characters.
const PAGE: usize = 14_000;
/// Everything about the project together.
const WHOLE: usize = 24_000;
/// The longest text of a component.
const TEXT: usize = 300;

/// What is sent about the project. `examples` also sends the example rows,
/// which somebody may have copied from real ones.
pub(crate) fn project(work: &Work, page: Option<&str>, node: Option<&str>, examples: bool) -> Json {
    let project = work.project();
    let mut whole = json!({
        "application": clip(&project.name),
        "navigation": match project.navigation {
            Navigation::Sidebar => "sidebar",
            Navigation::Tabs => "tabs",
            Navigation::None => "none",
        },
        "start_page": project.start_page,
        "currency": project.currency,
    });
    if !project.variables.is_empty() {
        whole["variables"] = project
            .variables
            .iter()
            .map(|one| json!({"name": one.name, "type": type_name(one.kind)}))
            .collect();
    }
    if !project.sources.is_empty() {
        whole["tables"] = project
            .sources
            .iter()
            .map(|source| table(work, &source.name, examples))
            .collect();
    }
    if project.sign_in.is_some() {
        whole["sign_in"] = "is set up".into();
    }
    if let Some((page, node)) = node.and_then(|id| project.node(id)) {
        whole["selected_component"] = json!({"page": page.id, "name": node.name});
    }
    if let Some(page) = page.and_then(|id| project.page(id)) {
        whole["open_page"] = page.id.clone().into();
    }
    let full: Vec<Json> = project
        .pages
        .iter()
        .map(|page| self::page(work, page))
        .collect();
    let size = |json: &Json| json.to_string().len();
    let mut room = WHOLE.saturating_sub(size(&whole));
    // The open page first, then as many others as there is room for.
    let mut order: Vec<usize> = (0..full.len()).collect();
    order.sort_by_key(|at| Some(project.pages[*at].id.as_str()) != page);
    let mut pages = vec![Json::Null; full.len()];
    for at in order {
        let size = size(&full[at]);
        pages[at] = if size <= PAGE && size <= room {
            full[at].clone()
        } else {
            outline(&project.pages[at])
        };
        room = room.saturating_sub(pages[at].to_string().len());
    }
    whole["pages"] = pages.into();
    whole
}

/// A page, or one component of it, in full.
pub(crate) fn look(work: &Work, page: &Page, name: Option<&str>) -> Json {
    let found = name.map(|name| {
        let mut found = None;
        page.root.walk(&mut |node| {
            if found.is_none() && node.name == name {
                found = Some(node);
            }
        });
        found
    });
    let json = match found {
        Some(Some(node)) => self::node(work, page, node),
        Some(None) => outline(page),
        None => self::page(work, page),
    };
    match json.to_string().len() > 2 * PAGE {
        true => outline(page),
        false => json,
    }
}

fn page(work: &Work, page: &Page) -> Json {
    let mut json = head(page);
    let content: Vec<Json> = page
        .root
        .children
        .iter()
        .map(|child| node(work, page, child))
        .collect();
    json["content"] = content.into();
    if !page.on_open.is_empty() {
        json["on_open"] = actions(page, &page.on_open);
    }
    json
}

fn head(page: &Page) -> Json {
    let mut json = json!({"page": page.id, "title": clip(&page.name)});
    if !page.in_menu {
        json["menu"] = false.into();
    }
    json
}

/// Only what there is and what it is called.
fn outline(page: &Page) -> Json {
    fn add(node: &Node, depth: usize, lines: &mut Vec<Json>) {
        if lines.len() >= 150 {
            return;
        }
        let mut line = format!("{}{}: {}", "  ".repeat(depth), node.name, node.kind);
        if let Some(Value::Text(source)) = node.props.get("source") {
            line.push_str(&format!(" of {source}"));
        }
        lines.push(line.into());
        for child in &node.children {
            add(child, depth + 1, lines);
        }
    }
    let mut found = Vec::new();
    for child in &page.root.children {
        add(child, 0, &mut found);
    }
    let mut json = head(page);
    json["only_names"] = found.into();
    json
}

fn table(work: &Work, name: &str, examples: bool) -> Json {
    let Some(source) = work.project().source(name) else {
        return Json::Null;
    };
    let mut json = json!({
        "name": source.name,
        "fields": source.fields.iter().map(|one| field(work, name, one)).collect::<Vec<_>>(),
    });
    match &source.kind {
        SourceKind::Table(_) => {}
        SourceKind::Sample(_) => json["saved"] = false.into(),
        SourceKind::Rest(rest) => {
            json["kind"] = "web service".into();
            json["operations"] = rest
                .operations
                .iter()
                .map(|one| Json::from(one.name.clone()))
                .collect();
        }
        SourceKind::Database(database) => {
            json["kind"] = "database".into();
            json["queries"] = database
                .queries
                .iter()
                .map(|one| Json::from(one.name.clone()))
                .collect();
        }
    }
    if source.fields.is_empty() {
        json["fields"] = source.known_fields().into();
    }
    if examples {
        let rows = source.design_rows().iter().take(5).map(|row| {
            let row: Map<String, Json> = row
                .iter()
                .filter(|(name, value)| !value_is_secret(name, value))
                .map(|(name, value)| (name.clone(), clip(&value.to_text()).into()))
                .collect();
            Json::Object(row)
        });
        json["examples"] = rows.collect();
    }
    json
}

fn field(work: &Work, source: &str, field: &Field) -> Json {
    let facts = work.facts(source, &field.name);
    let kind = match (&facts.choices, field.kind) {
        (Some(_), _) => "choice",
        (None, VariableKind::Number) if facts.money => "money",
        (None, VariableKind::Date) if field.with_time => "date_time",
        (None, kind) => type_name(kind),
    };
    let mut json = json!({"name": field.name, "type": kind});
    if !field.title.is_empty() && field.title != titled(&field.name) {
        json["title"] = clip(&field.title).into();
    }
    if field.required {
        json["required"] = true.into();
    }
    if let Some(choices) = facts.choices.filter(Json::is_array) {
        json["choices"] = choices;
    }
    json
}

fn type_name(kind: VariableKind) -> &'static str {
    match kind {
        VariableKind::Text => "text",
        VariableKind::Number => "number",
        VariableKind::YesNo => "yes_no",
        VariableKind::Date => "date",
        VariableKind::List => "list",
        VariableKind::Record => "record",
    }
}

fn node(work: &Work, page: &Page, one: &Node) -> Json {
    let mut json = Map::new();
    json.insert("is".into(), one.kind.clone().into());
    json.insert("name".into(), one.name.clone().into());
    let source = one.props.get("source").cloned().unwrap_or_default();
    for (key, value) in &one.props {
        let shown = match (key.as_str(), value) {
            ("source", Value::List(rows)) => format!("({} rows typed in)", rows.len()).into(),
            ("image", _) => "(a picture)".into(),
            ("columns", value) if one.kind == "table" => columns(work, &source, value),
            // A password in an input is a mistake the checker reports.
            ("value", value) if one.prop("mode").as_text() == Some("password") => {
                match value.is_empty() {
                    true => continue,
                    false => "(hidden)".into(),
                }
            }
            (_, value) => plain(value),
        };
        json.insert(key.clone(), shown);
    }
    let usual = component(&one.kind)
        .map(|spec| spec.sample().layout)
        .unwrap_or_default();
    if let (Ok(Json::Object(layout)), Ok(usual)) = (
        serde_json::to_value(&one.layout),
        serde_json::to_value(&usual),
    ) {
        for (key, value) in layout {
            if usual.get(&key) != Some(&value) {
                json.entry(key).or_insert(value);
            }
        }
    }
    if let Some(when) = &one.visible_when {
        json.insert("show_when".into(), formula(when.source()));
    }
    if let Some(when) = &one.enabled_when {
        json.insert("enabled_when".into(), formula(when.source()));
    }
    for (event, list) in &one.events {
        json.insert(format!("on_{event}"), actions(page, list));
    }
    if !one.children.is_empty() {
        let children: Vec<Json> = one
            .children
            .iter()
            .map(|child| node(work, page, child))
            .collect();
        json.insert("children".into(), children.into());
    }
    Json::Object(json)
}

fn columns(work: &Work, source: &Value, value: &Value) -> Json {
    Column::list_from(value)
        .into_iter()
        .map(|column| {
            if column == work.column(source, &column.field) {
                return column.field.into();
            }
            let mut json = json!({"field": column.field, "title": clip(&column.title)});
            if let Some(value) = &column.value {
                json["value"] = formula(value.source());
            }
            if !column.format.is_empty() {
                json["format"] = column.format.into();
            }
            if column.badge {
                json["badge"] = true.into();
            }
            json
        })
        .collect()
}

/// Actions with the names of dialogs and forms instead of their ids.
fn actions(page: &Page, list: &[Action]) -> Json {
    let mut list = list.to_vec();
    for action in &mut list {
        action.walk_mut(&mut |action| {
            if let Some(id) = action.step.node_mut() {
                if let Some(node) = page.root.find(id) {
                    id.clone_from(&node.name);
                }
            }
            for value in action.step.values_mut() {
                *value = from_plain(plain(value));
            }
        });
    }
    let mut json = serde_json::to_value(&list).unwrap_or_default();
    without_empty(&mut json);
    json
}

/// What a model writes itself is a text with `=`; the project stores a
/// formula another way.
fn from_plain(json: Json) -> Value {
    Value::from_json(json)
}

fn without_empty(json: &mut Json) {
    match json {
        Json::Array(list) => list.iter_mut().for_each(without_empty),
        Json::Object(map) => {
            map.retain(|_, value| {
                !(value.is_null() || value.as_array().is_some_and(Vec::is_empty))
            });
            map.values_mut().for_each(without_empty);
        }
        _ => {}
    }
}

fn plain(value: &Value) -> Json {
    match value {
        Value::Formula(one) => formula(one.source()),
        Value::Text(text) => clip(text).into(),
        Value::List(items) => items.iter().take(20).map(plain).collect(),
        Value::Record(fields) => Json::Object(
            fields
                .iter()
                .map(|(key, value)| {
                    let shown = match value_is_secret(key, value) {
                        true => "(hidden)".into(),
                        false => plain(value),
                    };
                    (key.clone(), shown)
                })
                .collect(),
        ),
        other => other.to_json(),
    }
}

fn formula(source: &str) -> Json {
    format!("={}", without_secrets(source)).into()
}

fn clip(text: &str) -> String {
    let text = without_secrets(text);
    match text.char_indices().nth(TEXT) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text,
    }
}
