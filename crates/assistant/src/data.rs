//! Tables, web services and variables, and the page that is made for the
//! records of a table.

use std::collections::BTreeMap;

use serde_json::{json, Map, Value as Json};
use studio_model::catalog::{Column, ColumnAlign};
use studio_model::names::{clean_name, free_name};
use studio_model::pages::page_for;
use studio_model::{
    DataSource, DatabaseEngine, DatabaseSource, Edit, Field, Formula, Header, HeaderValue, Method,
    Node, Operation, Page, PageSettings, Purpose, Record, RestSource, SampleSource, SourceKind,
    Step, TableSource, Value, Variable, VariableKind,
};

use crate::acts::{named, rows, with_values};
use crate::build::{icon, listed, titled, Site, Values};
use crate::formulas;
use crate::safety;
use crate::work::{plain_name, text_in, Work};

/// The types of a field as the model says them.
pub(crate) const TYPES: [&str; 10] = [
    "text",
    "long_text",
    "email",
    "phone",
    "number",
    "money",
    "date",
    "date_time",
    "yes_no",
    "choice",
];

/// What is known about a field besides its kind.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Facts {
    /// A list of texts, or a formula that gives one.
    pub choices: Option<Json>,
    /// Worked out when the record is stored, from `item`, the record itself.
    pub formula: Option<String>,
    pub money: bool,
    pub long: bool,
}

impl Work {
    pub(crate) fn source_named(&self, name: &str) -> Option<String> {
        let sources = &self.project().sources;
        let clean = clean_name(name.trim_start_matches('=').trim_end_matches(".rows"));
        let names: Vec<&str> = sources.iter().map(|source| source.name.as_str()).collect();
        names
            .iter()
            .find(|name| **name == clean)
            .or_else(|| {
                let bare = |name: &str| {
                    name.trim_end_matches("es")
                        .trim_end_matches('s')
                        .to_string()
                };
                names
                    .iter()
                    .find(|name| !clean.is_empty() && bare(name) == bare(&clean))
            })
            .map(|name| name.to_string())
    }

    pub(crate) fn no_source(&self, name: &str) -> String {
        let names: Vec<&str> = self
            .project()
            .sources
            .iter()
            .map(|source| source.name.as_str())
            .collect();
        format!(
            "there is no table “{name}”. Tables: {}. Add one with add_table.",
            listed(&names)
        )
    }

    /// What is known about a field: said in this conversation, or to be seen
    /// in the pages that are there.
    pub(crate) fn facts(&self, source: &str, field: &str) -> Facts {
        if let Some(facts) = self.known.get(&(source.to_string(), field.to_string())) {
            return facts.clone();
        }
        let small = field.to_lowercase();
        let mut facts = Facts {
            long: [
                "description",
                "notes",
                "comment",
                "message",
                "remarks",
                "catatan",
                "keterangan",
            ]
            .iter()
            .any(|word| small.contains(word)),
            ..Facts::default()
        };
        for page in &self.project().pages {
            page.root.walk(&mut |node| {
                if node.prop("source").as_text() == Some(source) {
                    for column in Column::list_from(&node.prop("columns")) {
                        facts.money |= column.field == field && column.format == "currency";
                    }
                }
            });
            if facts.choices.is_none() {
                facts.choices = stored_from(&page.root, source, field)
                    .and_then(|input| named(&page.root, &input))
                    .and_then(|node| node.props.get("options"))
                    .and_then(|options| match options {
                        Value::Formula(formula) => Some(json!(format!("={}", formula.source()))),
                        Value::List(items) if !items.is_empty() => {
                            Some(items.iter().map(Value::to_text).collect())
                        }
                        _ => None,
                    });
            }
        }
        facts
    }

    /// The word for one record: `supplier`.
    pub(crate) fn one(&self, source: &str) -> String {
        clean_name(&self.one_title(source))
    }

    pub(crate) fn one_title(&self, source: &str) -> String {
        if let Some(one) = self.singular.get(source) {
            return one.clone();
        }
        let name = titled(source).to_lowercase();
        if !self.words.is_english() {
            return name;
        }
        if let Some(stem) = name.strip_suffix("ies") {
            format!("{stem}y")
        } else if name.ends_with("ss") {
            name
        } else if let Some(stem) = ["sses", "xes", "ches", "shes"]
            .iter()
            .any(|end| name.ends_with(end))
            .then(|| &name[..name.len() - 2])
        {
            stem.into()
        } else {
            name.strip_suffix('s').unwrap_or(&name).to_string()
        }
    }

    /// A column with everything the field says about itself.
    pub(crate) fn column(&self, source: &Value, name: &str) -> Column {
        let mut column = Column::new(name, titled(name));
        let source = source.as_text().unwrap_or_default();
        let Some(table) = self.project().source(source) else {
            return column;
        };
        let Some(field) = table.fields.iter().find(|field| field.name == name) else {
            return column;
        };
        if !field.title.is_empty() {
            column.title.clone_from(&field.title);
        }
        let facts = self.facts(source, name);
        match field.kind {
            VariableKind::Date if field.with_time => column.format = "date and time".into(),
            VariableKind::Date => column.format = "date".into(),
            VariableKind::Number => {
                column.align = ColumnAlign::End;
                if facts.money {
                    column.format = "currency".into();
                }
            }
            _ => column.badge = facts.choices.as_ref().is_some_and(Json::is_array),
        }
        column
    }

    pub(crate) fn columns_of(&self, source: &str) -> Vec<Column> {
        let Some(table) = self.project().source(source) else {
            return Vec::new();
        };
        table
            .fields
            .iter()
            .filter(|field| !matches!(field.kind, VariableKind::List | VariableKind::Record))
            .filter(|field| !self.facts(source, &field.name).long)
            .take(7)
            .map(|field| self.column(&Value::text(source), &field.name))
            .collect()
    }

