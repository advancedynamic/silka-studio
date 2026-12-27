//! Values: what a property, a variable or a cell of a list can hold.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value as Json;

/// The deepest nesting of lists and records in a document.
pub const MAX_VALUE_DEPTH: usize = 12;

/// Whole numbers up to this size are exact in an `f64`.
const EXACT: f64 = 9_007_199_254_740_992.0;

/// One row of a list: field name to value.
pub type Record = BTreeMap<String, Value>;

/// The text of a formula as the user typed it, without the leading `=`.
///
/// The text is kept rather than a parsed form, so a half-typed formula can be
/// saved. Read it with [`crate::formula::parse`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Formula(pub String);

impl Formula {
    /// A formula from text, with or without the leading `=`.
    pub fn new(text: impl AsRef<str>) -> Self {
        let text = text.as_ref().trim_start();
        Self(text.strip_prefix('=').unwrap_or(text).to_string())
    }

    /// The text without the leading `=`.
    pub fn source(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for Formula {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "={}", self.0)
    }
}

/// A value in a document or in the running application.
///
/// In a project file a text, number, yes/no, list or record is the same JSON;
/// nothing is `null`, and a formula is `{"$formula": "total * 2"}`. A record
/// whose own field names start with `$` is wrapped in `{"$record": …}`, so it
/// can never be mistaken for a formula.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Value {
    Text(String),
    Number(f64),
    Bool(bool),
    List(Vec<Value>),
    Record(Record),
    Formula(Formula),
    #[default]
    Empty,
}

