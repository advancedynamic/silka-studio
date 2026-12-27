//! Components as the model writes them, made into components of the project.
//!
//! What cannot be understood is left out and reported, so one wrong word does
//! not cost a whole page.

use std::collections::{BTreeMap, HashSet};

use serde_json::{json, Map, Value as Json};
use studio_model::catalog::{catalog, component, fits, Accepts, ComponentSpec, Editor, PropSpec};
use studio_model::names::{clean_name, free_name};
use studio_model::{
    style, Align, Column, ColumnAlign, Edges, Formula, Justify, Layout, Node, NodeId, PageId,
    Record, Series, Size, SourceKind, Value,
};

use crate::formulas;
use crate::work::{text_in, Pending, Work};

/// A page while components are added to it.
pub(crate) struct Site {
    pub page: PageId,
    /// Names that cannot be given again on this page.
    pub taken: HashSet<String>,
    /// Components that belong directly in the page, wherever they were put.
    pub dialogs: Vec<Node>,
}

/// The settings that place a component, not a part of what it shows.
const LAYOUT: [&str; 9] = [
    "width",
    "height",
    "max_width",
    "padding",
    "gap",
    "align",
    "justify",
    "background",
    "radius",
];

/// Other words for the same component.
const KINDS: [(&str, &str); 34] = [
    ("input", "text_field"),
    ("textbox", "text_field"),
    ("text_input", "text_field"),
    ("textarea", "text_area"),
    ("number_input", "number_field"),
    ("number", "number_field"),
    ("dropdown", "select"),
    ("combobox", "combo_box"),
    ("toggle", "switch"),
    ("date", "date_picker"),
    ("date_field", "date_picker"),
    ("datepicker", "date_picker"),
    ("file", "file_picker"),
    ("radio_group", "radio"),
    ("title", "heading"),
    ("header", "heading"),
    ("label", "text"),
    ("paragraph", "text"),
    ("container", "column"),
    ("section", "column"),
    ("box", "column"),
    ("stack", "column"),
    ("vstack", "column"),
    ("hstack", "row"),
    ("panel", "card"),
    ("modal", "dialog"),
    ("popup", "dialog"),
    ("data_table", "table"),
    ("kpi", "stat"),
    ("metric", "stat"),
    ("chart", "bar_chart"),
    ("tag", "badge"),
    ("separator", "divider"),
    ("menu", "menu_button"),
];

/// Other words for the same setting. The first one the component has counts.
const PROPS: [(&str, &[&str]); 16] = [
    ("title", &["label", "text"]),
    ("label", &["text", "title"]),
    ("text", &["label", "title", "description"]),
    ("content", &["text"]),
    ("description", &["subtitle", "help", "text"]),
    ("subtitle", &["description"]),
    ("message", &["text"]),
    ("data", &["source"]),
    ("table", &["source"]),
    ("type", &["mode", "variant", "tone"]),
    ("style", &["variant"]),
    ("default", &["value"]),
    ("default_value", &["value"]),
    ("href", &["url"]),
    ("choices", &["options", "items"]),
    ("options", &["items"]),
];

fn kind_of(word: &str) -> Option<&'static ComponentSpec> {
    let name = clean_name(word);
    let found = |name: &str| component(name).filter(|spec| spec.kind != "page");
    found(&name)
        .or_else(|| {
            let (_, kind) = KINDS.iter().find(|(other, _)| *other == name)?;
            found(kind)
        })
        .or_else(|| {
            let bare = name.replace('_', "");
            catalog().iter().find(|spec| {
                spec.kind != "page"
                    && (spec.kind.replace('_', "") == bare || clean_name(spec.title) == name)
            })
        })
}

impl Work {
    /// A place to add to an existing page, or a new one with this id.
    pub(crate) fn site(&self, page: &str) -> Site {
        let project = self.project();
        let mut taken: HashSet<String> = project
            .variables
            .iter()
            .map(|variable| variable.name.clone())
            .chain(project.sources.iter().map(|source| source.name.clone()))
            .collect();
        if let Some(page) = project.page(page) {
            page.root.walk(&mut |node| {
                taken.insert(node.name.clone());
            });
        }
        taken.insert("page".into());
        Site {
            page: page.into(),
            taken,
            dialogs: Vec::new(),
        }
    }