    pub(crate) fn add_table(&mut self, map: &Map<String, Json>) -> Result<String, String> {
        let title = text(map, &["title", "name"]).unwrap_or_default();
        let given = text(map, &["name", "title"]).unwrap_or_default();
        let name = table_name(given).ok_or("a table needs a \"name\", for example suppliers.")?;
        let name = match studio_model::names::is_name(&name) {
            true => name,
            false => format!("{name}_table"),
        };
        if self.project().source(&name).is_some() && !self.made_sources.contains(&name) {
            return Err(format!(
                "the table `{name}` is there already. Change it with change_table, or choose \
                 another name."
            ));
        }
        if self.project().variable(&name).is_some() {
            return Err(format!(
                "`{name}` is a variable. Choose another name for the table."
            ));
        }
        let list = map.get("fields").and_then(Json::as_array);
        let mut fields = Vec::new();
        for field in list.into_iter().flatten() {
            self.add_field(&name, field, &mut fields);
        }
        if fields.is_empty() {
            return Err("a table needs \"fields\": [{\"name\": .., \"type\": ..}].".into());
        }
        if let Some(one) = text(map, &["one"]) {
            self.singular
                .insert(name.clone(), one.trim().to_lowercase());
        }
        let examples = ["examples", "rows", "sample_rows"]
            .iter()
            .find_map(|key| map.get(*key));
        let examples = self.examples(&name, &fields, examples);
        let saved = map.get("saved").and_then(Json::as_bool) != Some(false);
        let mut source = DataSource::new(
            name.clone(),
            match saved {
                true => SourceKind::Table(TableSource {
                    table: name.clone(),
                    ..TableSource::default()
                }),
                false => SourceKind::Sample(SampleSource {
                    rows: examples.clone(),
                    ..SampleSource::default()
                }),
            },
        );
        source.fields = fields;
        if saved {
            source.sample_rows = examples;
        }
        self.put_source(source, &format!("Add the table “{title}”"))?;
        Ok(format!("Added the table “{}”", titled(&name)))
    }

    fn put_source(&mut self, source: DataSource, label: &str) -> Result<(), String> {
        let name = source.name.clone();
        let mut sources = self.project().sources.clone();
        match sources.iter_mut().find(|known| known.name == name) {
            Some(known) => *known = source,
            None => sources.push(source),
        }
        self.apply(label, vec![Edit::SetSources { sources }])?;
        self.made_sources.insert(name);
        Ok(())
    }

    fn add_field(&mut self, table: &str, json: &Json, fields: &mut Vec<Field>) {
        let given = json
            .as_str()
            .or_else(|| text_in(json, &["name", "field", "title"]));
        let given = given.unwrap_or_default();
        let Some(name) = table_name(given) else {
            self.fix(format!(
                "a field of `{table}` has no name that can be used."
            ));
            return;
        };
        // Every table has its number by itself.
        if name == "id" || fields.iter().any(|field| field.name == name) {
            return;
        }
        let title = text_in(json, &["title", "label"]).map_or(titled(&name), str::to_string);
        let word = clean_name(text_in(json, &["type", "kind"]).unwrap_or("text"));
        let mut facts = Facts::default();
        let mut with_time = false;
        let choices = json.get("choices").or_else(|| json.get("options"));
        let from = text_in(json, &["choices_from"]).or_else(|| {
            choices
                .and_then(Json::as_str)
                .filter(|text| text.contains('.'))
        });
        let kind = match word.as_str() {
            "number" | "integer" | "int" | "float" | "decimal" | "percent" => VariableKind::Number,
            "money" | "currency" | "price" => {
                facts.money = true;
                VariableKind::Number
            }
            "date" => VariableKind::Date,
            "date_time" | "datetime" | "time" => {
                with_time = true;
                VariableKind::Date
            }
            "yes_no" | "boolean" | "bool" | "checkbox" => VariableKind::YesNo,
            "long_text" | "textarea" | "notes" => {
                facts.long = true;
                VariableKind::Text
            }
            _ => VariableKind::Text,
        };
        if let Some(from) = from {
            let from = from.trim_start_matches('=').replace(".rows.", ".");
            match from.split_once('.') {
                Some((source, field)) if self.source_named(source).is_some() => {
                    let source = self.source_named(source).unwrap_or_default();
                    match self.field(&Value::text(&source), field) {
                        Ok(field) => {
                            facts.choices = Some(json!(format!("={source}.rows.{field}")));
                        }
                        Err(why) => self.fix(format!("`{table}`.{name}, choices_from: {why}")),
                    }
                }
                _ => self.fix(format!(
                    "`{table}`.{name}: choices_from is another table and its field, for example \
                     customers.name. Add that table first."
                )),
            }
        } else if let Some(Json::Array(list)) = choices {
            facts.choices = Some(
                list.iter()
                    .filter_map(|item| match item {
                        Json::String(text) => Some(text.clone()),
                        Json::Number(number) => Some(number.to_string()),
                        other => text_in(other, &["label", "name", "value"]).map(str::to_string),
                    })
                    .collect(),
            );
        }
        let mut field = Field::new(&name, title, kind);
        field.with_time = with_time;
        field.required = json
            .get("required")
            .and_then(Json::as_bool)
            .unwrap_or(false);
        if let Some(formula) = text_in(json, &["formula", "value"]) {
            fields.push(field.clone());
            match self.computed(fields, formula) {
                Ok(formula) => facts.formula = Some(formula),
                Err(why) => self.fix(format!("`{table}`.{name}: {why}")),
            }
            fields.pop();
            field.required = false;
        }
        self.known.insert((table.to_string(), name), facts);
        fields.push(field);
    }

