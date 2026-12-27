//! Turns the open project into an earlier one as a normal change, so that
//! going back can be undone like everything else.

use std::collections::BTreeMap;

use serde_json::Value as Json;
use studio_model::document::{Extra, Page, Project};
use studio_model::editor::{Edit, Editor, ProjectSettings};
use studio_model::store;

/// The changes that make `target` out of `now`, tried out on a copy.
pub fn changes(now: &Project, target: &Project) -> Result<Vec<Edit>, String> {
    let mut edits = vec![
        // First, because the names of data and variables decide which names are
        // free on a page.
        Edit::SetSources {
            sources: target.sources.clone(),
        },
        Edit::SetVariables {
            variables: target.variables.clone(),
        },
    ];
    let same = |page: &Page| now.page(&page.id) == target.page(&page.id);
    let kept = |pages: &[Page]| -> Vec<String> {
        pages
            .iter()
            .filter(|page| same(page))
            .map(|page| page.id.clone())
            .collect()
    };
    // Pages that only stand in another order are taken out and put back too.
    let in_order = kept(&now.pages) == kept(&target.pages);
    let stays = |page: &Page| in_order && same(page);
    let old: Vec<_> = now.pages.iter().filter(|page| !stays(page)).collect();
    let new = target.pages.iter().enumerate();
    let new: Vec<_> = new.filter(|(_, page)| !stays(page)).collect();
    if !old.is_empty() || !new.is_empty() {
        // A project always has a page, also halfway.
        let helper = (0..)
            .map(|n| format!("going-back-{n}"))
            .find(|id| now.page(id).is_none() && target.page(id).is_none())
            .unwrap_or_default();
        edits.push(Edit::AddPage {
            page: Page::new(helper.clone(), "Going back"),
            index: None,
        });
        // All of them first: a component may have moved to another page, and
        // its id has to be free.
        edits.extend(old.iter().map(|page| Edit::RemovePage {
            page: page.id.clone(),
        }));
        edits.extend(new.iter().map(|(index, page)| Edit::AddPage {
            page: (*page).clone(),
            index: Some(*index),
        }));
        edits.push(Edit::RemovePage { page: helper });
    }
    edits.push(Edit::UpdateProject {
        settings: Box::new(ProjectSettings::of(target)),
    });

    let mut trial = Editor::new(now.clone());
    trial
        .apply_all("Go back", edits.clone())
        .map_err(|error| error.to_string())?;
    if like(trial.project()) == like(target) {
        Ok(edits)
    } else {
        Err("This version cannot be put back exactly, so nothing was changed.".into())
    }
}

/// Without what no change can reach: the fields of a later Studio in the
/// settings, and names nobody gave.
fn like(project: &Project) -> Project {
    let mut project = project.clone();
    project.extra = Extra::new();
    for page in &mut project.pages {
        page.root.walk_mut(&mut |node| {
            if node.name == node.kind {
                node.name.clear();
            }
        });
    }
    project
}

/// The same project with pictures under other names.
pub fn with_pictures(
    project: &Project,
    renamed: &BTreeMap<String, String>,
) -> Result<Project, String> {
    fn follow(json: &mut Json, renamed: &BTreeMap<String, String>) {
        match json {
            Json::String(text) => {
                if let Some(new) = renamed.get(text) {
                    text.clone_from(new);
                }
            }
            Json::Array(items) => items.iter_mut().for_each(|item| follow(item, renamed)),
            Json::Object(fields) => fields.values_mut().for_each(|item| follow(item, renamed)),
            _ => {}
        }
    }
    if renamed.is_empty() {
        return Ok(project.clone());
    }
    let mut files = store::to_files(project).map_err(|error| error.to_string())?;
    for bytes in files.values_mut() {
        let mut json: Json = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
        follow(&mut json, renamed);
        *bytes = serde_json::to_vec(&json).map_err(|error| error.to_string())?;
    }
    store::from_files(&files).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use studio_model::templates::{self, TEMPLATES};

    #[test]
    fn every_template_can_become_every_other_one_and_back() {
        for a in TEMPLATES {
            for b in TEMPLATES {
                let (now, target) = (a.project("One"), b.project("Two"));
                let edits = changes(&now, &target).unwrap_or_else(|e| panic!("{e}"));
                let mut editor = Editor::new(now.clone());
                editor.apply_all("Go back", edits).unwrap();
                assert_eq!(like(editor.project()), like(&target), "{} {}", a.key, b.key);
                assert!(editor.undo());
                assert_eq!(*editor.project(), now, "one step to undo");
            }
        }
    }

    #[test]
    fn only_the_pages_that_differ_are_touched() {
        let target = templates::template("admin").unwrap().project("Shop");
        let mut now = target.clone();
        now.pages[1].name = "Other".into();
        let edits = changes(&now, &target).unwrap();
        let added = edits.iter().filter(|e| matches!(e, Edit::AddPage { .. }));
        assert_eq!(added.count(), 2, "one page and the helper");
        now.pages.reverse();
        assert!(changes(&now, &target).is_ok());
    }

    #[test]
    fn a_picture_follows_its_new_name() {
        let mut project = templates::template("blank").unwrap().project("Shop");
        project.icon = Some("assets/logo.png".into());
        project.pages[0].name = "assets/logo.png and more".into();
        let names = BTreeMap::from([("assets/logo.png".into(), "assets/logo-2.png".into())]);
        let new = with_pictures(&project, &names).unwrap();
        assert_eq!(new.icon.as_deref(), Some("assets/logo-2.png"));
        assert_eq!(new.pages[0].name, "assets/logo.png and more");
    }
}
