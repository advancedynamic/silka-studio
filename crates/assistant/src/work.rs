//! The steps a model writes, carried out one after the other on a copy of the
//! project. Everything ends up as [`Edit`]s, so the same change can be made to
//! the real project later.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde_json::{Map, Value as Json};
use studio_model::names::clean_name;
use studio_model::{
    check, style, Appearance, Edit, Editor, Field, Layout, Navigation, Node, NodeId, Page, PageId,
    PageSettings, Preset, Problem, Project, ProjectSettings, PropSpec, Severity, Step,
};

use crate::acts::named;
use crate::build::{icon, listed, short, titled};
use crate::data::Facts;
use crate::safety;
use crate::words::Words;

/// The steps, in the order they are explained to the model.
pub(crate) const STEPS: [&str; 19] = [
    "add_table",
    "change_table",
    "remove_table",
    "records_page",
    "add_page",
    "change_page",
    "remove_page",
    "add",
    "change",
    "remove",
    "move",
    "add_filter",
    "app",
    "add_variable",
    "remove_variable",
    "add_web_service",
    "add_database",
    "rename_table",
    "rename_variable",
];

/// Actions wait until every page and dialog exists.
pub(crate) struct Pending {
    pub page: PageId,
    /// `None` for the actions of the page itself.
    pub node: Option<NodeId>,
    pub event: String,
    pub json: Json,
}

pub(crate) struct Work {
    before: Project,
    editor: Editor,
    edits: Vec<Edit>,
    /// The page the user looks at.
    page: Option<PageId>,
    pub(crate) ids: HashSet<NodeId>,
    pub(crate) made_pages: BTreeSet<PageId>,
    pub(crate) made_sources: BTreeSet<String>,
    pub(crate) known: BTreeMap<(String, String), Facts>,
    pub(crate) singular: BTreeMap<String, String>,
    pub(crate) words: Words,
    pub(crate) pending: Vec<Pending>,
    pub(crate) later: Vec<(&'static PropSpec, Json)>,
    /// New fields of tables that are shown somewhere already. They are added
    /// there at the end, unless that was done by then.
    pub(crate) new_fields: Vec<(String, Field)>,
    /// Where the work is, for the texts of `fix`.
    pub(crate) at: String,
    fixes: Vec<String>,
    notes: Vec<String>,
}

/// What came of a list of steps.
#[derive(Debug, Default)]
pub(crate) struct Outcome {
    /// For the user, in plain words.
    pub done: Vec<String>,
    /// For the model: what it has to do again.
    pub fixes: Vec<String>,
    pub notes: Vec<String>,
}

impl Work {
    pub fn new(project: &Project, page: Option<&PageId>) -> Self {
        let mut ids = HashSet::new();
        for page in &project.pages {
            page.root.walk(&mut |node| {
                ids.insert(node.id.clone());
            });
        }
        Self {
            before: project.clone(),
            editor: Editor::new(project.clone()),
            edits: Vec::new(),
            page: page.cloned(),
            ids,
            made_pages: BTreeSet::new(),
            made_sources: BTreeSet::new(),
            known: BTreeMap::new(),
            singular: BTreeMap::new(),
            words: Words::default(),
            pending: Vec::new(),
            later: Vec::new(),
            new_fields: Vec::new(),
            at: String::new(),
            fixes: Vec::new(),
            notes: Vec::new(),
        }
    }

    /// Goes on from a proposal that was not accepted yet. `false` when it does
    /// not fit the project any more.
    pub fn go_on(&mut self, draft: &[Edit]) -> bool {
        if draft.is_empty() {
            return true;
        }
        if self.apply("Go on", draft.to_vec()).is_err() {
            return false;
        }
        let project = self.editor.project();
        for page in &project.pages {
            if self.before.page(&page.id).is_none() {
                self.made_pages.insert(page.id.clone());
            }
            page.root.walk(&mut |node| {
                self.ids.insert(node.id.clone());
            });
        }
        for source in &project.sources {
            if self.before.source(&source.name).is_none() {
                self.made_sources.insert(source.name.clone());
            }
        }
        true
    }

    pub fn project(&self) -> &Project {
        self.editor.project()
    }

    pub fn before(&self) -> &Project {
        &self.before
    }

    pub fn into_edits(self) -> Vec<Edit> {
        self.edits
    }