    /// The formula of a field, with `item` before every other field.
    fn computed(&self, fields: &[Field], text: &str) -> Result<String, String> {
        let formula = formulas::formula(self.project(), text)?;
        let expr = studio_model::parse(&formula).map_err(|error| error.to_string())?;
        let has = |name: &str| {
            fields
                .iter()
                .any(|field| field.name.eq_ignore_ascii_case(name))
        };
        let mut bare = Vec::new();
        let mut roots = Vec::new();
        let mut unknown = None;
        expr.walk(&mut |part| {
            use studio_model::formula::ExprKind;
            match &part.kind {
                ExprKind::Field { of, name } => {
                    if let ExprKind::Name(root) = &of.kind {
                        roots.push(of.start);
                        if root == "item" && !has(name) {
                            unknown = Some(name.clone());
                        }
                    }
                }
                ExprKind::Name(name) if !roots.contains(&part.start) => match has(name) {
                    true => bare.push(part.start),
                    false => unknown = Some(name.clone()),
                },
                _ => {}
            }
        });
        if let Some(name) = unknown {
            return Err(format!(
                "its formula uses “{name}”, which is not a field that comes before it in the table."
            ));
        }
        let mut formula = formula;
        bare.sort_unstable();
        for at in bare.into_iter().rev() {
            formula.insert_str(at, "item.");
        }
        let small = formula.to_uppercase();
        if small.contains("TODAY(") || small.contains("NOW(") {
            return Err(
                "it is worked out when a record is saved, so it cannot depend on the day it is \
                 looked at. Leave this field out and work it out where it is shown, for example \
                 with FILTER_COUNT(tasks.rows, item.due < TODAY()) or as the filter of a table."
                    .into(),
            );
        }
        let is_yes_no = |name: &str| {
            fields.iter().any(|field| {
                field.name.eq_ignore_ascii_case(name) && field.kind == VariableKind::YesNo
            })
        };
        formulas::with_yes_no(&formula, &is_yes_no)
    }

    fn examples(&mut self, table: &str, fields: &[Field], json: Option<&Json>) -> Vec<Record> {
        let mut result = Vec::new();
        for row in json.map(rows).unwrap_or_default().into_iter().take(100) {
            let mut record = Record::new();
            record.insert("id".into(), (result.len() as i32 + 1).into());
            for field in fields {
                let found = row.iter().find(|(key, _)| {
                    let key = clean_name(key);
                    key == field.name || key == clean_name(&field.title)
                });
                let value = found.map(|(_, value)| fitting(value, field.kind));
                let value = value.filter(|value| !safety::value_is_secret(&field.name, value));
                if let Some(value) = value.filter(|value| !value.is_empty()) {
                    record.insert(field.name.clone(), value);
                }
            }
            for field in fields {
                let Some(formula) = self.facts(table, &field.name).formula else {
                    continue;
                };
                let item = Value::Record(record.clone());
                let value = studio_model::parse(&formula).ok().and_then(|expr| {
                    studio_model::formula::eval_with_item(&expr, &item, &NoNames).ok()
                });
                if let Some(value) = value {
                    record.insert(field.name.clone(), value);
                }
            }
            result.push(record);
        }
        result
    }

    pub(crate) fn change_table(&mut self, map: &Map<String, Json>) -> Result<String, String> {
        let name = text(map, &["name", "table"]).unwrap_or_default();
        let name = self
            .source_named(name)
            .ok_or_else(|| self.no_source(name))?;
        let mut source = self
            .project()
            .source(&name)
            .ok_or("the table is gone.")?
            .clone();
        let words = |key: &str| -> Vec<Json> {
            match map.get(key) {
                Some(Json::Array(list)) => list.clone(),
                Some(Json::Null) | None => Vec::new(),
                Some(one) => vec![one.clone()],
            }
        };
        let before = source.fields.len();
        for field in words("add_fields").iter().chain(&words("fields")) {
            self.add_field(&name, field, &mut source.fields);
        }
        let new: Vec<Field> = source.fields[before..].to_vec();
        for json in words("remove_fields") {
            let wanted = json
                .as_str()
                .or_else(|| text_in(&json, &["name"]))
                .unwrap_or_default();
            let field = self.field(&Value::text(&name), wanted)?;
            source.fields.retain(|one| one.name != field);
            for row in &mut source.sample_rows {
                row.remove(&field);
            }
        }
        for json in words("change_fields") {
            let wanted = text_in(&json, &["name", "field"]).unwrap_or_default();
            let field = self.field(&Value::text(&name), wanted)?;
            let mut one = Vec::new();
            self.add_field(&name, &json, &mut one);
            let place = source.fields.iter_mut().find(|known| known.name == field);
            if let (Some(place), Some(new)) = (place, one.pop()) {
                if json.get("title").is_some() {
                    place.title = new.title;
                }
                if json.get("type").is_some() {
                    place.kind = new.kind;
                    place.with_time = new.with_time;
                }
                if json.get("required").is_some() {
                    place.required = new.required;
                }
            }
        }
        if source.fields.is_empty() {
            return Err("a table needs at least one field.".into());
        }
        let mut sources = self.project().sources.clone();
        if let Some(place) = sources.iter_mut().find(|one| one.name == name) {
            *place = source;
        }
        self.apply("Change the table", vec![Edit::SetSources { sources }])?;
        self.new_fields
            .extend(new.into_iter().map(|field| (name.clone(), field)));
        Ok(format!("Changed the table “{}”", titled(&name)))
    }

