//! What this folder needs from the rest of the application.

use std::collections::BTreeMap;

pub use super::sql::{
    changes_data, is_private_ip, sql_parts, ColumnInfo, ColumnRef, DatabaseEngine, SqlPart,
    TableInfo,
};
use crate::kit::formula;
pub use crate::kit::formula::Value;

pub type Record = BTreeMap<String, Value>;

/// What a column holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VariableKind {
    Text,
    Number,
    YesNo,
    Date,
    List,
    Record,
}

/// A value the way it is shown.
pub fn text_of(value: &Value) -> String {
    value.to_string()
}

pub fn truthy(value: &Value) -> bool {
    formula::truthy(value)
}

/// `2026-12-31`, with or without a time.
pub fn is_date(text: &str) -> bool {
    !text.trim().is_empty() && formula::as_date(text).is_ok()
}
