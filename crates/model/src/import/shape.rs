//! What a piece of data looks like, from an example or from a description.

use crate::document::{Value, VariableKind};
use crate::formula::is_date;

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Shape {
    Text,
    /// `2026-12-31`
    Day,
    /// A day with a time.
    Moment,
    Number,
    YesNo,
    List(Box<Shape>),
    Record(Vec<Property>),
    Unknown,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Property {
    pub name: String,
    pub shape: Shape,
    pub required: bool,
    /// The service fills it in.
    pub automatic: bool,
}

/// Rows of a list that are looked at to learn their fields.
const ROWS: usize = 50;
/// How deep a list of records can be inside an answer.
const DEPTH: usize = 4;

impl Shape {
    pub fn of(value: &Value) -> Self {
        match value {
            Value::Text(text) if is_day(text) => Self::Day,
            Value::Text(text) if text.len() > 10 && is_date(text) => Self::Moment,
            Value::Text(_) => Self::Text,
            Value::Number(_) => Self::Number,
            Value::Bool(_) => Self::YesNo,
            Value::List(items) => {
                let items = items.iter().take(ROWS).map(Self::of);
                Self::List(Box::new(items.reduce(Self::or).unwrap_or(Self::Unknown)))
            }
            Value::Record(fields) => Self::Record(
                fields
                    .iter()
                    .map(|(name, value)| Property {
                        name: name.clone(),
                        shape: Self::of(value),
                        required: false,
                        automatic: false,
                    })
                    .collect(),
            ),
            Value::Empty | Value::Formula(_) => Self::Unknown,
        }
    }

    /// What fits both.
    pub fn or(self, other: Self) -> Self {
        match (self, other) {
            (Self::Unknown, other) | (other, Self::Unknown) => other,
            (Self::Day, Self::Moment) | (Self::Moment, Self::Day) => Self::Moment,
            (Self::Record(mut fields), Self::Record(more)) => {
                for property in more {
                    match fields.iter_mut().find(|known| known.name == property.name) {
                        Some(known) => {
                            let old = std::mem::replace(&mut known.shape, Self::Unknown);
                            known.shape = old.or(property.shape);
                            known.required |= property.required;
                            known.automatic |= property.automatic;
                        }
                        None => fields.push(property),
                    }
                }
                Self::Record(fields)
            }
            (Self::List(a), Self::List(b)) => Self::List(Box::new(a.or(*b))),
            (a, b) if a == b => a,
            _ => Self::Text,
        }
    }

    /// The path to the first text with one of these names, written without
    /// capital letters and signs.
    pub fn find_text(&self, names: &[&str]) -> Option<String> {
        names.iter().find_map(|name| self.path_to(name, DEPTH))
    }

    fn path_to(&self, wanted: &str, depth: usize) -> Option<String> {
        let Self::Record(fields) = self else {
            return None;
        };
        let squeezed = |name: &str| -> String {
            name.chars()
                .filter(|c| c.is_alphanumeric())
                .flat_map(char::to_lowercase)
                .collect()
        };
        let here = fields.iter().find(|field| {
            let is_value = !matches!(field.shape, Self::Record(_) | Self::List(_));
            is_value && squeezed(&field.name) == wanted && !field.name.contains('.')
        });
        if let Some(field) = here {
            return Some(field.name.clone());
        }
        if depth == 0 {
            return None;
        }
        fields
            .iter()
            .filter(|field| !field.name.contains('.'))
            .find_map(|field| {
                let rest = field.shape.path_to(wanted, depth - 1)?;
                Some(format!("{}.{rest}", field.name))
            })
    }
}

fn is_day(text: &str) -> bool {
    text.len() == 10 && is_date(text)
}

pub(super) fn field_kind(shape: &Shape) -> VariableKind {
    match shape {
        Shape::Text | Shape::Unknown => VariableKind::Text,
        Shape::Day | Shape::Moment => VariableKind::Date,
        Shape::Number => VariableKind::Number,
        Shape::YesNo => VariableKind::YesNo,
        Shape::List(_) => VariableKind::List,
        Shape::Record(_) => VariableKind::Record,
    }
}

/// The fields of a record, or of the record that is alone inside of it.
pub(super) fn fields_of(shape: &Shape) -> Option<Vec<Property>> {
    match shape {
        Shape::Record(fields) => match fields.as_slice() {
            [Property {
                shape: Shape::Record(inner),
                ..
            }] if !inner.is_empty() => Some(inner.clone()),
            _ => Some(fields.clone()),
        },
        _ => None,
    }
}

/// Where the rows are in an answer, and their fields. The nearest list of
/// records counts; among several, one with a usual name.
pub(super) fn find_rows(answer: &Shape) -> Option<(String, Vec<Property>)> {
    if let Some(fields) = rows_here(answer) {
        return Some((String::new(), fields));
    }
    let mut level: Vec<(String, &Shape)> = vec![(String::new(), answer)];
    for _ in 0..DEPTH {
        let mut next = Vec::new();
        let mut found: Vec<(String, Vec<Property>)> = Vec::new();
        for (path, shape) in level {
            let Shape::Record(fields) = shape else {
                continue;
            };
            for field in fields {
                // A path cannot say such a name.
                if field.name.contains('.') || field.name.is_empty() {
                    continue;
                }
                let path = match path.is_empty() {
                    true => field.name.clone(),
                    false => format!("{path}.{}", field.name),
                };
                match rows_here(&field.shape) {
                    Some(fields) => found.push((path, fields)),
                    None => next.push((path, &field.shape)),
                }
            }
        }
        const USUAL: &[&str] = &[
            "data", "items", "results", "records", "rows", "entries", "list", "value", "content",
            "hits",
        ];
        let rank = |path: &str| {
            let last = path.rsplit('.').next().unwrap_or(path).to_lowercase();
            USUAL
                .iter()
                .position(|name| *name == last)
                .unwrap_or(USUAL.len())
        };
        // Mistakes and links are lists as well, but not what somebody wants.
        found.retain(|(path, _)| {
            let last = path.rsplit('.').next().unwrap_or(path).to_lowercase();
            !["errors", "warnings", "links", "_links"].contains(&last.as_str())
        });
        if let Some(best) = found.into_iter().min_by_key(|(path, _)| rank(path)) {
            return Some(best);
        }
        level = next;
    }
    None
}

fn rows_here(shape: &Shape) -> Option<Vec<Property>> {
    match shape {
        Shape::List(row) => match row.as_ref() {
            Shape::Record(fields) => Some(fields.clone()),
            // An empty list can become one with records.
            Shape::Unknown => Some(Vec::new()),
            _ => None,
        },
        _ => None,
    }
}
