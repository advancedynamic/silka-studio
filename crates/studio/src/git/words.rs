//! What changed between two versions, said the way a person would.
//!
//! It is worked out from the two projects. The lines of the files would mean
//! nothing to somebody who draws pages.

use std::collections::{BTreeMap, BTreeSet};

use studio_model::action::describe_event;
use studio_model::catalog;
use studio_model::document::{Node, Page, Project, Size, Value};
use studio_model::language::{language_title, Language};

use super::repo::{is_picture, Tree};

/// Changes in one part of the project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// "Page “Orders”", or "Settings".
    pub place: String,
    pub what: Vec<String>,
}

const LONGEST: usize = 40;

fn short(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= LONGEST {
        return line;
    }
    line.chars().take(LONGEST - 1).chain(['…']).collect()
}

/// A value the way the field shows it.
fn shown(value: &Value) -> String {
    match value {
        Value::Empty => "nothing".into(),
        Value::Bool(on) => if *on { "yes" } else { "no" }.into(),
        Value::Text(text) if text.is_empty() => "nothing".into(),
        Value::Text(text) => format!("“{}”", short(text)),
        Value::Number(_) | Value::Formula(_) => format!("“{}”", short(&value.to_typed())),
        Value::List(items) => match items.len() {
            1 => "a list of 1".into(),
            n => format!("a list of {n}"),
        },
        Value::Record(_) => "other values".into(),
    }
}

/// "Button “Save”": what it is and the words on it, or else its name.
pub fn title(node: &Node) -> String {
    let spec = catalog::component(&node.kind);
    let kind = spec.map_or(node.kind.as_str(), |spec| spec.title);
    let words = ["label", "text", "title"].iter().find_map(|key| {
        node.props
            .get(*key)
            .and_then(Value::as_text)
            .filter(|text| !text.trim().is_empty())
    });
    match words {
        Some(words) => format!("{kind} “{}”", short(words)),
        None if node.name.is_empty() || node.name == node.kind => kind.to_string(),
        None => format!("{kind} “{}”", node.name),
    }
}

/// Everything that changed. `old` is empty for the first version.
pub fn describe(old: Option<(&Project, &Tree)>, new: (&Project, &Tree)) -> Vec<Change> {
    let Some((before, old_files)) = old else {
        let pages: Vec<_> = new
            .0
            .pages
            .iter()
            .map(|p| format!("“{}”", p.name))
            .collect();
        return vec![Change {
            place: "The first version".into(),
            what: vec![format!(
                "{} {}",
                if pages.len() == 1 { "Page" } else { "Pages" },
                pages.join(", ")
            )],
        }];
    };
    let (after, new_files) = new;
    let mut out = Vec::new();
    let mut add = |place: String, what: Vec<String>| {
        if !what.is_empty() {
            out.push(Change { place, what });
        }
    };
    for page_now in &after.pages {
        let place = format!("Page “{}”", page_now.name);
        match before.page(&page_now.id) {
            None => add(
                place,
                vec![format!("Added, with {}", count(&page_now.root))],
            ),
            Some(old) => add(place, page(old, page_now, after)),
        }
    }
    let gone = before
        .pages
        .iter()
        .filter(|page| after.page(&page.id).is_none())
        .map(|page| format!("Removed “{}”", page.name));
    let mut pages: Vec<_> = gone.collect();
    let order = |a: &Project, b: &Project| -> Vec<String> {
        let both = a.pages.iter().filter(|page| b.page(&page.id).is_some());
        both.map(|page| page.id.clone()).collect()
    };
    if order(before, after) != order(after, before) {
        pages.push("Changed the order of the pages".into());
    }
    add("Pages".into(), pages);
    add(
        "Settings, data and variables".into(),
        settings(Some(before), after),
    );
    add("Pictures".into(), pictures(old_files, new_files));
    out
}

fn count(root: &Node) -> String {
    let mut n = 0;
    root.walk(&mut |_| n += 1);
    match n - 1 {
        0 => "nothing on it yet".into(),
        1 => "1 component".into(),
        n => format!("{n} components"),
    }
}

fn pictures(old: &Tree, new: &Tree) -> Vec<String> {
    let name = |path: &str| path.trim_start_matches("assets/").to_string();
    let mut out = Vec::new();
    for (path, blob) in new.iter().filter(|(path, _)| is_picture(path)) {
        match old.get(path) {
            None => out.push(format!("Added “{}”", name(path))),
            Some(before) if before.id != blob.id => {
                out.push(format!("Replaced “{}”", name(path)));
            }
            Some(_) => {}
        }
    }
    let gone = old
        .keys()
        .filter(|path| is_picture(path) && !new.contains_key(*path));
    out.extend(gone.map(|path| format!("Removed “{}”", name(path))));
    out
}

