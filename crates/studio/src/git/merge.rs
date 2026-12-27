//! Puts the work of two people together, page by page.
//!
//! Git would merge the lines of the files and leave marks in them that no
//! project can be read with. Here whatever only one of them changed is taken
//! over, and for what both changed the user chooses.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value as Json;
use studio_model::document::Project;
use studio_model::language::language_title;
use studio_model::store::{self, PROJECT_FILE};

use super::repo::{is_document, is_picture, Snapshot, Tree};
use super::words;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    Mine,
    Theirs,
}

/// Something both changed, and differently.
#[derive(Debug, Clone, PartialEq)]
pub struct Conflict {
    /// The file it is about.
    pub key: String,
    /// "Page “Orders”"
    pub title: String,
    /// What each of them did, in words.
    pub mine: Vec<String>,
    pub theirs: Vec<String>,
}

/// What came out.
#[derive(Debug, Clone, PartialEq)]
pub struct Combined {
    pub project: Project,
    /// Everything that is not a page or the settings.
    pub files: Tree,
}

type Documents = BTreeMap<String, Json>;

/// The answer of a comparison of three: which one to take.
enum Take<'a, T> {
    This(Option<&'a T>),
    Both,
}

fn three<'a, T: PartialEq>(
    base: Option<&'a T>,
    mine: Option<&'a T>,
    theirs: Option<&'a T>,
) -> Take<'a, T> {
    if mine == theirs || theirs == base {
        Take::This(mine)
    } else if mine == base {
        Take::This(theirs)
    } else {
        Take::Both
    }
}

fn documents(project: &Project) -> Result<Documents, String> {
    store::to_files(project)
        .map_err(|error| error.to_string())?
        .into_iter()
        .map(|(path, bytes)| {
            serde_json::from_slice(&bytes)
                .map(|json| (path, json))
                .map_err(|error| error.to_string())
        })
        .collect()
}

/// Puts two versions together. `Err` holds what still has to be decided; `keep`
/// has what was decided already, by [`Conflict::key`].
pub fn combine(
    base: Option<&Snapshot>,
    mine: &Snapshot,
    theirs: &Snapshot,
    keep: &BTreeMap<String, Keep>,
) -> Result<Result<Combined, Vec<Conflict>>, String> {
    let none = Documents::new();
    let docs = |side: Option<&Snapshot>| side.map_or(Ok(none.clone()), |s| documents(&s.project));
    let (b, m, t) = (docs(base)?, docs(Some(mine))?, docs(Some(theirs))?);
    let mut open = Vec::new();

    let mut out = Documents::new();
    let paths: BTreeSet<_> = m.keys().chain(t.keys()).cloned().collect();
    for path in paths.iter().filter(|path| *path != PROJECT_FILE) {
        let taken = match (three(b.get(path), m.get(path), t.get(path)), keep.get(path)) {
            (Take::This(one), _) => one,
            (Take::Both, Some(Keep::Mine)) => m.get(path),
            (Take::Both, Some(Keep::Theirs)) => t.get(path),
            (Take::Both, None) => {
                let Some(code) = store::language_code_of(path) else {
                    open.push(page_conflict(path, base, mine, theirs));
                    continue;
                };
                match translations(b.get(path), m.get(path), t.get(path)) {
                    Some(both) => {
                        out.insert(path.clone(), both);
                    }
                    None => open.push(language_conflict(path, code, base, mine, theirs)),
                }
                continue;
            }
        };
        if let Some(page) = taken {
            out.insert(path.clone(), page.clone());
        }
    }

    let (own, other) = (&m[PROJECT_FILE], &t[PROJECT_FILE]);
    let before = b.get(PROJECT_FILE);
    let (own_head, other_head) = (own, other);
    let (before, own, other) = (
        before.map(without_languages),
        without_languages(own),
        without_languages(other),
    );
    let (before, own, other) = (before.as_ref(), &own, &other);
    match head(before, own, other, keep.get(PROJECT_FILE).copied()) {
        Some(mut head) => {
            order_pages(&mut head, before, own, other, &out);
            list_languages(&mut head, own_head, other_head, &out);
            out.insert(PROJECT_FILE.into(), head);
        }
        None => open.push(Conflict {
            key: PROJECT_FILE.into(),
            title: "Settings, data and variables".into(),
            mine: words::settings(base.map(|s| &s.project), &mine.project),
            theirs: words::settings(base.map(|s| &s.project), &theirs.project),
        }),
    }

    let mut files = Tree::new();
    let empty = Tree::new();
    let old = base.map_or(&empty, |s| &s.tree);
    let paths: BTreeSet<_> = mine.tree.keys().chain(theirs.tree.keys()).collect();
    for path in paths.into_iter().filter(|path| !is_document(path)) {
        let (o, a, z) = (old.get(path), mine.tree.get(path), theirs.tree.get(path));
        let taken = match (three(o, a, z), keep.get(path)) {
            (Take::This(one), _) => one,
            (Take::Both, Some(Keep::Mine)) => a,
            (Take::Both, Some(Keep::Theirs)) => z,
            (Take::Both, None) => {
                let name = path.rsplit('/').next().unwrap_or(path);
                let what = if is_picture(path) { "Picture" } else { "File" };
                let did = |side| match (o, side) {
                    (_, None) => vec!["Removed it".to_string()],
                    (None, _) => vec!["Added it".to_string()],
                    _ => vec!["Changed it".to_string()],
                };
                open.push(Conflict {
                    key: path.clone(),
                    title: format!("{what} “{name}”"),
                    mine: did(a),
                    theirs: did(z),
                });
                continue;
            }
        };
        if let Some(blob) = taken {
            files.insert(path.clone(), blob.clone());
        }
    }
    if !open.is_empty() {
        return Ok(Err(open));
    }
    let bytes = out
        .into_iter()
        .map(|(path, json)| (path, serde_json::to_vec(&json).unwrap_or_default()))
        .collect();
    // Read again as from a disk: two halves that are fine alone could still
    // not fit together.
    let project = store::from_files(&bytes).map_err(|error| error.to_string())?;
    Ok(Ok(Combined { project, files }))
}