    /// Puts a new field where the others are: in the tables and in the forms
    /// that write records.
    pub(crate) fn show_field(&mut self, source: &str, field: &Field) -> Result<(), String> {
        let mut shown = Vec::new();
        for page in self.project().pages.clone() {
            let mut tables = Vec::new();
            let mut forms: Vec<(String, usize)> = Vec::new();
            page.root.walk(&mut |node| {
                let own = node.prop("source").as_text() == Some(source);
                if own && node.kind == "table" && node.props.contains_key("columns") {
                    tables.push(node.clone());
                }
                let holds = node.children.iter().rposition(|child| {
                    writes(&page.root, source)
                        .iter()
                        .any(|(_, input)| *input == child.name)
                });
                if let Some(at) = holds {
                    forms.push((node.id.clone(), at + 1));
                }
            });
            let facts = self.facts(source, &field.name);
            for table in tables {
                let mut columns = Column::list_from(&table.prop("columns"));
                if facts.long || columns.iter().any(|column| column.field == field.name) {
                    continue;
                }
                columns.push(self.column(&Value::text(source), &field.name));
                shown.push(table.name.clone());
                self.apply(
                    "Show the field",
                    vec![Edit::SetProp {
                        page: page.id.clone(),
                        node: table.id.clone(),
                        key: "columns".into(),
                        value: Column::list_to(&columns),
                    }],
                )?;
            }
            if forms.is_empty() || stored_from(&page.root, source, &field.name).is_some() {
                continue;
            }
            let mut input = None;
            if facts.formula.is_none() {
                let (parent, index) = &forms[0];
                let mut json = self.input_for(source, field);
                json["name"] = format!("{}_input", field.name).into();
                // In a dialog that also changes records the others show what
                // is selected.
                if writes_selected(&page.root, source) {
                    json["value"] = format!("={source}.selected.{}", field.name).into();
                }
                let mut site = self.site(&page.id);
                let Some(node) = self.components(&mut site, &json, "card").pop() else {
                    continue;
                };
                input = Some(node.name.clone());
                shown.push(node.name.clone());
                self.apply(
                    "Add an input",
                    vec![Edit::InsertNode {
                        page: page.id.clone(),
                        parent: parent.clone(),
                        index: *index,
                        node,
                    }],
                )?;
            }
            self.write_field(&page.id, source, field, input.as_deref())?;
        }
        if !shown.is_empty() {
            self.note(format!(
                "`{}` was also added to {}",
                field.name,
                shown.join(", ")
            ));
        }
        Ok(())
    }

    /// Stores a new field wherever records of the table are stored.
    fn write_field(
        &mut self,
        page: &str,
        source: &str,
        field: &Field,
        input: Option<&str>,
    ) -> Result<(), String> {
        let formula = self.facts(source, &field.name).formula;
        let Some(root) = self.project().page(page).map(|page| page.root.clone()) else {
            return Ok(());
        };
        let mut edits = Vec::new();
        root.walk(&mut |node| {
            for (event, actions) in &node.events {
                let mut new = actions.clone();
                for action in &mut new {
                    action.walk_mut(&mut |action| {
                        add_value(&mut action.step, source, field, |values| {
                            match (&formula, input) {
                                (Some(formula), _) => {
                                    let parts: BTreeMap<&str, &Value> = values
                                        .iter()
                                        .map(|(key, value)| (key.as_str(), value))
                                        .collect();
                                    with_values(formula, &parts).map(Value::formula)
                                }
                                (None, Some(input)) => {
                                    Some(Value::formula(format!("{input}.value")))
                                }
                                _ => None,
                            }
                        })
                    });
                }
                if new != *actions {
                    edits.push(Edit::SetEvent {
                        page: page.into(),
                        node: node.id.clone(),
                        event: event.clone(),
                        actions: new,
                    });
                }
            }
        });
        match edits.is_empty() {
            true => Ok(()),
            false => self.apply("Store the field", edits),
        }
    }

    pub(crate) fn remove_table(&mut self, map: &Map<String, Json>) -> Result<String, String> {
        let name = text(map, &["name", "table"]).unwrap_or_default();
        let name = self
            .source_named(name)
            .ok_or_else(|| self.no_source(name))?;
        let mut sources = self.project().sources.clone();
        sources.retain(|source| source.name != name);
        self.apply("Remove the table", vec![Edit::SetSources { sources }])?;
        Ok(format!("Removed the table “{}”", titled(&name)))
    }

    pub(crate) fn records_page(&mut self, map: &Map<String, Json>) -> Result<String, String> {
        let wanted = text(map, &["table", "source", "name"]).unwrap_or_default();
        let source = self
            .source_named(wanted)
            .ok_or_else(|| self.no_source(wanted))?;
        let mut edits = page_for(self.project(), &source)?;
        let Some(Edit::AddPage { page, .. }) = edits.pop() else {
            return Err("this table has nothing to show.".into());
        };
        let title = text(map, &["title"]).map_or_else(|| page.name.clone(), str::to_string);
        let mut page = self.in_words(page, &source, &title);
        self.own_inputs(&mut page, &source);
        let filters = match map.get("filter_by") {
            Some(Json::Array(list)) => list.iter().filter_map(Json::as_str).collect(),
            Some(Json::String(one)) => vec![one.as_str()],
            _ => Vec::new(),
        };
        for field in filters {
            match self.field(&Value::text(&source), field) {
                Ok(field) => self.filter(&mut page, &source, &field),
                Err(why) => self.fix(format!("filter_by: {why}")),
            }
        }
        if let Some(columns) = map.get("columns") {
            let mut site = self.site("");
            site.page.clone_from(&page.id);
            let table = json!({"is": "table", "source": source, "columns": columns});
            let new = self.components(&mut site, &table, "page").pop();
            let new = new.and_then(|node| node.props.get("columns").cloned());
            if let (Some(new), Some(table)) = (new, find_kind(&mut page.root, "table")) {
                table.props.insert("columns".into(), new);
            }
        }
        page.name = title.clone();
        page.icon = text(map, &["icon"]).and_then(icon).map(str::to_string);
        self.put_page(page, map)?;
        Ok(format!("Added the page “{title}” for the records"))
    }

