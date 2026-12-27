//! The languages an application speaks.
//!
//! A project is written in its main language. For every other one it has a list
//! of texts with their translations, found by the text itself: "Save" is
//! translated once, wherever it stands, and a copy of a button needs no work.
//! What is data and not words (the value of an input, the key of a record)
//! never changes with the language.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::action::{Action, Step};
use crate::catalog::{self, Editor};
use crate::document::{Extra, Node, NodeId, PageId, Project, Value};
use crate::formula;
use crate::walk::{self, Spot, TextRef};

/// The language of a project that says nothing else.
pub const USUAL: &str = "en";

/// Which languages an application speaks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Languages {
    /// The code of the language the texts of the project are written in. It
    /// also decides how numbers and dates look.
    pub main: String,
    /// On disk each one is a file of its own, `languages/<code>.json`, and
    /// `project.json` has the list of codes.
    pub others: Vec<Language>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Default for Languages {
    fn default() -> Self {
        Self {
            main: USUAL.into(),
            others: Vec::new(),
            extra: Extra::new(),
        }
    }
}

impl Languages {
    pub fn other(&self, code: &str) -> Option<&Language> {
        self.others.iter().find(|language| language.code == code)
    }

    /// Whether the application can be shown in this language.
    pub fn has(&self, code: &str) -> bool {
        self.main == code || self.other(code).is_some()
    }

    /// Every code, the main one first.
    pub fn codes(&self) -> Vec<&str> {
        let others = self.others.iter().map(|language| language.code.as_str());
        std::iter::once(self.main.as_str()).chain(others).collect()
    }

    /// The best one for a computer that is set to `wanted`, such as `id-ID`.
    pub fn best_for(&self, wanted: &str) -> &str {
        let wanted = wanted.replace('_', "-").to_lowercase();
        let short = wanted.split('-').next().unwrap_or_default();
        let codes = self.codes();
        let exact = codes.iter().find(|code| code.to_lowercase() == wanted);
        exact
            .or_else(|| codes.iter().find(|code| **code == short))
            .copied()
            .unwrap_or(&self.main)
    }
}

/// One more language, with its translations.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Language {
    /// Such as `id`; also the name of its file.
    pub code: String,
    /// The text of the main language, and what it is in this one.
    #[serde(default)]
    pub texts: BTreeMap<String, String>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Language {
    pub fn new(code: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            ..Self::default()
        }
    }

    pub fn translation(&self, text: &str) -> Option<&str> {
        self.texts
            .get(text)
            .map(String::as_str)
            .filter(|translated| !translated.trim().is_empty())
    }
}

/// The languages the Studio offers, with their English names. All of them are
/// written from left to right, which is what the components can do.
pub const LANGUAGES: &[(&str, &str)] = &[
    ("en", "English"),
    ("id", "Indonesian"),
    ("ms", "Malay"),
    ("de", "German"),
    ("nl", "Dutch"),
    ("fr", "French"),
    ("es", "Spanish"),
    ("pt", "Portuguese"),
    ("it", "Italian"),
];

/// The English name of a language, or its code when it is not known.
pub fn language_title(code: &str) -> &str {
    LANGUAGES
        .iter()
        .find(|(known, _)| *known == code)
        .map_or(code, |(_, title)| title)
}

/// Whether a code can be the name of a file: small letters, digits and `-`.
pub fn is_language_code(code: &str) -> bool {
    (2..=12).contains(&code.len())
        && code.starts_with(|c: char| c.is_ascii_lowercase())
        && !code.ends_with('-')
        && code
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// A text people read, and the first place it stands at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    pub text: String,
    pub page: Option<PageId>,
    pub node: Option<NodeId>,
    pub spot: Spot,
}

/// Where a text stands, while the project is walked through.
struct At<'a> {
    page: Option<&'a str>,
    node: Option<&'a str>,
    spot: Spot,
    /// It is also a value formulas compare with, as the options of a menu are.
    /// Only what is shown may change.
    is_value: bool,
}

/// Whether there is something to translate: numbers, signs and formulas on
/// their own say the same in every language.
pub fn has_words(text: &str) -> bool {
    match formula::parse_template(text) {
        Ok(parts) => parts.iter().any(|part| match part {
            formula::TemplatePart::Text(text) => text.contains(char::is_alphabetic),
            formula::TemplatePart::Formula(_) => false,
        }),
        Err(_) => text.contains(char::is_alphabetic),
    }
}

