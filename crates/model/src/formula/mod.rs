//! The formula language: `=IF(total > 100, "High", "Low")`.
//!
//! - Names: `total`, `customers.selected.name`, `email.value`. A field of a
//!   list gives the list of that field: `SUM(orders.rows.total)`. A field name
//!   with spaces is written `item["first name"]`; `rows[1]` is the first item.
//! - Operators, weakest first: `=  <>  <  >  <=  >=` (also `==`, `!=`), `&` (join
//!   texts), `+ -`, `* /`, a leading `-`, and `%` after a number (`10%` is 0.1).
//! - Texts are in `"double"` or `'single'` quotes; double the quote to use it
//!   inside. Arguments are separated by `,` or `;`.
//! - A date with a number added is a date that many days later, and one date
//!   minus another is a number of days: `TODAY() + 7`, `TODAY() - item.due`.
//! - Names, functions and comparisons do not care about upper and lower case.
//!
//! A text with formulas in braces, such as `Hello {user.name}`, is a
//! *template*. `{{` and `}}` stand for the braces themselves.
//!
//! All positions are byte offsets into the text that was given, always at the
//! edge of a character. [`FormulaError::column`] turns one into a character
//! number for people.

pub(crate) mod eval;
mod format;
mod functions;
mod parser;
mod suggest;
mod words;

pub use eval::{
    eval, eval_parts, eval_text, eval_with_item, pick_rows, resolve, resolve_template, sort_order,
    truthy, uses_item, RowPick, Scope,
};
pub use format::{is_date, Moment};
pub use functions::Function;
pub use parser::{parse, parse_template, BinaryOp, Expr, ExprKind, TemplatePart, UnaryOp};
/// The way to read a field in a formula: `customers.name`, or
/// `customers["First name"]`.
pub fn field_path(of: &str, field: &str) -> String {
    let simple = field.starts_with(|c: char| c.is_alphabetic() || c == '_')
        && field.chars().all(|c| c.is_alphanumeric() || c == '_');
    if simple {
        format!("{of}.{field}")
    } else {
        format!("{of}[\"{}\"]", field.replace('"', "\"\""))
    }
}

pub use suggest::{suggest, suggest_in_text, Suggestion};

pub(crate) use parser::{rename_roots, rename_roots_in_text};

/// The longest formula or template, in bytes.
pub const MAX_SOURCE: usize = 20_000;
/// The deepest nesting of a formula. It bounds the use of the call stack.
pub const MAX_DEPTH: usize = 64;
/// The most work one evaluation may do.
pub const MAX_STEPS: usize = 1_000_000;
/// The longest text a formula may produce, in bytes.
pub const MAX_TEXT: usize = 1_000_000;

/// What is wrong with a formula, in words for people who do not program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormulaError {
    pub message: String,
    /// Where it starts, as a byte offset.
    pub start: usize,
    /// Where it ends; the same as `start` when something is missing there.
    pub end: usize,
}

impl FormulaError {
    pub fn new(message: impl Into<String>, start: usize, end: usize) -> Self {
        Self {
            message: message.into(),
            start,
            end,
        }
    }

    /// The number of the character where the problem starts, counted from 1.
    pub fn column(&self, source: &str) -> usize {
        source
            .char_indices()
            .take_while(|(at, _)| *at < self.start)
            .count()
            + 1
    }

    fn moved(mut self, by: usize) -> Self {
        self.start += by;
        self.end += by;
        self
    }
}

impl std::fmt::Display for FormulaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for FormulaError {}

#[cfg(test)]
mod tests;
