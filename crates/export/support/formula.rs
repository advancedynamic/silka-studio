//! The rules of the formulas in the Studio, as plain functions.
//!
//! A formula works like a cell of a spreadsheet: a text that holds a number
//! counts as that number, comparing ignores upper and lower case, and nothing
//! equals an empty text. Where the type of a value is known the code of the
//! pages uses it directly; these functions are for everything else.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fmt;

use chrono::{Datelike, Days, Months, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, Timelike};
use serde_json::Value as Json;

/// Whole numbers up to this size are exact in an `f64`.
const EXACT: f64 = 9_007_199_254_740_992.0;

/// A value whose kind is only known while the application runs.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Value {
    #[default]
    Empty,
    Text(String),
    Number(f64),
    Bool(bool),
    List(Vec<Value>),
    Record(BTreeMap<String, Value>),
}

/// What went wrong, as a sentence for the person who uses the application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

pub type Result<T = (), E = Error> = std::result::Result<T, E>;

/// Fails with a message for the person who uses the application.
pub fn problem<T>(message: impl Into<String>) -> Result<T> {
    Err(Error(message.into()))
}

impl Value {
    /// A record without fields. Add them with [`Value::with`].
    pub fn record() -> Self {
        Self::Record(BTreeMap::new())
    }

    /// The record with one more field.
    pub fn with(mut self, name: &str, value: impl Into<Value>) -> Self {
        if let Self::Record(fields) = &mut self {
            fields.insert(name.to_string(), value.into());
        }
        self
    }

    /// The same, but nothing is not added.
    pub fn with_some(self, name: &str, value: impl Into<Value>) -> Self {
        match value.into() {
            Self::Empty => self,
            value => self.with(name, value),
        }
    }

    pub fn is_empty(&self) -> bool {
        match self {
            Self::Empty => true,
            Self::Text(text) => text.is_empty(),
            Self::List(items) => items.is_empty(),
            Self::Record(fields) => fields.is_empty(),
            Self::Number(_) | Self::Bool(_) => false,
        }
    }

    /// A field as a text; empty when there is none.
    pub fn text(&self, name: &str) -> String {
        self.field(name).to_string()
    }

    /// A field as a number, if it is one.
    pub fn number(&self, name: &str) -> Option<f64> {
        self.get(name)
            .filter(|value| !is_blank(*value))
            .and_then(to_number)
    }

    /// A field as a whole number, if it is one.
    pub fn whole(&self, name: &str) -> Option<i64> {
        let number = self.number(name)?;
        (number.fract() == 0.0 && number.abs() < EXACT).then_some(number as i64)
    }

    /// A field as yes or no, if it has a value.
    pub fn yes_or_no(&self, name: &str) -> Option<bool> {
        self.get(name).filter(|value| !is_blank(*value)).map(truthy)
    }

    /// A field of a record; empty when it has none with this name.
    pub fn field(&self, name: &str) -> Value {
        self.get(name).cloned().unwrap_or_default()
    }

    /// A field of a record. The exact name wins; otherwise upper and lower
    /// case are treated the same.
    pub fn get(&self, name: &str) -> Option<&Value> {
        let Self::Record(fields) = self else {
            return None;
        };
        fields.get(name).or_else(|| {
            let wanted = name.to_lowercase();
            fields
                .iter()
                .find(|(key, _)| key.to_lowercase() == wanted)
                .map(|(_, value)| value)
        })
    }

    /// Follows a path such as `data.items` or `data.0.name`. An empty path is
    /// the value itself.
    pub fn at_path(&self, path: &str) -> Option<&Value> {
        let mut value = self;
        for part in path.split('.').filter(|part| !part.is_empty()) {
            value = match value {
                Self::List(items) => items.get(part.parse::<usize>().ok()?)?,
                other => other.get(part)?,
            };
        }
        Some(value)
    }

    /// Data from outside. A whole number too large to be exact becomes a text,
    /// so a long id survives.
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

    pub fn to_json(&self) -> Json {
        match self {
            Self::Empty => Json::Null,
            Self::Text(text) => Json::String(text.clone()),
            Self::Number(number) if number.fract() == 0.0 && number.abs() < EXACT => {
                Json::from(*number as i64)
            }
            Self::Number(number) => {
                serde_json::Number::from_f64(*number).map_or(Json::Null, Json::Number)
            }
            Self::Bool(value) => Json::Bool(*value),
            Self::List(items) => Json::Array(items.iter().map(Self::to_json).collect()),
            Self::Record(fields) => Json::Object(
                fields
                    .iter()
                    .map(|(key, value)| (key.clone(), value.to_json()))
                    .collect(),
            ),
        }
    }
}