/// The settings without the list of languages: the files that are left say
/// which there are.
fn without_languages(head: &Json) -> Json {
    let mut head = head.clone();
    if let Some(languages) = head.get_mut("languages").and_then(Json::as_object_mut) {
        languages.remove("others");
        // As the settings are when the list is the only thing in them.
        if languages.get("main").and_then(Json::as_str) == Some(studio_model::language::USUAL)
            && languages.len() == 1
        {
            languages.clear();
        }
    }
    if head["languages"].as_object().is_none_or(|l| l.is_empty()) {
        if let Some(fields) = head.as_object_mut() {
            fields.remove("languages");
        }
    }
    head
}

fn list_languages(head: &mut Json, mine: &Json, theirs: &Json, files: &Documents) {
    let mut codes: Vec<&str> = Vec::new();
    for side in [mine, theirs] {
        let others = side["languages"]["others"].as_array();
        for code in others.into_iter().flatten().filter_map(Json::as_str) {
            if !codes.contains(&code) && files.contains_key(&store::language_file(code)) {
                codes.push(code);
            }
        }
    }
    if !codes.is_empty() {
        head["languages"]["others"] = codes.into();
    }
}

/// The translations of one language, text by text. `None` when both changed
/// the same one differently.
fn translations(old: Option<&Json>, mine: Option<&Json>, theirs: Option<&Json>) -> Option<Json> {
    let (mine, theirs) = (mine?, theirs?);
    let all = |side: &Json| side["texts"].as_object().cloned().unwrap_or_default();
    let (o, a, z) = (old.map(all).unwrap_or_default(), all(mine), all(theirs));
    let mut texts = serde_json::Map::new();
    for text in a
        .keys()
        .chain(z.keys().filter(|text| !a.contains_key(*text)))
    {
        match three(o.get(text), a.get(text), z.get(text)) {
            Take::This(Some(one)) => {
                texts.insert(text.clone(), one.clone());
            }
            Take::This(None) => {}
            Take::Both => return None,
        }
    }
    let mut both = mine.clone();
    both["texts"] = Json::Object(texts);
    Some(both)
}

fn language_conflict(
    path: &str,
    code: &str,
    base: Option<&Snapshot>,
    mine: &Snapshot,
    theirs: &Snapshot,
) -> Conflict {
    let old = base.and_then(|side| side.project.languages.other(code));
    let did = |side: &Snapshot| match (old, side.project.languages.other(code)) {
        (_, None) => vec!["Removed the language".to_string()],
        (None, Some(_)) => vec!["Added the language".to_string()],
        (Some(old), Some(new)) => words::translations(old, new),
    };
    Conflict {
        key: path.into(),
        title: format!("Translations into {}", language_title(code)),
        mine: did(mine),
        theirs: did(theirs),
    }
}