impl Value {
    /// A text.
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text(text.into())
    }

    /// A formula, with or without the leading `=`.
    pub fn formula(text: impl AsRef<str>) -> Self {
        Self::Formula(Formula::new(text))
    }

    /// A record from pairs.
    pub fn record<K: Into<String>, V: Into<Value>>(
        pairs: impl IntoIterator<Item = (K, V)>,
    ) -> Self {
        Self::Record(
            pairs
                .into_iter()
                .map(|(key, value)| (key.into(), value.into()))
                .collect(),
        )
    }

    /// What the user means by typing this: a leading `=` makes a formula.
    pub fn from_typed(text: &str) -> Self {
        if text.starts_with('=') {
            Self::formula(text)
        } else {
            Self::text(text)
        }
    }

    /// The text for a field that is edited with [`Value::from_typed`].
    pub fn to_typed(&self) -> String {
        match self {
            Self::Formula(formula) => formula.to_string(),
            other => other.to_text(),
        }
    }

    pub fn is_empty(&self) -> bool {
        match self {
            Self::Empty => true,
            Self::Text(text) => text.is_empty(),
            Self::List(items) => items.is_empty(),
            Self::Record(fields) => fields.is_empty(),
            Self::Number(_) | Self::Bool(_) | Self::Formula(_) => false,
        }
    }

    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            _ => None,
        }
    }

    pub fn as_number(&self) -> Option<f64> {
        match self {
            Self::Number(number) => Some(*number),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_list(&self) -> Option<&[Value]> {
        match self {
            Self::List(items) => Some(items),
            _ => None,
        }
    }

    pub fn as_record(&self) -> Option<&Record> {
        match self {
            Self::Record(fields) => Some(fields),
            _ => None,
        }
    }

    pub fn as_formula(&self) -> Option<&Formula> {
        match self {
            Self::Formula(formula) => Some(formula),
            _ => None,
        }
    }

    /// A field of a record. The exact name wins; otherwise upper and lower
    /// case are treated the same.
    pub fn field(&self, name: &str) -> Option<&Value> {
        let fields = self.as_record()?;
        fields.get(name).or_else(|| {
            let wanted = name.to_lowercase();
            fields
                .iter()
                .find(|(key, _)| key.to_lowercase() == wanted)
                .map(|(_, value)| value)
        })
    }

    /// Follows a path such as `data.items` or `data.0.name` (list positions
    /// count from 0, as in web service documentation). An empty path is the
    /// value itself.
    pub fn at_path(&self, path: &str) -> Option<&Value> {
        let mut value = self;
        for part in path.split('.').filter(|part| !part.is_empty()) {
            value = match value {
                Self::List(items) => items.get(part.parse::<usize>().ok()?)?,
                other => other.field(part)?,
            };
        }
        Some(value)
    }

    /// The value as people read it.
    pub fn to_text(&self) -> String {
        match self {
            Self::Text(text) => text.clone(),
            Self::Number(number) => number_text(*number),
            Self::Bool(true) => "Yes".into(),
            Self::Bool(false) => "No".into(),
            Self::List(items) => items
                .iter()
                .map(Value::to_text)
                .collect::<Vec<_>>()
                .join(", "),
            Self::Record(fields) => fields
                .iter()
                .map(|(key, value)| format!("{key}: {}", value.to_text()))
                .collect::<Vec<_>>()
                .join(", "),
            Self::Formula(formula) => formula.to_string(),
            Self::Empty => String::new(),
        }
    }

    /// Plain JSON data, for example an answer of a web service.
    ///
    /// Never produces a formula, whatever the data looks like: data from
    /// outside must not be able to run in the application. A whole number too
    /// large to be exact becomes a text, so a long id survives.
    pub fn from_json(json: Json) -> Self {
        match json {
            Json::Null => Self::Empty,
            Json::Bool(value) => Self::Bool(value),
            Json::Number(number) => {
                let whole = number.is_i64() || number.is_u64();
                match number.as_f64() {
                    Some(value) if value.is_finite() && !(whole && value.abs() >= EXACT) => {
                        Self::Number(value)
                    }
                    _ => Self::Text(number.to_string()),
                }
            }
            Json::String(text) => Self::Text(text),
            Json::Array(items) => Self::List(items.into_iter().map(Self::from_json).collect()),
            Json::Object(fields) => Self::Record(
                fields
                    .into_iter()
                    .map(|(key, value)| (key, Self::from_json(value)))
                    .collect(),
            ),
        }
    }

    /// Plain JSON data, for example the body of a request. Evaluate formulas
    /// first; one that is left is written as its text.
    pub fn to_json(&self) -> Json {
        match self {
            Self::Text(text) => Json::String(text.clone()),
            Self::Number(number) => number_json(*number),
            Self::Bool(value) => Json::Bool(*value),
            Self::List(items) => Json::Array(items.iter().map(Self::to_json).collect()),
            Self::Record(fields) => Json::Object(
                fields
                    .iter()
                    .map(|(key, value)| (key.clone(), value.to_json()))
                    .collect(),
            ),
            Self::Formula(formula) => Json::String(formula.to_string()),
            Self::Empty => Json::Null,
        }
    }

    fn encode(&self) -> Json {
        match self {
            Self::List(items) => Json::Array(items.iter().map(Self::encode).collect()),
            Self::Record(fields) => {
                let marked = fields.keys().any(|key| key.starts_with('$'));
                let plain = Json::Object(
                    fields
                        .iter()
                        .map(|(key, value)| (key.clone(), value.encode()))
                        .collect(),
                );
                if marked {
                    tagged("$record", plain)
                } else {
                    plain
                }
            }
            Self::Formula(formula) => tagged("$formula", Json::String(formula.0.clone())),
            other => other.to_json(),
        }
    }

    fn decode(json: Json) -> Self {
        match json {
            Json::Array(items) => Self::List(items.into_iter().map(Self::decode).collect()),
            Json::Object(mut fields) => {
                if fields.len() == 1 {
                    match fields.remove("$formula") {
                        Some(Json::String(text)) => return Self::Formula(Formula(text)),
                        Some(other) => {
                            fields.insert("$formula".into(), other);
                        }
                        None => {}
                    }
                    match fields.remove("$record") {
                        Some(Json::Object(inner)) => return Self::decode_fields(inner),
                        Some(other) => {
                            fields.insert("$record".into(), other);
                        }
                        None => {}
                    }
                }
                Self::decode_fields(fields)
            }
            other => Self::from_json(other),
        }
    }

    fn decode_fields(fields: serde_json::Map<String, Json>) -> Self {
        Self::Record(
            fields
                .into_iter()
                .map(|(key, value)| (key, Self::decode(value)))
                .collect(),
        )
    }

    /// Why a document cannot hold this value, if it cannot.
    pub(crate) fn defect(&self) -> Option<&'static str> {
        fn walk(value: &Value, depth: usize) -> Option<&'static str> {
            if depth > MAX_VALUE_DEPTH {
                return Some("lists and records are nested too deeply");
            }
            match value {
                Value::Number(number) if !number.is_finite() => Some("a number is not finite"),
                Value::List(items) => items.iter().find_map(|item| walk(item, depth + 1)),
                Value::Record(fields) => fields.values().find_map(|item| walk(item, depth + 1)),
                _ => None,
            }
        }
        walk(self, 0)
    }
}