/// The value as people read it.
impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => Ok(()),
            Self::Text(text) => f.write_str(text),
            Self::Number(number) => f.write_str(&number_text(*number)),
            Self::Bool(true) => f.write_str("Yes"),
            Self::Bool(false) => f.write_str("No"),
            Self::List(items) => {
                for (index, item) in items.iter().enumerate() {
                    let separator = if index == 0 { "" } else { ", " };
                    write!(f, "{separator}{item}")?;
                }
                Ok(())
            }
            Self::Record(fields) => {
                for (index, (name, value)) in fields.iter().enumerate() {
                    let separator = if index == 0 { "" } else { ", " };
                    write!(f, "{separator}{name}: {value}")?;
                }
                Ok(())
            }
        }
    }
}

impl From<&Value> for Value {
    fn from(value: &Value) -> Self {
        value.clone()
    }
}
impl From<&str> for Value {
    fn from(text: &str) -> Self {
        Self::Text(text.to_string())
    }
}
impl From<String> for Value {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}
impl From<&String> for Value {
    fn from(text: &String) -> Self {
        Self::Text(text.clone())
    }
}
impl From<f64> for Value {
    fn from(number: f64) -> Self {
        Self::Number(number)
    }
}
impl From<i64> for Value {
    fn from(number: i64) -> Self {
        Self::Number(number as f64)
    }
}
impl From<usize> for Value {
    fn from(number: usize) -> Self {
        Self::Number(number as f64)
    }
}
impl From<bool> for Value {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}
impl<T: Into<Value>> From<Option<T>> for Value {
    fn from(value: Option<T>) -> Self {
        value.map_or(Self::Empty, Into::into)
    }
}
impl<T: Into<Value>, const N: usize> From<[T; N]> for Value {
    fn from(items: [T; N]) -> Self {
        Self::List(items.into_iter().map(Into::into).collect())
    }
}
impl<T: Into<Value>> From<Vec<T>> for Value {
    fn from(items: Vec<T>) -> Self {
        Self::List(items.into_iter().map(Into::into).collect())
    }
}

/// The value as text: `3`, `Yes`, `a, b`.
pub fn text(value: impl Into<Value>) -> String {
    match value.into() {
        Value::Text(text) => text,
        other => other.to_string(),
    }
}

/// A number without needless digits: `0.1 + 0.2` reads as `0.3`.
fn number_text(number: f64) -> String {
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

/// The start of a value in quotes, for a message.
fn shown(value: &Value) -> String {
    let text = value.to_string();
    if text.chars().count() > 40 {
        format!("“{}…”", text.chars().take(40).collect::<String>())
    } else {
        format!("“{text}”")
    }
}

/// Whether a value counts as yes. Nothing, `0`, an empty text or list, and the
/// texts `no` and `false` count as no.
pub fn truthy(value: impl Into<Value>) -> bool {
    match value.into() {
        Value::Bool(value) => value,
        Value::Number(number) => number != 0.0,
        Value::Text(text) => {
            let text = text.trim();
            !(text.is_empty()
                || text.eq_ignore_ascii_case("false")
                || text.eq_ignore_ascii_case("no")
                || text == "0")
        }
        other => !other.is_empty(),
    }
}

/// `EMPTY`: nothing, or a text of only spaces.
pub fn is_blank(value: impl Into<Value>) -> bool {
    match value.into() {
        Value::Text(text) => text.trim().is_empty(),
        other => other.is_empty(),
    }
}

/// `DEFAULT`: the value, or another one when it is empty.
pub fn or(value: impl Into<Value>, other: impl Into<Value>) -> Value {
    let value = value.into();
    if value.is_empty() {
        other.into()
    } else {
        value
    }
}

// Numbers

/// A text that is a number, as inputs and web services often give.
fn number_in(text: &str) -> Option<f64> {
    let text = text.trim();
    // `parse` also knows words such as "inf" and "nan".
    if !text
        .bytes()
        .all(|b| matches!(b, b'0'..=b'9' | b'.' | b'-' | b'+' | b'e' | b'E'))
    {
        return None;
    }
    text.parse().ok().filter(|number: &f64| number.is_finite())
}

fn to_number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => Some(*number),
        Value::Empty => Some(0.0),
        Value::Text(text) if text.trim().is_empty() => Some(0.0),
        Value::Text(text) => number_in(text),
        Value::Bool(value) => Some(f64::from(u8::from(*value))),
        Value::List(_) | Value::Record(_) => None,
    }
}