/// What is different outside the pages. Without `old` everything is new.
pub fn settings(old: Option<&Project>, new: &Project) -> Vec<String> {
    let empty;
    let old = match old {
        Some(old) => old,
        None => {
            empty = Project::new(new.name.clone());
            &empty
        }
    };
    let mut out = Vec::new();
    let mut turned = |what: &str, from: &str, to: &str| {
        if from != to {
            out.push(match (from.is_empty(), to.is_empty()) {
                (true, _) => format!("{what} is now “{}”", short(to)),
                (_, true) => format!("Removed the {}", what.to_lowercase()),
                _ => format!("{what}: “{}” is now “{}”", short(from), short(to)),
            });
        }
    };
    turned("Name", &old.name, &new.name);
    turned("Version", &old.version, &new.version);
    turned("Identifier", &old.id, &new.id);
    turned("Currency", &old.currency, &new.currency);
    turned(
        "Icon",
        old.icon.as_deref().unwrap_or(""),
        new.icon.as_deref().unwrap_or(""),
    );
    turned(
        "Main language",
        language_title(&old.languages.main),
        language_title(&new.languages.main),
    );
    if old.start_page != new.start_page {
        let name = new.page(&new.start_page).map(|page| page.name.as_str());
        out.push(format!(
            "Starts with “{}” now",
            name.unwrap_or("another page")
        ));
    }
    for (what, changed) in [
        ("Changed the look", old.theme != new.theme),
        ("Changed the window", old.window != new.window),
        ("Changed the menu", old.navigation != new.navigation),
        ("Changed how people sign in", old.sign_in != new.sign_in),
    ] {
        if changed {
            out.push(what.into());
        }
    }
    let spoken = |project: &'_ Project| -> BTreeMap<String, Language> {
        let others = project.languages.others.iter();
        others
            .map(|language| (language_title(&language.code).to_string(), language.clone()))
            .collect()
    };
    let (before, after) = (spoken(old), spoken(new));
    named(
        "language",
        &before.iter().map(|(name, l)| (name.as_str(), l)).collect(),
        &after.iter().map(|(name, l)| (name.as_str(), l)).collect(),
        &mut out,
    );
    named(
        "data",
        &old.sources.iter().map(|s| (s.name.as_str(), s)).collect(),
        &new.sources.iter().map(|s| (s.name.as_str(), s)).collect(),
        &mut out,
    );
    named(
        "variable",
        &old.variables.iter().map(|v| (v.name.as_str(), v)).collect(),
        &new.variables.iter().map(|v| (v.name.as_str(), v)).collect(),
        &mut out,
    );
    if out.is_empty() && old.extra != new.extra {
        out.push("Changed something this Studio does not know".into());
    }
    out
}

/// What is different in the translations of one language.
pub fn translations(old: &Language, new: &Language) -> Vec<String> {
    let texts: BTreeSet<_> = old.texts.keys().chain(new.texts.keys()).collect();
    let mut out: Vec<String> = texts
        .into_iter()
        .filter(|text| old.texts.get(*text) != new.texts.get(*text))
        .map(|text| match new.texts.get(text) {
            Some(translated) => format!("“{}” is now “{}”", short(text), short(translated)),
            None => format!("Removed the translation of “{}”", short(text)),
        })
        .collect();
    if out.len() > 6 {
        let more = out.len() - 5;
        out.truncate(5);
        out.push(format!("and {more} more"));
    }
    out
}

fn named<T: PartialEq>(
    what: &str,
    old: &BTreeMap<&str, &T>,
    new: &BTreeMap<&str, &T>,
    out: &mut Vec<String>,
) {
    for (name, item) in new {
        match old.get(name) {
            None => out.push(format!("Added the {what} “{name}”")),
            Some(before) if before != item => out.push(format!("Changed the {what} “{name}”")),
            Some(_) => {}
        }
    }
    for name in old.keys().filter(|name| !new.contains_key(*name)) {
        out.push(format!("Removed the {what} “{name}”"));
    }
}