    /// The components of a list, or of a single one.
    pub(crate) fn components(&mut self, site: &mut Site, json: &Json, parent: &str) -> Vec<Node> {
        let one;
        let list = match json {
            Json::Array(list) => list,
            Json::Null => return Vec::new(),
            other => {
                one = [other.clone()];
                &one[..]
            }
        };
        list.iter()
            .filter_map(|json| self.component(site, json, parent))
            .collect()
    }

    fn component(&mut self, site: &mut Site, json: &Json, parent: &str) -> Option<Node> {
        let map = match json {
            Json::String(text) => {
                let map = json!({"is": "text", "text": text});
                return self.component(site, &map, parent);
            }
            Json::Object(map) => map,
            _ => return None,
        };
        let mut map = flat(map);
        let word = ["is", "kind", "component", "type"]
            .iter()
            .find_map(|key| match map.get(*key) {
                // `type` is also how an input says that it is for an email.
                Some(Json::String(word)) if *key != "type" || kind_of(word).is_some() => {
                    Some((*key, word.clone()))
                }
                _ => None,
            });
        let Some((key, word)) = word else {
            self.fix(format!(
                "a component has no “is” that says what it is: {}",
                short(json)
            ));
            return None;
        };
        map.remove(key);
        if clean_name(&word) == "form" {
            return self.form(site, &map, parent);
        }
        let Some(spec) = kind_of(&word) else {
            let kinds: Vec<&str> = catalog().iter().map(|spec| spec.kind).skip(1).collect();
            self.fix(format!(
                "there is no component “{word}”. Use one of: {}.",
                kinds.join(", ")
            ));
            return None;
        };
        self.node(site, spec, map, parent)
    }

    fn node(
        &mut self,
        site: &mut Site,
        spec: &'static ComponentSpec,
        mut map: Map<String, Json>,
        parent: &str,
    ) -> Option<Node> {
        if spec.kind != "dialog" {
            if let Err(why) = fits(parent, spec.kind) {
                self.fix(why);
                return None;
            }
        }
        let mut node = Node::new(spec.kind);
        node.layout = spec.sample().layout;
        node.name = self.new_name(site, spec, &map);
        node.id = self.free_id(&site.page, &node.name);
        map.remove("name");
        let children = ["children", "content", "components"]
            .into_iter()
            .find(|key| spec.prop(key).is_none() && map.get(*key).is_some_and(|c| !c.is_string()))
            .and_then(|key| map.remove(key));
        let children = children.or_else(|| {
            // Tabs are often given as a list called after them.
            (spec.kind == "tabs").then(|| map.remove("tabs").or_else(|| map.remove("items")))?
        });
        self.settings(site, &mut node, map);
        if let Some(children) = children {
            if spec.accepts == Accepts::None {
                if children.as_array().is_none_or(|list| !list.is_empty()) {
                    self.fix(format!(
                        "nothing can be put inside `{}`, because it is a {}. Put it next to it.",
                        node.name, spec.kind
                    ));
                }
            } else {
                let children = match spec.kind {
                    "tabs" => as_tabs(children),
                    _ => children,
                };
                node.children = self.components(site, &children, spec.kind);
            }
        }
        if parent == "page" && spec.kind == "card" && node.layout.max_width.is_none() {
            // A form as wide as the window is hard to read.
            if node.children.iter().any(is_input) {
                node.layout.max_width = Some(640.0);
            }
        }
        if spec.kind == "dialog" && parent != "page" {
            site.dialogs.push(node);
            return None;
        }
        Some(node)
    }

    fn new_name(
        &mut self,
        site: &mut Site,
        spec: &ComponentSpec,
        map: &Map<String, Json>,
    ) -> String {
        let given = map.get("name").and_then(Json::as_str).unwrap_or_default();
        let wanted = match clean_name(given) {
            name if !name.is_empty() => name,
            _ => {
                let title = ["label", "title"]
                    .iter()
                    .find_map(|key| map.get(*key)?.as_str());
                let title: String = clean_name(title.unwrap_or_default());
                match title.is_empty() || title.len() > 30 {
                    true => spec.kind.to_string(),
                    false => format!("{title}_{}", spec.kind),
                }
            }
        };
        let mut name = free_name(&wanted, &|name| site.taken.contains(name));
        if name != wanted {
            // `customers_2` says less than `customers_table`.
            let longer = format!("{wanted}_{}", spec.kind);
            if !site.taken.contains(&longer) {
                name = longer;
            }
            if !given.is_empty() {
                self.note(format!(
                    "the name `{wanted}` was taken, so this {} is called `{name}`; use that in \
                     formulas and actions",
                    spec.kind
                ));
            }
        }
        site.taken.insert(name.clone());
        name
    }