    pub fn has_edits(&self) -> bool {
        !self.edits.is_empty()
    }

    pub(crate) fn apply(&mut self, label: &str, edits: Vec<Edit>) -> Result<(), String> {
        self.editor
            .apply_all(label, edits.clone())
            .map_err(|error| error.to_string())?;
        self.edits.extend(edits);
        Ok(())
    }

    /// Something the model has to do again.
    pub(crate) fn fix(&mut self, text: impl Into<String>) {
        let text = text.into();
        let text = match self.at.is_empty() {
            true => text,
            false => format!("{}: {text}", self.at),
        };
        if !self.fixes.contains(&text) {
            self.fixes.push(text);
        }
    }

    /// Something it only has to know.
    pub(crate) fn note(&mut self, text: impl Into<String>) {
        let text = text.into();
        if !self.notes.contains(&text) {
            self.notes.push(text);
        }
    }

    /// Carries out `{"steps": [..]}`, or a list of steps, or a single one.
    pub fn run(&mut self, json: &Json, on: &mut dyn FnMut(&str)) -> Outcome {
        if let Some(language) = text_in(json, &["language"]) {
            if let Some(words) = Words::of(language) {
                self.words = words;
            }
        }
        if let Some(texts) = json.get("texts").and_then(Json::as_object) {
            self.words.take(texts);
        }
        let parsed;
        let steps = match json.get("steps").unwrap_or(json) {
            // Written as a text with JSON in it.
            Json::String(text) => {
                parsed = crate::json::read(text)
                    .map(|loose| loose.json)
                    .unwrap_or_default();
                parsed.get("steps").unwrap_or(&parsed)
            }
            other => other,
        };
        let one;
        let steps = match steps {
            Json::Array(steps) => &steps[..],
            Json::Object(_) => {
                one = [steps.clone()];
                &one[..]
            }
            _ => &[],
        };
        if steps.is_empty() {
            self.fix("there are no steps. Give \"steps\": [{\"do\": ..}, ..].");
        }
        let mut order: Vec<(usize, &Json)> = steps.iter().enumerate().collect();
        // Pages show tables, so the tables have to be there first.
        order.sort_by_key(|(_, step)| !brings_data(step));
        let mut done = Vec::new();
        for (index, step) in order {
            let word = word_of(step);
            self.at = format!("step {} ({word})", index + 1);
            match self.step(&word, step) {
                Ok(text) => {
                    on(&text);
                    done.push(text);
                }
                Err(why) => self.fix(format!("not done: {why}")),
            }
        }
        self.at.clear();
        self.finish_events();
        for (source, field) in std::mem::take(&mut self.new_fields) {
            if let Err(why) = self.show_field(&source, &field) {
                self.fix(why);
            }
        }
        Outcome {
            done,
            fixes: std::mem::take(&mut self.fixes),
            notes: std::mem::take(&mut self.notes),
        }
    }

    fn step(&mut self, word: &str, json: &Json) -> Result<String, String> {
        let Json::Object(map) = json else {
            return Err("a step is an object with \"do\".".into());
        };
        match word {
            "add_table" | "create_table" => self.add_table(map),
            "change_table" | "update_table" => self.change_table(map),
            "remove_table" | "delete_table" => self.remove_table(map),
            "records_page" | "add_records_page" => self.records_page(map),
            "add_page" | "create_page" => self.add_page(map),
            "change_page" | "update_page" => {
                let page = self.page_of(map)?;
                self.page_settings(&page, map)?;
                Ok(format!("Changed the page “{}”", self.page_title(&page)))
            }
            "remove_page" | "delete_page" => {
                let page = self.page_of(map)?;
                let title = self.page_title(&page);
                self.apply("Remove the page", vec![Edit::RemovePage { page }])?;
                Ok(format!("Removed the page “{title}”"))
            }
            "add" | "add_component" | "add_components" | "insert" => self.add(map),
            "change" | "change_component" | "update" | "set" => self.change(map),
            "remove" | "remove_component" | "delete" => self.remove(map),
            "move" | "move_component" => self.move_it(map),
            "add_filter" => self.add_filter(map),
            "app" | "change_app" | "app_settings" => self.app(map),
            "add_variable" | "change_variable" => self.add_variable(map),
            "remove_variable" => self.remove_variable(map),
            "add_web_service" => self.add_web_service(map),
            "add_database" => self.add_database(map),
            "rename_table" | "rename_variable" => {
                let text = |keys: &[&str]| keys.iter().find_map(|key| map.get(*key)?.as_str());
                let from = clean_name(text(&["from", "name"]).unwrap_or_default());
                let to = clean_name(text(&["to", "new_name"]).unwrap_or_default());
                self.apply(
                    "Rename",
                    vec![match word == "rename_table" {
                        true => Edit::RenameSource {
                            from: from.clone(),
                            to: to.clone(),
                        },
                        false => Edit::RenameVariable {
                            from: from.clone(),
                            to: to.clone(),
                        },
                    }],
                )?;
                Ok(format!("Renamed “{from}” to “{to}”"))
            }
            "" => Err(format!("it has no \"do\": {}", short(json))),
            _ => Err(format!(
                "there is no such step. Use one of: {}.",
                STEPS.join(", ")
            )),
        }
    }

