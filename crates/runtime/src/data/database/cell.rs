//! Values on their way to and from a database server.

use chrono::{TimeZone, Timelike};

use super::model::{is_date, text_of, truthy, DatabaseEngine, Value, VariableKind};
use super::problem::{Problem, ProblemKind};

/// The longest whole number a number of a formula holds exactly.
const EXACT: i64 = 1 << 53;

/// Binary data up to this size is shown, and can be written back, as `0x…`.
pub(super) const SHOWN_BYTES: usize = 4096;

/// A value that travels beside the SQL.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Param {
    Null,
    Bool(bool),
    Int(i64),
    Number(f64),
    Text(String),
    Bytes(Vec<u8>),
}

/// What a column holds, as far as reading and writing it differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Family {
    Text,
    Number,
    Bool,
    Date,
    /// A day with a time, on the clock of whoever wrote it.
    Moment,
    /// A point in time, the same everywhere. Shown on the clock of this
    /// computer.
    Instant,
    Time,
    Uuid,
    Json,
    /// A list in one column, as only PostgreSQL has it.
    Array,
    Binary,
    /// Anything else. Read as text, and written as text.
    Other,
}

impl Family {
    pub fn kind(self) -> VariableKind {
        match self {
            Self::Text | Self::Time | Self::Uuid | Self::Binary | Self::Other => VariableKind::Text,
            Self::Number => VariableKind::Number,
            Self::Bool => VariableKind::YesNo,
            Self::Date | Self::Moment | Self::Instant => VariableKind::Date,
            Self::Json => VariableKind::Record,
            Self::Array => VariableKind::List,
        }
    }
}

impl Param {
    /// A value for a query somebody wrote, where the server decides the type.
    pub fn free(value: &Value) -> Self {
        match value {
            Value::Empty => Self::Null,
            Value::Bool(yes) => Self::Bool(*yes),
            Value::Number(number) => Self::number(*number),
            Value::Text(text) => Self::Text(text.clone()),
            other => Self::Text(other.to_json().to_string()),
        }
    }

    pub fn number(number: f64) -> Self {
        if number.fract() == 0.0 && number.abs() < EXACT as f64 {
            Self::Int(number as i64)
        } else {
            Self::Number(number)
        }
    }

    /// A value for a column. `title` is how people know the column.
    pub fn of(
        value: &Value,
        family: Family,
        engine: DatabaseEngine,
        title: &str,
    ) -> Result<Self, Problem> {
        if matches!(value, Value::Empty) {
            return Ok(Self::Null);
        }
        let wrong = |wanted: &str| {
            Problem::new(
                ProblemKind::BadValue,
                format!("“{title}” must be {wanted}."),
            )
        };
        if matches!(value, Value::Text(text) if text.trim().is_empty()) && family != Family::Text {
            return Ok(Self::Null);
        }
        Ok(match family {
            Family::Text | Family::Time | Family::Uuid | Family::Other => {
                Self::Text(text_of(value))
            }
            Family::Number => match value {
                // As text, because a decimal must not go through a binary
                // fraction on its way.
                Value::Number(number) => match Self::number(*number) {
                    Self::Int(whole) => Self::Int(whole),
                    _ => Self::Text(number.to_string()),
                },
                Value::Bool(yes) => Self::Int(i64::from(*yes)),
                Value::Text(text) if is_number(text.trim()) => Self::Text(text.trim().into()),
                _ => return Err(wrong("a number")),
            },
            Family::Bool => Self::Bool(truthy(value)),
            Family::Date | Family::Moment | Family::Instant => {
                let text = text_of(value);
                let text = text.trim();
                if !is_date(text) {
                    return Err(wrong("a date"));
                }
                Self::Text(match family {
                    Family::Date => text.chars().take(10).collect(),
                    Family::Moment => moment(text),
                    _ => instant(text).ok_or_else(|| wrong("a date"))?,
                })
            }
            Family::Json => {
                let already = match value {
                    Value::Text(text) => serde_json::from_str::<serde_json::Value>(text).is_ok(),
                    _ => false,
                };
                if already {
                    Self::Text(text_of(value))
                } else {
                    Self::Text(value.to_json().to_string())
                }
            }
            Family::Array => match value {
                Value::List(items) => Self::Text(array_text(items)),
                Value::Text(text) if engine == DatabaseEngine::Postgres => Self::Text(text.clone()),
                _ => return Err(wrong("a list")),
            },
            Family::Binary => Self::Bytes(
                from_hex(text_of(value).trim())
                    .ok_or_else(|| wrong("data written as 0x and pairs of 0-9 and a-f"))?,
            ),
        })
    }
}

/// `2026-12-27T10:11` with its seconds, which SQL Server insists on.
fn moment(text: &str) -> String {
    let mut text = text.replacen(' ', "T", 1);
    if text.len() == 10 {
        text.push_str("T00:00");
    }
    if text.len() == 16 {
        text.push_str(":00");
    }
    text
}

/// A moment on the clock of this computer, with its distance to UTC.
fn instant(text: &str) -> Option<String> {
    let text = moment(text);
    let ends = text.get(19..).unwrap_or_default();
    if ends.contains(['Z', 'z', '+', '-']) {
        return Some(text);
    }
    let here = chrono::NaiveDateTime::parse_from_str(&text, "%Y-%m-%dT%H:%M:%S%.f").ok()?;
    let here = chrono::Local.from_local_datetime(&here).earliest()?;
    Some(here.to_rfc3339_opts(chrono::SecondsFormat::AutoSi, false))
}

pub(super) fn local(moment: chrono::DateTime<chrono::Utc>) -> Value {
    date_time(moment.with_timezone(&chrono::Local).naive_local())
}