/// The value as a number, or a message that it is none.
pub fn number(value: impl Into<Value>) -> Result<f64> {
    number_of(&value.into())
}

fn number_of(value: &Value) -> Result<f64> {
    to_number(value).ok_or_else(|| {
        Error(match value {
            Value::List(_) => {
                "This is a list, not a number. SUM or COUNT can turn it into one.".into()
            }
            other => format!("{} is not a number.", shown(other)),
        })
    })
}

fn finite(number: f64) -> Result<f64> {
    if number.is_finite() {
        Ok(number)
    } else {
        problem("This number is too large.")
    }
}

/// A sum of `a` and `b` that should be nothing is often a tiny number, because
/// a computer cannot write 0.1 exactly. Whole numbers do not have that problem.
fn settled(sum: f64, a: f64, b: f64) -> f64 {
    let noise = a.abs().max(b.abs()) * 1e-15;
    if sum.abs() <= noise && (a.fract() != 0.0 || b.fract() != 0.0) {
        0.0
    } else {
        sum
    }
}

/// `a + b`: a sum, a date some days later, or two texts joined.
pub fn add(a: impl Into<Value>, b: impl Into<Value>) -> Result<Value> {
    let (a, b) = (a.into(), b.into());
    match (&a, &b) {
        (date @ Value::Text(_), Value::Number(days))
        | (Value::Number(days), date @ Value::Text(_)) => {
            if let Some(date) = date_in(date) {
                return moved(date, *days, "days");
            }
        }
        _ => {}
    }
    let blank = |value: &Value| matches!(value, Value::Text(text) if text.trim().is_empty());
    match (to_number(&a), to_number(&b)) {
        // Two inputs nobody has typed in are not the number 0.
        (Some(_), Some(_)) if blank(&a) && blank(&b) => Ok(Value::Text(format!("{a}{b}"))),
        (Some(x), Some(y)) => finite(settled(x + y, x, y)).map(Value::Number),
        // People also expect + to join texts.
        _ if matches!(a, Value::Text(_)) || matches!(b, Value::Text(_)) => {
            Ok(Value::Text(format!("{a}{b}")))
        }
        _ => {
            number_of(&a)?;
            number_of(&b).map(Value::Number)
        }
    }
}

/// `a - b`: a difference, a date some days earlier, or the days between dates.
pub fn subtract(a: impl Into<Value>, b: impl Into<Value>) -> Result<Value> {
    let (a, b) = (a.into(), b.into());
    match (&a, &b) {
        (Value::Text(_), Value::Number(days)) => {
            if let Some(date) = date_in(&a) {
                return moved(date, -days, "days");
            }
        }
        (Value::Text(_) | Value::Empty, Value::Text(_) | Value::Empty) => {
            match (date_in(&a), date_in(&b)) {
                (Some((a, _)), Some((b, _))) => {
                    return Ok(Value::Number((a - b).num_seconds() as f64 / 86_400.0));
                }
                // A row without a date has no number of days either.
                (Some(_), None) if b.is_empty() => return Ok(Value::Empty),
                (None, Some(_)) if a.is_empty() => return Ok(Value::Empty),
                _ => {}
            }
        }
        _ => {}
    }
    let (a, b) = (number_of(&a)?, number_of(&b)?);
    finite(settled(a - b, a, b)).map(Value::Number)
}

/// `a * b`.
pub fn multiply(a: impl Into<Value>, b: impl Into<Value>) -> Result<f64> {
    finite(number(a)? * number(b)?)
}

/// `a / b`.
pub fn divide(a: impl Into<Value>, b: impl Into<Value>) -> Result<f64> {
    let (a, b) = (number(a)?, number(b)?);
    if b == 0.0 {
        return problem("This divides by zero. Use IF to check for zero first.");
    }
    finite(a / b)
}

/// `ROUND`: half away from zero, the way people learn it.
pub fn round(value: impl Into<Value>, digits: impl Into<Value>) -> Result<f64> {
    let (value, digits) = (number(value)?, number(digits)?);
    finite(rounded(value, digits.clamp(-15.0, 15.0) as i32))
}