    /// The page in the words and the language of the application.
    fn in_words(&self, page: Page, source: &str, title: &str) -> Page {
        let one = self.one_title(source);
        let many = title.to_lowercase();
        let words = &self.words;
        let label = |name: &str, key: &str| {
            let node = named(&page.root, name)?;
            node.prop(key).as_text().map(str::to_string)
        };
        let old_one = label("new_button", "label")
            .and_then(|text| text.strip_prefix("New ").map(str::to_string))
            .unwrap_or("record".into());
        let old_many = page.name.clone();
        let small = old_many.to_lowercase();
        let one_in = |text: &str| text.replace("{}", &one);
        let selected = format!("EMPTY({source}.selected)");
        let texts: BTreeMap<String, String> = [
            (old_many, title.to_string()),
            (format!("New {old_one}"), one_in(&words.new)),
            (format!("Edit {old_one}"), one_in(&words.edit)),
            (
                format!("{{IF({selected}, \"New {old_one}\", \"Edit {old_one}\")}}"),
                format!(
                    "{{IF({selected}, \"{}\", \"{}\")}}",
                    one_in(&words.new).replace('"', "\"\""),
                    one_in(&words.edit).replace('"', "\"\"")
                ),
            ),
            ("Edit".into(), words.change.clone()),
            ("Search".into(), words.find.clone()),
            (format!("Search {small}"), words.search.replace("{}", &many)),
            (format!("No {small} found"), words.none.replace("{}", &many)),
            (format!("Delete this {old_one}?"), one_in(&words.ask_this)),
            ("This cannot be undone.".into(), words.forever.clone()),
            ("Delete".into(), words.delete.clone()),
            ("Keep".into(), words.keep.clone()),
            ("Cancel".into(), words.cancel.clone()),
            ("Save".into(), words.save.clone()),
            (format!("The {old_one} was saved."), words.saved(&one)),
            (
                format!("The {old_one} was deleted."),
                one_in(&words.was_deleted),
            ),
            ("Load again".into(), words.again.clone()),
        ]
        .into();
        let mut page = page;
        let ask = words.ask.clone();
        let change = |value: &mut Value| {
            let Value::Text(text) = value else {
                return;
            };
            if let Some(new) = texts.get(text) {
                text.clone_from(new);
            } else if let Some(who) = text
                .strip_prefix("Delete {")
                .and_then(|rest| rest.strip_suffix("}?"))
            {
                *text = ask.replace("{}", &format!("{{{who}}}"));
            }
        };
        page.root.walk_mut(&mut |node| {
            for key in ["text", "label", "title", "placeholder", "empty_text"] {
                if let Some(value) = node.props.get_mut(key) {
                    change(value);
                }
            }
            for actions in node.events.values_mut() {
                for action in actions {
                    action.walk_mut(&mut |action| match &mut action.step {
                        Step::ShowMessage { text, .. } => change(text),
                        Step::Confirm {
                            title,
                            text,
                            confirm_label,
                            cancel_label,
                            ..
                        } => {
                            change(title);
                            change(text);
                            for label in [confirm_label, cancel_label] {
                                if let Some(new) = texts.get(label) {
                                    label.clone_from(new);
                                }
                            }
                        }
                        _ => {}
                    });
                }
            }
        });
        page
    }

    /// Lists for choices, amounts of money, and what is worked out instead of
    /// typed in.
    fn own_inputs(&mut self, page: &mut Page, source: &str) {
        let Some(table) = self.project().source(source).cloned() else {
            return;
        };
        for field in &table.fields {
            let facts = self.facts(source, &field.name);
            let Some(input) = stored_from(&page.root, source, &field.name) else {
                continue;
            };
            if let Some(formula) = &facts.formula {
                let title = match field.title.is_empty() {
                    true => titled(&field.name),
                    false => field.title.clone(),
                };
                let mut text = None;
                page.root.walk_mut(&mut |node| {
                    for actions in node.events.values_mut() {
                        for action in actions {
                            action.walk_mut(&mut |action| {
                                let Some(values) = values_of(&mut action.step, source) else {
                                    return;
                                };
                                let parts = values
                                    .iter()
                                    .map(|(key, value)| (key.as_str(), value))
                                    .collect();
                                if let Some(new) = with_values(formula, &parts) {
                                    text = Some(new.clone());
                                    values.insert(field.name.clone(), Value::formula(new));
                                }
                            });
                        }
                    }
                });
                let Some(text) = text else {
                    continue;
                };
                let shown = match facts.money {
                    true => format!("{title}: {{FORMAT({text}, \"currency\")}}"),
                    false => format!("{title}: {{{text}}}"),
                };
                page.root.walk_mut(&mut |node| {
                    if node.name == input {
                        let mut new = Node::new("text");
                        new.id.clone_from(&node.id);
                        new.name = format!("{}_text", field.name);
                        new.props.insert("text".into(), shown.clone().into());
                        new.props.insert("weight".into(), "semibold".into());
                        *node = new;
                    }
                });
                continue;
            }
            let new = self.input_for(source, field);
            let kind = new["is"].as_str().unwrap_or_default().to_string();
            let options = match new.get("options") {
                Some(Json::String(text)) => Some(Value::from_typed(text)),
                Some(list) => Some(Value::from_json(list.clone())),
                None => None,
            };
            page.root.walk_mut(&mut |node| {
                if node.name == input && !kind.is_empty() {
                    node.kind.clone_from(&kind);
                    node.props.retain(|key, _| {
                        studio_model::component(&kind).is_some_and(|spec| spec.prop(key).is_some())
                    });
                    if let Some(options) = &options {
                        node.props.insert("options".into(), options.clone());
                    }
                    if let Some(mode) = new.get("mode").and_then(Json::as_str) {
                        node.props.insert("mode".into(), mode.into());
                    }
                }
            });
        }
        let columns = self.columns_of(source);
        if let Some(table) = find_kind(&mut page.root, "table") {
            table
                .props
                .insert("columns".into(), Column::list_to(&columns));
        }
    }

    /// A list above the table that shows only the rows with one choice.
    fn filter(&mut self, page: &mut Page, source: &str, field: &str) {
        let mut site = self.site("");
        site.page.clone_from(&page.id);
        page.root.walk(&mut |node| {
            site.taken.insert(node.name.clone());
        });
        let Some((node, when)) = self.filter_parts(&mut site, source, field) else {
            return;
        };
        if let Some(header) = page.root.children.first_mut() {
            let end = header.children.len().saturating_sub(1).max(1);
            header.children.insert(end, node);
        }
        if let Some(table) = find_kind(&mut page.root, "table") {
            let when = joined(table, when);
            table.props.insert("filter".into(), when);
        }
    }

