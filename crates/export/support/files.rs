//! What is written into the files a person saves.

use super::formula::{Error, Result, Value};

/// A list of records as a table for a spreadsheet: the names of the fields,
/// then a line for every record. The mark at the start says that it is UTF-8.
pub fn csv(content: impl Into<Value>) -> String {
    let rows = match content.into() {
        Value::List(rows) => rows,
        Value::Empty => Vec::new(),
        one => vec![one],
    };
    let mut names: Vec<&String> = Vec::new();
    for row in &rows {
        if let Value::Record(fields) = row {
            names.extend(
                fields
                    .keys()
                    .filter(|name| !names.contains(name))
                    .collect::<Vec<_>>(),
            );
        }
    }
    let mut lines = Vec::new();
    if names.is_empty() {
        lines.extend(rows.iter().map(cell));
    } else {
        let line = |cells: Vec<String>| cells.join(",");
        lines.push(line(
            names.iter().map(|name| cell(&Value::from(*name))).collect(),
        ));
        for row in &rows {
            lines.push(line(
                names.iter().map(|name| cell(&row.field(name))).collect(),
            ));
        }
    }
    lines
        .iter()
        .fold("\u{feff}".into(), |text: String, line| text + line + "\r\n")
}

fn cell(value: &Value) -> String {
    let mut text = value.to_string();
    // A spreadsheet would run such a text as a formula, and it may come from
    // somebody else.
    let runs =
        matches!(value, Value::Text(_)) && text.starts_with(['=', '+', '-', '@', '\t', '\r']);
    if runs && text.trim().parse::<f64>().is_err() {
        text.insert(0, '\'');
    }
    if text.contains([',', ';', '"', '\n', '\r']) || text.starts_with(' ') || text.ends_with(' ') {
        return format!("\"{}\"", text.replace('"', "\"\""));
    }
    text
}

pub fn json(content: impl Into<Value>) -> Result<String> {
    serde_json::to_string_pretty(&content.into().to_json())
        .map_err(|_| Error("This cannot be written as JSON.".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_of_records_becomes_a_table() {
        let rows = vec![
            Value::record()
                .with("name", "Ana, \"A\"")
                .with("total", 4.5),
            Value::record()
                .with("name", "=HYPERLINK()")
                .with("ok", true),
            Value::record().with("name", "-3"),
        ];
        assert_eq!(
            csv(rows),
            "\u{feff}name,total,ok\r\n\"Ana, \"\"A\"\"\",4.5,\r\n'=HYPERLINK(),,Yes\r\n-3,,\r\n"
        );
        assert_eq!(
            csv(vec![Value::from(1.0), Value::from("two")]),
            "\u{feff}1\r\ntwo\r\n"
        );
    }
}
