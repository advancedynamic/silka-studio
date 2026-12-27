//! Where formulas are written.
//!
//! Every field that takes a formula, or a text with formulas in it, is made by
//! [`formula_field`]. For now it is a plain field that says what is wrong. The
//! assistant that suggests names and shows the result takes the place of that
//! one function; it has everything it needs in [`FormulaInput`].

use std::rc::Rc;

use silka::paint::Insets;
use silka::prelude::*;
use studio_model::document::{NodeId, PageId};
use studio_model::formula::{parse, parse_template};
use studio_model::names::{names_at, NameInfo, NamePlace};

use crate::icons::{tool_icon, Tool};
use crate::kit::*;
use crate::studio::Studio;

pub type Apply = Rc<dyn Fn(&str) -> Result<(), String>>;

/// What is typed in the field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormulaKind {
    /// A formula without the leading `=`.
    Formula,
    /// Words in which `{name}` is worked out; with a leading `=` the whole of
    /// it is a formula.
    Text,
    /// The same over several lines.
    LongText,
}

/// The place in the project the formula is for. It decides which names can be
/// used.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FormulaPlace {
    pub page: Option<PageId>,
    pub node: Option<NodeId>,
    /// Worked out for every row, as in [`NamePlace::per_row`].
    pub per_row: bool,
    pub in_action: bool,
    pub in_request: bool,
}

impl FormulaPlace {
    /// The names that can be used here.
    pub fn names(&self, studio: &Studio) -> Vec<NameInfo> {
        studio
            .peek(|project| {
                names_at(
                    project,
                    NamePlace {
                        page: self.page.as_ref(),
                        node: self.node.as_ref(),
                        per_row: self.per_row,
                        in_action: self.in_action,
                        in_request: self.in_request,
                    },
                )
            })
            .unwrap_or_default()
    }
}

pub struct FormulaInput {
    /// The name of the field for undo and for what is being typed. Unique in
    /// the window.
    pub field: String,
    /// What a screen reader says.
    pub label: String,
    /// The text as it is in the project.
    pub saved: String,
    pub placeholder: String,
    pub kind: FormulaKind,
    pub place: FormulaPlace,
}

/// What is wrong with the text, in words for the user.
pub fn formula_error(kind: FormulaKind, text: &str) -> Option<String> {
    if text.trim().is_empty() {
        return None;
    }
    let result = match (kind, text.strip_prefix('=')) {
        (FormulaKind::Formula, _) => parse(text).map(drop),
        (_, Some(formula)) => parse(formula).map(drop),
        (_, None) => parse_template(text).map(drop),
    };
    result.err().map(|error| error.message)
}

/// The field. `apply` gets the text after every key and changes the project, or
/// says why it cannot.
pub fn formula_field(studio: &Studio, input: FormulaInput, apply: Apply) -> View {
    let FormulaInput {
        field,
        label,
        saved,
        placeholder,
        kind,
        place: _,
    } = input;
    let (shown, refused) = studio.draft_of(&field, saved);
    let wrong = refused.or_else(|| formula_error(kind, &shown));
    let (typing, done, key) = (studio.clone(), studio.clone(), field.clone());
    let on_change = move |text: &str| typing.typed(&key, text, || apply(text));
    if kind == FormulaKind::LongText {
        let typed = text_area(shown)
            .key(field)
            .label(label)
            .placeholder(placeholder)
            .rows(4)
            .padding(Insets::symmetric(7.0, 4.0))
            .corners(active_theme().corners(5.0))
            .on_change(on_change);
        return with_error(typed.into(), wrong);
    }
    let mut typed = crate::kit::input(shown, &label)
        .key(field)
        .placeholder(placeholder)
        .on_change(on_change)
        .on_submit(move |_| done.finish_typing());
    if kind == FormulaKind::Formula {
        typed = typed.leading(
            tool_icon(Tool::Formula)
                .size_raw(14.0)
                .color(ColorToken::Accent),
        );
    }
    with_error(typed.into(), wrong)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_kind_of_field_checks_its_own_way() {
        use FormulaKind::*;
        assert_eq!(formula_error(Formula, " "), None);
        assert_eq!(formula_error(Formula, "price * 2"), None);
        assert!(formula_error(Formula, "price *").is_some());
        assert_eq!(formula_error(Text, "price *"), None, "only words");
        assert!(formula_error(Text, "=price *").is_some());
        assert!(formula_error(LongText, "Hello {name").is_some());
    }
}
