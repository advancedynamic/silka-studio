//! Tree to value.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::HashMap;

use super::format::{self, Moment};
use super::parser::closest;
use super::{
    parse, parse_template, BinaryOp, Expr, ExprKind, FormulaError, Function, TemplatePart, UnaryOp,
    MAX_SOURCE, MAX_STEPS, MAX_TEXT,
};
use crate::value::Value;

/// Where a formula finds the values of its names.
pub trait Scope {
    /// The value of a name such as `total`, `customers` or `user`. The name is
    /// the first part of a path only, in small letters.
    fn get(&self, name: &str) -> Option<Value>;

    /// The value of `name.field`. Answer this directly when building the whole
    /// record is slow: `customers.count` should not copy every row. `None`
    /// means "use [`Scope::get`]".
    fn field(&self, name: &str, field: &str) -> Option<Value> {
        let _ = (name, field);
        None
    }

    /// The names that exist, for "Did you mean …?".
    fn names(&self) -> Vec<String> {
        Vec::new()
    }

    /// The date and time for `TODAY` and `NOW`.
    fn now(&self) -> Moment {
        Moment::now()
    }

    /// How many minutes the clock of the user is ahead of UTC. A date such as
    /// `2026-01-01T23:00:00Z` is moved by it before it is shown.
    fn utc_offset_minutes(&self) -> i32 {
        chrono::Local::now().offset().local_minus_utc() / 60
    }

    /// The sign for `FORMAT(x, "currency")`: `Project::currency`.
    fn currency(&self) -> String {
        "$".into()
    }

    /// The code of the language `FORMAT` writes numbers and dates in.
    fn language(&self) -> String {
        crate::language::USUAL.into()
    }
}

/// A scope with one name replaced, used for `item`.
struct With<'a> {
    name: &'a str,
    value: &'a Value,
    outer: &'a dyn Scope,
}

impl Scope for With<'_> {
    fn get(&self, name: &str) -> Option<Value> {
        if name == self.name {
            Some(self.value.clone())
        } else {
            self.outer.get(name)
        }
    }
    fn field(&self, name: &str, field: &str) -> Option<Value> {
        if name == self.name {
            self.value.field(field).cloned()
        } else {
            self.outer.field(name, field)
        }
    }
    fn names(&self) -> Vec<String> {
        self.outer.names()
    }
    fn now(&self) -> Moment {
        self.outer.now()
    }
    fn utc_offset_minutes(&self) -> i32 {
        self.outer.utc_offset_minutes()
    }
    fn currency(&self) -> String {
        self.outer.currency()
    }
    fn language(&self) -> String {
        self.outer.language()
    }
}

/// Works out a formula.
pub fn eval(expr: &Expr, scope: &dyn Scope) -> Result<Value, FormulaError> {
    Eval::new(scope).expr(expr, &mut 0)
}

/// Which rows of a table or list are shown, and in what order.
#[derive(Debug, Clone, Default)]
pub struct RowPick<'a> {
    /// Only rows that have this text in one of their fields; empty for all.
    pub search: &'a str,
    /// Only rows for which this is yes, with the row as `item`.
    pub filter: Option<&'a Expr>,
    /// The field to sort by, also inside another one: `address.city`. Empty
    /// keeps the order of the data.
    pub sort_by: &'a str,
    pub descending: bool,
}