    /// An id nothing in the project has.
    pub(crate) fn free_id(&mut self, page: &str, name: &str) -> NodeId {
        let wanted = format!("{page}-{name}");
        let mut id = wanted.clone();
        let mut number = 2;
        while !self.ids.insert(id.clone()) {
            id = format!("{wanted}-{number}");
            number += 1;
        }
        id
    }

    /// Everything a component is given besides its name and what is inside.
    pub(crate) fn settings(&mut self, site: &Site, node: &mut Node, map: Map<String, Json>) {
        let Some(spec) = component(&node.kind) else {
            return;
        };
        let names: HashSet<String> = site.taken.clone();
        for (key, json) in map {
            if LAYOUT.contains(&key.as_str()) && spec.prop(&key).is_none() {
                if let Err(why) = layout(&mut node.layout, &key, &json) {
                    self.fix(format!("`{}`: {why}", node.name));
                }
                continue;
            }
            let word = clean_name(&key);
            let word = word.as_str();
            if let Some(event) = word.strip_prefix("on_").or(word.strip_prefix("on")) {
                let known = spec.event(event).is_some()
                    || (spec.kind == "page" && matches!(event, "open" | "load"));
                if known || spec.prop(word).is_none() {
                    self.event(site, node, spec, event, json);
                    continue;
                }
            }
            match word {
                "show_when" | "visible_when" | "visible" | "enabled_when" | "enabled"
                | "hide_when" | "disabled_when" | "disabled"
                    if spec.prop(word).is_none() =>
                {
                    match self.when(&json) {
                        Ok(when) => {
                            let not = matches!(word, "hide_when" | "disabled_when" | "disabled");
                            let when = when.map(|when| match not {
                                true => Formula::new(format!("NOT({when})")),
                                false => Formula::new(when),
                            });
                            match word {
                                "show_when" | "visible_when" | "visible" | "hide_when" => {
                                    node.visible_when = when;
                                }
                                _ => node.enabled_when = when,
                            }
                        }
                        Err(why) => self.fix(format!("`{}`, {word}: {why}", node.name)),
                    }
                    continue;
                }
                _ => {}
            }
            let Some(prop) = prop_of(spec, word) else {
                if !json.is_null() {
                    let keys: Vec<&str> = spec.props.iter().map(|prop| prop.key).collect();
                    self.note(format!(
                        "`{}`: a {} has no “{key}”; it has {}",
                        node.name,
                        spec.kind,
                        keys.join(", ")
                    ));
                }
                continue;
            };
            if json.is_null() {
                node.props.remove(prop.key);
                continue;
            }
            // Which fields there are depends on the data, so those come last.
            if matches!(
                prop.editor,
                Editor::Columns | Editor::Series | Editor::Field
            ) {
                self.later.push((prop, json));
                continue;
            }
            self.set(node, prop, &json, &names);
        }
        for (prop, json) in std::mem::take(&mut self.later) {
            self.set(node, prop, &json, &names);
        }
        self.usual(node, spec);
    }

    fn set(
        &mut self,
        node: &mut Node,
        prop: &'static PropSpec,
        json: &Json,
        names: &HashSet<String>,
    ) {
        match self.prop_value(node, prop, json, names) {
            Ok(value) => {
                node.props.insert(prop.key.into(), value);
            }
            Err(why) => self.fix(format!("`{}`, {}: {why}", node.name, prop.key)),
        }
    }

    /// What nearly always belongs with a table or a chart.
    fn usual(&mut self, node: &mut Node, spec: &ComponentSpec) {
        let source = node.props.get("source").and_then(Value::as_text);
        let source = source.unwrap_or_default().to_string();
        if self.project().source(&source).is_none() {
            return;
        }
        if spec.kind == "table" && !node.props.contains_key("columns") {
            let columns = self.columns_of(&source);
            if !columns.is_empty() {
                node.props
                    .insert("columns".into(), Column::list_to(&columns));
            }
        }
    }