/// Settings that hold a text, but none for people to read.
pub fn is_technical(kind: &str, key: &str) -> bool {
    matches!(key, "url" | "min" | "max")
        || catalog::component(kind).is_some_and(|spec| spec.value_prop == Some(key))
}

type Visit<'v> = dyn FnMut(&At<'_>, &mut String) + 'v;

fn each_text(project: &mut Project, visit: &mut Visit<'_>) {
    if let Some(title) = &mut project.window.title {
        let at = At {
            page: None,
            node: None,
            spot: Spot::Whole,
            is_value: false,
        };
        visit(&at, title);
    }
    for page in &mut project.pages {
        let id = page.id.clone();
        let at = |spot: Spot| At {
            page: Some(&id),
            node: None,
            spot,
            is_value: false,
        };
        visit(&at(Spot::Whole), &mut page.name);
        in_actions(&mut page.on_open, &at(Spot::Event("on_open".into())), visit);
        in_node(&mut page.root, &id, visit);
    }
}

fn in_node(node: &mut Node, page: &str, visit: &mut Visit<'_>) {
    let (id, kind) = (node.id.clone(), node.kind.clone());
    let at = |spot: Spot, is_value: bool| At {
        page: Some(page),
        node: Some(&id),
        spot,
        is_value,
    };
    let props = catalog::component(&kind).map_or(&[][..], |spec| spec.props);
    for prop in props.iter().filter(|prop| !is_technical(&kind, prop.key)) {
        let place = at(
            Spot::Prop(prop.key.into()),
            matches!(prop.editor, Editor::Options),
        );
        match prop.editor {
            Editor::Text | Editor::LongText => match node.props.get_mut(prop.key) {
                Some(Value::Text(text)) => visit(&place, text),
                Some(_) => {}
                // What the catalog says is not in the project, but on the
                // screen it is.
                None => {
                    if let Some(usual) = prop.default.as_text().filter(|text| !text.is_empty()) {
                        let mut text = usual.to_string();
                        visit(&place, &mut text);
                        if text != usual {
                            node.props.insert(prop.key.into(), Value::Text(text));
                        }
                    }
                }
            },
            Editor::Options if prop.key != "extensions" => {
                if let Some(Value::List(items)) = node.props.get_mut(prop.key) {
                    for item in items {
                        if let Value::Text(text) = item {
                            visit(&place, text);
                        }
                    }
                }
            }
            Editor::Columns | Editor::Series => {
                if let Some(Value::List(items)) = node.props.get_mut(prop.key) {
                    for item in items {
                        if let Value::Record(fields) = item {
                            if let Some(Value::Text(text)) = fields.get_mut("title") {
                                visit(&place, text);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    for (key, actions) in &mut node.events {
        in_actions(actions, &at(Spot::Event(key.clone()), false), visit);
    }
    for child in &mut node.children {
        in_node(child, page, visit);
    }
}

/// Only what an action says to a person. What it stores or sends is data.
fn in_actions(actions: &mut [Action], at: &At<'_>, visit: &mut Visit<'_>) {
    for action in actions {
        action.walk_mut(&mut |action| match &mut action.step {
            Step::ShowMessage {
                text: Value::Text(text),
                ..
            } => visit(at, text),
            Step::Confirm {
                title,
                text,
                confirm_label,
                cancel_label,
                ..
            } => {
                for value in [title, text] {
                    if let Value::Text(text) = value {
                        visit(at, text);
                    }
                }
                visit(at, confirm_label);
                visit(at, cancel_label);
            }
            _ => {}
        });
    }
}

/// Every text people read, once, in the order of the pages.
pub fn texts(project: &Project) -> Vec<Said> {
    let mut seen = HashSet::new();
    all_texts(project)
        .into_iter()
        .filter(|said| has_words(&said.text) && seen.insert(said.text.clone()))
        .collect()
}

/// The same with every place, also of texts without words.
fn all_texts(project: &Project) -> Vec<Said> {
    let mut found = Vec::new();
    each_text(&mut project.clone(), &mut |at, text| {
        found.push(Said {
            text: text.clone(),
            page: at.page.map(str::to_string),
            node: at.node.map(str::to_string),
            spot: at.spot.clone(),
        });
    });
    found
}

/// The texts without a translation, in the order of the pages.
pub fn untranslated(project: &Project, code: &str) -> Vec<Said> {
    let Some(language) = project.languages.other(code) else {
        return Vec::new();
    };
    let mut texts = texts(project);
    texts.retain(|said| language.translation(&said.text).is_none());
    texts
}

impl Project {
    /// The project as it is shown in one of its languages: a copy with the
    /// translated texts, and with that language as the main one. What has no
    /// translation stays as it is. Options keep their text, because formulas
    /// compare with it; show them with [`Project::shown`].
    ///
    /// The copy is for showing only. Never edit or save it.
    pub fn in_language(&self, code: &str) -> Project {
        let mut shown = self.clone();
        let Some(language) = self.languages.other(code) else {
            return shown;
        };
        each_text(&mut shown, &mut |at, text| {
            if let Some(translated) = language.translation(text).filter(|_| !at.is_value) {
                *text = translated.to_string();
            }
        });
        shown.languages.main = code.into();
        shown
    }

    /// The words for an option in the language that is shown.
    pub fn shown<'a>(&'a self, text: &'a str) -> &'a str {
        // Only a copy of `in_language` has its main language also in the list.
        self.languages
            .other(&self.languages.main)
            .and_then(|language| language.translation(text))
            .unwrap_or(text)
    }
}

/// Lets the translations follow texts that changed from `before` to `after`:
/// a corrected mistake in the main language must not cost a translation, and a
/// renamed variable has its new name in every language.
pub(crate) fn follow(before: &Project, after: &mut Project, renamed: &HashMap<String, String>) {
    let (old, new) = (all_texts(before), all_texts(after));
    if old.len() != new.len() {
        return;
    }
    let used: HashSet<&str> = new.iter().map(|said| said.text.as_str()).collect();
    let changed: Vec<(&str, &str)> = old
        .iter()
        .zip(&new)
        .filter(|(old, new)| old.text != new.text)
        .map(|(old, new)| (old.text.as_str(), new.text.as_str()))
        .collect();
    for language in &mut after.languages.others {
        for (old, new) in &changed {
            let Some(translated) = language.texts.get(*old).cloned() else {
                continue;
            };
            // Another place still says the old text, so only a rename, which
            // is not a change of the words, takes the translation along.
            if !used.contains(old) {
                language.texts.remove(*old);
            } else if renamed.is_empty() {
                continue;
            }
            let mut translated = translated;
            if !renamed.is_empty() {
                let place = walk::TextPlace {
                    node: None,
                    spot: Spot::Whole,
                    per_row: false,
                    in_action: false,
                };
                walk::renamer(renamed)(&place, TextRef::Template(&mut translated));
            }
            if !new.trim().is_empty() {
                language
                    .texts
                    .entry((*new).to_string())
                    .or_insert(translated);
            }
        }
    }
}

/// What is wrong with a translation, in words for the user.
pub fn translation_defect(text: &str, translated: &str) -> Option<String> {
    if translated.trim().is_empty() {
        return None;
    }
    if let Err(error) = formula::parse_template(translated) {
        return Some(error.message);
    }
    let known = names_in(text);
    let other = names_in(translated)
        .into_iter()
        .find(|name| !known.contains(name))?;
    Some(format!(
        "“{other}” is not in the original text. Keep what is in braces as it is."
    ))
}

/// The names the formulas in a text begin with.
fn names_in(text: &str) -> Vec<String> {
    let found = std::cell::RefCell::new(Vec::new());
    formula::rename_roots_in_text(text, &|name| {
        found.borrow_mut().push(name.to_string());
        None
    });
    found.into_inner()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::{Edit, Editor};

    fn project() -> Project {
        let mut project = Project::new("Shop");
        let mut save = Node::new("button");
        (save.id, save.name) = ("save".into(), "save".into());
        save.props.insert("label".into(), Value::text("Save"));
        save.events.insert(
            "click".into(),
            vec![Step::ShowMessage {
                text: Value::text("Hello {customer}"),
                tone: Default::default(),
            }
            .into()],
        );
        let mut state = Node::new("select");
        (state.id, state.name) = ("state".into(), "state".into());
        state.props.insert("label".into(), Value::text("State"));
        state.props.insert(
            "options".into(),
            Value::List(vec![Value::text("Paid"), Value::text("Open")]),
        );
        let mut plain = Node::new("button");
        (plain.id, plain.name) = ("plain".into(), "plain".into());
        project.pages[0].root.children = vec![save, state, plain];
        project
            .variables
            .push(crate::Variable::new("customer", crate::VariableKind::Text));
        let mut indonesian = Language::new("id");
        for (from, to) in [
            ("Save", "Simpan"),
            ("Hello {customer}", "Halo {customer}"),
            ("Paid", "Lunas"),
            ("Home", "Beranda"),
            ("Button", "Tombol"),
        ] {
            indonesian.texts.insert(from.into(), to.into());
        }
        project.languages.others.push(indonesian);
        project
    }

    fn prop(project: &Project, node: &str, key: &str) -> Value {
        project.node(node).unwrap().1.prop(key)
    }

    #[test]
    fn a_project_is_shown_in_another_language() {
        let project = project();
        let shown = project.in_language("id");
        assert_eq!(shown.pages[0].name, "Beranda");
        assert_eq!(prop(&shown, "save", "label"), Value::text("Simpan"));
        assert_eq!(
            prop(&shown, "plain", "label"),
            Value::text("Tombol"),
            "the text of the catalog as well"
        );
        assert_eq!(
            prop(&shown, "state", "label"),
            Value::text("State"),
            "without a translation it stays"
        );
        assert_eq!(
            prop(&shown, "state", "options"),
            prop(&project, "state", "options"),
            "formulas compare with these"
        );
        assert_eq!(shown.shown("Paid"), "Lunas");
        assert_eq!(project.shown("Paid"), "Paid");
        assert_eq!(shown.languages.main, "id");
        assert_eq!(project.in_language("xx"), project);
    }

    #[test]
    fn what_is_missing_is_known() {
        let missing: Vec<String> = untranslated(&project(), "id")
            .into_iter()
            .map(|said| said.text)
            .collect();
        assert_eq!(missing, ["State", "Open"]);
        assert!(!has_words("{total} %"));
        assert!(has_words("{total} rows"));
    }

    #[test]
    fn a_translation_follows_its_text() {
        let mut editor = Editor::new(project());
        let label = |text: &str| Edit::SetProp {
            page: "home".into(),
            node: "save".into(),
            key: "label".into(),
            value: Value::text(text),
        };
        for text in ["Save i", "Save it"] {
            editor.apply(label(text)).unwrap();
        }
        let shown = editor.project().in_language("id");
        assert_eq!(prop(&shown, "save", "label"), Value::text("Simpan"));
        assert!(!editor.project().languages.others[0]
            .texts
            .contains_key("Save"));
        assert!(editor.undo(), "typing is one step");
        assert_eq!(*editor.project(), project());

        editor
            .apply(Edit::RenameVariable {
                from: "customer".into(),
                to: "client".into(),
            })
            .unwrap();
        let texts = &editor.project().languages.others[0].texts;
        assert_eq!(texts["Hello {client}"], "Halo {client}");
        assert!(!texts.contains_key("Hello {customer}"));
    }

    #[test]
    fn a_translation_keeps_its_formulas() {
        assert_eq!(translation_defect("Hello {name}", "Halo {name}"), None);
        let wrong = translation_defect("Hello {name}", "Halo {nama}").unwrap();
        assert!(wrong.contains("nama"), "{wrong}");
        assert!(translation_defect("Hello {name}", "Halo {name").is_some());
    }

    #[test]
    fn the_language_of_the_computer_is_found() {
        let languages = project().languages;
        for (computer, best) in [
            ("id-ID", "id"),
            ("id_ID", "id"),
            ("en-GB", "en"),
            ("ja", "en"),
        ] {
            assert_eq!(languages.best_for(computer), best);
        }
        assert!(is_language_code("pt-br"));
        for bad in ["", "e", "EN", "../x", "en-"] {
            assert!(!is_language_code(bad), "{bad}");
        }
    }
}