fn rounded(value: f64, digits: i32) -> f64 {
    let factor = 10_f64.powi(digits);
    let scaled = value * factor;
    if !scaled.is_finite() || factor == 0.0 {
        return value;
    }
    // `1.005 * 100` is a hair below 100.5; a nudge the size of that error
    // makes it round up.
    let nudged = scaled + scaled.signum() * scaled.abs() * f64::EPSILON;
    nudged.round() / factor
}

// Comparing

/// `a = b` the way a spreadsheet sees it.
pub fn equals(a: impl Into<Value>, b: impl Into<Value>) -> bool {
    same(&a.into(), &b.into())
}

fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Text(a), Value::Text(b)) => a == b || a.to_lowercase() == b.to_lowercase(),
        (Value::Text(text), Value::Number(number)) | (Value::Number(number), Value::Text(text)) => {
            number_in(text).is_some_and(|text| compare(text, *number) == Some(Ordering::Equal))
        }
        (Value::Number(a), Value::Number(b)) => compare(*a, *b) == Some(Ordering::Equal),
        (Value::Text(text), Value::Bool(value)) | (Value::Bool(value), Value::Text(text)) => {
            text.eq_ignore_ascii_case(if *value { "yes" } else { "no" })
                || text.eq_ignore_ascii_case(if *value { "true" } else { "false" })
        }
        // Databases often keep yes and no as 1 and 0.
        (Value::Number(number), Value::Bool(value))
        | (Value::Bool(value), Value::Number(number)) => *number == f64::from(u8::from(*value)),
        (Value::Empty, other) | (other, Value::Empty) => other.is_empty(),
        (Value::List(a), Value::List(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b))
        }
        (a, b) => a == b,
    }
}

/// Compares numbers the way they are shown: `0.1 + 0.2` is `0.3`. Whole
/// numbers, such as long order numbers, are compared exactly.
fn compare(x: f64, y: f64) -> Option<Ordering> {
    let close = (x - y).abs() <= x.abs().max(y.abs()) * 1e-14;
    if close && (x.fract() != 0.0 || y.fract() != 0.0) {
        Some(Ordering::Equal)
    } else {
        x.partial_cmp(&y)
    }
}

fn order(a: &Value, b: &Value) -> Result<Ordering> {
    let order = match (a, b) {
        (Value::Text(x), Value::Text(y)) => match (number_in(x), number_in(y)) {
            (Some(x), Some(y)) => compare(x, y),
            // Dates are written so that this order is also the order in time.
            _ => Some(x.to_lowercase().cmp(&y.to_lowercase())),
        },
        (Value::Text(x), Value::Empty) => Some(x.as_str().cmp("")),
        (Value::Empty, Value::Text(y)) => Some("".cmp(y.as_str())),
        _ => match (to_number(a), to_number(b)) {
            (Some(a), Some(b)) => compare(a, b),
            _ => None,
        },
    };
    order.ok_or_else(|| Error(format!("{} and {} cannot be compared.", shown(a), shown(b))))
}

/// `a < b`.
pub fn less(a: impl Into<Value>, b: impl Into<Value>) -> Result<bool> {
    order(&a.into(), &b.into()).map(Ordering::is_lt)
}

/// `a <= b`.
pub fn at_most(a: impl Into<Value>, b: impl Into<Value>) -> Result<bool> {
    order(&a.into(), &b.into()).map(Ordering::is_le)
}

/// `a > b`.
pub fn greater(a: impl Into<Value>, b: impl Into<Value>) -> Result<bool> {
    order(&a.into(), &b.into()).map(Ordering::is_gt)
}

/// `a >= b`.
pub fn at_least(a: impl Into<Value>, b: impl Into<Value>) -> Result<bool> {
    order(&a.into(), &b.into()).map(Ordering::is_ge)
}

/// An order for any two values, to sort rows by a field: numbers first (also
/// numbers written as text), then texts without regard to capitals, then lists
/// and records, and what is empty at the end.
pub fn sort_order(a: &Value, b: &Value) -> Ordering {
    fn class(value: &Value) -> (u8, f64) {
        match value {
            Value::Bool(value) => (0, f64::from(u8::from(*value))),
            Value::Number(number) => (0, *number),
            value if value.is_empty() => (3, 0.0),
            Value::Text(text) => number_in(text).map_or((1, 0.0), |number| (0, number)),
            _ => (2, 0.0),
        }
    }
    let ((kind_a, x), (kind_b, y)) = (class(a), class(b));
    kind_a
        .cmp(&kind_b)
        .then_with(|| x.total_cmp(&y))
        .then_with(|| match kind_a {
            1 | 2 => a
                .to_string()
                .to_lowercase()
                .cmp(&b.to_string().to_lowercase()),
            _ => Ordering::Equal,
        })
}