    fn event(&mut self, site: &Site, node: &Node, spec: &ComponentSpec, event: &str, json: Json) {
        let page = spec.kind == "page";
        let event = match event {
            "press" | "tap" if spec.event("click").is_some() => "click",
            "enter" if spec.event("submit").is_some() => "submit",
            "load" if page => "open",
            other => other,
        };
        if !page && spec.event(event).is_none() {
            let known: Vec<String> = spec
                .events
                .iter()
                .map(|event| format!("on_{}", event.key))
                .collect();
            self.fix(match known.is_empty() {
                true => format!(
                    "`{}`: a {} does nothing by itself; put a button next to it.",
                    node.name, spec.kind
                ),
                false => format!(
                    "`{}`: a {} has no on_{event}; it has {}.",
                    node.name,
                    spec.kind,
                    known.join(", ")
                ),
            });
            return;
        }
        self.pending.push(Pending {
            page: site.page.clone(),
            node: (!page).then(|| node.id.clone()),
            event: event.to_string(),
            json,
        });
    }

    /// A condition; `None` for one that is always so.
    pub(crate) fn when(&self, json: &Json) -> Result<Option<String>, String> {
        match json {
            Json::Null | Json::Bool(true) => Ok(None),
            Json::String(text) if text.trim().is_empty() => Ok(None),
            Json::Bool(false) => Ok(Some("no".into())),
            Json::String(text) => formulas::condition(self.project(), text).map(Some),
            other => Err(format!("{} is not a condition.", short(other))),
        }
    }

    fn prop_value(
        &mut self,
        node: &Node,
        prop: &'static PropSpec,
        json: &Json,
        names: &HashSet<String>,
    ) -> Result<Value, String> {
        let project = self.project();
        let text = json.as_str().map(str::trim);
        if matches!(prop.key, "filter" | "valid_when") {
            return Ok(match self.when(json)? {
                Some(when) => Value::formula(when),
                None => Value::Empty,
            });
        }
        if let Some(text) = text.filter(|text| text.starts_with('=')) {
            // `"source": "=orders"` means the table and not a calculation.
            let bare = clean_name(&text[1..]);
            if prop.editor == Editor::Source && project.source(&bare).is_some() {
                return Ok(bare.into());
            }
            if prop.editor == Editor::Field || prop.editor == Editor::Variable {
                return self.prop_value(node, prop, &Json::String(text[1..].into()), names);
            }
            return formulas::formula(project, text).map(Value::formula);
        }
        let known = |name: &str| names.contains(name);
        let or_formula = |text: &str, wanted: &str| match formulas::value(project, &known, text)? {
            value @ Value::Formula(_) => Ok(value),
            _ => Err(format!("“{text}” is not {wanted}.")),
        };
        let value = match prop.editor {
            Editor::Text | Editor::LongText => match json {
                Json::String(text) => formulas::template(project, text)?,
                Json::Number(_) | Json::Bool(_) => json.to_string().into(),
                _ => return Err("this is a text.".into()),
            },
            Editor::Formula => match json {
                Json::String(text) => formulas::value(project, &known, text)?,
                other => Value::from_json(other.clone()),
            },
            Editor::Number { min, max, .. } => {
                let number = json.as_f64().or_else(|| {
                    let text = text?.trim_end_matches("px").trim_end_matches('%').trim();
                    text.parse().ok()
                });
                match (number, text) {
                    (Some(number), _) => Value::Number(number.clamp(min, max)),
                    (None, Some(text)) => or_formula(text, "a number")?,
                    _ => return Err("this is a number.".into()),
                }
            }
            Editor::Switch => match (json, text) {
                (Json::Bool(yes), _) => (*yes).into(),
                (_, Some(text)) => match text.to_lowercase().as_str() {
                    "yes" | "true" | "on" => true.into(),
                    "no" | "false" | "off" => false.into(),
                    _ => or_formula(text, "true or false")?,
                },
                _ => return Err("this is true or false.".into()),
            },
            Editor::Choice(options) => {
                let text = text.ok_or("this is one of the texts in the list of components.")?;
                match choice(options, text) {
                    Some(key) => key.into(),
                    None => {
                        let keys: Vec<&str> = options
                            .iter()
                            .map(|(key, _)| *key)
                            .filter(|key| !key.is_empty())
                            .collect();
                        or_formula(text, &format!("one of {}", keys.join(", ")))?
                    }
                }
            }
            Editor::Color => {
                let text = text.ok_or("this is the name of a color.")?;
                match color(text) {
                    Some(name) => name.into(),
                    None => or_formula(text, "a color; use a name from the list or #RRGGBB")?,
                }
            }
            Editor::Icon => match icon(text.unwrap_or_default()) {
                Some(icon) => icon.into(),
                None => Value::Empty,
            },
            Editor::Image => {
                return Err("only a person can choose a picture; leave it out.".into());
            }
            Editor::Options => self.options(json, &known)?,
            Editor::Source => self.source_value(json, &known)?,
            Editor::Variable => {
                let name = clean_name(text.unwrap_or_default());
                if project.variable(&name).is_none() {
                    let all: Vec<&str> = project
                        .variables
                        .iter()
                        .map(|one| one.name.as_str())
                        .collect();
                    return Err(format!(
                        "there is no variable “{name}”. Variables: {}. Add it with add_variable.",
                        listed(&all)
                    ));
                }
                name.into()
            }
            Editor::Field => {
                let text = text.unwrap_or_default();
                let field = text.trim_start_matches("item.");
                self.field(&source_of(node), field)?.into()
            }
            Editor::Columns => {
                let columns = self.columns(&source_of(node), json)?;
                Column::list_to(&columns)
            }
            Editor::Series => {
                let one;
                let list = match json {
                    Json::Array(list) => &list[..],
                    other => {
                        one = [other.clone()];
                        &one[..]
                    }
                };
                let source = source_of(node);
                let mut series = Vec::new();
                for item in list {
                    let field = item.as_str().or_else(|| text_in(item, &["field", "value"]));
                    let field = self.field(&source, field.unwrap_or_default())?;
                    series.push(Series {
                        title: match text_in(item, &["title", "label", "name"]) {
                            Some(title) if !item.is_string() => title.into(),
                            _ => self.field_title(&source, &field),
                        },
                        color: text_in(item, &["color"]).and_then(color),
                        field,
                        ..Series::default()
                    });
                }
                Series::list_to(&series)
            }
        };
        if !prop.accepts(&value) {
            return Err(format!("{} does not fit here.", short(json)));
        }
        Ok(value)
    }

