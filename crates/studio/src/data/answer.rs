//! The answer of a web service, as a tree in which the list with the records
//! can be clicked.

use silka::core::view::pad;
use silka::prelude::*;
use studio_model::document::{Record, Value};

use crate::area::area;
use crate::formula_field::live::in_words;
use crate::kit::*;

/// More lines do not help to find something.
const MOST_LINES: usize = 200;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Line {
    pub depth: usize,
    pub name: String,
    /// The way to it, as [`Value::at_path`] reads it.
    pub path: String,
    pub words: String,
    /// It is a list of records, with this many.
    pub records: Option<usize>,
}

fn records(value: &Value) -> Option<usize> {
    let list = value.as_list()?;
    (!list.is_empty() && list.iter().all(|one| one.as_record().is_some())).then_some(list.len())
}

/// The tree as lines. Of a list only the first item is shown: the others look
/// the same.
pub(crate) fn lines(value: &Value) -> Vec<Line> {
    fn add(out: &mut Vec<Line>, value: &Value, name: &str, path: &str, depth: usize) {
        if out.len() >= MOST_LINES || depth > 8 {
            return;
        }
        out.push(Line {
            depth,
            name: name.into(),
            path: path.into(),
            words: in_words(value),
            records: records(value),
        });
        let below = |key: &str| {
            if path.is_empty() {
                key.to_string()
            } else {
                format!("{path}.{key}")
            }
        };
        match value {
            Value::Record(fields) => {
                for (key, value) in fields {
                    add(out, value, key, &below(key), depth + 1);
                }
            }
            Value::List(items) => {
                if let Some(first) = items.first() {
                    add(out, first, "the first one", &below("0"), depth + 1);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    add(&mut out, value, "The whole answer", "", 0);
    out
}

/// The lines to look at. `press` is told the path of a line; only those `can`
/// agrees with can be pressed.
pub(crate) fn tree(
    lines: &[Line],
    chosen: impl Fn(&Line) -> bool,
    can: impl Fn(&Line) -> bool,
    press: impl Fn(&Line, crate::area::Press) + Clone + 'static,
) -> View {
    let t = active_theme();
    stretched(lines.iter().map(|line| {
        let is = chosen(line);
        let can = can(line);
        let mut parts = vec![
            View::from(body(&line.name).size(12.0).text_color_raw(if can {
                t.color.label
            } else {
                soft_ink(&t)
            })),
            cut(faint(&line.words).size(11.0)),
        ];
        if is {
            parts.push(small("chosen").text_color(ColorToken::Label).into());
        } else if let Some(count) = line.records.filter(|_| can) {
            parts.push(
                small(format!("use this list ({count})"))
                    .text_color(ColorToken::Accent)
                    .single_line()
                    .into(),
            );
        }
        let inside = high(
            20.0,
            row(parts)
                .spacing(8.0)
                .cross(CrossAlign::Center)
                .padding(edges(0.0, 8.0, 0.0, 8.0 + line.depth as f32 * 14.0)),
        );
        if !can {
            return inside;
        }
        let fill = if is { chosen_color(&t) } else { invisible() };
        let (press, own) = (press.clone(), line.clone());
        area(format!("{}: {}", line.name, line.words), inside)
            .selected(is)
            .radius(3.0)
            .colors(fill, t.color.surface_hover, t.color.surface_hover)
            .on_press(move |at| press(&own, at))
            .into()
    }))
}

/// The answer as the text it was.
pub(crate) fn as_text(value: &Value) -> View {
    let text = serde_json::to_string_pretty(&value.to_json()).unwrap_or_default();
    let mut short: String = text.chars().take(20_000).collect();
    if short.len() < text.len() {
        short.push_str("\n…");
    }
    text_area(short)
        .key("answer text")
        .label("The answer as text")
        .read_only(true)
        .rows(12)
        .into()
}

/// The records at a path; a single record counts as a list of one.
pub(crate) fn rows_at(value: &Value, path: &str) -> Vec<Record> {
    match value.at_path(path) {
        Some(Value::List(items)) => items
            .iter()
            .filter_map(|item| item.as_record().cloned())
            .collect(),
        Some(Value::Record(record)) => vec![record.clone()],
        _ => Vec::new(),
    }
}

/// What the words mean when there is no list to choose.
pub(crate) fn hint() -> View {
    pad(
        edges(0.0, 0.0, 4.0, 0.0),
        small("Click the list with the records you want to show."),
    )
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lists_of_records_are_found_with_their_way() {
        let value = Value::from_json(serde_json::json!({
            "total": 2, "tags": ["a"],
            "data": {"items": [{"id": 1, "name": "Ana"}, {"id": 2, "name": "Budi"}]}
        }));
        let lines = lines(&value);
        let list = lines.iter().find(|l| l.records.is_some()).unwrap();
        assert_eq!((list.path.as_str(), list.records), ("data.items", Some(2)));
        assert_eq!(rows_at(&value, &list.path).len(), 2);
        assert!(lines.iter().any(|l| l.path == "data.items.0.name"));
        assert!(rows_at(&value, "nothing").is_empty());
    }
}