    pub(crate) fn page_title(&self, id: &str) -> String {
        self.project()
            .page(id)
            .map(|page| page.name.clone())
            .unwrap_or_default()
    }

    /// The id of a page by its id or title.
    pub(crate) fn page_named(&self, name: &str) -> Result<PageId, String> {
        let pages = &self.project().pages;
        let clean = clean_name(name);
        let found = pages.iter().find(|page| page.id == name).or_else(|| {
            pages
                .iter()
                .find(|page| clean_name(&page.id) == clean || clean_name(&page.name) == clean)
        });
        if let Some(page) = found {
            return Ok(page.id.clone());
        }
        let ids: Vec<&str> = pages.iter().map(|page| page.id.as_str()).collect();
        Err(format!(
            "there is no page “{name}”. Pages: {}.",
            listed(&ids)
        ))
    }

    pub(crate) fn page_of(&self, map: &Map<String, Json>) -> Result<PageId, String> {
        match map.get("page").and_then(Json::as_str) {
            Some(name) => self.page_named(name),
            None => {
                let open = self
                    .page
                    .as_deref()
                    .and_then(|page| self.project().page(page));
                match open.or(self.project().pages.first()) {
                    Some(page) => Ok(page.id.clone()),
                    None => Err("say which \"page\".".into()),
                }
            }
        }
    }

    /// A component by its name: on the page that was said, else wherever it is.
    pub(crate) fn component_of(
        &self,
        map: &Map<String, Json>,
        keys: &[&str],
    ) -> Result<(PageId, Node), String> {
        let name = keys
            .iter()
            .find_map(|key| map.get(*key)?.as_str())
            .ok_or(format!("say which component with \"{}\".", keys[0]))?;
        let page = self.page_of(map)?;
        let mut pages: Vec<&Page> = self.project().pages.iter().collect();
        pages.sort_by_key(|one| one.id != page);
        if map.get("page").is_some() {
            pages.truncate(1);
        }
        let clean = clean_name(name);
        for one in &pages {
            let found = one.root.find(name).or_else(|| named(&one.root, &clean));
            if let Some(node) = found {
                return Ok((one.id.clone(), node.clone()));
            }
        }
        let mut names = Vec::new();
        if let Some(page) = pages.first() {
            page.root.walk(&mut |node| names.push(node.name.as_str()));
        }
        names.truncate(60);
        Err(format!(
            "there is no component “{name}” on the page `{page}`. Components there: {}.",
            listed(&names)
        ))
    }

    fn add_page(&mut self, map: &Map<String, Json>) -> Result<String, String> {
        let text = |key: &str| map.get(key).and_then(Json::as_str);
        let title = text("title")
            .or(text("name"))
            .or(text("page"))
            .unwrap_or_default()
            .trim();
        if title.is_empty() {
            return Err("a page needs a \"title\".".into());
        }
        let wanted = studio_model::paths::page_id_from(title);
        let mut id = wanted.clone();
        let mut number = 2;
        while self
            .project()
            .page(&id)
            .is_some_and(|page| clean_name(&page.name) != clean_name(title))
        {
            id = format!("{wanted}-{number}");
            number += 1;
        }
        // The names of a page that is about to be filled again are free.
        let mut site = self.site("");
        site.page.clone_from(&id);
        let mut page = Page::new(id, title);
        page.icon = text("icon").and_then(icon).map(str::to_string);
        let content = ["content", "children", "components"]
            .iter()
            .find_map(|key| map.get(*key));
        page.root.children = self.components(&mut site, content.unwrap_or(&Json::Null), "page");
        page.root.children.append(&mut site.dialogs);
        let count = page.root.children.len();
        self.put_page(page, map)?;
        if count == 0 {
            self.fix("the page is empty: give it \"content\".");
        }
        Ok(format!("Added the page “{title}”"))
    }