    fn options(&self, json: &Json, known: &dyn Fn(&str) -> bool) -> Result<Value, String> {
        let texts: Vec<Value> = match json {
            Json::Array(list) => list
                .iter()
                .filter_map(|item| match item {
                    Json::String(text) => Some(text.clone()),
                    Json::Number(_) | Json::Bool(_) => Some(item.to_string()),
                    _ => text_in(item, &["label", "title", "text", "name", "value"])
                        .map(str::to_string),
                })
                .map(Value::from)
                .collect(),
            Json::String(text) => match formulas::value(self.project(), known, text)? {
                formula @ Value::Formula(_) => return Ok(formula),
                _ => text
                    .split(',')
                    .map(str::trim)
                    .filter(|text| !text.is_empty())
                    .map(Value::from)
                    .collect(),
            },
            _ => return Err("this is a list of texts.".into()),
        };
        Ok(Value::List(texts))
    }

    fn source_value(&self, json: &Json, known: &dyn Fn(&str) -> bool) -> Result<Value, String> {
        match json {
            Json::String(text) => {
                let name = clean_name(text.trim_end_matches(".rows"));
                match self.source_named(&name) {
                    Some(name) => Ok(name.into()),
                    None => match formulas::value(self.project(), known, text)? {
                        formula @ Value::Formula(_) => Ok(formula),
                        _ => Err(self.no_source(text)),
                    },
                }
            }
            Json::Array(rows) => Ok(Value::List(
                rows.iter()
                    .filter(|row| row.is_object())
                    .map(|row| Value::from_json(row.clone()))
                    .collect(),
            )),
            _ => Err("this is the name of a table.".into()),
        }
    }

    /// The name of a field as it is stored, whichever way it was written.
    pub(crate) fn field(&self, source: &Value, wanted: &str) -> Result<String, String> {
        let known = self.fields_of(source);
        if known.is_empty() {
            return Ok(wanted.to_string());
        }
        let clean = clean_name(wanted);
        let titled = |name: &str| clean_name(&self.field_title(source, name)) == clean;
        let found = known
            .iter()
            .find(|name| *name == wanted || clean_name(name) == clean)
            .or_else(|| known.iter().find(|name| titled(name)));
        if let Some(found) = found {
            return Ok(found.clone());
        }
        let known: Vec<&str> = known.iter().map(String::as_str).collect();
        Err(format!(
            "there is no field “{wanted}”. Fields: {}.",
            listed(&known)
        ))
    }