    /// The input with the choices, and the condition for the rows.
    fn filter_parts(
        &mut self,
        site: &mut Site,
        source: &str,
        field: &str,
    ) -> Option<(Node, String)> {
        let facts = self.facts(source, field);
        let table = self.project().source(source)?;
        let kind = table
            .fields
            .iter()
            .find(|one| one.name == field)
            .map(|one| one.kind);
        let name = free_name(&format!("{field}_filter"), &|name| {
            site.taken.contains(name)
        });
        let title = self.column(&Value::text(source), field).title;
        let all = self.words.all.clone();
        let quoted = |text: &str| text.replace('"', "\"\"");
        let mut json = json!({"name": name, "label": title, "width": 180});
        let when = if let Some(Json::String(list)) = facts.choices {
            // The rows of another table; nothing chosen shows everything.
            json["is"] = "combo_box".into();
            json["options"] = list.into();
            json["placeholder"] = all.into();
            format!("OR(EMPTY({name}.value), item.{field} = {name}.value)")
        } else if kind == Some(VariableKind::YesNo) {
            let (yes, no) = (&self.words.yes, &self.words.no);
            json["is"] = "select".into();
            json["options"] = json!([all, yes, no]);
            json["value"] = all.clone().into();
            format!(
                "OR({name}.value = \"{}\", item.{field} = ({name}.value = \"{}\"))",
                quoted(&all),
                quoted(yes)
            )
        } else {
            let choices = match facts.choices {
                Some(Json::Array(choices)) => choices,
                _ => self.values_in_examples(source, field),
            };
            if choices.is_empty() {
                self.note(format!(
                    "there is no filter for `{field}`, because it is not of the type choice; the \
                     search finds it, so there is nothing to do"
                ));
                return None;
            }
            json["is"] = "select".into();
            json["options"] = std::iter::once(json!(all)).chain(choices).collect();
            json["value"] = all.clone().into();
            format!(
                "OR({name}.value = \"{}\", item.{field} = {name}.value)",
                quoted(&all)
            )
        };
        let node = self.components(site, &json, "row").pop()?;
        Some((node, when))
    }

    /// A field that always holds one of a few texts is a choice, even when
    /// nobody said so.
    fn values_in_examples(&self, source: &str, field: &str) -> Vec<Json> {
        let Some(table) = self.project().source(source) else {
            return Vec::new();
        };
        let mut found: Vec<Json> = Vec::new();
        let rows = table.design_rows();
        for text in rows.iter().filter_map(|row| row.get(field)?.as_text()) {
            if !found.iter().any(|known| known == text) {
                found.push(text.into());
            }
        }
        match found.len() < rows.len() && found.len() <= 8 {
            true => found,
            false => Vec::new(),
        }
    }

    /// A filter for a table or a list that is there already.
    pub(crate) fn add_filter(&mut self, map: &Map<String, Json>) -> Result<String, String> {
        let page = self.page_of(map)?;
        let root = self
            .project()
            .page(&page)
            .ok_or("the page is gone.")?
            .root
            .clone();
        let table = match map.get("name").or(map.get("table")).and_then(Json::as_str) {
            Some(name) => {
                let source = self.source_named(name);
                find(&root, &|node| {
                    node.name == clean_name(name)
                        || (source.is_some() && node.prop("source").as_text() == source.as_deref())
                })
            }
            None => find(&root, &|node| {
                matches!(node.kind.as_str(), "table" | "list")
            }),
        };
        let table = table.ok_or(format!("there is no table on the page `{page}`."))?;
        let Some(source) = table.prop("source").as_text().map(str::to_string) else {
            return Err(format!("`{}` has no table to take rows from.", table.name));
        };
        let field = self.field(
            &Value::text(&source),
            text(map, &["field", "filter_by"]).unwrap_or_default(),
        )?;
        let mut site = self.site(&page);
        let Some((node, when)) = self.filter_parts(&mut site, &source, &field) else {
            return Err(format!(
                "`{field}` is not a choice, so there is nothing to choose from."
            ));
        };
        // Next to the search when there is one, else above the table.
        let search = find(&root, &|node| node.prop("mode").as_text() == Some("search"));
        let beside = search.map_or(&table.id, |node| &node.id);
        let (parent, index) = root.parent_of(beside).ok_or("the table is gone.")?;
        let place = index + usize::from(search.is_some());
        let title = plain_name(&node);
        self.apply(
            "Add a filter",
            vec![
                Edit::InsertNode {
                    page: page.clone(),
                    parent: parent.id.clone(),
                    index: place,
                    node,
                },
                Edit::SetProp {
                    page: page.clone(),
                    node: table.id.clone(),
                    key: "filter".into(),
                    value: joined(table, when),
                },
            ],
        )?;
        Ok(format!(
            "Added a filter for “{title}” to the page “{}”",
            self.page_title(&page)
        ))
    }

    pub(crate) fn add_variable(&mut self, map: &Map<String, Json>) -> Result<String, String> {
        let name = clean_name(text(map, &["name", "variable"]).unwrap_or_default());
        if !studio_model::names::is_name(&name) {
            return Err(format!("“{name}” cannot be the name of a variable."));
        }
        if self.project().source(&name).is_some() {
            return Err(format!(
                "`{name}` is a table. Choose another name for the variable."
            ));
        }
        let value = ["value", "initial"].iter().find_map(|key| map.get(*key));
        let kind = match (text(map, &["type", "kind"]), value) {
            (Some("number" | "money"), _) => VariableKind::Number,
            (Some("yes_no" | "boolean" | "bool"), _) => VariableKind::YesNo,
            (Some("date"), _) => VariableKind::Date,
            (Some("list" | "array"), _) => VariableKind::List,
            (Some("record" | "object"), _) => VariableKind::Record,
            (Some(_), _) => VariableKind::Text,
            (None, Some(Json::Number(_))) => VariableKind::Number,
            (None, Some(Json::Bool(_))) => VariableKind::YesNo,
            (None, Some(Json::Array(_))) => VariableKind::List,
            _ => VariableKind::Text,
        };
        let mut variable = Variable::new(name.clone(), kind);
        if let Some(value) = value.filter(|value| !value.is_null()) {
            let value = match value.as_str() {
                Some(text) if text.trim().starts_with('=') => {
                    Value::formula(formulas::formula(self.project(), text)?)
                }
                _ => fitting(&Value::from_json(value.clone()), kind),
            };
            if kind.accepts(&value) {
                variable.initial = value;
            }
        }
        variable.remember = map.get("remember").and_then(Json::as_bool).unwrap_or(false);
        let mut variables = self.project().variables.clone();
        match variables.iter_mut().find(|one| one.name == name) {
            Some(known) => *known = variable,
            None => variables.push(variable),
        }
        self.apply("Add a variable", vec![Edit::SetVariables { variables }])?;
        Ok(format!("Added the variable “{name}”"))
    }

