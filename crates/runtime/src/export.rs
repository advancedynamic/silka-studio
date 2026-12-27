//! Turns a value into the contents of a file.

use studio_model::{FileFormat, Value};

/// The bytes of a file in one of the formats.
pub(crate) fn bytes(content: &Value, format: FileFormat) -> Result<Vec<u8>, String> {
    match format {
        FileFormat::Text => Ok(content.to_text().into_bytes()),
        FileFormat::Json => serde_json::to_vec_pretty(&content.to_json())
            .map_err(|_| "This cannot be written as JSON.".to_string()),
        FileFormat::Csv => csv(content),
    }
}

/// A table a spreadsheet opens: the fields as the first line, then a line per
/// record. The mark at the start tells Excel that it is UTF-8.
fn csv(content: &Value) -> Result<Vec<u8>, String> {
    let rows: Vec<&Value> = match content {
        Value::List(items) => items.iter().collect(),
        Value::Empty => Vec::new(),
        one => vec![one],
    };
    let mut fields: Vec<&str> = Vec::new();
    for row in &rows {
        for name in row.as_record().into_iter().flat_map(|record| record.keys()) {
            if !fields.contains(&name.as_str()) {
                fields.push(name);
            }
        }
    }
    let mut text = String::from("\u{feff}");
    if fields.is_empty() {
        // Plain values: one per line.
        for row in rows {
            text.push_str(&cell(&row.to_text(), row));
            text.push_str("\r\n");
        }
        return Ok(text.into_bytes());
    }
    let mut line = |cells: Vec<String>| {
        text.push_str(&cells.join(","));
        text.push_str("\r\n");
    };
    line(
        fields
            .iter()
            .map(|name| cell(name, &Value::Text((*name).into())))
            .collect(),
    );
    for row in rows {
        line(
            fields
                .iter()
                .map(|name| {
                    let value = row.field(name).unwrap_or(&Value::Empty);
                    cell(&value.to_text(), value)
                })
                .collect(),
        );
    }
    Ok(text.into_bytes())
}

fn cell(text: &str, value: &Value) -> String {
    // A text that a spreadsheet would run as a formula gets a quote in front,
    // because the data may come from other people.
    let runs =
        matches!(value, Value::Text(_)) && text.starts_with(['=', '+', '-', '@', '\t', '\r']);
    let text = if runs && text.trim().parse::<f64>().is_err() {
        format!("'{text}")
    } else {
        text.to_string()
    };
    if text.contains([',', ';', '"', '\n', '\r']) || text.starts_with(' ') || text.ends_with(' ') {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_of_records_becomes_a_table() {
        let rows = Value::from_json(serde_json::json!([
            {"name": "Ana, \"A\"", "total": 4.5},
            {"name": "=HYPERLINK(\"x\")", "ok": true},
            {"name": "-3"}
        ]));
        let text = String::from_utf8(bytes(&rows, FileFormat::Csv).unwrap()).unwrap();
        assert_eq!(
            text,
            "\u{feff}name,total,ok\r\n\"Ana, \"\"A\"\"\",4.5,\r\n\"'=HYPERLINK(\"\"x\"\")\",,Yes\r\n-3,,\r\n"
        );
        let plain = Value::List(vec![1.into(), "two".into()]);
        assert_eq!(
            bytes(&plain, FileFormat::Csv).unwrap(),
            "\u{feff}1\r\ntwo\r\n".as_bytes()
        );
        assert_eq!(bytes(&"Hi".into(), FileFormat::Text).unwrap(), b"Hi");
        assert_eq!(
            bytes(&plain, FileFormat::Json).unwrap(),
            b"[\n  1,\n  \"two\"\n]"
        );
    }
}
