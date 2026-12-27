//! What a request or a query wants to be given, and values as they are typed.

use studio_model::document::{Value, VariableKind};
use studio_model::formula::{parse, parse_template, Expr, TemplatePart};
use studio_model::{DataSource, HeaderValue, Purpose, SourceKind};

fn each_formula(value: &Value, visit: &mut dyn FnMut(&Expr)) {
    match value {
        Value::Formula(formula) => {
            if let Ok(expr) = parse(formula.source()) {
                visit(&expr);
            }
        }
        Value::Text(text) if text.contains('{') => {
            for part in parse_template(text).unwrap_or_default() {
                if let TemplatePart::Formula(expr) = part {
                    visit(&expr);
                }
            }
        }
        Value::List(items) => items.iter().for_each(|v| each_formula(v, visit)),
        Value::Record(fields) => fields.values().for_each(|v| each_formula(v, visit)),
        _ => {}
    }
}

/// The names behind `input.` in some values, in the order they are found.
pub(crate) fn inputs_in<'a>(values: impl IntoIterator<Item = &'a Value>) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for value in values {
        each_formula(value, &mut |expr| {
            expr.walk(&mut |part| {
                if let Some(["input", name, ..]) = part.as_path().as_deref() {
                    if !found.iter().any(|known| known == name) {
                        found.push((*name).to_string());
                    }
                }
            });
        });
    }
    found
}

/// What an action has to pass to an operation or a query of a source.
pub(crate) fn inputs_of(source: &DataSource, operation: &str) -> Vec<String> {
    match &source.kind {
        SourceKind::Rest(rest) => {
            let Some(operation) = rest.operation(operation) else {
                return Vec::new();
            };
            let mut values = vec![Value::text(&operation.path)];
            values.extend(operation.query.iter().map(|item| item.value.clone()));
            let body = operation.sent_body();
            let whole = matches!(&body, Value::Formula(f) if f.source().trim() == "input");
            values.push(body);
            values.extend(rest.headers.iter().filter_map(|h| match &h.value {
                HeaderValue::Text(text) => Some(Value::text(text)),
                HeaderValue::Secret { .. } => None,
            }));
            let mut names = inputs_in(&values);
            // The whole record is sent, so all of its fields can be given.
            if whole {
                let update = operation.purpose == Purpose::Update;
                for name in source.known_fields() {
                    if (update || name != source.key_field) && !names.contains(&name) {
                        names.push(name);
                    }
                }
            }
            names
        }
        SourceKind::Database(base) => base
            .query(operation)
            .map(|query| inputs_in(query.parameters.iter().map(|p| &p.value)))
            .unwrap_or_default(),
        SourceKind::Table(_) | SourceKind::Sample(_) => Vec::new(),
    }
}

/// What somebody means by typing this in a field of a kind.
pub(crate) fn typed_value(kind: VariableKind, text: &str) -> Result<Value, String> {
    let plain = text.trim();
    if plain.is_empty() {
        return Ok(kind.empty_value());
    }
    if plain.starts_with('=') {
        return Ok(Value::from_typed(plain));
    }
    match kind {
        VariableKind::Number => number(plain)
            .map(Value::Number)
            .ok_or_else(|| "Type a number.".into()),
        VariableKind::YesNo => yes_or_no(plain)
            .map(Value::Bool)
            .ok_or_else(|| "Type yes or no.".into()),
        VariableKind::Date if !studio_model::formula::is_date(plain) => {
            Err("Type a date like 2026-05-31.".into())
        }
        VariableKind::List | VariableKind::Record => serde_json::from_str(plain)
            .map(Value::from_json)
            .map_err(|_| "Type it as JSON, or a formula that starts with =.".into()),
        _ => Ok(Value::text(text)),
    }
}

/// `1,234.50`, `1.234,50` and `12,5` are how people write numbers.
pub(crate) fn number(text: &str) -> Option<f64> {
    let text: String = text
        .trim()
        .chars()
        .filter(|c| !matches!(c, ' ' | '\u{a0}' | '\u{202f}' | '\''))
        .collect();
    let digits = |t: &str| {
        t.trim_start_matches(['-', '+'])
            .starts_with(|c: char| c.is_ascii_digit() || c == '.')
    };
    if !digits(&text.replace(',', ".")) {
        return None;
    }
    let (dots, commas) = (text.matches('.').count(), text.matches(',').count());
    let plain = match (dots, commas) {
        (_, 0) if dots <= 1 => text,
        (0, 1) => text.replace(',', "."),
        // The last one is the decimal sign, the others only group.
        (_, _) if dots > 0 && commas > 0 => {
            if text.rfind(',') > text.rfind('.') {
                text.replace('.', "").replace(',', ".")
            } else {
                text.replace(',', "")
            }
        }
        _ => text.replace([',', '.'], ""),
    };
    plain.parse::<f64>().ok().filter(|n| n.is_finite())
}

pub(crate) fn yes_or_no(text: &str) -> Option<bool> {
    match text.trim().to_lowercase().as_str() {
        "yes" | "true" | "on" => Some(true),
        "no" | "false" | "off" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use studio_model::{Method, Operation, RestSource};

    #[test]
    fn numbers_as_people_write_them() {
        for (text, number_) in [
            ("12", 12.0),
            ("12,5", 12.5),
            ("1,234.50", 1234.5),
            ("1.234,50", 1234.5),
            ("1.234.567", 1_234_567.0),
            ("-3", -3.0),
            ("1 000", 1000.0),
        ] {
            assert_eq!(number(text), Some(number_), "{text}");
        }
        for text in ["", "abc", "inf", "NaN", "12a", "-"] {
            assert_eq!(number(text), None, "{text}");
        }
    }

    #[test]
    fn an_operation_says_what_it_needs() {
        let mut rest = RestSource::default();
        rest.operations.push(Operation::new(
            "Change",
            Purpose::Update,
            Method::Put,
            "/people/{input.id}",
        ));
        let mut source = DataSource::new("people", SourceKind::Rest(rest));
        source
            .fields
            .push(studio_model::Field::new("name", "Name", VariableKind::Text));
        assert_eq!(inputs_of(&source, "Change"), ["id", "name"]);
        assert!(inputs_of(&source, "Other").is_empty());
    }
}
