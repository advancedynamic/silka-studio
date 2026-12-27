//! What a formula gives with the start values and example rows of the project,
//! which is also what the canvas shows.

use std::cell::Cell;

use studio_model::catalog::{self, Editor};
use studio_model::document::{Node, Project};
use studio_model::formula::{
    eval, eval_parts, parse, parse_template, resolve, resolve_template, FormulaError, Scope,
};
use studio_model::Value;

use super::{FormulaKind, FormulaPlace};

/// `a` can start as `b` and `b` as `a`; after so many steps it is a circle.
const DEEPEST: usize = 12;

/// The values the names of a place have while designing.
pub struct Design<'a> {
    project: &'a Project,
    page: Option<&'a Node>,
    item: Option<Value>,
    depth: Cell<usize>,
}

impl<'a> Design<'a> {
    pub fn new(project: &'a Project, place: &FormulaPlace) -> Self {
        let page = place
            .page
            .as_ref()
            .and_then(|id| project.page(id))
            .map(|page| &page.root);
        let mut design = Self {
            project,
            page,
            item: None,
            depth: Cell::new(0),
        };
        design.item = design.row_of(place);
        design
    }

    /// The first row of the list the place is in, or belongs to.
    fn row_of(&self, place: &FormulaPlace) -> Option<Value> {
        self.list_rows(place).into_iter().next()
    }

    /// All rows of that list.
    pub fn list_rows(&self, place: &FormulaPlace) -> Vec<Value> {
        self.list_of(place)
            .map(|list| self.rows(list))
            .unwrap_or_default()
    }

    fn list_of(&self, place: &FormulaPlace) -> Option<&'a Node> {
        let path = self.page?.path_to(place.node.as_ref()?);
        let own = path.len().saturating_sub(1);
        let list = path.iter().enumerate().rev().find(|(at, node)| {
            (*at == own && place.per_row)
                || (*at != own && catalog::component(&node.kind).is_some_and(|s| s.repeats))
        })?;
        Some(list.1)
    }

    fn source_rows(&self, name: &str) -> Option<Vec<Value>> {
        let source = self.project.source(name)?;
        let rows = source.design_rows().iter().cloned();
        Some(rows.map(Value::Record).collect())
    }

    /// The rows a table or a list shows.
    fn rows(&self, node: &Node) -> Vec<Value> {
        match node.prop("source") {
            Value::Text(name) => self.source_rows(name.trim()).unwrap_or_default(),
            other => match self.deeper(|| resolve(&other, self).ok()).flatten() {
                Some(Value::List(rows)) => rows,
                _ => Vec::new(),
            },
        }
    }

    fn deeper<R>(&self, f: impl FnOnce() -> R) -> Option<R> {
        let depth = self.depth.get();
        if depth >= DEEPEST {
            return None;
        }
        self.depth.set(depth + 1);
        let result = f();
        self.depth.set(depth);
        Some(result)
    }

    fn component(&self, name: &str) -> Option<&'a Node> {
        let mut found = None;
        self.page?.walk(&mut |node| {
            let read = || catalog::component(&node.kind).is_some_and(|s| !s.exposed().is_empty());
            if found.is_none() && node.name.eq_ignore_ascii_case(name) && read() {
                found = Some(node);
            }
        });
        found
    }

    fn component_field(&self, node: &Node, field: &str) -> Option<Value> {
        let spec = catalog::component(&node.kind)?;
        spec.exposed().iter().find(|known| known.name == field)?;
        if spec.value_prop == Some(field) {
            let value = node.prop(field);
            let is_template = spec.prop(field).is_some_and(|prop| prop.is_template());
            let value = self
                .deeper(|| {
                    if is_template {
                        resolve_template(&value, self)
                    } else {
                        resolve(&value, self)
                    }
                })
                .and_then(Result::ok)
                .unwrap_or_default();
            let editor = spec.prop(field).map(|prop| prop.editor);
            return Some(match (editor, value) {
                (Some(Editor::Switch), Value::Empty) => Value::Bool(false),
                (_, value) => value,
            });
        }
        Some(match field {
            "count" => Value::Number(self.rows(node).len() as f64),
            "selected" => self.rows(node).into_iter().next().unwrap_or_default(),
            _ => Value::Empty,
        })
    }

    fn source_field(&self, name: &str, field: &str) -> Option<Value> {
        let rows = self.source_rows(name)?;
        Some(match field {
            "count" => Value::Number(rows.len() as f64),
            "rows" => Value::List(rows),
            "selected" => rows.into_iter().next().unwrap_or_default(),
            "loading" => Value::Bool(false),
            "error" => Value::text(""),
            _ => return None,
        })
    }

    /// Somebody with every role, as on the canvas.
    fn user(&self) -> Value {
        let mut roles: Vec<Value> = Vec::new();
        for role in self.project.pages.iter().flat_map(|page| &page.roles) {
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
}

impl Scope for Design<'_> {
    fn get(&self, name: &str) -> Option<Value> {
        if name == "item" {
            return self.item.clone();
        }
        if let Some(node) = self.component(name) {
            let spec = catalog::component(&node.kind)?;
            return Some(Value::record(spec.exposed().iter().filter_map(|field| {
                Some((field.name, self.component_field(node, field.name)?))
            })));
        }
        if let Some(variable) = self.project.variable(name) {
            let start = self
                .deeper(|| resolve(&variable.initial, self).ok())
                .flatten();
            return Some(match start {
                None | Some(Value::Empty) => variable.kind.empty_value(),
                Some(value) => value,
            });
        }
        if self.project.source(name).is_some() {
            return Some(Value::record(
                ["rows", "selected", "count", "loading", "error"]
                    .into_iter()
                    .filter_map(|field| Some((field, self.source_field(name, field)?))),
            ));
        }
        (name == "user").then(|| self.user())
    }

    fn field(&self, name: &str, field: &str) -> Option<Value> {
        if name == "item" {
            return None;
        }
        if let Some(node) = self.component(name) {
            return self.component_field(node, field);
        }
        if self.project.variable(name).is_some() {
            return None;
        }
        self.source_field(name, field)
    }

    fn currency(&self) -> String {
        self.project.currency.clone()
    }
}