/// Whether a text is somewhere in a value, also inside its lists and fields.
/// `wanted` is in small letters.
pub fn has_text(value: &Value, wanted: &str) -> bool {
    match value {
        Value::List(items) => items.iter().any(|item| has_text(item, wanted)),
        Value::Record(fields) => fields.values().any(|item| has_text(item, wanted)),
        other => other.to_string().to_lowercase().contains(wanted),
    }
}

/// `CONTAINS`: whether a list has an item, or a text has a part.
pub fn contains(place: impl Into<Value>, wanted: impl Into<Value>) -> bool {
    match (place.into(), wanted.into()) {
        (Value::List(items), wanted) => items.iter().any(|item| same(item, &wanted)),
        (text, part) => {
            let part = part.to_string().to_lowercase();
            text.to_string().to_lowercase().contains(&part)
        }
    }
}

// Lists

/// The items of a list. Nothing is an empty list.
pub fn items(value: impl Into<Value>) -> Result<Vec<Value>> {
    match value.into() {
        Value::List(items) => Ok(items),
        Value::Empty => Ok(Vec::new()),
        Value::Record(fields) if fields.contains_key("rows") => {
            problem("This is a data source. Add .rows to use its list.")
        }
        other => problem(format!("{} is not a list.", shown(&other))),
    }
}

/// `value.name`: a field of a record, or of every record in a list.
pub fn field(value: impl Into<Value>, name: &str) -> Result<Value> {
    match value.into() {
        // Nothing is selected, or nothing has been loaded yet.
        Value::Empty => Ok(Value::Empty),
        value @ Value::Record(_) => Ok(value.get(name).cloned().unwrap_or_default()),
        Value::List(items) => Ok(Value::List(
            items
                .iter()
                .map(|item| item.get(name).cloned().unwrap_or_default())
                .collect(),
        )),
        other => problem(format!("{} has no field called “{name}”.", shown(&other))),
    }
}

/// `value[index]`: an item of a list, counted from 1, or a field by its name.
pub fn at(value: impl Into<Value>, index: impl Into<Value>) -> Result<Value> {
    let value = value.into();
    match index.into() {
        Value::Text(name) => field(value, &name),
        Value::Number(number) => match value {
            Value::Empty => Ok(Value::Empty),
            Value::List(items) => {
                if number < 1.0 || number.fract() != 0.0 {
                    return problem("The first item of a list is number 1.");
                }
                let item = items.into_iter().nth(number as usize - 1);
                Ok(item.unwrap_or_default())
            }
            other => problem(format!("{} is not a list.", shown(&other))),
        },
        _ => problem("Between [ and ] goes a number or the name of a field in quotes."),
    }
}

/// `COUNT`.
pub fn count(list: impl Into<Value>) -> Result<usize> {
    items(list).map(|items| items.len())
}

/// `FIRST`.
pub fn first(list: impl Into<Value>) -> Result<Value> {
    items(list).map(|items| items.into_iter().next().unwrap_or_default())
}

/// `LAST`.
pub fn last(list: impl Into<Value>) -> Result<Value> {
    items(list).map(|mut items| items.pop().unwrap_or_default())
}

/// `FILTER_COUNT`: how many rows fit a condition that can fail.
pub fn count_where<T>(
    rows: impl IntoIterator<Item = T>,
    fits: impl Fn(T) -> Result<bool>,
) -> Result<usize> {
    let mut count = 0;
    for row in rows {
        count += usize::from(fits(row)?);
    }
    Ok(count)
}

/// `SUM`. What is empty is left out.
pub fn sum<T: Into<Value>>(values: impl IntoIterator<Item = T>) -> Result<f64> {
    finite(total(values)?.0)
}

/// `AVERAGE`. Empty when there is nothing to work with.
pub fn average<T: Into<Value>>(values: impl IntoIterator<Item = T>) -> Result<Option<f64>> {
    match total(values)? {
        (_, 0) => Ok(None),
        (sum, count) => finite(sum / count as f64).map(Some),
    }
}