/// What is different on a page. `project` is the newer one; actions name its
/// pages.
pub fn page(old: &Page, new: &Page, project: &Project) -> Vec<String> {
    let mut out = Vec::new();
    if old == new {
        return out;
    }
    if old.name != new.name {
        out.push(format!("Renamed from “{}”", old.name));
    }
    if old.in_menu != new.in_menu {
        out.push(if new.in_menu {
            "Is in the menu now".into()
        } else {
            "Is not in the menu any more".into()
        });
    }
    if old.icon != new.icon {
        out.push("Changed its icon".into());
    }
    if (old.needs_sign_in, &old.roles) != (new.needs_sign_in, &new.roles) {
        out.push(match (new.needs_sign_in, new.roles.is_empty()) {
            (false, _) => "Everybody can open it now".into(),
            (true, true) => "Only people who signed in can open it now".into(),
            (true, false) => format!("Only for {} now", new.roles.join(", ")),
        });
    }
    if old.on_open != new.on_open {
        out.push(describe_event("When it opens", &new.on_open, project));
    }
    let (before, after) = (places(&old.root), places(&new.root));
    // What came or went with something around it is not listed by itself.
    for (id, place) in &after {
        if !before.contains_key(id) && place.parent.is_none_or(|p| before.contains_key(p)) {
            out.push(match count(place.node).as_str() {
                "nothing on it yet" => format!("Added {}", title(place.node)),
                inside => format!("Added {} with {inside}", title(place.node)),
            });
        }
    }
    for (id, place) in &before {
        if !after.contains_key(id) && place.parent.is_none_or(|p| after.contains_key(p)) {
            out.push(format!("Removed {}", title(place.node)));
        }
    }
    for id in order_of(&new.root) {
        if let (Some(a), Some(b)) = (before.get(id), after.get(id)) {
            node(a.node, b.node, project, &mut out);
            if a.parent != b.parent {
                let to = b.parent.and_then(|p| after.get(p)).map(|p| title(p.node));
                out.push(match to {
                    Some(to) if b.parent != Some(new.root.id.as_str()) => {
                        format!("Moved {} into {to}", title(b.node))
                    }
                    _ => format!("Moved {}", title(b.node)),
                });
            }
        }
    }
    for id in order_of(&new.root) {
        let (Some(a), Some(b)) = (before.get(id), after.get(id)) else {
            continue;
        };
        let stayed = |own: &Node, other: &Node| -> Vec<String> {
            let there = |id: &String| other.children.iter().any(|c| c.id == *id);
            own.children
                .iter()
                .map(|c| c.id.clone())
                .filter(there)
                .collect()
        };
        if stayed(a.node, b.node) != stayed(b.node, a.node) {
            out.push(if b.parent.is_none() {
                "Changed the order on the page".into()
            } else {
                format!("Changed the order in {}", title(b.node))
            });
        }
    }
    if out.is_empty() {
        out.push("Changed a small thing".into());
    }
    out
}

struct Place<'a> {
    node: &'a Node,
    parent: Option<&'a str>,
}

fn places(root: &Node) -> BTreeMap<&str, Place<'_>> {
    fn collect<'a>(
        node: &'a Node,
        parent: Option<&'a str>,
        out: &mut BTreeMap<&'a str, Place<'a>>,
    ) {
        out.insert(&node.id, Place { node, parent });
        for child in &node.children {
            collect(child, Some(&node.id), out);
        }
    }
    let mut out = BTreeMap::new();
    collect(root, None, &mut out);
    out
}

fn order_of(root: &Node) -> Vec<&str> {
    let mut out = Vec::new();
    root.walk(&mut |node| out.push(node.id.as_str()));
    out
}

