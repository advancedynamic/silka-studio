//! What the names in a formula stand for.

use std::cell::RefCell;

use studio_model::formula::{eval, Expr, FormulaError};
use studio_model::names::LANGUAGE;
use studio_model::{Project, Scope, Value};

use crate::parts::{Part, Prop};
use crate::session::{example_user, Place, Session};

/// The names at a place of a page, in the order the model gives them: the row,
/// components, variables, data sources, the user, and what an action has.
///
/// Reading through this while a component is built makes the component follow
/// the value.
pub(crate) struct Names<'a> {
    session: &'a Session,
    place: Option<&'a Place>,
    pub item: Option<&'a Value>,
    pub result: Option<&'a Value>,
    pub input: Option<&'a Value>,
}

impl<'a> Names<'a> {
    pub fn at(session: &'a Session, place: &'a Place) -> Self {
        Self {
            session,
            place: Some(place),
            item: place.item(),
            result: None,
            input: None,
        }
    }

    /// Without a page, as in the requests of a web service.
    pub fn request(session: &'a Session, input: &'a Value) -> Self {
        Self {
            session,
            place: None,
            item: None,
            result: None,
            input: Some(input),
        }
    }

    pub fn with_item(mut self, item: Option<&'a Value>) -> Self {
        self.item = item.or(self.item);
        self
    }

    fn part(&self, name: &str) -> Option<(&'a Place, &'a Part)> {
        let place = self.place?;
        let part = place.sheet.named(name)?;
        // Components without anything to read hide no variable of that name.
        part.spec
            .is_some_and(|spec| !spec.exposed().is_empty())
            .then_some((place, part.as_ref()))
    }

    fn source_field(&self, name: &str, field: &str) -> Option<Value> {
        let session = self.session;
        if session.is_design() {
            let loaded = session.project();
            let source = loaded.project.source(name)?;
            let rows = source.design_rows();
            return Some(match field {
                "rows" => Value::List(rows.iter().cloned().map(Value::Record).collect()),
                "count" => Value::Number(rows.len() as f64),
                "selected" => rows.first().cloned().map_or(Value::Empty, Value::Record),
                "loading" => Value::Bool(false),
                "error" => Value::text(""),
                _ => return None,
            });
        }
        let known = matches!(field, "rows" | "count" | "selected" | "loading" | "error");
        if !known {
            return None;
        }
        let source = session.source_on_screen(name)?;
        Some(match field {
            "rows" => Value::List(source.rows.with(|rows| rows.as_ref().clone())),
            "count" => {
                let here = source.rows.with(|rows| rows.len());
                Value::Number(source.total.get().unwrap_or(here) as f64)
            }
            "selected" => source.selected.get(),
            "loading" => Value::Bool(source.loading.get()),
            _ => Value::Text(source.error.get()),
        })
    }
}

impl Scope for Names<'_> {
    fn get(&self, name: &str) -> Option<Value> {
        if name == "item" {
            return self.item.cloned();
        }
        if let Some((place, part)) = self.part(name) {
            let fields = part.spec?.exposed();
            return Some(Value::Record(
                fields
                    .iter()
                    .filter_map(|field| {
                        let value = self.session.part_field(part, place, field.name)?;
                        Some((field.name.to_string(), value))
                    })
                    .collect(),
            ));
        }
        let session = self.session;
        if session.is_design() {
            let loaded = session.project();
            if let Some(value) = design_variable(&loaded.project, name, self) {
                return Some(value);
            }
        } else if let Some(signal) = session.variable(name) {
            return Some(signal.get());
        }
        let is_source = session.project().project.source(name).is_some();
        if is_source {
            return Some(Value::record(
                ["rows", "selected", "count", "loading", "error"]
                    .into_iter()
                    .filter_map(|field| Some((field, self.source_field(name, field)?))),
            ));
        }
        match name {
            "user" if session.is_design() => Some(example_user(&session.project().project)),
            "user" => Some(session.0.user.get()),
            "result" => self.result.cloned(),
            "input" => self.input.cloned(),
            LANGUAGE => {
                let loaded = session.project();
                let languages = &loaded.project.languages;
                (!languages.others.is_empty()).then(|| Value::text(&languages.main))
            }
            _ => None,
        }
    }

    fn field(&self, name: &str, field: &str) -> Option<Value> {
        if name == "item" {
            return None;
        }
        if let Some((place, part)) = self.part(name) {
            return self.session.part_field(part, place, field);
        }
        let session = self.session;
        let is_variable = if session.is_design() {
            let loaded = session.project();
            loaded.project.variables.iter().any(|v| v.name == name)
        } else {
            session.variable(name).is_some()
        };
        if is_variable {
            return None;
        }
        self.source_field(name, field)
    }

    fn names(&self) -> Vec<String> {
        let loaded = self.session.project();
        let project = &loaded.project;
        let mut names: Vec<String> = Vec::new();
        if let Some(place) = self.place {
            names.extend(place.sheet.names().cloned());
        }
        names.extend(project.variables.iter().map(|v| v.name.clone()));
        names.extend(project.sources.iter().map(|s| s.name.clone()));
        names.push("user".into());
        for (name, there) in [
            ("item", self.item),
            ("result", self.result),
            ("input", self.input),
        ] {
            if there.is_some() {
                names.push(name.into());
            }
        }
        names
    }

    fn currency(&self) -> String {
        self.session.project().project.currency.clone()
    }

    fn language(&self) -> String {
        self.session.project().project.languages.main.clone()
    }
}