/// The value of what is typed, or what is wrong with it. `None` when there is
/// nothing to work out, or when it depends on something that is only known
/// while the application runs.
pub fn try_out(
    project: &Project,
    place: &FormulaPlace,
    kind: FormulaKind,
    text: &str,
) -> Option<Result<Value, FormulaError>> {
    if text.trim().is_empty() {
        return None;
    }
    let design = Design::new(project, place);
    let formula = match kind {
        FormulaKind::Formula => Some((text, 0)),
        _ => text.strip_prefix('=').map(|formula| (formula, 1)),
    };
    let moved = |mut error: FormulaError, by: usize| {
        error.start += by;
        error.end += by;
        error
    };
    if let Some((formula, by)) = formula {
        if formula.trim().is_empty() {
            return None;
        }
        return match parse(formula) {
            Err(error) => Some(Err(moved(error, by))),
            Ok(expr) => {
                let mut late = false;
                expr.walk(&mut |part| {
                    late |= part
                        .as_path()
                        .is_some_and(|path| only_while_running(path[0]));
                });
                (!late).then(|| eval(&expr, &design).map_err(|error| moved(error, by)))
            }
        };
    }
    if !text.contains(['{', '}']) {
        return None;
    }
    match parse_template(text) {
        Err(error) => Some(Err(error)),
        Ok(parts) => {
            let mut late = false;
            for part in &parts {
                if let studio_model::formula::TemplatePart::Formula(expr) = part {
                    expr.walk(&mut |part| {
                        late |= part
                            .as_path()
                            .is_some_and(|path| only_while_running(path[0]));
                    });
                }
            }
            (!late).then(|| eval_parts(&parts, &design).map(Value::Text))
        }
    }
}

fn only_while_running(name: &str) -> bool {
    matches!(name, "result" | "input")
}

/// A value in a few words.
pub fn in_words(value: &Value) -> String {
    match value {
        Value::Empty => "nothing".into(),
        Value::Text(text) if text.is_empty() => "nothing".into(),
        Value::Text(text) => {
            let short: String = text.chars().take(60).collect();
            let more = if short.len() < text.len() { "…" } else { "" };
            format!("“{}{more}”", short.replace('\n', " "))
        }
        Value::List(items) => match items.len() {
            0 => "an empty list".into(),
            1 => "a list of 1".into(),
            n => format!("a list of {n}"),
        },
        Value::Record(fields) => {
            let first = fields
                .values()
                .find(|v| matches!(v, Value::Text(t) if !t.is_empty()))
                .map(|v| format!(": {}", in_words(v)))
                .unwrap_or_default();
            format!("a record{first}")
        }
        other => other.to_text(),
    }
}