fn total<T: Into<Value>>(values: impl IntoIterator<Item = T>) -> Result<(f64, usize)> {
    let mut sum: f64 = 0.0;
    let mut largest: f64 = 0.0;
    let mut count = 0;
    for value in values {
        let value = value.into();
        if value == Value::Empty || value == Value::Text(String::new()) {
            continue;
        }
        let number = to_number(&value)
            .ok_or_else(|| Error(format!("{} is not a number.", shown(&value))))?;
        sum += number;
        largest = largest.max(number.abs());
        count += 1;
    }
    Ok((settled(sum, largest, sum), count))
}

/// `MIN`: the smallest number, or the earliest date or text.
pub fn min<T: Into<Value>>(values: impl IntoIterator<Item = T>) -> Result<Value> {
    best(values, Ordering::Less)
}

/// `MAX`: the largest number, or the latest date or text.
pub fn max<T: Into<Value>>(values: impl IntoIterator<Item = T>) -> Result<Value> {
    best(values, Ordering::Greater)
}

fn best<T: Into<Value>>(values: impl IntoIterator<Item = T>, wanted: Ordering) -> Result<Value> {
    let mut best = Value::Empty;
    for value in values {
        let value = value.into();
        if value.is_empty() {
            continue;
        }
        if best.is_empty() || order(&value, &best)? == wanted {
            best = value;
        }
    }
    Ok(best)
}

/// The numbers of `SUM(a, b)`, `SUM(list)` or `SUM(rows, "field")`, for
/// arguments whose kind is only known while the application runs.
pub fn numbers<const N: usize>(values: [Value; N]) -> Result<Vec<Value>> {
    if let [Value::List(rows), Value::Text(field)] = values.as_slice() {
        if rows.iter().any(|row| matches!(row, Value::Record(_))) || rows.is_empty() {
            return Ok(rows
                .iter()
                .map(|row| row.get(field).cloned().unwrap_or_default())
                .collect());
        }
    }
    let mut flat = Vec::new();
    for value in values {
        match value {
            Value::List(items) => {
                if items.iter().any(|item| matches!(item, Value::Record(_))) {
                    return problem(
                        "These are rows. Say which field to use, for example orders.rows.total.",
                    );
                }
                flat.extend(items);
            }
            other => flat.push(other),
        }
    }
    Ok(flat)
}

// Dates

/// `TODAY`, as `2026-12-31`.
pub fn today() -> String {
    write_date(chrono::Local::now().naive_local(), false)
}

/// `NOW`, as `2026-12-31T18:30:00`.
pub fn now() -> String {
    write_date(chrono::Local::now().naive_local(), true)
}

/// `DATE_ADD`: a date moved by days, weeks, months, years, hours or minutes.
pub fn date_add(
    date: impl Into<Value>,
    amount: impl Into<Value>,
    unit: impl Into<Value>,
) -> Result<Value> {
    let date = date.into();
    if date.is_empty() {
        return Ok(Value::Empty);
    }
    let Some(start) = date_in(&date) else {
        return problem(format!(
            "{} is not a date such as 2026-12-31.",
            shown(&date)
        ));
    };
    moved(start, number(amount)?, &text(unit))
}

fn date_in(value: &Value) -> Option<(NaiveDateTime, bool)> {
    let Value::Text(text) = value else {
        return None;
    };
    let text = text.trim_start();
    // Most texts are no dates, and asking for the time zone takes a while.
    if text.len() < 10 || !text.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    read_date(text)
}

/// Reads a date, and whether it has a time. A time with a zone is moved to the
/// clock of this computer.
fn read_date(text: &str) -> Option<(NaiveDateTime, bool)> {
    let text = text.trim();
    // Everything that is read has only ASCII characters.
    if !text.is_ascii() || text.len() < 10 || text.len() > 40 {
        return None;
    }
    let date = NaiveDate::parse_from_str(&text[..10], "%Y-%m-%d").ok()?;
    if text.len() == 10 {
        return Some((date.and_time(NaiveTime::MIN), false));
    }
    if !matches!(text.as_bytes()[10], b'T' | b't' | b' ') {
        return None;
    }
    let clock = &text[11..];
    if let Ok(time) = NaiveTime::parse_from_str(clock, "%H:%M:%S%.f")
        .or_else(|_| NaiveTime::parse_from_str(clock, "%H:%M"))
    {
        return Some((date.and_time(time), true));
    }
    let zoned = format!("{}T{clock}", &text[..10]);
    let zoned = chrono::DateTime::parse_from_rfc3339(&zoned).ok()?;
    let ahead = chrono::Local::now().offset().local_minus_utc() / 60;
    let local = zoned
        .naive_utc()
        .checked_add_signed(TimeDelta::minutes(i64::from(ahead)))?;
    Some((local, true))
}

