//! Dates, and numbers and dates as text.

use chrono::{Datelike, Days, Months, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, Timelike};

use super::words::words;
use crate::value::number_text;

/// A date and time on the clock of the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Moment {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

impl Moment {
    /// Now, in the time zone of this computer.
    pub fn now() -> Self {
        Self::from_chrono(chrono::Local::now().naive_local())
    }

    fn from_chrono(time: NaiveDateTime) -> Self {
        Self {
            year: time.year(),
            month: time.month(),
            day: time.day(),
            hour: time.hour(),
            minute: time.minute(),
            second: time.second(),
        }
    }

    /// `2026-12-31`
    pub fn date_text(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    /// `2026-12-31T18:30:00`
    pub fn text(&self) -> String {
        format!(
            "{}T{:02}:{:02}:{:02}",
            self.date_text(),
            self.hour,
            self.minute,
            self.second
        )
    }
}

/// Whether a text is a date, such as `2026-12-31` or `2026-12-31T18:30:00`.
pub fn is_date(text: &str) -> bool {
    read_date(text, 0).is_some()
}

/// Reads a date, and whether it has a time. A time with a zone is moved to
/// the clock of the user, which is `offset` minutes ahead of UTC.
pub(super) fn read_date(text: &str, offset: i32) -> Option<(NaiveDateTime, bool)> {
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
    let local = zoned
        .naive_utc()
        .checked_add_signed(TimeDelta::minutes(i64::from(offset)))?;
    Some((local, true))
}

pub(super) fn write_date(time: NaiveDateTime, with_time: bool) -> String {
    let moment = Moment::from_chrono(time);
    if with_time {
        moment.text()
    } else {
        moment.date_text()
    }
}

pub(super) const UNITS: &str = "days, weeks, months, years, hours or minutes";

/// Moves a date. The error is a sentence for the user.
pub(super) fn add(
    (time, with_time): (NaiveDateTime, bool),
    amount: f64,
    unit: &str,
) -> Result<(NaiveDateTime, bool), String> {
    let far = || "This date is too far away.".to_string();
    if amount.abs() > 1e9 {
        return Err(far());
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
        _ => return Err(format!("“{unit}” is not a unit of time. Use {UNITS}.")),
    };
    let moved = moved
        .filter(|time| (0..=9999).contains(&time.year()))
        .ok_or_else(far)?;
    Ok((moved, with_time))
}

/// A pattern for a number, by name or written out. `None` when `style` is
/// neither.
pub(super) fn number(value: f64, style: &str, currency: &str, language: &str) -> Option<String> {
    let english = number_in_english(value, style, currency)?;
    let words = words(language);
    if (words.group, words.point) == (",", ".") {
        return Some(english);
    }
    // The sign of the currency can have a point of its own, as `Rp.` has.
    let start = if style.trim().eq_ignore_ascii_case("currency") {
        english.find(currency).map_or(0, |at| at + currency.len())
    } else {
        0
    };
    let mut out = english[..start].to_string();
    for c in english[start..].chars() {
        match c {
            ',' => out.push_str(words.group),
            '.' => out.push_str(words.point),
            c => out.push(c),
        }
    }
    Some(out)
}

fn number_in_english(value: f64, style: &str, currency: &str) -> Option<String> {
    let named = style.trim().to_lowercase();
    let sign = if value < 0.0 { "-" } else { "" };
    let size = value.abs();
    let signed = |text: String, unsigned: &dyn Fn(String) -> String| {
        // Rounding may leave nothing of a small negative number.
        let zero = !text.bytes().any(|b| matches!(b, b'1'..=b'9'));
        format!("{}{}", if zero { "" } else { sign }, unsigned(text))
    };
    let plain = |text: String| text;
    Some(match named.as_str() {
        "currency" => signed(digits(size, 2, true), &|text| format!("{currency}{text}")),
        "percent" => signed(trimmed(size * 100.0, 1), &|text| format!("{text}%")),
        "number" => signed(trimmed(size, 2), &plain),
        "integer" => signed(digits(size, 0, true), &plain),
        _ => {
            let pattern = style.trim();
            if !pattern.contains(['0', '#'])
                || !pattern
                    .chars()
                    .all(|c| matches!(c, '0' | '#' | ',' | '.' | '%'))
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
            let text = drop_zeros(text, optional);
            signed(text, &|text| {
                format!("{text}{}", if percent { "%" } else { "" })
            })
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

fn trimmed(size: f64, decimals: usize) -> String {
    drop_zeros(digits(size, decimals, true), decimals)
}

/// Rounds half away from zero, the way people learn it.
pub(super) fn round(value: f64, decimals: i32) -> f64 {
    let factor = 10_f64.powi(decimals);
    let scaled = value * factor;
    if !scaled.is_finite() || factor == 0.0 {
        return value;
    }
    // `1.005 * 100` is a hair below 100.5; a nudge the size of that error
    // makes it round up.
    let nudged = scaled + scaled.signum() * scaled.abs() * f64::EPSILON;
    nudged.round() / factor
}

fn digits(size: f64, decimals: usize, group: bool) -> String {
    if size >= 1e15 {
        return number_text(size);
    }
    let text = format!("{:.decimals$}", round(size, decimals as i32));
    if !group {
        return text;
    }
    let (whole, rest) = match text.split_once('.') {
        Some((whole, rest)) => (whole, Some(rest)),
        None => (text.as_str(), None),
    };
    let mut out = String::new();
    for (index, c) in whole.chars().enumerate() {
        if index > 0 && (whole.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if let Some(rest) = rest {
        out.push('.');
        out.push_str(rest);
    }
    out
}

/// A date in a style, by name or as a pattern. `None` when `style` is neither.
pub(super) fn date(time: NaiveDateTime, style: &str, language: &str) -> Option<String> {
    let words = words(language);
    let named = |pattern: &str| {
        let pattern = pattern.replace("d ", &format!("d{} ", words.after_day));
        date(time, &pattern, language)
    };
    match style.trim().to_lowercase().as_str() {
        "date" => return named("d MMM yyyy"),
        "long date" => return named("EEEE, d MMMM yyyy"),
        "time" => return named("HH:mm"),
        "date and time" | "datetime" => return named("d MMM yyyy, HH:mm"),
        _ => {}
    }
    let mut out = String::new();
    let mut found = false;
    let mut rest = style.trim();
    while let Some(first) = rest.chars().next() {
        let run = rest.len() - rest.trim_start_matches(first).len();
        let (token, after) = rest.split_at(run);
        rest = after;
        let month = time.month0() as usize;
        let day = time.weekday().num_days_from_monday() as usize;
        let text = match token {
            "yyyy" | "YYYY" => format!("{:04}", time.year()),
            "yy" | "YY" => format!("{:02}", time.year() % 100),
            "MMMM" => words.months[month].to_string(),
            "MMM" => words.short_months[month].to_string(),
            "MM" => format!("{:02}", time.month()),
            "M" => time.month().to_string(),
            "dd" | "DD" => format!("{:02}", time.day()),
            "d" | "D" => time.day().to_string(),
            "EEEE" => words.days[day].to_string(),
            "EEE" => words.short_days[day].to_string(),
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
        out.push_str(&text);
    }
    found.then_some(out)
}