    /// The settings of a page and its place in the menu.
    pub(crate) fn page_settings(
        &mut self,
        id: &str,
        map: &Map<String, Json>,
    ) -> Result<(), String> {
        let page = self.project().page(id).ok_or("the page is gone.")?.clone();
        let mut settings = PageSettings::of(&page);
        if let Some(title) = map.get("title").and_then(Json::as_str) {
            settings.name = title.trim().into();
        }
        if let Some(word) = map.get("icon").and_then(Json::as_str) {
            settings.icon = icon(word).map(str::to_string);
        }
        if let Some(menu) = map.get("menu").and_then(Json::as_bool) {
            settings.in_menu = menu;
        }
        if settings != PageSettings::of(&page) {
            self.apply(
                "Change the page",
                vec![Edit::UpdatePage {
                    page: id.into(),
                    settings,
                }],
            )?;
        }
        let mut layout = Map::new();
        for key in [
            "padding",
            "gap",
            "align",
            "justify",
            "background",
            "max_width",
        ] {
            if let Some(value) = map.get(key) {
                layout.insert(key.into(), value.clone());
            }
        }
        if !layout.is_empty() {
            let mut root = page.root.clone();
            let site = self.site(id);
            self.settings(&site, &mut root, layout);
            self.set_layout(id, &page.root, root.layout)?;
        }
        if map.get("start").and_then(Json::as_bool) == Some(true) {
            let mut settings = ProjectSettings::of(self.project());
            settings.start_page = id.into();
            self.apply(
                "Choose the start page",
                vec![Edit::UpdateProject {
                    settings: Box::new(settings),
                }],
            )?;
        }
        if let Some(actions) = map.get("on_open") {
            self.pending.push(Pending {
                page: id.into(),
                node: None,
                event: "open".into(),
                json: actions.clone(),
            });
        }
        Ok(())
    }

    fn set_layout(&mut self, page: &str, node: &Node, layout: Layout) -> Result<(), String> {
        if layout == node.layout {
            return Ok(());
        }
        self.apply(
            "Change the layout",
            vec![Edit::SetLayout {
                page: page.into(),
                node: node.id.clone(),
                layout,
            }],
        )
    }

    /// Where something goes: `to`, `after` or `before` a component.
    fn target(&self, map: &Map<String, Json>) -> Result<(PageId, NodeId, usize), String> {
        for (key, more) in [("after", 1), ("before", 0)] {
            if map.get(key).is_some_and(|value| !value.is_null()) {
                let (page, node) = self.component_of(map, &[key])?;
                let root = &self.project().page(&page).ok_or("the page is gone.")?.root;
                let (parent, index) = root
                    .parent_of(&node.id)
                    .ok_or("nothing can be next to the page; use \"to\".")?;
                return Ok((page, parent.id.clone(), index + more));
            }
        }
        if map.get("to").is_some_and(|value| !value.is_null()) {
            let (page, node) = self.component_of(map, &["to"])?;
            return Ok((page, node.id.clone(), end_of(&node)));
        }
        let page = self.page_of(map)?;
        let root = &self.project().page(&page).ok_or("the page is gone.")?.root;
        Ok((page.clone(), root.id.clone(), end_of(root)))
    }