fn write_date(time: NaiveDateTime, with_time: bool) -> String {
    let date = format!("{:04}-{:02}-{:02}", time.year(), time.month(), time.day());
    if with_time {
        format!(
            "{date}T{:02}:{:02}:{:02}",
            time.hour(),
            time.minute(),
            time.second()
        )
    } else {
        date
    }
}

fn moved((time, with_time): (NaiveDateTime, bool), amount: f64, unit: &str) -> Result<Value> {
    const FAR: &str = "This date is too far away.";
    if amount.abs() > 1e9 {
        return problem(FAR);
    }
    let amount = amount.trunc() as i64;
    let size = amount.unsigned_abs();
    let days = |size: u64| {
        if amount < 0 {
            time.checked_sub_days(Days::new(size))
        } else {
            time.checked_add_days(Days::new(size))
        }
    };
    let months = |size: u64| {
        let size = Months::new(u32::try_from(size).ok()?);
        if amount < 0 {
            time.checked_sub_months(size)
        } else {
            time.checked_add_months(size)
        }
    };
    let (moved, with_time) = match unit.trim().to_lowercase().as_str() {
        "day" | "days" => (days(size), with_time),
        "week" | "weeks" => (days(size * 7), with_time),
        "month" | "months" => (months(size), with_time),
        "year" | "years" => (months(size * 12), with_time),
        "hour" | "hours" => (time.checked_add_signed(TimeDelta::hours(amount)), true),
        "minute" | "minutes" => (time.checked_add_signed(TimeDelta::minutes(amount)), true),
        _ => {
            return problem(format!(
                "“{unit}” is not a unit of time. Use days, weeks, months, years, hours or minutes."
            ))
        }
    };
    match moved.filter(|time| (0..=9999).contains(&time.year())) {
        Some(time) => Ok(Value::Text(write_date(time, with_time))),
        None => problem(FAR),
    }
}

// Showing values

/// `FORMAT`: a number or a date in a style such as `currency`, `long date`,
/// `0.00` or `d MMM yyyy`.
pub fn format(
    value: impl Into<Value>,
    style: impl Into<Value>,
    currency: impl Into<Value>,
) -> Result<String> {
    let (value, style) = (value.into(), text(style));
    if value.is_empty() {
        return Ok(String::new());
    }
    let currency = text(currency);
    if let Some(text) = to_number(&value).and_then(|n| format_number(n, &style, &currency)) {
        return Ok(text);
    }
    if let Some((time, _)) = date_in(&value) {
        if let Some(text) = format_date(time, &style) {
            return Ok(text);
        }
    }
    // Say which of the two is wrong.
    if format_number(1.0, &style, "").is_some() {
        return problem(format!("{} is not a number.", shown(&value)));
    }
    if format_date(NaiveDateTime::default(), &style).is_some() {
        return problem(format!(
            "{} is not a date such as 2026-12-31.",
            shown(&value)
        ));
    }
    problem(format!(
        "“{style}” is not a way to show a value. Use currency, percent, number, integer, \
         date, long date, time or date and time."
    ))
}

fn format_number(value: f64, style: &str, currency: &str) -> Option<String> {
    let named = style.trim().to_lowercase();
    let size = value.abs();
    let signed = |text: String, before: &str, after: &str| {
        // Rounding may leave nothing of a small negative number.
        let zero = !text.bytes().any(|b| matches!(b, b'1'..=b'9'));
        let sign = if value < 0.0 && !zero { "-" } else { "" };
        format!("{sign}{before}{text}{after}")
    };
    Some(match named.as_str() {
        "currency" => signed(digits(size, 2, true), currency, ""),
        "percent" => signed(drop_zeros(digits(size * 100.0, 1, true), 1), "", "%"),
        "number" => signed(drop_zeros(digits(size, 2, true), 2), "", ""),
        "integer" => signed(digits(size, 0, true), "", ""),
        _ => {
            let pattern = style.trim();
            let mut signs = pattern.chars();
            if !pattern.contains(['0', '#'])
                || !signs.all(|c| matches!(c, '0' | '#' | ',' | '.' | '%'))
            {
                return None;
            }
            let percent = pattern.ends_with('%');
            let pattern = pattern.trim_end_matches('%');
            let (whole, rest) = pattern.split_once('.').unwrap_or((pattern, ""));
            let scaled = if percent { size * 100.0 } else { size };
            let text = digits(scaled, rest.len().min(12), whole.contains(','));
            // `#` after the point drops zeros that say nothing.
            let optional = rest.len() - rest.trim_end_matches('#').len();
            signed(
                drop_zeros(text, optional),
                "",
                if percent { "%" } else { "" },
            )
        }
    })
}

