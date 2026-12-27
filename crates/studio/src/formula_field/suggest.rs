//! What can be put in a formula, in groups, and how it is put there.

use studio_model::document::{Project, VariableKind};
use studio_model::formula::{suggest, suggest_in_text, Function, Suggestion};
use studio_model::names::{NameInfo, NameKind};
use studio_model::{Purpose, SourceKind};

use super::FormulaKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    /// Whole formulas that are often wanted.
    Ready,
    Fields,
    Page,
    Data,
    Variables,
    User,
    Functions,
}

impl Group {
    pub fn title(self) -> &'static str {
        match self {
            Self::Ready => "Often used",
            Self::Fields => "Fields",
            Self::Page => "This page",
            Self::Data => "Data",
            Self::Variables => "Variables",
            Self::User => "The person who uses it",
            Self::Functions => "Functions",
        }
    }

    pub fn of(kind: NameKind) -> Self {
        match kind {
            NameKind::Variable => Self::Variables,
            NameKind::Source => Self::Data,
            NameKind::User => Self::User,
            NameKind::Field => Self::Fields,
            _ => Self::Page,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Offer {
    pub group: Group,
    pub title: String,
    pub detail: String,
    /// There are fields behind it, so a dot follows.
    pub goes_on: bool,
    suggestion: Suggestion,
    /// Outside braces, where the braces have to be written as well.
    braces: bool,
}

/// How many rows the data has, and what its numbers add up to. They take the
/// place of what is in the field, which was a plain number or nothing.
pub fn ready_made(kind: FormulaKind, text: &str, project: &Project) -> Vec<Offer> {
    let mut offers = Vec::new();
    let mut add = |title: String, formula: String| {
        let insert = match kind {
            FormulaKind::Formula => formula.clone(),
            _ => format!("={formula}"),
        };
        offers.push(Offer {
            group: Group::Ready,
            title,
            detail: formula,
            goes_on: false,
            suggestion: Suggestion {
                title: String::new(),
                detail: String::new(),
                cursor: insert.len(),
                insert,
                replace: 0..text.len(),
            },
            braces: false,
        });
    };
    for source in &project.sources {
        // A service that only signs somebody in has no rows to count.
        if let SourceKind::Rest(rest) = &source.kind {
            if rest.operation_for(Purpose::List).is_none() {
                continue;
            }
        }
        let name = &source.name;
        let words = name.replace('_', " ");
        add(format!("Number of {words}"), format!("{name}.count"));
        for field in &source.fields {
            let is_key = field.name == source.key_field || field.name.ends_with("_id");
            if field.kind == VariableKind::Number && !is_key {
                let title = if field.title.is_empty() {
                    &field.name
                } else {
                    &field.title
                };
                add(
                    format!("{title} of all {words}"),
                    format!("SUM({name}.rows, {:?})", field.name),
                );
            }
        }
    }
    offers
}

impl Offer {
    /// Whether what a whole formula gives is an amount of money, as far as the
    /// name of the field says so.
    pub fn is_money(&self) -> bool {
        const WORDS: &[&str] = &[
            "amount", "balance", "cost", "earning", "fee", "income", "price", "profit", "revenue",
            "salary", "tax", "total", "turnover", "value",
        ];
        let field = self.detail.split('"').nth(1).unwrap_or_default();
        let field = field.to_lowercase();
        self.group == Group::Ready && WORDS.iter().any(|word| field.contains(word))
    }
}

/// Whether the text says nothing yet, or only an amount that stands for one.
pub fn is_example(text: &str) -> bool {
    !text
        .chars()
        .any(|c| c.is_alphabetic() || "={}\"".contains(c))
}

/// What fits at `at`, in the order of the groups. With `all` something is
/// offered where nothing was typed yet.
pub fn offers(
    kind: FormulaKind,
    text: &str,
    at: usize,
    names: &[NameInfo],
    all: bool,
) -> Vec<Offer> {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    let formula = match kind {
        FormulaKind::Formula => Some(0),
        _ => text.starts_with('=').then_some(1),
    };
    let mut braces = false;
    let found = match formula {
        Some(from) => suggest(&text[from..], at.max(from) - from, names)
            .into_iter()
            .map(|mut s| {
                s.replace = s.replace.start + from..s.replace.end + from;
                s
            })
            .collect(),
        None => {
            let inside = suggest_in_text(text, at, names);
            if inside.is_empty() && all && !in_braces(text, at) {
                braces = true;
                suggest("", 0, names)
                    .into_iter()
                    .map(|mut s| {
                        s.replace = at..at;
                        s
                    })
                    .collect()
            } else {
                inside
            }
        }
    };
    if !all && found.iter().all(|s| s.replace.is_empty()) && !after_dot(text, at) {
        // Nothing typed at this place: a list would only be in the way.
        return Vec::new();
    }
    let deep = after_dot(text, found.first().map_or(at, |s| s.replace.start));
    let mut offers: Vec<Offer> = found
        .into_iter()
        .map(|suggestion| {
            let function = Function::ALL
                .iter()
                .any(|f| f.signature() == suggestion.title);
            let info = names.iter().find(|n| n.name == suggestion.title);
            let (group, goes_on) = if function {
                (Group::Functions, false)
            } else if deep {
                (Group::Fields, false)
            } else {
                info.map_or((Group::Page, false), |info| {
                    let plain = info.kind == NameKind::Variable && info.fields.is_empty();
                    (
                        Group::of(info.kind),
                        !info.fields.is_empty() || (info.open && !plain),
                    )
                })
            };
            Offer {
                group,
                title: suggestion.title.clone(),
                detail: suggestion.detail.clone(),
                goes_on: goes_on && !matches!(info.map(|i| i.kind), Some(NameKind::Result)),
                suggestion,
                braces,
            }
        })
        .collect();
    offers.sort_by_key(|offer| offer.group);
    offers
}

fn after_dot(text: &str, at: usize) -> bool {
    text[..at].trim_end().ends_with('.')
}

/// Whether the cursor is between braces, closed or not.
fn in_braces(text: &str, at: usize) -> bool {
    let mut open = false;
    let mut chars = text[..at].chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' if chars.next_if_eq(&'{').is_some() => {}
            '{' => open = true,
            '}' => open = false,
            _ => {}
        }
    }
    open
}

impl Offer {
    /// The text with this put in, and where the cursor is then.
    pub fn put_in(&self, kind: FormulaKind, text: &str) -> (String, usize) {
        let range = self.suggestion.replace.clone();
        let mut new = self.suggestion.insert.clone();
        if self.group == Group::Functions {
            // The cursor goes behind what is put in, so the closing
            // parenthesis is left to be typed after the values.
            if self.suggestion.cursor + 1 == new.len() {
                new.pop();
            }
        } else if self.goes_on && !text[range.end..].starts_with('.') {
            new.push('.');
        }
        if self.braces {
            new.insert(0, '{');
        }
        let is_ready = self.group == Group::Ready;
        let template = kind != FormulaKind::Formula && !text.starts_with('=') && !is_ready;
        let closed = text[range.end..]
            .find(['{', '}'])
            .is_some_and(|i| text.as_bytes()[range.end + i] == b'}');
        if template && !self.goes_on && self.group != Group::Functions && !closed {
            new.push('}');
        }
        let whole = format!("{}{new}{}", &text[..range.start], &text[range.end..]);
        (whole, range.start + new.len())
    }
}

/// Where the cursor is after a change, when the field does not say so: behind
/// the part that is different.
pub fn cursor_after(old: &str, new: &str) -> usize {
    let same = old
        .chars()
        .rev()
        .zip(new.chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum::<usize>();
    let start = old
        .chars()
        .zip(new.chars())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum::<usize>();
    if new.len() >= old.len() && start + same >= old.len() {
        // Something was only added. The beginning tells where, because after a
        // letter typed twice the end looks longer than it is.
        start + new.len() - old.len()
    } else if new.len() >= old.len() {
        new.len() - same
    } else {
        new.len() - same.min(new.len() - start.min(new.len()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formula_field::FormulaPlace;
    use studio_model::names::{names_at, NamePlace};

    fn names() -> (Project, Vec<NameInfo>) {
        let project = studio_model::templates::template("admin")
            .unwrap()
            .project("Shop");
        let names = names_at(
            &project,
            NamePlace {
                page: Some(&"customers".to_string()),
                ..NamePlace::default()
            },
        );
        (project, names)
    }

    #[test]
    fn offers_are_put_in_where_the_cursor_is() {
        let (_, names) = names();
        let source = names
            .iter()
            .find(|n| n.kind == NameKind::Source)
            .unwrap()
            .name
            .clone();
        let short = &source[..3];
        let list = offers(FormulaKind::Formula, short, 3, &names, false);
        let offer = list.iter().find(|o| o.title == source).unwrap();
        assert_eq!(offer.group, Group::Data);
        let (text, at) = offer.put_in(FormulaKind::Formula, short);
        assert_eq!(text, format!("{source}."));
        assert_eq!(at, text.len());
        let fields = offers(FormulaKind::Formula, &text, at, &names, false);
        let count = fields.iter().find(|o| o.title == "count").unwrap();
        assert_eq!(count.group, Group::Fields);

        // In a text the braces come along, and close after the last part.
        assert!(offers(FormulaKind::Text, "There are ", 10, &names, false).is_empty());
        let list = offers(FormulaKind::Text, "There are ", 10, &names, true);
        let offer = list.iter().find(|o| o.title == source).unwrap();
        let (text, at) = offer.put_in(FormulaKind::Text, "There are ");
        assert_eq!(text, format!("There are {{{source}."));
        let fields = offers(FormulaKind::Text, &text, at, &names, false);
        let count = fields.iter().find(|o| o.title == "count").unwrap();
        let (text, _) = count.put_in(FormulaKind::Text, &text);
        assert_eq!(text, format!("There are {{{source}.count}}"));

        let list = offers(FormulaKind::Text, "=rou", 4, &names, false);
        assert_eq!(list[0].group, Group::Functions);
        assert_eq!(list[0].put_in(FormulaKind::Text, "=rou").0, "=ROUND(");
        assert!(FormulaPlace::default().page.is_none());
    }

    #[test]
    fn a_number_becomes_one_of_the_data() {
        let (project, _) = names();
        let ready = ready_made(FormulaKind::Text, "128", &project);
        let titles: Vec<_> = ready.iter().map(|o| o.title.as_str()).collect();
        assert!(titles.contains(&"Number of customers"), "{titles:?}");
        assert!(!titles.iter().any(|t| t.contains("account")), "{titles:?}");
        let sum = ready.iter().find(|o| o.detail.starts_with("SUM(")).unwrap();
        let (text, at) = sum.put_in(FormulaKind::Text, "128");
        assert_eq!(text, format!("={}", sum.detail));
        assert_eq!(at, text.len());
        studio_model::formula::parse(&sum.detail).unwrap();
        assert!(is_example("4200") && is_example("$ 12,5") && !is_example("=orders.count"));
    }

    #[test]
    fn the_cursor_is_behind_what_changed() {
        assert_eq!(cursor_after("Hello ", "Hello {"), 7);
        assert_eq!(cursor_after("ab cd", "ab x cd"), 5);
        assert_eq!(cursor_after("a b c", "a xyz c"), 5);
        assert_eq!(cursor_after("", "é"), 2);
        assert_eq!(cursor_after("abc", "ab"), 2);
        assert_eq!(cursor_after("abc", "ac"), 1);
        assert_eq!(cursor_after("aa", "aaa"), 3);
    }
}