    pub(crate) fn remove_variable(&mut self, map: &Map<String, Json>) -> Result<String, String> {
        let name = clean_name(text(map, &["name", "variable"]).unwrap_or_default());
        let mut variables = self.project().variables.clone();
        let before = variables.len();
        variables.retain(|one| one.name != name);
        if variables.len() == before {
            return Err(format!("there is no variable “{name}”."));
        }
        self.apply("Remove a variable", vec![Edit::SetVariables { variables }])?;
        Ok(format!("Removed the variable “{name}”"))
    }

    /// A name for a new source, or the source it already is.
    fn outside_name(&self, map: &Map<String, Json>) -> Result<String, String> {
        let name = clean_name(text(map, &["name"]).unwrap_or_default());
        if !studio_model::names::is_name(&name) {
            return Err("this needs a \"name\", for example orders.".into());
        }
        let project = self.project();
        let taken = project.source(&name).is_some() && !self.made_sources.contains(&name);
        if taken || project.variable(&name).is_some() {
            return Err(format!("`{name}` is there already. Choose another name."));
        }
        Ok(name)
    }

    fn outside_fields(&mut self, name: &str, map: &Map<String, Json>) -> Vec<Field> {
        let mut fields = Vec::new();
        let list = map.get("fields").and_then(Json::as_array).cloned();
        for field in list.iter().flatten() {
            self.add_field(name, field, &mut fields);
        }
        fields
    }

    pub(crate) fn add_web_service(&mut self, map: &Map<String, Json>) -> Result<String, String> {
        let name = self.outside_name(map)?;
        let address = text(map, &["address", "url", "base_url"]).unwrap_or_default();
        let address = address.trim().trim_end_matches('/');
        if studio_model::source::origin(address).is_none() {
            return Err(
                "a web service needs its \"address\", which the user has to give you. Do not \
                 invent one; use a table instead."
                    .into(),
            );
        }
        let mut operations = Vec::new();
        for (key, title, purpose, method) in [
            ("list", "List", Purpose::List, Method::Get),
            ("create", "Create", Purpose::Create, Method::Post),
            ("update", "Update", Purpose::Update, Method::Put),
            ("delete", "Delete", Purpose::Delete, Method::Delete),
        ] {
            let Some(path) = map.get(key).and_then(Json::as_str) else {
                continue;
            };
            let path = path
                .replace("{id}", "{input.id}")
                .replace(":id", "{input.id}");
            let path = match formulas::template(self.project(), &path)? {
                Value::Text(path) if path.starts_with('/') || path.is_empty() => path,
                Value::Text(path) => format!("/{path}"),
                _ => return Err(format!("{key} is a path such as /orders.")),
            };
            let mut operation = Operation::new(title, purpose, method, path);
            if key == "list" {
                operation = operation.rows_at(text(map, &["rows_at"]).unwrap_or_default());
            }
            operations.push(operation);
        }
        if operations.is_empty() {
            return Err("a web service needs at least \"list\": \"/path\".".into());
        }
        let mut rest = RestSource {
            base_url: address.into(),
            operations,
            ..RestSource::default()
        };
        if let Some(header) = text(map, &["key_header"]).filter(|header| !header.is_empty()) {
            let bearer = header.eq_ignore_ascii_case("authorization");
            rest.headers.push(Header::new(
                header,
                HeaderValue::secret(
                    format!("{} key", titled(&name).to_lowercase()),
                    if bearer { "Bearer " } else { "" },
                ),
            ));
        }
        let mut source = DataSource::new(name.clone(), SourceKind::Rest(rest));
        source.fields = self.outside_fields(&name, map);
        self.put_source(source, "Add a web service")?;
        Ok(format!("Added the web service “{}”", titled(&name)))
    }

    pub(crate) fn add_database(&mut self, map: &Map<String, Json>) -> Result<String, String> {
        let name = self.outside_name(map)?;
        let engine = clean_name(text(map, &["engine", "type"]).unwrap_or_default());
        let engine = match engine.as_str() {
            "postgres" | "postgresql" | "" => DatabaseEngine::Postgres,
            "mysql" | "mariadb" => DatabaseEngine::MySql,
            "sql_server" | "sqlserver" | "mssql" => DatabaseEngine::SqlServer,
            other => {
                return Err(format!(
                    "“{other}” is not one of postgres, mysql, sql_server."
                ))
            }
        };
        let need = |keys: &[&str]| {
            text(map, keys)
                .filter(|text| !text.trim().is_empty())
                .ok_or(format!(
                "a database needs its \"{}\", which the user has to give you. Do not invent one; \
                 use a table instead.",
                keys[0]
            ))
        };
        let mut database = DatabaseSource::new(
            engine,
            need(&["server", "host"])?,
            need(&["database"])?,
            text(map, &["user"]).unwrap_or_default(),
        );
        database.table = need(&["table"])?.into();
        database.password = format!("{} password", titled(&name).to_lowercase());
        database.port = map
            .get("port")
            .and_then(Json::as_u64)
            .and_then(|port| port.try_into().ok());
        // Nobody asked for changes unless it is said.
        database.read_only = map.get("read_only").and_then(Json::as_bool).unwrap_or(true);
        let mut source = DataSource::new(name.clone(), SourceKind::Database(database));
        source.fields = self.outside_fields(&name, map);
        self.put_source(source, "Add a database")?;
        Ok(format!("Added the database “{}”", titled(&name)))
    }