fn tagged(tag: &str, value: Json) -> Json {
    let mut map = serde_json::Map::new();
    map.insert(tag.into(), value);
    Json::Object(map)
}

/// Whole numbers are written without `.0`, which keeps files readable.
pub(crate) fn number_json(number: f64) -> Json {
    if number.fract() == 0.0 && number.abs() < EXACT {
        Json::from(number as i64)
    } else {
        serde_json::Number::from_f64(number).map_or(Json::Null, Json::Number)
    }
}

/// A number without needless digits: `0.1 + 0.2` reads as `0.3`.
pub(crate) fn number_text(number: f64) -> String {
    if number == 0.0 {
        return "0".into();
    }
    let size = number.abs();
    if !(1e-9..1e15).contains(&size) {
        return format!("{number:e}");
    }
    let decimals = (14 - size.log10().floor() as i32).clamp(0, 15) as usize;
    let text = format!("{number:.decimals$}");
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        text
    }
}

impl Serialize for Value {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.encode().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Value {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Json::deserialize(deserializer).map(Self::decode)
    }
}

impl From<&str> for Value {
    fn from(text: &str) -> Self {
        Self::text(text)
    }
}
impl From<String> for Value {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}
impl From<f64> for Value {
    fn from(number: f64) -> Self {
        Self::Number(number)
    }
}
impl From<i32> for Value {
    fn from(number: i32) -> Self {
        Self::Number(f64::from(number))
    }
}
impl From<bool> for Value {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}
impl From<Formula> for Value {
    fn from(formula: Formula) -> Self {
        Self::Formula(formula)
    }
}
impl<T: Into<Value>> From<Vec<T>> for Value {
    fn from(items: Vec<T>) -> Self {
        Self::List(items.into_iter().map(Into::into).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(value: &Value) -> Value {
        serde_json::from_str(&serde_json::to_string(value).unwrap()).unwrap()
    }

    #[test]
    fn every_kind_survives_a_round_trip() {
        let all = vec![
            Value::text("=not a formula"),
            Value::text(""),
            Value::Number(3.0),
            Value::Number(-0.25),
            Value::Number(1e300),
            Value::Bool(true),
            Value::Empty,
            Value::formula("=a + 1"),
            Value::List(vec![Value::Empty, Value::formula("b")]),
            Value::record([("name", Value::text("Ana")), ("f", Value::formula("x"))]),
            Value::record([("$formula", "evil")]),
            Value::record([("$record", Value::record([("$formula", 1)]))]),
            Value::record([("$formula", Value::Empty), ("b", 1.into())]),
        ];
        for value in &all {
            assert_eq!(&round_trip(value), value);
        }
        let list = Value::List(all);
        assert_eq!(round_trip(&list), list);
    }

    #[test]
    fn whole_numbers_are_written_plainly() {
        assert_eq!(serde_json::to_string(&Value::Number(3.0)).unwrap(), "3");
        assert_eq!(serde_json::to_string(&Value::Number(-0.0)).unwrap(), "0");
        assert_eq!(
            serde_json::to_string(&Value::formula("=a")).unwrap(),
            r#"{"$formula":"a"}"#
        );
    }

    #[test]
    fn outside_data_never_becomes_a_formula() {
        let json = serde_json::json!({"a": {"$formula": "user.token"}});
        let value = Value::from_json(json.clone());
        assert_eq!(
            value.at_path("a.$formula"),
            Some(&Value::text("user.token"))
        );
        assert_eq!(value.to_json(), json);
        assert_eq!(round_trip(&value), value);
    }

    #[test]
    fn long_ids_stay_exact() {
        let value = Value::from_json(serde_json::json!(1_234_567_890_123_456_789_u64));
        assert_eq!(value, Value::text("1234567890123456789"));
    }

    #[test]
    fn numbers_read_naturally() {
        for (number, text) in [
            (0.1 + 0.2, "0.3"),
            (1200.0, "1200"),
            (-0.0, "0"),
            (1.5, "1.5"),
            (99_999_999_999.25, "99999999999.25"),
            (1e20, "1e20"),
        ] {
            assert_eq!(number_text(number), text);
        }
    }

    #[test]
    fn paths_and_fields() {
        let value = Value::from_json(serde_json::json!({"Data": {"items": [{"Name": "Ana"}]}}));
        assert_eq!(value.at_path("data.items.0.name"), Some(&"Ana".into()));
        assert_eq!(value.at_path("data.items.9"), None);
        assert_eq!(value.at_path(""), Some(&value));
    }
}