    fn add(&mut self, map: &Map<String, Json>) -> Result<String, String> {
        let (page, parent, index) = self.target(map)?;
        let kind = {
            let page = self.project().page(&page).ok_or("the page is gone.")?;
            page.root
                .find(&parent)
                .map(|node| node.kind.clone())
                .unwrap_or_default()
        };
        let content = ["content", "component", "components", "children"]
            .iter()
            .find_map(|key| map.get(*key))
            .ok_or("say what to add with \"content\": [..].")?;
        let mut site = self.site(&page);
        let nodes = self.components(&mut site, content, &kind);
        if nodes.is_empty() && site.dialogs.is_empty() {
            return Err("there was nothing to add.".into());
        }
        let names: Vec<String> = nodes
            .iter()
            .chain(&site.dialogs)
            .map(|node| format!("“{}”", plain_name(node)))
            .collect();
        let mut edits: Vec<Edit> = Vec::new();
        for (at, node) in nodes.into_iter().enumerate() {
            edits.push(Edit::InsertNode {
                page: page.clone(),
                parent: parent.clone(),
                index: index + at,
                node,
            });
        }
        let root = &self.project().page(&page).ok_or("the page is gone.")?.root;
        for node in site.dialogs {
            edits.push(Edit::InsertNode {
                page: page.clone(),
                parent: root.id.clone(),
                index: usize::MAX,
                node,
            });
        }
        self.apply("Add components", edits)?;
        Ok(format!(
            "Added {} to the page “{}”",
            names.join(", "),
            self.page_title(&page)
        ))
    }

    fn change(&mut self, map: &Map<String, Json>) -> Result<String, String> {
        let (page, node) = self.component_of(map, &["name", "component"])?;
        let mut set = match map.get("set") {
            Some(Json::Object(set)) => set.clone(),
            // Written without `set`: what is left are the settings.
            _ => {
                let mut rest = map.clone();
                for key in ["do", "page", "name", "component", "set"] {
                    rest.remove(key);
                }
                rest
            }
        };
        if set.is_empty() {
            return Err("say what to change with \"set\": {..}.".into());
        }
        let mut node = node;
        let new_name = set
            .remove("name")
            .and_then(|name| name.as_str().map(clean_name));
        let new_kind = set.get("is").and_then(Json::as_str).map(clean_name);
        if new_kind.as_deref() == Some(node.kind.as_str()) {
            set.remove("is");
        } else if new_kind.is_some() {
            return self.replace(&page, &node, set);
        }
        let children = ["children", "content"].iter().find_map(|key| {
            let spec = studio_model::component(&node.kind)?;
            (spec.is_container() && spec.prop(key).is_none()).then(|| set.remove(*key))?
        });
        let old = node.clone();
        let mut site = self.site(&page);
        self.settings(&site, &mut node, set);
        let mut edits = Vec::new();
        let place = || (page.clone(), node.id.clone());
        for (key, value) in &node.props {
            if old.props.get(key) != Some(value) {
                let (page, node) = place();
                edits.push(Edit::SetProp {
                    page,
                    node,
                    key: key.clone(),
                    value: value.clone(),
                });
            }
        }
        for key in old.props.keys() {
            if !node.props.contains_key(key) {
                let (page, node) = place();
                edits.push(Edit::ClearProp {
                    page,
                    node,
                    key: key.clone(),
                });
            }
        }
        if node.layout != old.layout {
            let (page, id) = place();
            edits.push(Edit::SetLayout {
                page,
                node: id,
                layout: node.layout.clone(),
            });
        }
        if node.visible_when != old.visible_when {
            let (page, id) = place();
            edits.push(Edit::SetVisibleWhen {
                page,
                node: id,
                when: node.visible_when.clone(),
            });
        }
        if node.enabled_when != old.enabled_when {
            let (page, id) = place();
            edits.push(Edit::SetEnabledWhen {
                page,
                node: id,
                when: node.enabled_when.clone(),
            });
        }
        if let Some(children) = children {
            for child in &old.children {
                child.walk(&mut |child| {
                    site.taken.remove(&child.name);
                });
                edits.push(Edit::RemoveNode {
                    page: page.clone(),
                    node: child.id.clone(),
                });
            }
            for (index, child) in self
                .components(&mut site, &children, &node.kind)
                .into_iter()
                .enumerate()
            {
                edits.push(Edit::InsertNode {
                    page: page.clone(),
                    parent: node.id.clone(),
                    index,
                    node: child,
                });
            }
        }
        if let Some(name) = new_name.filter(|name| !name.is_empty() && *name != old.name) {
            let (page, id) = place();
            edits.push(Edit::RenameNode {
                page,
                node: id,
                name,
            });
        }
        if edits.is_empty() && self.pending.is_empty() {
            return Ok(format!("“{}” is like that already", plain_name(&old)));
        }
        if !edits.is_empty() {
            self.apply("Change a component", edits)?;
        }
        Ok(format!(
            "Changed “{}” on the page “{}”",
            plain_name(&old),
            self.page_title(&page)
        ))
    }

