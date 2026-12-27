//! What a proposal changes, in words for the user. Worked out from the two
//! projects and not from what the model says it did.

use std::collections::BTreeMap;

use studio_model::{
    component, DataSource, Node, NodeId, Page, PageId, Project, ProjectSettings, SourceKind,
};

use crate::build::titled;
use crate::work::plain_name;

/// More than this about one page is not read by anybody.
const PER_PAGE: usize = 8;

pub(crate) fn between(before: &Project, after: &Project) -> Vec<String> {
    let mut list = Vec::new();
    settings(before, after, &mut list);
    for source in &after.sources {
        match before.source(&source.name) {
            None => list.push(new_source(source)),
            Some(old) if old != source => changed_source(old, source, &mut list),
            Some(_) => {}
        }
    }
    for source in &before.sources {
        if after.source(&source.name).is_none() {
            list.push(format!("Removes the data “{}”", titled(&source.name)));
        }
    }
    let names = |project: &Project| -> BTreeMap<String, studio_model::Variable> {
        project
            .variables
            .iter()
            .map(|one| (one.name.clone(), one.clone()))
            .collect()
    };
    let (old, new) = (names(before), names(after));
    for (name, variable) in &new {
        match old.get(name) {
            None => list.push(format!("New variable “{name}”")),
            Some(known) if known != variable => list.push(format!("Changes the variable “{name}”")),
            Some(_) => {}
        }
    }
    for name in old.keys().filter(|name| !new.contains_key(*name)) {
        list.push(format!("Removes the variable “{name}”"));
    }
    for page in &after.pages {
        match before.page(&page.id) {
            None => list.push(filled_page("New page", page)),
            Some(old) if old.root.children.is_empty() && !page.root.children.is_empty() => {
                list.push(filled_page("Fills the empty page", page));
            }
            Some(old) if old != page => changed_page(old, page, &mut list),
            Some(_) => {}
        }
    }
    for page in &before.pages {
        if after.page(&page.id).is_none() {
            list.push(match page.root.children.is_empty() {
                true => format!("Removes the empty page “{}”", page.name),
                false => format!("Removes the page “{}” with everything on it", page.name),
            });
        }
    }
    let order = |project: &Project, other: &Project| -> Vec<PageId> {
        let known = project
            .pages
            .iter()
            .filter(|page| other.page(&page.id).is_some());
        known.map(|page| page.id.clone()).collect()
    };
    if order(before, after) != order(after, before) {
        list.push("Changes the order of the pages".into());
    }
    list
}

fn settings(before: &Project, after: &Project, list: &mut Vec<String>) {
    let (old, new) = (ProjectSettings::of(before), ProjectSettings::of(after));
    if old.name != new.name {
        list.push(format!("The application is called “{}”", new.name));
    }
    if old.navigation != new.navigation {
        list.push(match new.navigation {
            studio_model::Navigation::Sidebar => "The menu is at the side".into(),
            studio_model::Navigation::Tabs => "The menu is a row of tabs".into(),
            studio_model::Navigation::None => "There is no menu".into(),
        });
    }
    if old.theme != new.theme {
        list.push("Changes the look of the application".into());
    }
    if old.currency != new.currency {
        list.push(format!("Amounts of money are in {}", new.currency));
    }
    if old.start_page != new.start_page {
        let name = after.page(&new.start_page).map_or("", |page| &page.name);
        list.push(format!("Starts with the page “{name}”"));
    }
    if old.sign_in != new.sign_in {
        list.push("Changes how people sign in".into());
    }
    if old.window != new.window || old.id != new.id || old.version != new.version {
        list.push("Changes the settings of the application".into());
    }
}

fn new_source(source: &DataSource) -> String {
    let name = titled(&source.name);
    let fields: Vec<String> = source
        .fields
        .iter()
        .map(|field| match field.title.is_empty() {
            true => titled(&field.name),
            false => field.title.clone(),
        })
        .collect();
    let what = match source.kind {
        SourceKind::Table(_) => "New table",
        SourceKind::Sample(_) => "New example data",
        SourceKind::Rest(_) => "New web service",
        SourceKind::Database(_) => "New database",
    };
    match fields.is_empty() {
        true => format!("{what} “{name}”"),
        false => format!("{what} “{name}” with {}", some(&fields)),
    }
}