/// Works out the props `search`, `filter`, `sort_by` and `descending` of a
/// table or list. Gives the places of the rows to show, counted from 0. Much
/// faster than [`eval_with_item`] for every row, because the parts of the
/// filter that do not depend on the row are worked out only once.
pub fn pick_rows(
    rows: &[Value],
    pick: &RowPick<'_>,
    scope: &dyn Scope,
) -> Result<Vec<usize>, FormulaError> {
    let wanted = pick.search.trim().to_lowercase();
    let mut shown: Vec<usize> = (0..rows.len())
        .filter(|index| wanted.is_empty() || has_text(&rows[*index], &wanted))
        .collect();
    if let Some(filter) = pick.filter {
        let eval = Eval::new(scope);
        let fixed = Fixed::of(filter);
        let mut kept = Vec::new();
        // A long table may take more work than a single formula, but not
        // without end.
        let mut total = 0;
        for index in shown {
            let mut steps = 0;
            if truthy(&eval.for_row(filter, &rows[index], &fixed, &mut steps)?) {
                kept.push(index);
            }
            total += steps;
            if total > 5 * MAX_STEPS {
                return Err(too_much(filter));
            }
        }
        shown = kept;
    }
    if !pick.sort_by.is_empty() {
        let keys: Vec<&Value> = rows
            .iter()
            .map(|row| {
                row.field(pick.sort_by)
                    .or_else(|| row.at_path(pick.sort_by))
                    .unwrap_or(&Value::Empty)
            })
            .collect();
        shown.sort_by(|a, b| {
            let (a, b) = (keys[*a], keys[*b]);
            let order = sort_order(a, b);
            // Rows without a value stay at the end either way.
            if pick.descending && a.is_empty() == b.is_empty() {
                order.reverse()
            } else {
                order
            }
        });
    }
    Ok(shown)
}

fn has_text(value: &Value, wanted: &str) -> bool {
    match value {
        Value::List(items) => items.iter().any(|item| has_text(item, wanted)),
        Value::Record(fields) => fields.values().any(|item| has_text(item, wanted)),
        other => other.to_text().to_lowercase().contains(wanted),
    }
}

/// An order for any two values, to sort rows by a field: numbers first (also
/// numbers and dates written as text among themselves), then texts without
/// regard to capitals, then lists and records, and what is empty at the end.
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
        // Unlike `<`, this also has a place for what is not a number.
        .then_with(|| x.total_cmp(&y))
        .then_with(|| match kind_a {
            1 | 2 => a.to_text().to_lowercase().cmp(&b.to_text().to_lowercase()),
            _ => Ordering::Equal,
        })
}

/// Works out a formula for one row, which it knows as `item`.
pub fn eval_with_item(expr: &Expr, item: &Value, scope: &dyn Scope) -> Result<Value, FormulaError> {
    eval(
        expr,
        &With {
            name: "item",
            value: item,
            outer: scope,
        },
    )
}

/// Fills in a text such as `Hello {user.name}`.
pub fn eval_text(template: &str, scope: &dyn Scope) -> Result<String, FormulaError> {
    if !template.contains(['{', '}']) {
        return Ok(template.to_string());
    }
    if template.len() > MAX_SOURCE {
        return Err(FormulaError::new(
            "This text with formulas is too long.",
            0,
            template.len(),
        ));
    }
    eval_parts(&parse_template(template)?, scope)
}

/// Like [`eval_text`] for a text that was read before with [`parse_template`],
/// so it is not read again every time it is drawn.
pub fn eval_parts(parts: &[TemplatePart], scope: &dyn Scope) -> Result<String, FormulaError> {
    let mut out = String::new();
    let mut steps = 0;
    for part in parts {
        match part {
            TemplatePart::Text(text) => out.push_str(text),
            TemplatePart::Formula(expr) => {
                let value = Eval::new(scope).expr(expr, &mut steps)?;
                out.push_str(&value.to_text());
                check_length(&out, expr)?;
            }
        }
    }
    Ok(out)
}

/// The value with its formulas worked out. Texts are taken as they are.
pub fn resolve(value: &Value, scope: &dyn Scope) -> Result<Value, FormulaError> {
    resolve_in(value, scope, false)
}

/// Like [`resolve`], but texts may embed formulas in braces. Use it for texts
/// the user wrote for people to read, and for the values of actions.
pub fn resolve_template(value: &Value, scope: &dyn Scope) -> Result<Value, FormulaError> {
    resolve_in(value, scope, true)
}

fn resolve_in(value: &Value, scope: &dyn Scope, texts: bool) -> Result<Value, FormulaError> {
    Ok(match value {
        Value::Formula(formula) => eval(&parse(&formula.0)?, scope)?,
        Value::Text(text) if texts => Value::Text(eval_text(text, scope)?),
        Value::List(items) => Value::List(
            items
                .iter()
                .map(|item| resolve_in(item, scope, texts))
                .collect::<Result<_, _>>()?,
        ),
        Value::Record(fields) => Value::Record(
            fields
                .iter()
                .map(|(key, value)| Ok((key.clone(), resolve_in(value, scope, texts)?)))
                .collect::<Result<_, _>>()?,
        ),
        other => other.clone(),
    })
}

