//! Rows that are part of the application. Changes last until it closes.

use silka::prelude::*;

use super::formula::{Error, Result, Value};

#[derive(Clone, Copy)]
pub struct Memory {
    key: &'static str,
    rows: Signal<Vec<Value>>,
}

impl Memory {
    /// Starts with the rows of a JSON list.
    pub fn new(rt: &Runtime, key: &'static str, json: &str) -> Self {
        let json = serde_json::from_str(json).expect("the rows are valid JSON");
        let rows = match Value::from_json(json) {
            Value::List(rows) => rows,
            _ => Vec::new(),
        };
        Self {
            key,
            rows: rt.signal(rows),
        }
    }

    pub fn list(self) -> Vec<Value> {
        self.rows.peek()
    }

    /// Adds a row. Without a key it gets the next free number.
    pub fn create(self, record: Value) -> Value {
        self.rows.update(|rows| {
            let record = match record.get(self.key) {
                Some(key) if !key.is_empty() => record,
                _ => {
                    let used = rows.iter().filter_map(|row| match row.get(self.key) {
                        Some(Value::Number(number)) => Some(number.floor()),
                        _ => None,
                    });
                    record.with(self.key, used.fold(0.0, f64::max) + 1.0)
                }
            };
            rows.push(record.clone());
            record
        })
    }

    pub fn update(self, key: &Value, changes: Value) -> Result<Value> {
        self.rows.update(|rows| {
            let row = rows
                .iter_mut()
                .find(|row| row.get(self.key) == Some(key))
                .ok_or_else(gone)?;
            if let (Value::Record(row), Value::Record(changes)) = (&mut *row, changes) {
                row.extend(changes);
            }
            Ok(row.clone())
        })
    }

    pub fn delete(self, key: &Value) -> Result {
        self.rows.update(|rows| {
            let before = rows.len();
            rows.retain(|row| row.get(self.key) != Some(key));
            if rows.len() == before {
                return Err(gone());
            }
            Ok(())
        })
    }
}

fn gone() -> Error {
    Error("This record is no longer there.".into())
}