fn changed_source(old: &DataSource, new: &DataSource, list: &mut Vec<String>) {
    let name = titled(&new.name);
    let count = list.len();
    for field in &new.fields {
        match old.fields.iter().find(|one| one.name == field.name) {
            None => list.push(format!("New field “{}” in “{name}”", titled(&field.name))),
            Some(known) if known != field => {
                list.push(format!(
                    "Changes the field “{}” in “{name}”",
                    titled(&field.name)
                ));
            }
            Some(_) => {}
        }
    }
    for field in &old.fields {
        if !new.fields.iter().any(|one| one.name == field.name) {
            list.push(format!(
                "Removes the field “{}” from “{name}”, with what is stored in it",
                titled(&field.name)
            ));
        }
    }
    if list.len() == count || old.kind != new.kind {
        list.push(format!("Changes the data “{name}”"));
    }
}

fn filled_page(what: &str, page: &Page) -> String {
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    page.root.walk(&mut |node| {
        let shown = matches!(
            node.kind.as_str(),
            "table"
                | "list"
                | "dialog"
                | "stat"
                | "line_chart"
                | "bar_chart"
                | "pie_chart"
                | "gauge"
        );
        if shown {
            if let Some(spec) = component(&node.kind) {
                *kinds.entry(spec.title).or_default() += 1;
            }
        }
    });
    let parts: Vec<String> = kinds
        .into_iter()
        .map(|(title, count)| match count {
            1 => title.to_lowercase(),
            count => format!("{count} × {}", title.to_lowercase()),
        })
        .collect();
    match parts.is_empty() {
        true => format!("{what} “{}”", page.name),
        false => format!("{what} “{}” with {}", page.name, some(&parts)),
    }
}

fn changed_page(old: &Page, new: &Page, list: &mut Vec<String>) {
    let mut found = Vec::new();
    if old.name != new.name {
        found.push(format!("The page “{}” is called “{}”", old.name, new.name));
    }
    let place = format!("on “{}”", new.name);
    if (&old.icon, old.in_menu, old.needs_sign_in, &old.roles)
        != (&new.icon, new.in_menu, new.needs_sign_in, &new.roles)
    {
        found.push(format!("Changes the settings of the page “{}”", new.name));
    }
    if old.on_open != new.on_open {
        found.push(format!("Changes what happens when “{}” opens", new.name));
    }
    differences(&old.root, &new.root, &mut |what, node| {
        found.push(match what {
            What::New => {
                let kind = component(&node.kind).map_or("component", |spec| spec.title);
                format!("New {} “{}” {place}", kind.to_lowercase(), plain_name(node))
            }
            What::Changed if node.kind == "page" => {
                format!("Changes the layout of the page “{}”", new.name)
            }
            What::Changed => format!("Changes “{}” {place}", plain_name(node)),
            What::Removed => format!("Removes “{}” {place}", plain_name(node)),
            What::Moved => format!("Moves “{}” {place}", plain_name(node)),
        });
    });
    let more = found.len().saturating_sub(PER_PAGE);
    if more > 1 {
        found.truncate(PER_PAGE);
        found.push(format!("{more} more changes {place}"));
    }
    list.append(&mut found);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum What {
    New,
    Changed,
    Removed,
    Moved,
}

/// The outermost new and removed components, and every one that is not as it
/// was. What is inside of a new one is a part of it.
fn differences<'a>(old: &'a Node, new: &'a Node, visit: &mut dyn FnMut(What, &'a Node)) {
    fn own(node: &Node) -> Node {
        Node {
            children: Vec::new(),
            ..node.clone()
        }
    }
    fn walk<'a>(
        old: &'a Node,
        node: &'a Node,
        parent: Option<&str>,
        visit: &mut dyn FnMut(What, &'a Node),
    ) {
        let Some(known) = old.find(&node.id) else {
            visit(What::New, node);
            return;
        };
        if own(known) != own(node) {
            visit(What::Changed, node);
        } else if old
            .parent_of(&node.id)
            .map(|(parent, _)| parent.id.as_str())
            != parent
        {
            visit(What::Moved, node);
        } else {
            // Only the order of those that were there says that they moved.
            let ids = |one: &Node, other: &Node| -> Vec<NodeId> {
                let there = |id: &str| other.children.iter().any(|child| child.id == id);
                let kept = one.children.iter().filter(|child| there(&child.id));
                kept.map(|child| child.id.clone()).collect()
            };
            if ids(known, node) != ids(node, known) {
                visit(What::Moved, node);
            }
        }
        for child in &node.children {
            walk(old, child, Some(&node.id), visit);
        }
    }
    fn gone<'a>(node: &'a Node, new: &Node, visit: &mut dyn FnMut(What, &'a Node)) {
        if new.find(&node.id).is_none() {
            visit(What::Removed, node);
            return;
        }
        for child in &node.children {
            gone(child, new, visit);
        }
    }
    walk(old, new, None, visit);
    gone(old, new, visit);
}