/// Whether a value counts as yes. Nothing, `0`, an empty text or list, and the
/// texts `no` and `false` count as no.
pub fn truthy(value: &Value) -> bool {
    match value {
        Value::Bool(value) => *value,
        Value::Number(number) => *number != 0.0,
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

fn check_length(text: &str, expr: &Expr) -> Result<(), FormulaError> {
    if text.len() > MAX_TEXT {
        return Err(problem(expr, "The text this makes is too long."));
    }
    Ok(())
}

fn problem(expr: &Expr, message: impl Into<String>) -> FormulaError {
    FormulaError::new(message, expr.start, expr.end)
}

fn too_much(expr: &Expr) -> FormulaError {
    problem(
        expr,
        "This formula takes too long. Use a shorter list or a simpler condition.",
    )
}

/// How much there is in a value, so copying a long list costs steps.
fn weight(value: &Value) -> usize {
    match value {
        Value::List(items) => 1 + items.iter().map(weight).sum::<usize>(),
        Value::Record(fields) => 1 + fields.values().map(weight).sum::<usize>(),
        Value::Text(text) => 1 + text.len() / 64,
        _ => 1,
    }
}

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

fn shown(value: &Value) -> String {
    let text = value.to_text();
    if text.chars().count() > 40 {
        format!("“{}…”", text.chars().take(40).collect::<String>())
    } else {
        format!("“{text}”")
    }
}

/// The parts of a condition that are the same for every row, by the address of
/// their tree, with their values once they are known. Without this
/// `FILTER_COUNT(orders.rows, item.total > AVERAGE(orders.rows.total))` would
/// work out the average again for every row.
struct Fixed(RefCell<HashMap<*const Expr, Option<Value>>>);

impl Fixed {
    fn of(condition: &Expr) -> Self {
        let mut parts = HashMap::new();
        Self::find(condition, &mut parts);
        Self(RefCell::new(parts))
    }

    fn find(expr: &Expr, parts: &mut HashMap<*const Expr, Option<Value>>) {
        if matches!(
            expr.kind,
            ExprKind::Number(_) | ExprKind::Text(_) | ExprKind::Bool(_) | ExprKind::Empty
        ) {
            return;
        }
        if !uses_item(expr) {
            parts.insert(expr, None);
            return;
        }
        // Inside another FILTER_COUNT `item` is the row of that one, but what
        // does not use `item` at all is fixed there as well.
        for part in expr.parts() {
            Self::find(part, parts);
        }
    }
}

/// Whether a formula depends on the row it is worked out for.
pub fn uses_item(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Name(name) => name == "item",
        ExprKind::Call {
            function: Function::FilterCount,
            args,
        } if args.len() == 2 => uses_item(&args[0]),
        _ => expr.parts().into_iter().any(uses_item),
    }
}

struct Eval<'a> {
    scope: &'a dyn Scope,
    /// Inside a condition for rows: what is fixed there, and how to work it out.
    fixed: Option<(&'a Fixed, &'a Eval<'a>)>,
}

impl<'a> Eval<'a> {
    fn new(scope: &'a dyn Scope) -> Self {
        Self { scope, fixed: None }
    }

    /// Works out a condition for one row.
    fn for_row(
        &self,
        condition: &Expr,
        row: &Value,
        fixed: &Fixed,
        steps: &mut usize,
    ) -> Result<Value, FormulaError> {
        let scope = With {
            name: "item",
            value: row,
            outer: self.scope,
        };
        Eval {
            scope: &scope,
            fixed: Some((fixed, self)),
        }
        .expr(condition, steps)
    }

    /// The value of a part that is the same for every row.
    fn fixed(&self, expr: &Expr, steps: &mut usize) -> Option<Result<Value, FormulaError>> {
        let (fixed, outer) = self.fixed?;
        let key: *const Expr = expr;
        let known = fixed.0.borrow().get(&key)?.clone();
        Some(match known {
            Some(value) => self
                .spend(steps, 1 + weight(&value) / 4, expr)
                .map(|()| value),
            None => outer.expr(expr, steps).inspect(|value| {
                fixed.0.borrow_mut().insert(key, Some(value.clone()));
            }),
        })
    }

    fn spend(&self, steps: &mut usize, amount: usize, expr: &Expr) -> Result<(), FormulaError> {
        *steps = steps.saturating_add(amount);
        if *steps > MAX_STEPS {
            return Err(too_much(expr));
        }
        Ok(())
    }

    fn expr(&self, expr: &Expr, steps: &mut usize) -> Result<Value, FormulaError> {
        if let Some(value) = self.fixed(expr, steps) {
            return value;
        }
        self.spend(steps, 1, expr)?;
        match &expr.kind {
            ExprKind::Number(number) => Ok(Value::Number(*number)),
            ExprKind::Text(text) => Ok(Value::Text(text.clone())),
            ExprKind::Bool(value) => Ok(Value::Bool(*value)),
            ExprKind::Empty => Ok(Value::Empty),
            ExprKind::Name(name) => {
                let value = self
                    .scope
                    .get(name)
                    .ok_or_else(|| self.unknown(name, expr))?;
                self.spend(steps, weight(&value) / 16, expr)?;
                Ok(value)
            }
            ExprKind::Field { of, name } => {
                if let ExprKind::Name(root) = &of.kind {
                    if let Some(value) = self.scope.field(root, name) {
                        self.spend(steps, weight(&value) / 16, expr)?;
                        return Ok(value);
                    }
                }
                let of = self.expr(of, steps)?;
                field_of(of, name, expr)
            }
            ExprKind::Index { of, index } => {
                let list = self.expr(of, steps)?;
                match self.expr(index, steps)? {
                    Value::Text(name) => field_of(list, &name, expr),
                    Value::Number(number) => match list {
                        Value::Empty => Ok(Value::Empty),
                        Value::List(mut items) => {
                            if number < 1.0 || number.fract() != 0.0 {
                                return Err(problem(
                                    index,
                                    "The first item of a list is number 1.",
                                ));
                            }
                            let at = number as usize - 1;
                            Ok(if at < items.len() {
                                items.swap_remove(at)
                            } else {
                                Value::Empty
                            })
                        }
                        other => Err(problem(of, format!("{} is not a list.", shown(&other)))),
                    },
                    _ => Err(problem(
                        index,
                        "Between [ and ] goes a number or the name of a field in quotes.",
                    )),
                }
            }
            ExprKind::Unary { op, of } => {
                let number = self.number(of, steps)?;
                Ok(Value::Number(match op {
                    UnaryOp::Minus => -number,
                    UnaryOp::Percent => number / 100.0,
                }))
            }
            ExprKind::Binary { op, left, right } => self.binary(*op, left, right, expr, steps),
            ExprKind::Call { function, args } => self.call(*function, args, expr, steps),
        }
    }

    fn unknown(&self, name: &str, expr: &Expr) -> FormulaError {
        let names = self.scope.names();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        problem(expr, unknown_name(name, &names))
    }

    fn number(&self, expr: &Expr, steps: &mut usize) -> Result<f64, FormulaError> {
        number_of(&self.expr(expr, steps)?, expr)
    }

    fn text(&self, expr: &Expr, steps: &mut usize) -> Result<String, FormulaError> {
        let text = self.expr(expr, steps)?.to_text();
        self.spend(steps, text.len() / 64, expr)?;
        check_length(&text, expr)?;
        Ok(text)
    }

    fn list(&self, expr: &Expr, steps: &mut usize) -> Result<Vec<Value>, FormulaError> {
        match self.expr(expr, steps)? {
            Value::List(items) => Ok(items),
            Value::Empty => Ok(Vec::new()),
            Value::Record(fields) if fields.contains_key("rows") => Err(problem(
                expr,
                "This is a data source. Add .rows to use its list.",
            )),
            other => Err(problem(expr, format!("{} is not a list.", shown(&other)))),
        }
    }

    fn binary(
        &self,
        op: BinaryOp,
        left: &Expr,
        right: &Expr,
        whole: &Expr,
        steps: &mut usize,
    ) -> Result<Value, FormulaError> {
        match op {
            BinaryOp::Join => {
                let mut text = self.text(left, steps)?;
                text.push_str(&self.text(right, steps)?);
                check_length(&text, whole)?;
                Ok(Value::Text(text))
            }
            BinaryOp::Add => {
                let a = self.expr(left, steps)?;
                let b = self.expr(right, steps)?;
                if let Some(result) = self.with_dates(op, &a, &b, whole) {
                    return result;
                }
                let blank = |value: &Value| value.as_text().is_some_and(|t| t.trim().is_empty());
                match (to_number(&a), to_number(&b)) {
                    // Two inputs nobody has typed in are not the number 0.
                    (Some(_), Some(_)) if blank(&a) && blank(&b) => {
                        Ok(Value::Text(a.to_text() + &b.to_text()))
                    }
                    (Some(x), Some(y)) => finite(settled(x + y, x, y), whole),
                    // People also expect + to join texts.
                    _ if matches!(a, Value::Text(_)) || matches!(b, Value::Text(_)) => {
                        let text = a.to_text() + &b.to_text();
                        self.spend(steps, text.len() / 64, whole)?;
                        check_length(&text, whole)?;
                        Ok(Value::Text(text))
                    }
                    _ => {
                        number_of(&a, left)?;
                        number_of(&b, right).map(Value::Number)
                    }
                }
            }
            BinaryOp::Subtract | BinaryOp::Multiply | BinaryOp::Divide => {
                let a = self.expr(left, steps)?;
                let b = self.expr(right, steps)?;
                if let Some(result) = self.with_dates(op, &a, &b, whole) {
                    return result;
                }
                let (a, b) = (number_of(&a, left)?, number_of(&b, right)?);
                match op {
                    BinaryOp::Subtract => finite(settled(a - b, a, b), whole),
                    BinaryOp::Multiply => finite(a * b, whole),
                    _ if b == 0.0 => Err(problem(
                        right,
                        "This divides by zero. Use IF to check for zero first.",
                    )),
                    _ => finite(a / b, whole),
                }
            }
            _ => {
                let a = self.expr(left, steps)?;
                let b = self.expr(right, steps)?;
                self.spend(steps, (weight(&a) + weight(&b)) / 16, whole)?;
                let result = match op {
                    BinaryOp::Equal => same(&a, &b),
                    BinaryOp::NotEqual => !same(&a, &b),
                    _ => {
                        let order = order(&a, &b).ok_or_else(|| {
                            problem(
                                whole,
                                format!("{} and {} cannot be compared.", shown(&a), shown(&b)),
                            )
                        })?;
                        match op {
                            BinaryOp::Less => order.is_lt(),
                            BinaryOp::LessOrEqual => order.is_le(),
                            BinaryOp::Greater => order.is_gt(),
                            _ => order.is_ge(),
                        }
                    }
                };
                Ok(Value::Bool(result))
            }
        }
    }

    /// `TODAY() + 7` is a date, and the difference of two dates is a number of
    /// days, as in a spreadsheet. `None` when this is no such calculation.
    fn with_dates(
        &self,
        op: BinaryOp,
        a: &Value,
        b: &Value,
        whole: &Expr,
    ) -> Option<Result<Value, FormulaError>> {
        let move_date = |date: &Value, days: f64| {
            let date = self.date(date)?;
            Some(
                format::add(date, days, "days")
                    .map(|(moved, with_time)| Value::Text(format::write_date(moved, with_time)))
                    .map_err(|message| problem(whole, message)),
            )
        };
        match (op, a, b) {
            (BinaryOp::Add, date @ Value::Text(_), Value::Number(days))
            | (BinaryOp::Add, Value::Number(days), date @ Value::Text(_)) => move_date(date, *days),
            (BinaryOp::Subtract, date @ Value::Text(_), Value::Number(days)) => {
                move_date(date, -days)
            }
            (BinaryOp::Subtract, Value::Text(_) | Value::Empty, Value::Text(_) | Value::Empty) => {
                match (self.date(a), self.date(b)) {
                    (Some((a, _)), Some((b, _))) => {
                        let days = (a - b).num_seconds() as f64 / 86_400.0;
                        Some(Ok(Value::Number(days)))
                    }
                    // A row without a date has no number of days either.
                    (Some(_), None) if b.is_empty() => Some(Ok(Value::Empty)),
                    (None, Some(_)) if a.is_empty() => Some(Ok(Value::Empty)),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn call(
        &self,
        function: Function,
        args: &[Expr],
        whole: &Expr,
        steps: &mut usize,
    ) -> Result<Value, FormulaError> {
        use Function as F;
        // The parser has checked the number of arguments.
        Ok(match function {
            F::If => {
                let chosen = if truthy(&self.expr(&args[0], steps)?) {
                    1
                } else {
                    2
                };
                match args.get(chosen) {
                    Some(arg) => self.expr(arg, steps)?,
                    None => Value::Empty,
                }
            }
            F::And => {
                for arg in args {
                    if !truthy(&self.expr(arg, steps)?) {
                        return Ok(Value::Bool(false));
                    }
                }
                Value::Bool(true)
            }
            F::Or => {
                for arg in args {
                    if truthy(&self.expr(arg, steps)?) {
                        return Ok(Value::Bool(true));
                    }
                }
                Value::Bool(false)
            }
            F::Not => Value::Bool(!truthy(&self.expr(&args[0], steps)?)),
            F::Count => Value::Number(self.list(&args[0], steps)?.len() as f64),
            F::Sum | F::Average => {
                let values = self.values(args, steps)?;
                let mut sum: f64 = 0.0;
                let mut largest: f64 = 0.0;
                let mut count = 0.0;
                for (value, arg) in &values {
                    if matches!(value, Value::Empty) || value.as_text() == Some("") {
                        continue;
                    }
                    let number = to_number(value).ok_or_else(|| {
                        problem(arg, format!("{} is not a number.", shown(value)))
                    })?;
                    sum += number;
                    largest = largest.max(number.abs());
                    count += 1.0;
                }
                let sum = settled(sum, largest, sum);
                match function {
                    F::Sum => finite(sum, whole)?,
                    _ if count == 0.0 => Value::Empty,
                    _ => finite(sum / count, whole)?,
                }
            }
            F::Min | F::Max => {
                let mut best = Value::Empty;
                for (value, arg) in self.values(args, steps)? {
                    if value.is_empty() {
                        continue;
                    }
                    if best.is_empty() {
                        best = value;
                        continue;
                    }
                    let order = order(&value, &best).ok_or_else(|| {
                        problem(
                            arg,
                            format!("{} and {} cannot be compared.", shown(&value), shown(&best)),
                        )
                    })?;
                    if order
                        == if function == F::Min {
                            Ordering::Less
                        } else {
                            Ordering::Greater
                        }
                    {
                        best = value;
                    }
                }
                best
            }
            F::Round => {
                let number = self.number(&args[0], steps)?;
                let digits = match args.get(1) {
                    Some(arg) => self.number(arg, steps)?,
                    None => 0.0,
                };
                finite(
                    format::round(number, digits.clamp(-15.0, 15.0) as i32),
                    whole,
                )?
            }
            F::Abs => Value::Number(self.number(&args[0], steps)?.abs()),
            F::Concat => {
                let mut text = String::new();
                for arg in args {
                    text.push_str(&self.text(arg, steps)?);
                    check_length(&text, whole)?;
                }
                Value::Text(text)
            }
            F::Upper => Value::Text(self.text(&args[0], steps)?.to_uppercase()),
            F::Lower => Value::Text(self.text(&args[0], steps)?.to_lowercase()),
            F::Trim => Value::Text(self.text(&args[0], steps)?.trim().to_string()),
            F::Len => Value::Number(self.text(&args[0], steps)?.chars().count() as f64),
            F::Contains => {
                let place = self.expr(&args[0], steps)?;
                self.spend(steps, weight(&place) / 4, whole)?;
                Value::Bool(match place {
                    Value::List(items) => {
                        let wanted = self.expr(&args[1], steps)?;
                        items.iter().any(|item| same(item, &wanted))
                    }
                    other => {
                        let part = self.text(&args[1], steps)?.to_lowercase();
                        other.to_text().to_lowercase().contains(&part)
                    }
                })
            }
            F::Today => Value::Text(self.scope.now().date_text()),
            F::Now => Value::Text(self.scope.now().text()),
            F::DateAdd => {
                let start = self.expr(&args[0], steps)?;
                if start.is_empty() {
                    return Ok(Value::Empty);
                }
                let date = self.date(&start).ok_or_else(|| {
                    problem(
                        &args[0],
                        format!("{} is not a date such as 2026-12-31.", shown(&start)),
                    )
                })?;
                let amount = self.number(&args[1], steps)?;
                let unit = match args.get(2) {
                    Some(arg) => self.text(arg, steps)?,
                    None => "days".into(),
                };
                let (moved, with_time) = format::add(date, amount, &unit)
                    .map_err(|message| problem(args.get(2).unwrap_or(&args[1]), message))?;
                Value::Text(format::write_date(moved, with_time))
            }
            F::Format => self.format(args, steps)?,
            F::FilterCount => {
                let rows = self.list(&args[0], steps)?;
                let mut count = 0.0;
                if let Some(wanted) = args.get(2) {
                    let field = self.text(&args[1], steps)?;
                    let wanted = self.expr(wanted, steps)?;
                    self.spend(steps, rows.len(), whole)?;
                    for row in &rows {
                        if same(row.field(&field).unwrap_or(&Value::Empty), &wanted) {
                            count += 1.0;
                        }
                    }
                } else {
                    let fixed = Fixed::of(&args[1]);
                    for row in &rows {
                        if truthy(&self.for_row(&args[1], row, &fixed, steps)?) {
                            count += 1.0;
                        }
                    }
                }
                Value::Number(count)
            }
            F::First => self
                .list(&args[0], steps)?
                .into_iter()
                .next()
                .unwrap_or_default(),
            F::Last => self.list(&args[0], steps)?.pop().unwrap_or_default(),
            F::Empty => Value::Bool(match self.expr(&args[0], steps)? {
                Value::Text(text) => text.trim().is_empty(),
                other => other.is_empty(),
            }),
            F::Default => {
                let value = self.expr(&args[0], steps)?;
                if value.is_empty() {
                    self.expr(&args[1], steps)?
                } else {
                    value
                }
            }
        })
    }

    /// The numbers of `SUM(a, b)`, `SUM(list)` or `SUM(rows, "field")`, each
    /// with the argument it came from.
    fn values<'e>(
        &self,
        args: &'e [Expr],
        steps: &mut usize,
    ) -> Result<Vec<(Value, &'e Expr)>, FormulaError> {
        let mut values = Vec::new();
        for arg in args {
            match self.expr(arg, steps)? {
                Value::List(items) => values.push((Value::List(items), arg)),
                other => values.push((other, arg)),
            }
        }
        // Rows followed by the name of a field.
        if let [(Value::List(rows), list), (Value::Text(field), _)] = values.as_slice() {
            if rows.iter().any(|row| matches!(row, Value::Record(_))) || rows.is_empty() {
                let list = *list;
                return Ok(rows
                    .iter()
                    .map(|row| (row.field(field).cloned().unwrap_or_default(), list))
                    .collect());
            }
        }
        let mut flat = Vec::new();
        for (value, arg) in values {
            match value {
                Value::List(items) => {
                    if items.iter().any(|item| matches!(item, Value::Record(_))) {
                        return Err(problem(
                            arg,
                            "These are rows. Say which field to use, for example orders.rows.total.",
                        ));
                    }
                    flat.extend(items.into_iter().map(|item| (item, arg)));
                }
                other => flat.push((other, arg)),
            }
        }
        Ok(flat)
    }

    fn date(&self, value: &Value) -> Option<(chrono::NaiveDateTime, bool)> {
        let text = value.as_text()?.trim_start();
        // Most texts are no dates, and asking for the time zone takes a while.
        if text.len() < 10 || !text.starts_with(|c: char| c.is_ascii_digit()) {
            return None;
        }
        format::read_date(text, self.scope.utc_offset_minutes())
    }

    fn format(&self, args: &[Expr], steps: &mut usize) -> Result<Value, FormulaError> {
        let value = self.expr(&args[0], steps)?;
        let style = self.text(&args[1], steps)?;
        if value.is_empty() {
            return Ok(Value::text(""));
        }
        let currency = match args.get(2) {
            Some(arg) => self.text(arg, steps)?,
            None => self.scope.currency(),
        };
        let language = self.scope.language();
        if let Some(text) = to_number(&value)
            .and_then(|number| format::number(number, &style, &currency, &language))
        {
            return Ok(Value::Text(text));
        }
        if let Some((time, _)) = self.date(&value) {
            if let Some(text) = format::date(time, &style, &language) {
                return Ok(Value::Text(text));
            }
        }
        // Say which of the two is wrong.
        if format::number(1.0, &style, "", &language).is_some() {
            return Err(problem(
                &args[0],
                format!("{} is not a number.", shown(&value)),
            ));
        }
        let some_day = chrono::NaiveDateTime::default();
        if format::date(some_day, &style, &language).is_some() {
            return Err(problem(
                &args[0],
                format!("{} is not a date such as 2026-12-31.", shown(&value)),
            ));
        }
        Err(problem(
            &args[1],
            format!(
                "“{style}” is not a way to show a value. Use currency, percent, number, integer, \
                 date, long date, time or date and time."
            ),
        ))
    }
}

pub(crate) fn unknown_name(name: &str, known: &[&str]) -> String {
    match closest(name, known) {
        Some(near) => format!("There is nothing called “{name}”. Did you mean “{near}”?"),
        None => format!("There is nothing called “{name}”."),
    }
}

fn field_of(value: Value, name: &str, expr: &Expr) -> Result<Value, FormulaError> {
    match value {
        // Nothing is selected, or nothing has been loaded yet.
        Value::Empty => Ok(Value::Empty),
        Value::Record(_) => Ok(value.field(name).cloned().unwrap_or_default()),
        Value::List(items) => Ok(Value::List(
            items
                .iter()
                .map(|item| item.field(name).cloned().unwrap_or_default())
                .collect(),
        )),
        other => Err(problem(
            expr,
            format!("{} has no field called “{name}”.", shown(&other)),
        )),
    }
}

fn to_number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => Some(*number),
        Value::Empty => Some(0.0),
        Value::Text(text) if text.trim().is_empty() => Some(0.0),
        Value::Text(text) => number_in(text),
        Value::Bool(value) => Some(f64::from(u8::from(*value))),
        _ => None,
    }
}

fn number_of(value: &Value, expr: &Expr) -> Result<f64, FormulaError> {
    to_number(value).ok_or_else(|| {
        problem(
            expr,
            match value {
                Value::List(_) => {
                    "This is a list, not a number. SUM or COUNT can turn it into one.".into()
                }
                other => format!("{} is not a number.", shown(other)),
            },
        )
    })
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

fn finite(number: f64, expr: &Expr) -> Result<Value, FormulaError> {
    if number.is_finite() {
        Ok(Value::Number(number))
    } else {
        Err(problem(expr, "This number is too large."))
    }
}

/// Equality the way a spreadsheet sees it: case does not matter, a text that
/// is a number equals that number, and nothing equals an empty text.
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
        // Local tables keep yes and no as 1 and 0.
        (Value::Number(number), Value::Bool(value))
        | (Value::Bool(value), Value::Number(number)) => *number == f64::from(u8::from(*value)),
        (Value::Empty, other) | (other, Value::Empty) => other.is_empty(),
        (Value::List(a), Value::List(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b))
        }
        (a, b) => a == b,
    }
}

fn order(a: &Value, b: &Value) -> Option<Ordering> {
    match (a, b) {
        (Value::Text(x), Value::Text(y)) => match (number_in(x), number_in(y)) {
            (Some(x), Some(y)) => compare(x, y),
            // Dates are written so that this order is also the order in time.
            _ => Some(x.to_lowercase().cmp(&y.to_lowercase())),
        },
        (Value::Text(x), Value::Empty) => Some(x.as_str().cmp("")),
        (Value::Empty, Value::Text(y)) => Some("".cmp(y.as_str())),
        _ => compare(to_number(a)?, to_number(b)?),
    }
}