    /// Another kind of component in the same place.
    fn replace(
        &mut self,
        page: &str,
        old: &Node,
        mut set: Map<String, Json>,
    ) -> Result<String, String> {
        let root = &self.project().page(page).ok_or("the page is gone.")?.root;
        let (parent, index) = root
            .parent_of(&old.id)
            .map(|(parent, index)| (parent.clone(), index))
            .ok_or("the page itself cannot be another component.")?;
        let mut site = self.site(page);
        old.walk(&mut |node| {
            site.taken.remove(&node.name);
        });
        set.insert("name".into(), old.name.clone().into());
        let mut node = self
            .components(&mut site, &Json::Object(set), &parent.kind)
            .pop()
            .ok_or("this cannot be put in its place.")?;
        // What the new one has as well stays as it was.
        if let Some(spec) = studio_model::component(&node.kind) {
            for (key, value) in &old.props {
                let fits = spec.prop(key).is_some_and(|prop| prop.accepts(value));
                if fits && !node.props.contains_key(key) {
                    node.props.insert(key.clone(), value.clone());
                }
            }
            for (key, actions) in &old.events {
                if spec.event(key).is_some() && !node.events.contains_key(key) {
                    node.events.insert(key.clone(), actions.clone());
                }
            }
        }
        node.visible_when = node.visible_when.or(old.visible_when.clone());
        node.enabled_when = node.enabled_when.or(old.enabled_when.clone());
        self.apply(
            "Replace a component",
            vec![
                Edit::RemoveNode {
                    page: page.into(),
                    node: old.id.clone(),
                },
                Edit::InsertNode {
                    page: page.into(),
                    parent: parent.id,
                    index,
                    node,
                },
            ],
        )?;
        Ok(format!("Replaced “{}”", plain_name(old)))
    }

    fn remove(&mut self, map: &Map<String, Json>) -> Result<String, String> {
        let names: Vec<Json> = match map
            .get("names")
            .or(map.get("name"))
            .or(map.get("component"))
        {
            Some(Json::Array(names)) => names.clone(),
            Some(name) => vec![name.clone()],
            None => return Err("say what to remove with \"name\".".into()),
        };
        let mut removed = Vec::new();
        for name in names {
            let mut one = map.clone();
            one.insert("name".into(), name);
            let (page, node) = self.component_of(&one, &["name"])?;
            self.apply(
                "Remove a component",
                vec![Edit::RemoveNode {
                    page,
                    node: node.id.clone(),
                }],
            )?;
            removed.push(format!("“{}”", plain_name(&node)));
        }
        Ok(format!("Removed {}", removed.join(", ")))
    }

    fn move_it(&mut self, map: &Map<String, Json>) -> Result<String, String> {
        let (page, node) = self.component_of(map, &["name", "component"])?;
        let mut place = map.clone();
        place.insert("page".into(), page.clone().into());
        let (_, parent, index) = self.target(&place)?;
        self.apply(
            "Move a component",
            vec![Edit::MoveNode {
                page,
                node: node.id.clone(),
                parent,
                index,
            }],
        )?;
        Ok(format!("Moved “{}”", plain_name(&node)))
    }

    fn app(&mut self, map: &Map<String, Json>) -> Result<String, String> {
        let mut settings = ProjectSettings::of(self.project());
        let text = |keys: &[&str]| keys.iter().find_map(|key| map.get(*key)?.as_str());
        if let Some(name) = text(&["name", "title"]).filter(|name| !name.trim().is_empty()) {
            settings.name = name.trim().into();
        }
        if let Some(currency) = text(&["currency"]).filter(|text| text.chars().count() <= 5) {
            settings.currency = currency.trim().into();
        }
        match text(&["navigation", "menu"]) {
            Some("sidebar") => settings.navigation = Navigation::Sidebar,
            Some("tabs" | "top") => settings.navigation = Navigation::Tabs,
            Some("none") => settings.navigation = Navigation::None,
            Some(_) => self.fix("navigation is sidebar, tabs or none."),
            None => {}
        }
        match text(&["look", "preset", "theme"]) {
            Some("cupertino") => settings.theme.preset = Preset::Cupertino,
            Some("tailwind") => settings.theme.preset = Preset::Tailwind,
            Some("dark") => settings.theme.appearance = Appearance::Dark,
            Some("light") => settings.theme.appearance = Appearance::Light,
            Some("system") => settings.theme.appearance = Appearance::System,
            _ => {}
        }
        match text(&["appearance", "mode"]) {
            Some("dark") => settings.theme.appearance = Appearance::Dark,
            Some("light") => settings.theme.appearance = Appearance::Light,
            Some("system") => settings.theme.appearance = Appearance::System,
            _ => {}
        }
        if let Some(accent) = text(&["accent", "accent_color", "color"]) {
            match style::parse_hex(accent) {
                Some(_) => settings.theme.accent = Some(accent.into()),
                None => self.fix("accent is a color such as #2563EB."),
            }
        }
        if let Some(page) = text(&["start_page", "start"]) {
            settings.start_page = self.page_named(page)?;
        }
        if settings != ProjectSettings::of(self.project()) {
            self.apply(
                "Change the application",
                vec![Edit::UpdateProject {
                    settings: Box::new(settings),
                }],
            )?;
        }
        Ok("Changed the settings of the application".into())
    }