/// The components to mark on the canvas.
pub(crate) fn touched(before: &Project, after: &Project) -> Vec<(PageId, NodeId)> {
    let mut found = Vec::new();
    for page in &after.pages {
        match before.page(&page.id) {
            Some(old) if old == page => {}
            Some(old) => differences(&old.root, &page.root, &mut |what, node| {
                if what != What::Removed && node.kind != "page" {
                    found.push((page.id.clone(), node.id.clone()));
                }
            }),
            None => {
                for child in &page.root.children {
                    found.push((page.id.clone(), child.id.clone()));
                }
            }
        }
    }
    found
}

fn some(parts: &[String]) -> String {
    match parts {
        [start @ .., last] if !start.is_empty() && parts.len() <= 6 => {
            format!("{} and {last}", start.join(", "))
        }
        _ if parts.len() > 6 => {
            format!("{} and {} more", parts[..5].join(", "), parts.len() - 5)
        }
        _ => parts.join(""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use studio_model::{templates, Edit, Editor};

    #[test]
    fn a_change_is_told_once_and_in_its_place() {
        let before = templates::form("Shop");
        let mut editor = Editor::new(before.clone());
        let page = before.pages[0].id.clone();
        let card = before.pages[0].root.children[0].id.clone();
        let mut row = Node::new("row");
        row.name = "extra".into();
        row.id = "extra".into();
        row.children = vec![Node::new("text"), Node::new("button")];
        editor
            .apply_all(
                "x",
                vec![
                    Edit::InsertNode {
                        page: page.clone(),
                        parent: card.clone(),
                        index: 1,
                        node: row,
                    },
                    Edit::SetProp {
                        page: page.clone(),
                        node: card.clone(),
                        key: "title".into(),
                        value: "Tell us".into(),
                    },
                    Edit::RemoveNode {
                        page: page.clone(),
                        node: before.pages[0].root.children[0].children[0].id.clone(),
                    },
                ],
            )
            .unwrap();
        let after = editor.project();
        assert_eq!(
            between(&before, after),
            [
                "Changes “Tell us” on “Feedback”",
                "New row “Extra” on “Feedback”",
                "Removes “Name” on “Feedback”"
            ]
        );
        assert_eq!(
            touched(&before, after),
            [(page.clone(), card), (page, "extra".into())]
        );
        assert!(between(&before, &before).is_empty());
        assert!(touched(&before, &before).is_empty());
    }

    #[test]
    fn lists_are_short() {
        let texts = |count: usize| (0..count).map(|n| n.to_string()).collect::<Vec<_>>();
        assert_eq!(some(&texts(1)), "0");
        assert_eq!(some(&texts(3)), "0, 1 and 2");
        assert_eq!(some(&texts(8)), "0, 1, 2, 3, 4 and 3 more");
    }
}