fn drop_zeros(mut text: String, most: usize) -> String {
    for _ in 0..most {
        if text.contains('.') && text.ends_with('0') {
            text.pop();
        }
    }
    if text.ends_with('.') {
        text.pop();
    }
    text
}

fn digits(size: f64, decimals: usize, group: bool) -> String {
    if size >= 1e15 {
        return number_text(size);
    }
    let text = format!("{:.decimals$}", rounded(size, decimals as i32));
    if !group {
        return text;
    }
    let whole = text.find('.').unwrap_or(text.len());
    let mut out = String::new();
    for (index, c) in text[..whole].chars().enumerate() {
        if index > 0 && (whole - index) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out + &text[whole..]
}

fn format_date(time: NaiveDateTime, style: &str) -> Option<String> {
    let pattern = match style.trim().to_lowercase().as_str() {
        "date" => "d MMM yyyy",
        "long date" => "EEEE, d MMMM yyyy",
        "time" => "HH:mm",
        "date and time" | "datetime" => "d MMM yyyy, HH:mm",
        _ => style.trim(),
    };
    let mut out = String::new();
    let mut found = false;
    let mut rest = pattern;
    while let Some(first) = rest.chars().next() {
        let run = rest.len() - rest.trim_start_matches(first).len();
        let (token, after) = rest.split_at(run);
        rest = after;
        let part = match token {
            "yyyy" | "YYYY" => format!("{:04}", time.year()),
            "yy" | "YY" => format!("{:02}", time.year() % 100),
            "MMMM" => time.format("%B").to_string(),
            "MMM" => time.format("%b").to_string(),
            "MM" => format!("{:02}", time.month()),
            "M" => time.month().to_string(),
            "dd" | "DD" => format!("{:02}", time.day()),
            "d" | "D" => time.day().to_string(),
            "EEEE" => time.format("%A").to_string(),
            "EEE" => time.format("%a").to_string(),
            "HH" => format!("{:02}", time.hour()),
            "H" => time.hour().to_string(),
            "mm" => format!("{:02}", time.minute()),
            "ss" => format!("{:02}", time.second()),
            other if !first.is_alphanumeric() => {
                out.push_str(other);
                continue;
            }
            _ => return None,
        };
        found = true;
        out.push_str(&part);
    }
    found.then_some(out)
}
/// The number in a value, if there is one.
pub fn maybe_number(value: impl Into<Value>) -> Option<f64> {
    let value = value.into();
    if is_blank(&value) {
        return None;
    }
    number(value).ok()
}

/// A value for a variable that holds a number.
pub fn as_number(value: impl Into<Value>) -> Result<f64> {
    match value.into() {
        value if value.is_empty() => Ok(0.0),
        Value::Bool(yes) => Ok(f64::from(u8::from(yes))),
        Value::Number(number) => Ok(number),
        Value::Text(text) => match text.trim().parse::<f64>() {
            Ok(number) if number.is_finite() => Ok(number),
            _ => problem(format!("“{text}” is not a number.")),
        },
        _ => problem("This is not a number."),
    }
}

/// A value for a variable that holds a date; the empty text is no date.
pub fn as_date(value: impl Into<Value>) -> Result<String> {
    let value = value.into();
    let text = value.to_string();
    if value.is_empty() || date_add(&value, 0.0, "days").is_ok() {
        return Ok(text);
    }
    problem(format!("“{text}” is not a date."))
}

/// A value for a variable that holds a list.
pub fn as_list(value: impl Into<Value>) -> Result<Value> {
    match value.into() {
        list @ Value::List(_) => Ok(list),
        value if value.is_empty() => Ok(Value::List(Vec::new())),
        _ => problem("This is not a list."),
    }
}

/// A value for a variable that holds a record.
pub fn as_record(value: impl Into<Value>) -> Result<Value> {
    match value.into() {
        record @ Value::Record(_) => Ok(record),
        value if value.is_empty() => Ok(Value::record()),
        _ => problem("This is not a record."),
    }
}