/// One component, without what is in it.
fn node(old: &Node, new: &Node, project: &Project, out: &mut Vec<String>) {
    let called = if new.kind == "page" {
        "the page".to_string()
    } else {
        title(old)
    };
    if old.kind != new.kind {
        out.push(format!("Turned {called} into {}", title(new)));
        return;
    }
    let spec = catalog::component(&new.kind);
    let keys = old.props.keys().chain(new.props.keys());
    let keys: std::collections::BTreeSet<_> = keys.collect();
    for key in keys {
        let (a, b) = (old.prop(key), new.prop(key));
        if a == b {
            continue;
        }
        let name = spec
            .and_then(|spec| spec.prop(key))
            .map_or(key.as_str(), |prop| prop.title);
        out.push(match (&a, &b) {
            (Value::List(_) | Value::Record(_), _) | (_, Value::List(_) | Value::Record(_)) => {
                format!("{called}: changed “{name}”")
            }
            _ => format!("{called}: “{name}” from {} to {}", shown(&a), shown(&b)),
        });
    }
    if old.name != new.name {
        out.push(format!(
            "{called}: its name in formulas is “{}” now",
            new.name
        ));
    }
    if old.layout != new.layout {
        let (a, b) = (&old.layout, &new.layout);
        let points = |size: &Size| match size {
            Size::Fixed(points) => format!("{points}"),
            Size::Fill => "all the room".into(),
            Size::Hug => "as needed".into(),
        };
        let mut what = Vec::new();
        for (name, from, to) in [
            ("width", &a.width, &b.width),
            ("height", &a.height, &b.height),
        ] {
            if from != to {
                what.push(format!("{name} from {} to {}", points(from), points(to)));
            }
        }
        out.push(if what.is_empty() {
            format!("{called}: changed the layout")
        } else {
            format!("{called}: {}", what.join(", "))
        });
    }
    let events: std::collections::BTreeSet<_> =
        old.events.keys().chain(new.events.keys()).collect();
    for key in events {
        let (a, b) = (old.events.get(key), new.events.get(key));
        if a != b {
            let name = spec
                .and_then(|spec| spec.event(key))
                .map_or(key.as_str(), |event| event.title);
            let actions = b.map_or(&[][..], Vec::as_slice);
            out.push(format!(
                "{called}: {}",
                describe_event(name, actions, project)
            ));
        }
    }
    for (what, a, b) in [
        ("is visible", &old.visible_when, &new.visible_when),
        ("can be used", &old.enabled_when, &new.enabled_when),
    ] {
        if a != b {
            out.push(match b {
                Some(when) => format!("{called}: {what} when “{}”", short(&when.0)),
                None => format!("{called}: always {what} now"),
            });
        }
    }
    if out.is_empty() && old.extra != new.extra {
        out.push(format!("{called}: changed a small thing"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::repo::Blob;
    use studio_model::action::Step;
    use studio_model::document::{Formula, Variable, VariableKind};
    use studio_model::templates;

    fn blob(id: &str) -> Blob {
        Blob {
            mode: "100644".into(),
            id: id.into(),
        }
    }

    fn button(id: &str, label: &str) -> Node {
        let mut node = Node::new("button");
        node.id = id.into();
        node.props.insert("label".into(), Value::text(label));
        node
    }

    #[test]
    fn changes_read_like_sentences() {
        let mut old = templates::template("blank").unwrap().project("Shop");
        let mut card = Node::new("card");
        card.id = "card".into();
        old.pages[0].root.children = vec![button("a", "Save"), button("b", "Close"), card];
        let mut new = old.clone();
        let root = &mut new.pages[0].root;
        root.children[0]
            .props
            .insert("label".into(), Value::text("Send"));
        let event = catalog::component("button").unwrap().events[0].key;
        root.children[0]
            .events
            .insert(event.into(), vec![Step::GoBack.into()]);
        root.children[0].layout.width = Size::Fixed(120.0);
        root.children[0].visible_when = Some(Formula("total > 3".into()));
        let close = root.children.remove(1);
        root.children[1].children.push(close);
        root.children.push(button("c", "Help"));
        new.version = "1.1.0".into();
        new.variables
            .push(Variable::new("total", VariableKind::Number));
        let files = Tree::from([("assets/logo.png".to_string(), blob("1"))]);
        let found = describe(Some((&old, &Tree::new())), (&new, &files));
        let all: Vec<_> = found
            .iter()
            .flat_map(|c| c.what.iter().map(move |w| format!("{}: {w}", c.place)))
            .collect();
        let page = format!("Page “{}”", old.pages[0].name);
        for wanted in [
            format!("{page}: Added Button “Help”"),
            format!("{page}: Button “Save”: “Text” from “Save” to “Send”"),
            format!("{page}: Button “Save”: width from as needed to 120"),
            format!("{page}: Button “Save”: is visible when “total > 3”"),
            format!("{page}: Moved Button “Close” into Card"),
            "Settings, data and variables: Version: “1.0.0” is now “1.1.0”".into(),
            "Settings, data and variables: Added the variable “total”".into(),
            "Pictures: Added “logo.png”".into(),
        ] {
            assert!(all.contains(&wanted), "{wanted}\n{all:#?}");
        }
        assert!(
            all.iter()
                .any(|w| w.contains("go back") || w.contains("Go back")),
            "{all:#?}"
        );
    }

    #[test]
    fn something_that_came_with_its_content_is_one_line() {
        let old = templates::template("blank").unwrap().project("Shop");
        let mut new = old.clone();
        let mut card = Node::new("card");
        card.id = "card".into();
        card.children = vec![button("a", "Save"), button("b", "Close")];
        new.pages[0].root.children.push(card);
        let what = page(&old.pages[0], &new.pages[0], &new);
        assert_eq!(what, ["Added Card with 2 components"]);
        assert_eq!(page(&new.pages[0], &old.pages[0], &old), ["Removed Card"]);
        assert!(page(&old.pages[0], &old.pages[0], &old).is_empty());
    }
}