fn page_conflict(
    path: &str,
    base: Option<&Snapshot>,
    mine: &Snapshot,
    theirs: &Snapshot,
) -> Conflict {
    let id = path
        .trim_start_matches("pages/")
        .trim_end_matches(".json")
        .to_string();
    let old = base.and_then(|s| s.project.page(&id));
    let title = [&mine.project, &theirs.project]
        .into_iter()
        .find_map(|p| p.page(&id))
        .or(old)
        .map_or(id.clone(), |page| page.name.clone());
    let did = |side: &Snapshot| match (old, side.project.page(&id)) {
        (_, None) => vec!["Removed the page".to_string()],
        (None, Some(_)) => vec!["Added the page".to_string()],
        (Some(old), Some(new)) => words::page(old, new, &side.project),
    };
    Conflict {
        key: path.into(),
        title: format!("Page “{title}”"),
        mine: did(mine),
        theirs: did(theirs),
    }
}

/// Everything but the pages, setting by setting. `None` when both changed the
/// same one and `keep` does not say whose to take.
fn head(before: Option<&Json>, mine: &Json, theirs: &Json, keep: Option<Keep>) -> Option<Json> {
    let mut out = serde_json::Map::new();
    let names: BTreeSet<_> = [mine, theirs]
        .into_iter()
        .filter_map(Json::as_object)
        .flat_map(|fields| fields.keys())
        .collect();
    // `mine` gives the order, so that the file stays as it was.
    let order = mine
        .as_object()
        .into_iter()
        .flat_map(|fields| fields.keys())
        .chain(
            names
                .iter()
                .copied()
                .filter(|name| mine.get(name).is_none()),
        );
    for name in order {
        let old = before.and_then(|b| b.get(name));
        let (a, z) = (mine.get(name), theirs.get(name));
        let value = match name.as_str() {
            "pages" => a.cloned(),
            "variables" | "sources" => Some(named_list(old, a, z, keep)?),
            _ => match (three(old, a, z), keep) {
                (Take::This(one), _) => one.cloned(),
                (Take::Both, Some(Keep::Mine)) => a.cloned(),
                (Take::Both, Some(Keep::Theirs)) => z.cloned(),
                (Take::Both, None) => return None,
            },
        };
        if let Some(value) = value {
            out.insert(name.clone(), value);
        }
    }
    Some(Json::Object(out))
}

/// A list of things with a name, such as the variables, thing by thing.
fn named_list(
    old: Option<&Json>,
    mine: Option<&Json>,
    theirs: Option<&Json>,
    keep: Option<Keep>,
) -> Option<Json> {
    fn items(list: Option<&Json>) -> Vec<(&str, &Json)> {
        list.and_then(Json::as_array)
            .into_iter()
            .flatten()
            .map(|item| (item["name"].as_str().unwrap_or_default(), item))
            .collect()
    }
    if let Take::This(one) = three(old, mine, theirs) {
        return Some(one.cloned().unwrap_or(Json::Array(Vec::new())));
    }
    let (old, mine, theirs) = (items(old), items(mine), items(theirs));
    let find = |list: &[(&str, &Json)], name: &str| {
        list.iter()
            .find(|(own, _)| *own == name)
            .map(|(_, item)| (*item).clone())
    };
    let new = theirs
        .iter()
        .filter(|(name, _)| !mine.iter().any(|(own, _)| own == name));
    let mut out = Vec::new();
    for (name, _) in mine.iter().chain(new) {
        let (o, a, z) = (find(&old, name), find(&mine, name), find(&theirs, name));
        let taken = match (three(o.as_ref(), a.as_ref(), z.as_ref()), keep) {
            (Take::This(one), _) => one.cloned(),
            (Take::Both, Some(Keep::Mine)) => a,
            (Take::Both, Some(Keep::Theirs)) => z,
            (Take::Both, None) => return None,
        };
        out.extend(taken);
    }
    Some(Json::Array(out))
}