pub(super) fn date_time(moment: chrono::NaiveDateTime) -> Value {
    Value::from(format!(
        "{}T{}",
        moment.date(),
        clock(
            i64::from(moment.time().num_seconds_from_midnight()),
            i64::from(moment.time().nanosecond() / 1000)
        )
    ))
}

pub(super) fn is_number(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'.' | b'-' | b'+' | b'e' | b'E'))
        && text.parse::<f64>().is_ok()
}

/// `{"a","b"}`, the way PostgreSQL writes a list.
fn array_text(items: &[Value]) -> String {
    let items: Vec<String> = items
        .iter()
        .map(|item| match item {
            Value::Empty => "NULL".to_string(),
            Value::List(items) => array_text(items),
            Value::Bool(yes) => yes.to_string(),
            Value::Number(number) => number.to_string(),
            Value::Record(_) => quoted_item(&item.to_json().to_string()),
            other => quoted_item(&text_of(other)),
        })
        .collect();
    format!("{{{}}}", items.join(","))
}

fn quoted_item(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// A decimal as a number when a number shows the very same digits, else as
/// text, so that no digit gets lost.
pub(super) fn decimal(text: &str) -> Value {
    let short = if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.')
    } else {
        text
    };
    let short = match short {
        "" | "-" | "-0" => "0",
        short => short,
    };
    match short.parse::<f64>() {
        Ok(number) if number.is_finite() && number.to_string() == short => Value::Number(number),
        _ => Value::Text(text.into()),
    }
}

pub(super) fn whole(number: i64) -> Value {
    if number.abs() < EXACT {
        Value::Number(number as f64)
    } else {
        Value::Text(number.to_string())
    }
}

pub(super) fn float(number: f64) -> Value {
    if number.is_finite() {
        Value::Number(number)
    } else {
        Value::Text(number.to_string())
    }
}

/// The digits a short float is written with, not those it is stored with:
/// 0.1 and not 0.10000000149.
pub(super) fn short_float(number: f32) -> Value {
    float(number.to_string().parse().unwrap_or(f64::from(number)))
}

pub(super) fn json(text: &[u8]) -> Value {
    serde_json::from_slice(text).map_or_else(
        |_| Value::Text(String::from_utf8_lossy(text).into_owned()),
        Value::from_json,
    )
}

pub(super) fn binary(bytes: &[u8]) -> Value {
    if bytes.len() > SHOWN_BYTES {
        return Value::from(format!("({} KB{DATA_END}", bytes.len().div_ceil(1024)));
    }
    let mut text = String::with_capacity(2 + 2 * bytes.len());
    text.push_str("0x");
    for byte in bytes {
        text.push_str(&format!("{byte:02x}"));
    }
    Value::Text(text)
}

const DATA_END: &str = " of data)";

/// Whether this only stands for data that is too large to show. Writing it
/// back would destroy the data.
pub(super) fn is_stand_in(value: &Value) -> bool {
    matches!(value, Value::Text(text) if text.starts_with('(') && text.ends_with(DATA_END))
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    let digits = text.strip_prefix("0x")?;
    if digits.len() % 2 != 0 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..digits.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&digits[at..at + 2], 16).ok())
        .collect()
}

/// A time of day without the parts that say nothing.
pub(super) fn clock(seconds: i64, micros: i64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    let mut text = format!("{h:02}:{m:02}:{s:02}");
    if micros != 0 {
        text.push_str(format!(".{micros:06}").trim_end_matches('0'));
    }
    text
}

/// How much room a value takes, to stop before the memory is full.
pub(super) fn weight(value: &Value) -> usize {
    match value {
        Value::Text(text) => 24 + text.len(),
        Value::List(items) => 24 + items.iter().map(weight).sum::<usize>(),
        Value::Record(fields) => fields
            .iter()
            .map(|(name, value)| 48 + name.len() + weight(value))
            .sum(),
        _ => 16,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_digit_of_a_decimal_gets_lost() {
        assert_eq!(decimal("19.90"), Value::Number(19.9));
        assert_eq!(decimal("0.00"), Value::Number(0.0));
        assert_eq!(decimal("100"), Value::Number(100.0));
        assert_eq!(decimal("-0.5"), Value::Number(-0.5));
        for long in ["12345678901234567890.12", "0.12345678901234567890"] {
            assert_eq!(decimal(long), Value::from(long));
        }
        assert_eq!(
            whole(9_007_199_254_740_993),
            Value::from("9007199254740993")
        );
    }

    #[test]
    fn values_for_columns() {
        let of = |value: Value, family| {
            Param::of(&value, family, DatabaseEngine::Postgres, "Total").map_err(|e| e.message)
        };
        assert_eq!(
            of("19.90".into(), Family::Number),
            Ok(Param::Text("19.90".into()))
        );
        assert_eq!(
            of(0.1.into(), Family::Number),
            Ok(Param::Text("0.1".into()))
        );
        assert_eq!(of("".into(), Family::Number), Ok(Param::Null));
        assert_eq!(of("".into(), Family::Text), Ok(Param::Text(String::new())));
        assert!(of("1; DROP".into(), Family::Number)
            .unwrap_err()
            .contains("“Total”"));
        assert!(of("soon".into(), Family::Date).is_err());
        assert_eq!(
            of("2026-01-02 10:20".into(), Family::Moment),
            Ok(Param::Text("2026-01-02T10:20:00".into()))
        );
        assert_eq!(
            of(Value::List(vec!["a\"b".into(), 1.into()]), Family::Array),
            Ok(Param::Text("{\"a\\\"b\",1}".into()))
        );
        let bytes = Value::from("0x00ff");
        assert_eq!(
            of(bytes.clone(), Family::Binary),
            Ok(Param::Bytes(vec![0, 255]))
        );
        assert_eq!(binary(&[0, 255]), bytes);
    }
}
