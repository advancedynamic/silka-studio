//! Conditions that are chosen instead of written: `[status] [is] [active]`.
//!
//! What is chosen is always an ordinary formula, and a formula of this shape
//! can be read back, whoever wrote it.

use std::rc::Rc;

use silka::prelude::*;
use silka::widgets::menu::{item, separator, MenuEntry};
use studio_model::formula::{field_path, parse, BinaryOp, Expr, ExprKind, Function, Scope};
use studio_model::names::{NameInfo, NameKind};
use studio_model::Value;

use super::live::Design;
use super::suggest::Group;
use super::{Apply, FormulaInput};
use crate::kit::*;
use crate::studio::Studio;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Test {
    Is,
    IsNot,
    Contains,
    Filled,
    Empty,
    Yes,
    No,
    More,
    AtLeast,
    Less,
    AtMost,
}

impl Test {
    pub const ALL: [Self; 11] = [
        Self::Is,
        Self::IsNot,
        Self::Contains,
        Self::Filled,
        Self::Empty,
        Self::Yes,
        Self::No,
        Self::More,
        Self::AtLeast,
        Self::Less,
        Self::AtMost,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Is => "is",
            Self::IsNot => "is not",
            Self::Contains => "contains",
            Self::Filled => "is filled in",
            Self::Empty => "is empty",
            Self::Yes => "is yes",
            Self::No => "is no",
            Self::More => "is more than",
            Self::AtLeast => "is at least",
            Self::Less => "is less than",
            Self::AtMost => "is at most",
        }
    }

    pub fn needs_value(self) -> bool {
        !matches!(self, Self::Filled | Self::Empty | Self::Yes | Self::No)
    }

    fn operator(self) -> Option<BinaryOp> {
        Some(match self {
            Self::Is => BinaryOp::Equal,
            Self::IsNot => BinaryOp::NotEqual,
            Self::More => BinaryOp::Greater,
            Self::AtLeast => BinaryOp::GreaterOrEqual,
            Self::Less => BinaryOp::Less,
            Self::AtMost => BinaryOp::LessOrEqual,
            _ => return None,
        })
    }
}

/// What something is compared with.
#[derive(Debug, Clone, PartialEq)]
pub enum Other {
    Text(String),
    Number(String),
    /// Another name, or any other part of a formula.
    Formula(String),
}

impl Other {
    pub fn shown(&self) -> &str {
        let (Self::Text(text) | Self::Number(text) | Self::Formula(text)) = self;
        text
    }

    fn source(&self) -> String {
        match self {
            Self::Text(text) => format!("\"{}\"", text.replace('"', "\"\"")),
            Self::Number(text) | Self::Formula(text) => text.clone(),
        }
    }