fn page_ids(head: Option<&Json>) -> Vec<String> {
    head.and_then(|head| head["pages"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|id| id.as_str().map(str::to_string))
        .collect()
}

/// The list of the pages that are there: in my order, with new ones of the
/// others behind the page they put them after.
fn order_pages(
    head: &mut Json,
    before: Option<&Json>,
    mine: &Json,
    theirs: &Json,
    pages: &Documents,
) {
    let (old, mine, theirs) = (
        page_ids(before),
        page_ids(Some(mine)),
        page_ids(Some(theirs)),
    );
    let mut order = if mine == old { theirs.clone() } else { mine };
    for (at, id) in theirs.iter().enumerate() {
        if !order.contains(id) {
            let after = theirs[..at]
                .iter()
                .rev()
                .find_map(|id| order.iter().position(|own| own == id));
            order.insert(after.map_or(0, |at| at + 1), id.clone());
        }
    }
    order.retain(|id| pages.contains_key(&format!("pages/{id}.json")));
    let start = head["start_page"].as_str().unwrap_or_default().to_string();
    if !order.contains(&start) {
        if let Some(first) = order.first() {
            head["start_page"] = first.clone().into();
        }
    }
    head["pages"] = order.into();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::repo::Blob;
    use studio_model::document::{Node, Page, Value, Variable, VariableKind};
    use studio_model::templates;

    fn side(project: &Project) -> Snapshot {
        Snapshot {
            project: project.clone(),
            tree: Tree::new(),
        }
    }

    fn blob(id: &str) -> Blob {
        Blob {
            mode: "100644".into(),
            id: id.into(),
        }
    }

    fn start() -> Project {
        templates::template("admin").unwrap().project("Shop")
    }

    fn done(base: &Project, mine: &Project, theirs: &Project) -> Result<Combined, Vec<Conflict>> {
        combine(
            Some(&side(base)),
            &side(mine),
            &side(theirs),
            &BTreeMap::new(),
        )
        .unwrap()
    }

    #[test]
    fn translations_of_two_people_go_together() {
        let speaks = |project: &Project, texts: &[(&str, &str)]| {
            let mut project = project.clone();
            let mut language = studio_model::Language::new("id");
            for (text, other) in texts {
                language.texts.insert((*text).into(), (*other).into());
            }
            project.languages.others = vec![language];
            project
        };
        let plain = start();
        let base = speaks(&plain, &[("Name", "Nama")]);
        let mine = speaks(&plain, &[("Name", "Nama"), ("Save", "Simpan")]);
        let mut theirs = speaks(&plain, &[("Name", "Nama"), ("Delete", "Hapus")]);
        theirs
            .languages
            .others
            .push(studio_model::Language::new("fr"));
        let both = done(&base, &mine, &theirs).unwrap().project;
        let codes = both.languages.codes();
        assert!(codes.contains(&"id") && codes.contains(&"fr"), "{codes:?}");
        let id = both.languages.other("id").unwrap();
        for (text, other) in [("Name", "Nama"), ("Save", "Simpan"), ("Delete", "Hapus")] {
            assert_eq!(id.translation(text), Some(other));
        }

        // The same text in two ways: somebody has to decide.
        let theirs = speaks(&plain, &[("Name", "Nama"), ("Save", "Rekam")]);
        let open = done(&base, &mine, &theirs).unwrap_err();
        assert_eq!(open.len(), 1);
        assert!(open[0].title.starts_with("Translations into"));
        let keep = BTreeMap::from([(open[0].key.clone(), Keep::Theirs)]);
        let (one, two, three) = (side(&base), side(&mine), side(&theirs));
        let both = combine(Some(&one), &two, &three, &keep).unwrap().unwrap();
        let id = both.project.languages.other("id").unwrap();
        assert_eq!(id.translation("Save"), Some("Rekam"));
    }

    #[test]
    fn work_on_different_pages_goes_together() {
        let base = start();
        let (mut mine, mut theirs) = (base.clone(), base.clone());
        mine.pages[0].name = "Welcome".into();
        mine.name = "My shop".into();
        mine.variables
            .push(Variable::new("mine", VariableKind::Text));
        theirs.pages[1].root.children.push(Node {
            id: "zz9999".into(),
            name: "extra".into(),
            ..Node::new("button")
        });
        theirs
            .variables
            .push(Variable::new("theirs", VariableKind::Number));
        let mut page = Page::new("suppliers", "Suppliers");
        page.root.id = "yy9999".into();
        theirs.pages.insert(1, page);
        let both = done(&base, &mine, &theirs).unwrap().project;
        assert_eq!(both.name, "My shop");
        assert_eq!(both.pages[0].name, "Welcome");
        assert_eq!(both.pages[1].id, "suppliers");
        assert_eq!(both.pages[2], theirs.pages[2]);
        for name in ["mine", "theirs"] {
            assert!(both.variables.iter().any(|v| v.name == name), "{name}");
        }
    }

    #[test]
    fn the_same_page_is_a_question_and_the_answer_counts() {
        let base = start();
        let (mut mine, mut theirs) = (base.clone(), base.clone());
        mine.pages[0].name = "Welcome".into();
        theirs.pages[0].name = "Start".into();
        theirs.pages[1].in_menu = !theirs.pages[1].in_menu;
        let open = done(&base, &mine, &theirs).unwrap_err();
        assert_eq!(open.len(), 1);
        assert!(!open[0].mine.is_empty() && !open[0].theirs.is_empty());
        for (keep, name) in [(Keep::Mine, "Welcome"), (Keep::Theirs, "Start")] {
            let answers = BTreeMap::from([(open[0].key.clone(), keep)]);
            let both = combine(Some(&side(&base)), &side(&mine), &side(&theirs), &answers)
                .unwrap()
                .unwrap();
            assert_eq!(both.project.pages[0].name, name);
            // What is not in question is taken over either way.
            assert_eq!(both.project.pages[1], theirs.pages[1]);
        }
    }

    #[test]
    fn a_page_that_one_removed_and_the_other_changed_is_a_question() {
        let base = start();
        let (mut mine, mut theirs) = (base.clone(), base.clone());
        let gone = mine.pages.pop().unwrap();
        theirs.page_mut(&gone.id).unwrap().name = "Kept".into();
        let open = done(&base, &mine, &theirs).unwrap_err();
        assert_eq!(open[0].mine, ["Removed the page"]);
        let answers = BTreeMap::from([(open[0].key.clone(), Keep::Mine)]);
        let both = combine(Some(&side(&base)), &side(&mine), &side(&theirs), &answers)
            .unwrap()
            .unwrap();
        assert!(both.project.page(&gone.id).is_none());
    }

    #[test]
    fn settings_are_compared_one_by_one() {
        let base = start();
        let (mut mine, mut theirs) = (base.clone(), base.clone());
        mine.version = "2.0.0".into();
        theirs.currency = "€".into();
        let both = done(&base, &mine, &theirs).unwrap().project;
        assert_eq!(
            (both.version.as_str(), both.currency.as_str()),
            ("2.0.0", "€")
        );
        theirs.version = "3.0.0".into();
        let open = done(&base, &mine, &theirs).unwrap_err();
        assert_eq!(open[0].key, PROJECT_FILE);
        assert!(open[0].mine[0].contains("2.0.0"), "{:?}", open[0]);
        let mut a = base.clone();
        let mut z = base.clone();
        a.variables.push(Variable::new("same", VariableKind::Text));
        let mut other = Variable::new("same", VariableKind::Text);
        other.initial = Value::text("x");
        z.variables.push(other);
        assert_eq!(done(&base, &a, &z).unwrap_err()[0].key, PROJECT_FILE);
    }

    #[test]
    fn pictures_of_both_are_kept_and_a_changed_one_is_a_question() {
        let project = start();
        let (mut base, mut mine, mut theirs) = (side(&project), side(&project), side(&project));
        base.tree.insert("assets/logo.png".into(), blob("1"));
        base.tree.insert("README.md".into(), blob("r"));
        mine.tree = base.tree.clone();
        theirs.tree = base.tree.clone();
        mine.tree.insert("assets/mine.png".into(), blob("2"));
        theirs.tree.insert("assets/theirs.png".into(), blob("3"));
        theirs.tree.remove("README.md");
        let both = combine(Some(&base), &mine, &theirs, &BTreeMap::new())
            .unwrap()
            .unwrap();
        assert_eq!(both.files.len(), 3);
        mine.tree.insert("assets/logo.png".into(), blob("4"));
        theirs.tree.insert("assets/logo.png".into(), blob("5"));
        let open = combine(Some(&base), &mine, &theirs, &BTreeMap::new())
            .unwrap()
            .unwrap_err();
        assert_eq!(open[0].title, "Picture “logo.png”");
    }
}