thread_local! {
    /// Variables whose start value is being worked out, to notice circles.
    static STARTING: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// The start value of a variable on the canvas.
fn design_variable(project: &Project, name: &str, names: &Names<'_>) -> Option<Value> {
    let variable = project.variables.iter().find(|v| v.name == name)?;
    let empty = || variable.kind.empty_value();
    Some(match &variable.initial {
        Value::Empty => empty(),
        Value::Formula(_) => {
            if STARTING.with_borrow(|all| all.iter().any(|other| other == name)) {
                return Some(empty());
            }
            STARTING.with_borrow_mut(|all| all.push(name.to_string()));
            let value = Prop::of(&variable.initial, false).get(names);
            STARTING.with_borrow_mut(Vec::pop);
            value.unwrap_or_else(|_| empty())
        }
        value => value.clone(),
    })
}

impl Session {
    /// A field formulas can read from a component: `email.value`.
    pub(crate) fn part_field(&self, part: &Part, place: &Place, field: &str) -> Option<Value> {
        if part.value_key() == Some(field) {
            return Some(self.value_of(part, place));
        }
        part.spec?
            .exposed()
            .iter()
            .find(|known| known.name == field)?;
        let Some(key) = place.key(part) else {
            return Some(Value::Empty);
        };
        let place = place.around(part);
        Some(match (part.kind.as_str(), field) {
            ("table" | "list", "count") => Value::Number(self.count_of(part, &place) as f64),
            ("table" | "list", "selected") => {
                if let Some(name) = self.source_name(part) {
                    return self.selected_of(&name);
                }
                if self.is_design() {
                    let rows = self.shown_rows(part, &place);
                    let first = rows.places.first().and_then(|at| rows.all.get(*at));
                    return Some(first.cloned().unwrap_or_default());
                }
                self.pick(&key).get()
            }
            ("file_picker", "file_name") => {
                let path = self.value_of(part, &place).to_text();
                Value::Text(crate::services::name_of(&path))
            }
            ("breadcrumb", "value") | ("menu_button", "value") => {
                if self.is_design() {
                    Value::Empty
                } else {
                    self.pick(&key).get()
                }
            }
            _ => Value::Empty,
        })
    }

    fn selected_of(&self, source: &str) -> Option<Value> {
        let input = Value::Empty;
        Names::request(self, &input).source_field(source, "selected")
    }

    /// The data source a component shows, when its `source` is just a name.
    pub(crate) fn source_name(&self, part: &Part) -> Option<String> {
        match part.prop("source")? {
            Prop::Fixed(Value::Text(name)) => {
                let name = name.trim();
                let loaded = self.project();
                loaded
                    .project
                    .source(name)
                    .map(|source| source.name.clone())
            }
            _ => None,
        }
    }

    /// The value of an input or dialog: what was entered, else its prop.
    pub(crate) fn value_of(&self, part: &Part, place: &Place) -> Value {
        let Some(key) = place.key(part) else {
            return Value::Empty;
        };
        if part.kind == "dialog" {
            return Value::Bool(self.0.dialogs.with(|open| open.contains(&part.id)));
        }
        if !self.is_design() {
            if let Some(value) = self.input(&key).edited.get() {
                return value;
            }
        }
        self.start_value(part, place)
    }

    /// The value an input shows before anybody touches it.
    pub(crate) fn start_value(&self, part: &Part, place: &Place) -> Value {
        let Some(prop) = part.value_key().and_then(|key| part.prop(key)) else {
            return Value::Empty;
        };
        if let Prop::Fixed(value) = prop {
            return self.shaped(part, value.clone());
        }
        // `a` starts with `b` and `b` with `a`.
        if self.0.resolving.borrow().contains(&part.id) {
            return Value::Empty;
        }
        self.0.resolving.borrow_mut().push(part.id.clone());
        let place = place.around(part);
        let value = prop.get(&Names::at(self, &place)).unwrap_or_default();
        self.0.resolving.borrow_mut().pop();
        self.shaped(part, value)
    }

    /// The value in the form the input works with, so that a formula reads the
    /// same kind before and after somebody edits it.
    fn shaped(&self, part: &Part, value: Value) -> Value {
        match part.kind.as_str() {
            "checkbox" | "switch" => Value::Bool(studio_model::formula::truthy(&value)),
            "number_field" | "slider" | "tabs" | "pagination" => match &value {
                Value::Number(_) | Value::Empty => value,
                other => other
                    .to_text()
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|number| number.is_finite())
                    .map_or(Value::Empty, Value::Number),
            },
            "date_picker" => {
                let text = value.to_text();
                // A time of the day is of no use to a calendar.
                let day: String = text.chars().take(10).collect();
                if studio_model::formula::is_date(&day) {
                    Value::Text(day)
                } else {
                    Value::text("")
                }
            }
            "text_field" | "text_area" | "radio" | "select" | "combo_box" | "file_picker" => {
                Value::Text(value.to_text())
            }
            _ => value,
        }
    }

    /// Takes what a person entered, and writes it to the variable of
    /// `save_to`.
    pub(crate) fn enter(&self, part: &Part, place: &Place, value: Value) {
        if self.is_design() {
            return;
        }
        let Some(key) = place.key(part) else { return };
        let state = self.input(&key);
        let place = place.around(part);
        self.0.rt.clone().batch(|| {
            crate::session::put(state.edited, Some(value.clone()));
            crate::session::put(state.wrong, None);
            let target = part.prop("save_to").and_then(|prop| match prop {
                Prop::Fixed(Value::Text(name)) if !name.is_empty() => Some(name.clone()),
                _ => None,
            });
            if let Some(name) = target {
                // An unfinished number or date is saved when it is finished.
                if self.set_variable(&name, value.clone()).is_ok() {
                    // An input that shows the variable it writes to follows it
                    // again, also when something else changes the variable.
                    let same =
                        silka::core::signals::untracked(|| self.start_value(part, &place) == value);
                    if same {
                        crate::session::put(state.edited, None);
                    }
                }
            }
        });
        if part.events.contains_key("change") {
            self.fire(part, &place, "change", None);
        }
    }

    /// Works out a prop; a mistake in it becomes empty and is told by the
    /// checker of the Studio.
    pub(crate) fn prop(&self, part: &Part, place: &Place, key: &str) -> Value {
        self.try_prop(part, place, key).unwrap_or_default()
    }

    pub(crate) fn try_prop(
        &self,
        part: &Part,
        place: &Place,
        key: &str,
    ) -> Result<Value, FormulaError> {
        match part.prop(key) {
            Some(Prop::Fixed(value)) => Ok(value.clone()),
            Some(prop) => prop.get(&Names::at(self, place)),
            None => Ok(Value::Empty),
        }
    }

    /// Whether a condition holds. One with a mistake counts as `otherwise`.
    pub(crate) fn holds(&self, prop: &Prop, place: &Place, otherwise: bool) -> bool {
        prop.get(&Names::at(self, place))
            .map_or(otherwise, |value| studio_model::formula::truthy(&value))
    }

    /// Formats a value like `FORMAT(x, "currency")`.
    pub(crate) fn format(&self, value: &Value, format: &str) -> String {
        if format.is_empty() {
            return value.to_text();
        }
        if value.is_empty() {
            return String::new();
        }
        let none = Value::Empty;
        let names = Names::request(self, &none).with_item(Some(value));
        FORMATS
            .with_borrow_mut(|formats| {
                let expr = formats.entry(format.to_string()).or_insert_with(|| {
                    let quoted = format.replace(['"', '\\'], "");
                    studio_model::parse(&format!("FORMAT(item, \"{quoted}\")")).ok()
                });
                expr.clone()
            })
            .and_then(|expr| eval(&expr, &names).ok())
            .map_or_else(|| value.to_text(), |value| value.to_text())
    }
}

thread_local! {
    static FORMATS: RefCell<std::collections::HashMap<String, Option<Expr>>> =
        RefCell::default();
}