    /// What somebody means by typing this next to something that is a text, or
    /// not.
    fn typed(text: &str, is_text: bool) -> Self {
        let plain = text.trim();
        if !is_text && !plain.is_empty() && plain.parse::<f64>().is_ok_and(f64::is_finite) {
            Self::Number(plain.into())
        } else {
            Self::Text(text.into())
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Condition {
    pub what: String,
    pub test: Test,
    pub other: Other,
}

impl Default for Condition {
    fn default() -> Self {
        Self {
            what: String::new(),
            test: Test::Is,
            other: Other::Text(String::new()),
        }
    }
}

impl Condition {
    fn source(&self) -> String {
        let what = &self.what;
        match self.test {
            Test::Contains => format!("CONTAINS({what}, {})", self.other.source()),
            Test::Filled => format!("NOT(EMPTY({what}))"),
            Test::Empty => format!("EMPTY({what})"),
            Test::Yes => what.clone(),
            Test::No => format!("NOT({what})"),
            test => format!(
                "{what} {} {}",
                test.operator().map_or("=", BinaryOp::symbol),
                self.other.source()
            ),
        }
    }

    fn read(source: &str, expr: &Expr) -> Option<Self> {
        let words = |e: &Expr| source[e.start..e.end].trim().to_string();
        // Only something with a name can be chosen from the list.
        let named = |e: &Expr| {
            matches!(
                e.kind,
                ExprKind::Name(_) | ExprKind::Field { .. } | ExprKind::Index { .. }
            )
            .then(|| words(e))
        };
        let plain = |what: String, test| Self {
            what,
            test,
            other: Other::Text(String::new()),
        };
        let other = |e: &Expr| match &e.kind {
            ExprKind::Text(text) => Some(Other::Text(text.clone())),
            ExprKind::Number(_) => Some(Other::Number(words(e))),
            _ => named(e).map(Other::Formula),
        };
        match &expr.kind {
            ExprKind::Binary { op, left, right } => {
                let test = Test::ALL.into_iter().find(|t| t.operator() == Some(*op))?;
                let what = named(left)?;
                Some(match right.kind {
                    ExprKind::Bool(yes) if matches!(test, Test::Is | Test::IsNot) => {
                        let yes = yes == (test == Test::Is);
                        plain(what, if yes { Test::Yes } else { Test::No })
                    }
                    _ => Self {
                        what,
                        test,
                        other: other(right)?,
                    },
                })
            }
            ExprKind::Call { function, args } => match (function, args.as_slice()) {
                (Function::Contains, [what, text]) => Some(Self {
                    what: named(what)?,
                    test: Test::Contains,
                    other: other(text)?,
                }),
                (Function::Empty, [what]) => Some(plain(named(what)?, Test::Empty)),
                (Function::Not, [inner]) => match &inner.kind {
                    ExprKind::Call {
                        function: Function::Empty,
                        args,
                    } => Some(plain(named(args.first()?)?, Test::Filled)),
                    _ => Some(plain(named(inner)?, Test::No)),
                },
                _ => None,
            },
            _ => Some(plain(named(expr)?, Test::Yes)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Conditions {
    /// One of them is enough.
    pub any: bool,
    pub list: Vec<Condition>,
}

impl Conditions {
    /// The formula, without the lines nothing was chosen in yet.
    pub fn source(&self) -> String {
        let parts: Vec<String> = self
            .list
            .iter()
            .filter(|one| !one.what.is_empty())
            .map(Condition::source)
            .collect();
        match parts.as_slice() {
            [] => String::new(),
            [one] => one.clone(),
            _ => format!(
                "{}({})",
                if self.any { "OR" } else { "AND" },
                parts.join(", ")
            ),
        }
    }

    /// Reads a formula. `None` when it is more than a list of conditions.
    pub fn read(source: &str) -> Option<Self> {
        if source.trim().is_empty() {
            return Some(Self {
                any: false,
                list: vec![Condition::default()],
            });
        }
        let expr = parse(source).ok()?;
        let (any, parts) = match &expr.kind {
            ExprKind::Call { function, args }
                if matches!(function, Function::And | Function::Or) =>
            {
                (*function == Function::Or, args.iter().collect())
            }
            _ => (false, vec![&expr]),
        };
        let list: Option<Vec<_>> = parts
            .into_iter()
            .map(|part| Condition::read(source, part))
            .collect();
        Some(Self { any, list: list? })
    }
}

/// The names of a place as a menu, a submenu for each group.
pub fn name_menu(names: &[NameInfo]) -> Vec<MenuEntry> {
    let mut entries: Vec<MenuEntry> = Vec::new();
    for group in [
        Group::Fields,
        Group::Page,
        Group::Data,
        Group::Variables,
        Group::User,
    ] {
        let inside: Vec<&NameInfo> = names
            .iter()
            .filter(|info| Group::of(info.kind) == group)
            .collect();
        if inside.is_empty() {
            continue;
        }
        if !entries.is_empty() {
            entries.push(separator());
        }
        for info in inside {
            entries.push(entry(&info.name, info, 0));
        }
    }
    entries
}

fn entry(path: &str, info: &NameInfo, depth: usize) -> MenuEntry {
    let title = match (info.kind, info.title.as_str()) {
        (NameKind::Item, _) => "This row".to_string(),
        (NameKind::User, _) => "The person who signed in".to_string(),
        (NameKind::Result, _) => "The answer of the action before".to_string(),
        (NameKind::Field, title) if !title.is_empty() => title.to_string(),
        (NameKind::Component, title) if !title.is_empty() => format!("{title} ({})", info.name),
        _ => info.name.clone(),
    };
    let own = item(path, title);
    if info.fields.is_empty() || depth >= 3 {
        return own.into();
    }
    let mut inside: Vec<MenuEntry> = Vec::new();
    for field in &info.fields {
        // The whole list is never one value to compare or to show.
        let is_rows = depth == 0 && info.kind == NameKind::Source && field.name == "rows";
        if !is_rows {
            inside.push(entry(&field_path(path, &field.name), field, depth + 1));
        }
    }
    own.submenu(inside).into()
}

/// How a name is shown to somebody who does not write formulas.
fn spoken(names: &[NameInfo], path: &str) -> String {
    let mut parts = path.split('.');
    let Some(root) = parts.next() else {
        return path.into();
    };
    let Some(info) = names.iter().find(|n| n.name == root) else {
        return path.into();
    };
    let mut fields = &info.fields;
    let mut last = String::new();
    for part in parts {
        let Some(field) = fields.iter().find(|f| f.name == part) else {
            return path.into();
        };
        last = if field.title.is_empty() {
            field.name.clone()
        } else {
            field.title.clone()
        };
        fields = &field.fields;
    }
    match (info.kind, last.is_empty()) {
        (NameKind::Item, false) => last,
        (_, false) => format!("{last} · {root}"),
        _ => root.into(),
    }
}

/// The values the example rows have at this name, for a menu.
fn known_values(studio: &Studio, input: &FormulaInput, what: &str) -> Vec<String> {
    let Some((list, field)) = what.rsplit_once('.') else {
        return Vec::new();
    };
    studio
        .peek(|project| {
            let source = match list.strip_suffix(".selected") {
                Some(name) => project.source(name)?.design_rows().to_vec(),
                None if list == "item" => Design::new(project, &input.place)
                    .list_rows(&input.place)
                    .into_iter()
                    .filter_map(|row| row.as_record().cloned())
                    .collect(),
                None => return None,
            };
            let mut values: Vec<String> = Vec::new();
            for row in &source {
                if let Some(Value::Text(text)) = row.get(field) {
                    if !text.is_empty() && !values.contains(text) {
                        values.push(text.clone());
                    }
                }
            }
            // More than a handful are not a choice but contents.
            (values.len() <= 12).then_some(values)
        })
        .flatten()
        .unwrap_or_default()
}

/// The lines under a field in which the condition is put together.
pub fn builder(studio: &Studio, input: &Rc<FormulaInput>, apply: &Apply, now: Conditions) -> View {
    let names = Rc::new(input.place.names(studio));
    let change: Rc<dyn Fn(Conditions, bool)> = {
        let (studio, input, apply) = (studio.clone(), input.clone(), apply.clone());
        Rc::new(move |new: Conditions, typing: bool| {
            let source = new.source();
            studio
                .actions
                .conditions
                .set(Some((input.field.clone(), new)));
            if !typing {
                studio.finish_typing();
            }
            studio.typed(&input.field, &source, || apply(&source));
        })
    };
    let mut lines: Vec<View> = Vec::new();
    let several = now.list.len() > 1;
    if several {
        let (change, now) = (change.clone(), now.clone());
        lines.push(choices(
            "How many have to be true",
            &[(false, "All of these"), (true, "One of these")],
            now.any,
            move |any| {
                change(
                    Conditions {
                        any,
                        list: now.list.clone(),
                    },
                    false,
                )
            },
        ));
    }
    for (i, one) in now.list.iter().enumerate() {
        let number = if several {
            format!(" {}", i + 1)
        } else {
            String::new()
        };
        let set: Rc<dyn Fn(Condition, bool)> = {
            let (change, now) = (change.clone(), now.clone());
            Rc::new(move |one, typing| {
                let mut new = now.clone();
                new.list[i] = one;
                change(new, typing);
            })
        };
        let shown = if one.what.is_empty() {
            faint("Choose what to look at").size(13.0)
        } else {
            body(spoken(&names, &one.what))
        };
        let what = popup_button(
            studio,
            &format!("What to look at{number}"),
            shown,
            &one.what,
            {
                let names = names.clone();
                move || name_menu(&names)
            },
            {
                let (set, one, studio, input) =
                    (set.clone(), one.clone(), studio.clone(), input.clone());
                move |path: &str| {
                    let mut new = one.clone();
                    new.what = path.into();
                    // Yes or no is the only question about a switch.
                    let value = studio
                        .peek(|p| parse(path).ok().map(|e| value_of(p, &input, &e)))
                        .flatten();
                    if matches!(value, Some(Value::Bool(_))) && new.test.needs_value() {
                        new.test = Test::Yes;
                    }
                    set(new, false);
                }
            },
        );
        let mut first = vec![View::from(expanded(what))];
        if several {
            let (change, now) = (change.clone(), now.clone());
            first.push(
                icon_tool(
                    small_icon(IconName::Minus).size_raw(12.0),
                    &format!("Remove the condition{number}"),
                    true,
                )
                .on_press(move |_| {
                    let mut new = now.clone();
                    new.list.remove(i);
                    change(new, false);
                })
                .into(),
            );
        }
        lines.push(row(first).spacing(2.0).cross(CrossAlign::Center).into());

        let test = popup_button(
            studio,
            &format!("How it is compared{number}"),
            body(one.test.title()),
            one.test.title(),
            || {
                Test::ALL
                    .iter()
                    .map(|t| item(t.title(), t.title()).into())
                    .collect()
            },
            {
                let (set, one) = (set.clone(), one.clone());
                move |title: &str| {
                    if let Some(test) = Test::ALL.into_iter().find(|t| t.title() == title) {
                        set(
                            Condition {
                                test,
                                ..one.clone()
                            },
                            false,
                        );
                    }
                }
            },
        );
        let mut second = vec![wide(112.0, test)];
        if one.test.needs_value() {
            let is_text = studio
                .peek(|p| {
                    let value = parse(&one.what).ok().map(|e| value_of(p, input, &e));
                    matches!(value, Some(Value::Text(_)))
                })
                .unwrap_or_default();
            let (typed_set, typed_one) = (set.clone(), one.clone());
            let typed = crate::kit::input(one.other.shown(), &format!("Compared with{number}"))
                .key(format!("condition value {i}"))
                .placeholder("Value")
                .on_change(move |text| {
                    typed_set(
                        Condition {
                            other: Other::typed(text, is_text),
                            ..typed_one.clone()
                        },
                        true,
                    );
                });
            second.push(expanded(typed).into());
            let values = known_values(studio, input, &one.what);
            let names = names.clone();
            let (set, one) = (set.clone(), one.clone());
            let menu_studio = studio.clone();
            second.push(
                icon_tool(
                    small_icon(IconName::ChevronDown).size_raw(12.0),
                    &format!("Choose a value{number}"),
                    true,
                )
                .on_down()
                .on_press(move |press| {
                    let mut entries: Vec<MenuEntry> = values
                        .iter()
                        .map(|v| item(format!("value:{v}"), v).into())
                        .collect();
                    if !entries.is_empty() {
                        entries.push(separator());
                    }
                    entries.extend(name_menu(&names));
                    let (set, one) = (set.clone(), one.clone());
                    menu_studio.popup_under(press.rect, entries, move |id| {
                        let other = match id.strip_prefix("value:") {
                            Some(value) => Other::Text(value.into()),
                            None => Other::Formula(id.into()),
                        };
                        set(
                            Condition {
                                other,
                                ..one.clone()
                            },
                            false,
                        );
                    });
                })
                .into(),
            );
        }
        lines.push(row(second).spacing(4.0).cross(CrossAlign::Center).into());
    }
    let (more, close) = (now.clone(), studio.clone());
    lines.push(
        row([
            View::from(push("Add a condition", true).on_press(move |_| {
                let mut new = more.clone();
                new.list.push(Condition::default());
                change(new, false);
            })),
            push("Ready", true)
                .on_press(move |_| {
                    close.finish_typing();
                    close.actions.conditions.set(None);
                })
                .into(),
        ])
        .spacing(6.0)
        .into(),
    );
    super::boxed(stretched([column(lines)
        .spacing(4.0)
        .cross(CrossAlign::Stretch)
        .padding(edges(6.0, 6.0, 6.0, 6.0))
        .into()]))
}

fn value_of(project: &studio_model::Project, input: &FormulaInput, expr: &Expr) -> Value {
    let design = Design::new(project, &input.place);
    studio_model::formula::eval(expr, &design as &dyn Scope).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conditions_are_formulas_and_can_be_read_back() {
        for source in [
            "item.status = \"active\"",
            "price >= 10.5",
            "CONTAINS(name, \"an\")",
            "NOT(EMPTY(email.value))",
            "EMPTY(email.value)",
            "user.signed_in",
            "NOT(user.signed_in)",
            "OR(a = b, item[\"First name\"] <> \"say \"\"hi\"\"\")",
            "AND(a > 1, b < 2, c <= 3)",
        ] {
            let read = Conditions::read(source).unwrap_or_else(|| panic!("{source}"));
            assert_eq!(read.source(), source);
        }
        let yes = Conditions::read("done = false").unwrap();
        assert_eq!(yes.list[0].test, Test::No);
        for more in ["a + 1 = 2", "AND(a, OR(b, c))", "price *", "\"text\""] {
            assert_eq!(Conditions::read(more), None, "{more}");
        }
        assert_eq!(Conditions::read(" ").unwrap().source(), "");
    }

    #[test]
    fn a_number_is_only_a_number_beside_something_that_is_no_text() {
        assert_eq!(Other::typed("12", false), Other::Number("12".into()));
        assert_eq!(Other::typed("12", true), Other::Text("12".into()));
        assert_eq!(Other::typed("inf", false), Other::Text("inf".into()));
    }
}