    /// Problems of the project that were not there before, as the checker of
    /// the Studio finds them, with the names the model knows.
    pub fn problems(&self) -> Vec<Problem> {
        let old = check(&self.before);
        check(self.project())
            .into_iter()
            .filter(|problem| {
                !old.iter()
                    .any(|old| old.place == problem.place && old.message == problem.message)
            })
            .collect()
    }

    pub fn problem_text(&self, problem: &Problem) -> String {
        let mut place = Vec::new();
        if let Some(page) = &problem.place.page {
            place.push(format!("page `{page}`"));
        }
        if let Some((_, node)) = problem
            .place
            .node
            .as_ref()
            .and_then(|id| self.project().node(id))
        {
            place.push(format!("`{}`", node.name));
        }
        use studio_model::Spot;
        match &problem.place.spot {
            Spot::Prop(key) => place.push(key.clone()),
            Spot::Event(event) => place.push(format!("on_{}", event.trim_start_matches("on_"))),
            Spot::VisibleWhen => place.push("show_when".into()),
            Spot::EnabledWhen => place.push("enabled_when".into()),
            Spot::Source(name) | Spot::Variable(name) => place.push(format!("`{name}`")),
            _ => {}
        }
        format!("{}: {} {}", place.join(", "), problem.message, problem.fix)
    }

    /// What must be put right before this can be a proposal.
    pub fn refused(&self) -> Vec<String> {
        safety::refused(&self.before, self.project())
    }

    /// Things that are allowed but were probably forgotten.
    pub fn forgotten(&self) -> Vec<String> {
        let mut found = Vec::new();
        for page in &self.project().pages {
            let changed = self.before.page(&page.id) != Some(page);
            if !changed {
                continue;
            }
            if page.root.children.is_empty() && self.project().pages.len() > 1 {
                if !self.is_first_page(page) {
                    found.push(format!("the page `{}` is empty.", page.id));
                }
                continue;
            }
            let text = serde_json::to_string(page).unwrap_or_default();
            let mut opened = HashSet::new();
            page.root.walk(&mut |node| {
                for action in node.events.values().flatten() {
                    action.walk(&mut |action| {
                        if let Step::OpenDialog { dialog } = &action.step {
                            opened.insert(dialog.clone());
                        }
                    });
                }
            });
            for action in &page.on_open {
                action.walk(&mut |action| {
                    if let Step::OpenDialog { dialog } = &action.step {
                        opened.insert(dialog.clone());
                    }
                });
            }
            let old = self.before.page(&page.id);
            page.root.walk(&mut |node| {
                let is_old = old.is_some_and(|old| old.root.find(&node.id) == Some(node));
                if is_old {
                    return;
                }
                let name = &node.name;
                let quiet = |event: &str| !node.events.contains_key(event);
                match node.kind.as_str() {
                    "button" | "icon_button" if quiet("click") => {
                        found.push(format!("page `{}`: the button `{name}` has no on_click.", page.id));
                    }
                    "menu_button" if quiet("select") => {
                        found.push(format!("page `{}`: the menu `{name}` has no on_select.", page.id));
                    }
                    "dialog" if !opened.contains(&node.id) && node.prop("open").as_bool() != Some(true) => {
                        found.push(format!(
                            "page `{}`: nothing opens the dialog `{name}`; a button needs {{\"do\": \
                             \"open_dialog\", \"dialog\": \"{name}\"}}.",
                            page.id
                        ));
                    }
                    "list" | "card" | "grid" | "tabs" | "tab" if node.children.is_empty() => {
                        found.push(format!(
                            "page `{}`: there is nothing in the {} `{name}`; it needs \"children\".",
                            page.id, node.kind
                        ));
                    }
                    "line_chart" | "bar_chart" | "pie_chart" => {
                        if let Some(why) = self.repeated(node) {
                            found.push(format!("page `{}`: `{name}`: {why}", page.id));
                        }
                    }
                    kind => {
                        let input = studio_model::component(kind).is_some_and(|spec| spec.is_input());
                        let used = text.contains(&format!("{name}."))
                            || node.props.contains_key("save_to")
                            || !node.events.is_empty();
                        if input && !used {
                            found.push(format!(
                                "page `{}`: nothing uses what is entered in `{name}`.",
                                page.id
                            ));
                        }
                    }
                }
            });
        }
        found
    }

