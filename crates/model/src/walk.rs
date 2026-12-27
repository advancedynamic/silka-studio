//! Every place in a document where a formula can be.

use std::collections::HashMap;

use crate::action::{Action, Step};
use crate::catalog::{self, Editor};
use crate::document::{Node, NodeId, Page, Value};
use crate::formula;
use crate::source::{DataSource, HeaderValue, SourceKind};

/// The part of a component, page or project that something is about.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Spot {
    /// The thing itself.
    Whole,
    /// A prop, by key.
    Prop(String),
    Layout,
    /// The actions of an event, by key; `on_open` for a page.
    Event(String),
    VisibleWhen,
    EnabledWhen,
    /// A variable, by name.
    Variable(String),
    /// A data source, by name.
    Source(String),
    SignIn,
    /// The languages and their translations.
    Languages,
}

/// Where a formula was found.
pub(crate) struct TextPlace<'a> {
    pub node: Option<&'a NodeId>,
    pub spot: Spot,
    pub per_row: bool,
    pub in_action: bool,
}

pub(crate) enum TextRef<'a> {
    Formula(&'a mut String),
    /// A text that may embed formulas in braces.
    Template(&'a mut String),
}

type Visit<'v> = dyn FnMut(&TextPlace<'_>, TextRef<'_>) + 'v;

pub(crate) fn page_texts(page: &mut Page, visit: &mut Visit<'_>) {
    on_open_texts(page, visit);
    node_texts(&mut page.root, visit);
}

pub(crate) fn on_open_texts(page: &mut Page, visit: &mut Visit<'_>) {
    let place = TextPlace {
        node: None,
        spot: Spot::Event("on_open".into()),
        per_row: false,
        in_action: true,
    };
    action_texts(&mut page.on_open, &place, visit);
}

/// The formulas of a component and of everything inside it.
pub(crate) fn node_texts(node: &mut Node, visit: &mut Visit<'_>) {
    let spec = catalog::component(&node.kind);
    let place = |spot: Spot, per_row: bool, in_action: bool| TextPlace {
        node: Some(&node.id),
        spot,
        per_row,
        in_action,
    };
    for (key, value) in &mut node.props {
        let prop = spec.and_then(|spec| spec.prop(key));
        let per_row =
            prop.is_some_and(|prop| prop.per_row || matches!(prop.editor, Editor::Columns));
        let template = prop.is_some_and(catalog::PropSpec::is_template);
        value_texts(
            value,
            template,
            &place(Spot::Prop(key.clone()), per_row, false),
            visit,
        );
    }
    for (key, actions) in &mut node.events {
        let per_row = spec
            .and_then(|spec| spec.event(key))
            .is_some_and(|event| event.gives_item);
        action_texts(
            actions,
            &place(Spot::Event(key.clone()), per_row, true),
            visit,
        );
    }
    if let Some(when) = &mut node.visible_when {
        let place = place(Spot::VisibleWhen, false, false);
        visit(&place, TextRef::Formula(&mut when.0));
    }
    if let Some(when) = &mut node.enabled_when {
        let place = place(Spot::EnabledWhen, false, false);
        visit(&place, TextRef::Formula(&mut when.0));
    }
    for child in &mut node.children {
        node_texts(child, visit);
    }
}

fn action_texts(actions: &mut [Action], place: &TextPlace<'_>, visit: &mut Visit<'_>) {
    for action in actions {
        action.walk_mut(&mut |action| {
            if let Step::If { when, .. } = &mut action.step {
                visit(place, TextRef::Formula(&mut when.0));
            }
            for value in action.step.values_mut() {
                value_texts(value, true, place, visit);
            }
        });
    }
}

pub(crate) fn value_texts(
    value: &mut Value,
    template: bool,
    place: &TextPlace<'_>,
    visit: &mut Visit<'_>,
) {
    match value {
        Value::Formula(formula) => visit(place, TextRef::Formula(&mut formula.0)),
        Value::Text(text) if template => visit(place, TextRef::Template(text)),
        Value::List(items) => {
            for item in items {
                value_texts(item, template, place, visit);
            }
        }
        Value::Record(fields) => {
            for item in fields.values_mut() {
                value_texts(item, template, place, visit);
            }
        }
        _ => {}
    }
}

/// The formulas in the requests of a data source.
pub(crate) fn source_texts(source: &mut DataSource, visit: &mut Visit<'_>) {
    let place = TextPlace {
        node: None,
        spot: Spot::Source(source.name.clone()),
        per_row: false,
        in_action: false,
    };
    if let SourceKind::Database(database) = &mut source.kind {
        for query in &mut database.queries {
            for parameter in &mut query.parameters {
                value_texts(&mut parameter.value, true, &place, visit);
            }
        }
    }
    if let SourceKind::Rest(rest) = &mut source.kind {
        for header in &mut rest.headers {
            if let HeaderValue::Text(text) = &mut header.value {
                visit(&place, TextRef::Template(text));
            }
        }
        for operation in &mut rest.operations {
            visit(&place, TextRef::Template(&mut operation.path));
            for item in &mut operation.query {
                value_texts(&mut item.value, true, &place, visit);
            }
            value_texts(&mut operation.body, true, &place, visit);
        }
    }
}

/// A visitor that gives names in formulas a new name.
pub(crate) fn renamer(
    names: &HashMap<String, String>,
) -> impl FnMut(&TextPlace<'_>, TextRef<'_>) + '_ {
    move |_, text| {
        let new_name = |name: &str| names.get(name).map(String::as_str);
        match text {
            TextRef::Formula(text) => {
                if let Some(changed) = formula::rename_roots(text, &new_name) {
                    *text = changed;
                }
            }
            TextRef::Template(text) => {
                if let Some(changed) = formula::rename_roots_in_text(text, &new_name) {
                    *text = changed;
                }
            }
        }
    }
}