    /// Adds a page, or fills one of the same name that is empty or was made
    /// just now.
    pub(crate) fn put_page(&mut self, page: Page, map: &Map<String, Json>) -> Result<(), String> {
        let same = self
            .project()
            .pages
            .iter()
            .find(|old| old.id == page.id || clean_name(&old.name) == clean_name(&page.name));
        let id = match same.cloned() {
            None => {
                let id = page.id.clone();
                page.root.walk(&mut |node| {
                    self.ids.insert(node.id.clone());
                });
                self.apply(
                    &format!("Add the page “{}”", page.name),
                    vec![Edit::AddPage { page, index: None }],
                )?;
                id
            }
            Some(old) => {
                if !(old.root.children.is_empty() || self.made_pages.contains(&old.id)) {
                    return Err(format!(
                        "the page `{}` (“{}”) is there already. Use add or change with \"page\": \
                         \"{}\", or choose another title.",
                        old.id, old.name, old.id
                    ));
                }
                self.fill_page(&old, page)?;
                old.id
            }
        };
        self.made_pages.insert(id.clone());
        self.page_settings(&id, map)
    }

    fn fill_page(&mut self, old: &Page, new: Page) -> Result<(), String> {
        let mut edits: Vec<Edit> = old
            .root
            .children
            .iter()
            .map(|child| Edit::RemoveNode {
                page: old.id.clone(),
                node: child.id.clone(),
            })
            .collect();
        edits.push(Edit::SetLayout {
            page: old.id.clone(),
            node: old.root.id.clone(),
            layout: new.root.layout,
        });
        for (index, node) in new.root.children.into_iter().enumerate() {
            edits.push(Edit::InsertNode {
                page: old.id.clone(),
                parent: old.root.id.clone(),
                index,
                node,
            });
        }
        edits.push(Edit::UpdatePage {
            page: old.id.clone(),
            settings: PageSettings {
                name: new.name,
                icon: new.icon,
                needs_sign_in: new.needs_sign_in || old.needs_sign_in,
                ..PageSettings::of(old)
            },
        });
        self.apply("Fill the page", edits)
    }
}

/// A condition together with the one that is there.
fn joined(table: &Node, when: String) -> Value {
    Value::Formula(Formula::new(
        match table.props.get("filter").and_then(Value::as_formula) {
            Some(old) => format!("AND({}, {when})", old.source()),
            None => when,
        },
    ))
}

fn find<'a>(root: &'a Node, wanted: &dyn Fn(&Node) -> bool) -> Option<&'a Node> {
    if wanted(root) {
        return Some(root);
    }
    root.children.iter().find_map(|child| find(child, wanted))
}

/// Formulas of example rows know nothing but the row.
struct NoNames;

impl studio_model::Scope for NoNames {
    fn get(&self, _: &str) -> Option<Value> {
        None
    }
}

/// The name of the input a field is stored from, when it is stored as it is.
fn stored_from(root: &Node, source: &str, field: &str) -> Option<String> {
    writes(root, source)
        .into_iter()
        .find(|(name, _)| name == field)
        .map(|(_, input)| input)
}

/// Every field a page stores in a table, with its input.
fn writes(root: &Node, source: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    root.walk(&mut |node| {
        for actions in node.events.values() {
            for action in actions {
                action.walk(&mut |action| {
                    let (Step::CreateRecord {
                        source: name,
                        values,
                    }
                    | Step::UpdateRecord {
                        source: name,
                        values,
                        ..
                    }) = &action.step
                    else {
                        return;
                    };
                    if name != source {
                        return;
                    }
                    for (field, value) in values {
                        let input = value.as_formula().and_then(|formula| {
                            let name = formula.source().strip_suffix(".value")?;
                            studio_model::names::is_name(name).then(|| name.to_string())
                        });
                        if let Some(input) = input {
                            found.push((field.clone(), input));
                        }
                    }
                });
            }
        }
    });
    found
}

fn writes_selected(root: &Node, source: &str) -> bool {
    let mut found = false;
    root.walk(&mut |node| {
        for action in node.events.values().flatten() {
            action.walk(&mut |action| {
                found |= matches!(&action.step, Step::UpdateRecord { source: name, .. } if name == source);
            });
        }
    });
    found
}

fn values_of<'a>(step: &'a mut Step, source: &str) -> Option<&'a mut Values> {
    match step {
        Step::CreateRecord {
            source: name,
            values,
        }
        | Step::UpdateRecord {
            source: name,
            values,
            ..
        } if name == source => Some(values),
        _ => None,
    }
}

fn add_value(
    step: &mut Step,
    source: &str,
    field: &Field,
    value: impl Fn(&Values) -> Option<Value>,
) {
    if let Some(values) = values_of(step, source) {
        if !values.contains_key(&field.name) {
            if let Some(value) = value(values) {
                values.insert(field.name.clone(), value);
            }
        }
    }
}

fn find_kind<'a>(node: &'a mut Node, kind: &str) -> Option<&'a mut Node> {
    if node.kind == kind {
        return Some(node);
    }
    node.children
        .iter_mut()
        .find_map(|child| find_kind(child, kind))
}

fn text<'a>(map: &'a Map<String, Json>, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|key| map.get(*key)?.as_str())
}

/// A name for a table or a field in a local table: only plain letters.
fn table_name(wanted: &str) -> Option<String> {
    let name: String = clean_name(wanted)
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .take(60)
        .collect();
    let name = name.trim_matches('_').to_string();
    studio_model::source::is_table_name(&name).then_some(name)
}

/// An example value in the kind of its field.
fn fitting(value: &Value, kind: VariableKind) -> Value {
    if kind.accepts(value) && !matches!(value, Value::Formula(_)) {
        return value.clone();
    }
    let text = value.to_text();
    match kind {
        VariableKind::Text => text.into(),
        VariableKind::Number => {
            let plain: String = text
                .chars()
                .filter(|c| c.is_ascii_digit() || matches!(c, '.' | '-'))
                .collect();
            plain.parse::<f64>().map_or(Value::Empty, Value::Number)
        }
        VariableKind::YesNo => match text.to_lowercase().as_str() {
            "yes" | "true" | "ya" | "1" => true.into(),
            _ => false.into(),
        },
        _ => Value::Empty,
    }
}