    fn fields_of(&self, source: &Value) -> Vec<String> {
        match source {
            Value::Text(name) => match self.project().source(name) {
                // A web service can send more than is known.
                Some(source) if matches!(source.kind, SourceKind::Rest(_)) => Vec::new(),
                Some(source) => source.known_fields(),
                None => Vec::new(),
            },
            Value::List(rows) => {
                let mut names: Vec<String> = rows
                    .iter()
                    .filter_map(Value::as_record)
                    .flat_map(|row| row.keys().cloned())
                    .collect();
                names.sort();
                names.dedup();
                names
            }
            _ => Vec::new(),
        }
    }

    fn field_title(&self, source: &Value, field: &str) -> String {
        let listed = source
            .as_text()
            .and_then(|name| self.project().source(name))
            .and_then(|source| source.fields.iter().find(|one| one.name == field));
        match listed {
            Some(field) if !field.title.is_empty() => field.title.clone(),
            _ => titled(field),
        }
    }

    fn columns(&mut self, source: &Value, json: &Json) -> Result<Vec<Column>, String> {
        let words: Vec<Json>;
        let list = match json {
            Json::Array(list) => list,
            Json::String(text) => {
                words = text.split(',').map(|word| json!(word.trim())).collect();
                &words
            }
            _ => return Err("this is a list of fields.".into()),
        };
        let mut columns = Vec::new();
        for item in list {
            let title = text_in(item, &["title", "label", "header"]);
            let worked_out = text_in(item, &["value", "formula"]);
            if let Some(text) = worked_out.filter(|text| text.contains(['.', '('])) {
                let formula = formulas::formula(self.project(), text)?;
                let field = text_in(item, &["field", "name"]).unwrap_or_default();
                let mut column = Column::new(
                    self.field(source, field).unwrap_or_default(),
                    title.unwrap_or(field),
                );
                column.value = Some(Formula::new(formula));
                self.column_look(&mut column, item)?;
                columns.push(column);
                continue;
            }
            let field = item
                .as_str()
                .or_else(|| text_in(item, &["field", "name", "key"]))
                .or(worked_out)
                .unwrap_or_default();
            let field = field.trim_start_matches("item.");
            let field = match (self.field(source, field), title) {
                (Ok(field), _) => field,
                (Err(_), Some(title)) if self.field(source, title).is_ok() => {
                    self.field(source, title)?
                }
                (Err(why), _) => {
                    self.fix(format!("a column: {why}"));
                    continue;
                }
            };
            let mut column = self.column(source, &field);
            if let Some(title) = title {
                column.title = title.into();
            }
            self.column_look(&mut column, item)?;
            columns.push(column);
        }
        Ok(columns)
    }

    fn column_look(&self, column: &mut Column, item: &Json) -> Result<(), String> {
        if let Some(format) = text_in(item, &["format"]) {
            let known = studio_model::catalog::FORMATS;
            match choice(known, format) {
                Some(key) => column.format = key.into(),
                None if formulas_format(format) => column.format = format.into(),
                None => {}
            }
        }
        if let Some(width) = item.get("width").and_then(Json::as_f64) {
            column.width = Some(width.clamp(30.0, 1000.0));
        }
        match text_in(item, &["align"]) {
            Some("center") => column.align = ColumnAlign::Center,
            Some("end" | "right") => column.align = ColumnAlign::End,
            Some(_) => column.align = ColumnAlign::Start,
            None => {}
        }
        if let Some(badge) = item.get("badge").and_then(Json::as_bool) {
            column.badge = badge;
        }
        Ok(())
    }
}

/// Patterns such as `0.00` and `dd/MM/yyyy`, which are more than a word.
fn formulas_format(format: &str) -> bool {
    format.contains(['0', '#']) || (format.contains('d') && format.contains('y'))
}

fn source_of(node: &Node) -> Value {
    node.props.get("source").cloned().unwrap_or_default()
}

