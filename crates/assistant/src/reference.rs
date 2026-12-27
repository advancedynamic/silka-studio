//! The components, formulas and actions as the model reads them. Everything
//! here comes from the lists the Studio itself uses, so that a new component
//! is known to the model without another word being written.

use studio_model::catalog::{catalog, Accepts, ComponentSpec, Editor, PropSpec};
use studio_model::formula::Function;

/// Settings every input has; they are explained once.
const INPUT: [&str; 7] = [
    "label",
    "value",
    "help",
    "save_to",
    "required",
    "valid_when",
    "invalid_message",
];

/// One line for a component:
/// `badge(text, tone: neutral|info): A small label. on_click`.
pub(crate) fn component_line(spec: &ComponentSpec) -> String {
    let props: Vec<String> = spec
        .props
        .iter()
        .filter(|prop| !(spec.is_input() && INPUT.contains(&prop.key)))
        .map(prop_text)
        .collect();
    let mut line = format!("{}({})", spec.kind, props.join(", "));
    if spec.is_input() {
        line.insert(0, '*');
    }
    line.push_str(": ");
    line.push_str(spec.summary);
    if let Accepts::Only(kinds) = spec.accepts {
        line.push_str(&format!(" children: only {}.", kinds.join(", ")));
    }
    if spec.repeats {
        line.push_str(" children are repeated, item is the row.");
    }
    for event in spec.events {
        line.push_str(&format!(" on_{}", event.key));
        if event.gives_item {
            line.push_str("(item)");
        }
    }
    let reads: Vec<String> = spec
        .exposed()
        .iter()
        .filter(|one| !(spec.is_input() && one.name == "value"))
        .map(|one| format!(".{}", one.name))
        .collect();
    if !reads.is_empty() {
        line.push_str(&format!(" reads {}", reads.join(" ")));
    }
    line
}

fn prop_text(prop: &PropSpec) -> String {
    let more = match prop.editor {
        Editor::Choice(options) => {
            let keys: Vec<&str> = options.iter().map(|(key, _)| *key).collect();
            format!(": {}", keys.join("|"))
        }
        Editor::Switch => ": yes/no".into(),
        Editor::Number { .. } => ": number".into(),
        Editor::Options => ": [texts]".into(),
        Editor::Columns => ": [columns]".into(),
        Editor::Series => ": [series]".into(),
        Editor::Source => ": table name".into(),
        Editor::Field => ": field name".into(),
        _ => String::new(),
    };
    format!("{}{more}", prop.key)
}

/// Every component a model can use.
pub(crate) fn components() -> String {
    catalog()
        .iter()
        .filter(|spec| spec.kind != "page")
        .map(component_line)
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn functions() -> String {
    Function::ALL
        .iter()
        .map(|function| function.signature())
        .collect::<Vec<_>>()
        .join(", ")
}