    /// A chart has one bar for every row. Rows with the same name give the
    /// same bar again and again instead of their sum.
    fn repeated(&self, chart: &Node) -> Option<String> {
        let source = chart.props.get("source")?.as_text()?;
        let field = chart.props.get("category")?.as_text()?;
        let rows = self.project().source(source)?.design_rows();
        let names: Vec<String> = rows
            .iter()
            .filter_map(|row| Some(row.get(field)?.to_text()))
            .collect();
        let different: BTreeSet<&String> = names.iter().collect();
        (different.len() < names.len()).then(|| {
            format!(
                "a chart has one bar or point for every row and adds nothing up, but several rows \
                 of `{source}` have the same {field}. Give it a table with one row for every \
                 {field}."
            )
        })
    }

    /// The empty page every new project starts with.
    fn is_first_page(&self, page: &Page) -> bool {
        self.before.pages.len() == 1
            && self.before.pages[0].id == page.id
            && self.before.pages[0].root.children.is_empty()
    }

    /// Takes away the empty page a new project starts with, when others were
    /// made instead of it.
    pub fn tidy(&mut self) {
        let Some(first) = self.before.pages.first().map(|page| page.id.clone()) else {
            return;
        };
        let empty = self
            .project()
            .page(&first)
            .is_some_and(|page| page.root.children.is_empty() && self.is_first_page(page));
        if !empty || self.project().pages.len() < 2 {
            return;
        }
        let mut edits = Vec::new();
        let project = self.project();
        if project.start_page == first {
            let next = project
                .pages
                .iter()
                .find(|page| page.id != first && page.in_menu);
            if let Some(next) = next.or(project.pages.iter().find(|page| page.id != first)) {
                let mut settings = ProjectSettings::of(project);
                settings.start_page = next.id.clone();
                edits.push(Edit::UpdateProject {
                    settings: Box::new(settings),
                });
            }
        }
        edits.push(Edit::RemovePage { page: first });
        // Something may still go there; then the page stays.
        drop(self.apply("Remove the empty page", edits));
    }

    pub fn errors(&self) -> Vec<Problem> {
        let mut problems = self.problems();
        problems.retain(|problem| problem.severity == Severity::Error);
        problems
    }
}

/// Before the dialogs, which are not a part of what is seen.
fn end_of(node: &Node) -> usize {
    match node.kind.as_str() {
        "page" => node
            .children
            .iter()
            .rposition(|child| child.kind != "dialog")
            .map_or(0, |at| at + 1),
        _ => node.children.len(),
    }
}

/// How a person would call a component.
pub(crate) fn plain_name(node: &Node) -> String {
    for key in ["label", "title", "text"] {
        if let Some(text) = node.props.get(key).and_then(studio_model::Value::as_text) {
            if !text.is_empty() && !text.contains('{') && text.chars().count() <= 40 {
                return text.to_string();
            }
        }
    }
    titled(&node.name)
}

fn word_of(step: &Json) -> String {
    clean_name(text_in(step, &["do", "step", "action", "type"]).unwrap_or_default())
}

fn brings_data(step: &Json) -> bool {
    matches!(
        word_of(step).as_str(),
        "add_table" | "create_table" | "add_variable" | "add_web_service" | "add_database"
    )
}

pub(crate) fn text_in<'a>(json: &'a Json, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|key| json.get(*key)?.as_str())
}