/// Settings are flat, but some models put them into groups.
fn flat(map: &Map<String, Json>) -> Map<String, Json> {
    let mut flat = Map::new();
    for (key, value) in map {
        match (key.as_str(), value) {
            ("props" | "properties" | "layout" | "style" | "settings", Json::Object(inner)) => {
                for (key, value) in inner {
                    flat.entry(key.clone()).or_insert_with(|| value.clone());
                }
            }
            ("events" | "actions", Json::Object(inner)) => {
                for (key, value) in inner {
                    let key = format!("on_{}", key.trim_start_matches("on_"));
                    flat.entry(key).or_insert_with(|| value.clone());
                }
            }
            _ => {
                flat.insert(key.clone(), value.clone());
            }
        }
    }
    flat
}

/// Tabs without the word: `[{"title": "One", "children": []}]`.
fn as_tabs(children: Json) -> Json {
    let Json::Array(list) = children else {
        return children;
    };
    list.into_iter()
        .map(|mut child| {
            if let Json::Object(map) = &mut child {
                let named = ["is", "kind", "component"]
                    .iter()
                    .any(|key| map.contains_key(*key));
                if !named {
                    map.insert("is".into(), "tab".into());
                }
            }
            child
        })
        .collect()
}

fn prop_of(spec: &'static ComponentSpec, word: &str) -> Option<&'static PropSpec> {
    spec.prop(word).or_else(|| {
        let (_, others) = PROPS.iter().find(|(other, _)| *other == word)?;
        others.iter().find_map(|key| spec.prop(key))
    })
}

fn choice(options: &[(&'static str, &str)], text: &str) -> Option<&'static str> {
    let wanted = clean_name(text);
    options
        .iter()
        .find(|(key, title)| {
            *key == text || clean_name(key) == wanted || clean_name(title) == wanted
        })
        .map(|(key, _)| *key)
        .or_else(|| {
            let other = match wanted.as_str() {
                "error" | "red" | "destructive" => "danger",
                "danger" | "delete" => "destructive",
                "green" => "success",
                "yellow" | "orange" => "warning",
                "blue" | "info" => "accent",
                "gray" | "grey" | "default" | "outline" => "neutral",
                "h1" => "title1",
                "h2" => "title2",
                "h3" => "title3",
                "small" => "sm",
                "medium" => "md",
                "large" => "lg",
                "money" => "currency",
                _ => return None,
            };
            options
                .iter()
                .map(|(key, _)| *key)
                .find(|key| *key == other)
        })
        // A plain button is what somebody means who asks for an outline.
        .or_else(|| {
            let quiet = matches!(wanted.as_str(), "outline" | "default" | "neutral");
            let key = options
                .iter()
                .map(|(key, _)| *key)
                .find(|key| *key == "secondary");
            key.filter(|_| quiet)
        })
}

fn color(text: &str) -> Option<String> {
    if style::is_color(text) {
        return Some(text.into());
    }
    let wanted = clean_name(text);
    let wanted = match wanted.as_str() {
        "red" | "error" => "danger",
        "green" => "success",
        "yellow" | "orange" => "warning",
        "blue" | "primary" => "accent",
        "gray" | "grey" | "muted" | "secondary" => "secondary_label",
        other => other,
    };
    style::COLORS
        .iter()
        .find(|color| color.token == wanted || clean_name(color.title) == wanted)
        .map(|color| color.token.to_string())
}

/// The nearest icon; a decoration is not worth asking about.
pub(crate) fn icon(text: &str) -> Option<&'static str> {
    let wanted = clean_name(text);
    let has = |name: &str| {
        style::ICONS
            .iter()
            .copied()
            .find(|icon| clean_name(icon) == name)
    };
    has(&wanted).or_else(|| {
        let other = match wanted.as_str() {
            "add" | "new" | "plus_circle" => "plus",
            "delete" | "remove" | "bin" => "trash",
            "close" | "cancel" => "x",
            "users" | "people" | "person" | "customer" | "customers" | "team" | "contact"
            | "supplier" | "suppliers" => "user",
            "ok" | "done" | "save" | "checkmark" => "check",
            "find" | "magnifyingglass" => "search",
            "alert" | "exclamationmark" => "warning",
            "date" | "clock" => "calendar",
            "list" | "table" | "invoice" | "document" | "file" | "orders" => "menu",
            "favorite" | "home" | "dashboard" | "chart" => "star",
            "notification" => "bell",
            "help" | "question" => "info",
            "next" => "chevron.right",
            "export" => "download",
            "import" => "upload",
            _ => return None,
        };
        has(&clean_name(other))
    })
}

fn layout(layout: &mut Layout, key: &str, json: &Json) -> Result<(), String> {
    let size = || -> Result<Size, String> {
        if let Some(points) = json.as_f64() {
            return Ok(Size::Fixed(points.clamp(0.0, 4000.0)));
        }
        let text = json.as_str().unwrap_or_default().trim().to_lowercase();
        match text.as_str() {
            "fill" | "full" | "100%" | "stretch" => Ok(Size::Fill),
            "hug" | "auto" | "fit" | "fit_content" | "content" | "" => Ok(Size::Hug),
            other => other
                .trim_end_matches("px")
                .parse()
                .ok()
                .filter(|points: &f64| points.is_finite())
                .map(|points| Size::Fixed(points.clamp(0.0, 4000.0)))
                .ok_or(format!("{key} is \"fill\", \"hug\" or a number of points.")),
        }
    };
    let number = || {
        let number = json
            .as_f64()
            .or_else(|| json.as_str()?.trim_end_matches("px").trim().parse().ok());
        number.filter(|number| number.is_finite())
    };
    // One step is 4 points; who writes 16 means points.
    let steps = |number: f64| match number > 10.0 {
        true => (number / style::STEP_POINTS).clamp(0.0, 24.0),
        false => number.max(0.0),
    };
    let word = clean_name(json.as_str().unwrap_or_default());
    match key {
        "width" => layout.width = size()?,
        "height" => layout.height = size()?,
        "max_width" => layout.max_width = number().map(|number| number.clamp(40.0, 4000.0)),
        "gap" => layout.gap = steps(number().ok_or("gap is a number of steps.")?),
        "padding" => {
            layout.padding = match (number(), serde_json::from_value::<Edges>(json.clone())) {
                (Some(number), _) => Edges::all(steps(number)),
                (None, Ok(edges)) => Edges {
                    top: steps(edges.top),
                    right: steps(edges.right),
                    bottom: steps(edges.bottom),
                    left: steps(edges.left),
                },
                _ => return Err("padding is a number of steps.".into()),
            }
        }
        "align" => {
            layout.align = match word.as_str() {
                "start" | "left" | "top" => Align::Start,
                "center" | "middle" => Align::Center,
                "end" | "right" | "bottom" => Align::End,
                "stretch" | "fill" => Align::Stretch,
                _ => return Err("align is start, center, end or stretch.".into()),
            }
        }
        "justify" => {
            layout.justify = match word.as_str() {
                "start" | "left" => Justify::Start,
                "center" => Justify::Center,
                "end" | "right" => Justify::End,
                "space_between" | "between" => Justify::SpaceBetween,
                "space_around" => Justify::SpaceAround,
                "space_evenly" => Justify::SpaceEvenly,
                _ => return Err("justify is start, center, end or space_between.".into()),
            }
        }
        "background" => {
            layout.background = match json.as_str() {
                Some(text) if !text.is_empty() => Some(
                    color(text).ok_or("the background is not a color from the list or #RRGGBB.")?,
                ),
                _ => None,
            }
        }
        "radius" => {
            layout.radius = json
                .as_str()
                .and_then(|text| choice(style::RADII, text))
                .map(Into::into)
        }
        _ => {}
    }
    Ok(())
}

fn is_input(node: &Node) -> bool {
    component(&node.kind).is_some_and(|spec| spec.is_input())
        || (matches!(node.kind.as_str(), "row" | "column" | "grid")
            && node.children.iter().any(is_input))
}

/// A few words of what was written, to recognise it.
pub(crate) fn short(json: &Json) -> String {
    let text = json.to_string();
    match text.char_indices().nth(80) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text,
    }
}

pub(crate) fn listed(names: &[&str]) -> String {
    match names.is_empty() {
        true => "none".into(),
        false => names.join(", "),
    }
}

/// `unit_price` → `Unit price`.
pub(crate) fn titled(name: &str) -> String {
    let words = name.replace(['_', '-', '.'], " ");
    let mut chars = words.trim().chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The values of a record, by the name of the field.
pub(crate) type Values = BTreeMap<String, Value>;

pub(crate) fn record(json: &Json) -> Record {
    match Value::from_json(json.clone()) {
        Value::Record(record) => record,
        _ => Record::new(),
    }
}
