//! Finding mistakes before the application is built.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

use crate::action::{Action, Step};
use crate::catalog::{self, Column, ComponentSpec, Editor, Series};
use crate::document::{Appearance, Navigation, Node, NodeId, Page, PageId, Project, Value};
use crate::formula::{self, Expr, ExprKind, FormulaError, Function};
use crate::names::{is_name, names_at, NameInfo, NamePlace};
use crate::source::{
    exposed_secrets, is_private_address, is_table_name, names_secret, origin, value_has_secret,
    DataSource, Purpose, SourceKind,
};
use crate::store;
use crate::style;
use crate::walk::{self, Spot, TextPlace, TextRef};

/// Whether a problem stops a build.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    /// The application would not work. It cannot be built.
    Error,
    /// The application works, but not as well as it could.
    Warning,
}

/// Where a problem is, so the Studio can go there.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Place {
    pub page: Option<PageId>,
    pub node: Option<NodeId>,
    pub spot: Spot,
}

/// Something that is wrong, in words for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub severity: Severity,
    pub place: Place,
    /// What is wrong.
    pub message: String,
    /// What to do about it.
    pub fix: String,
}

/// Finds the problems of a project, errors first. Whether pictures exist needs
/// the disk: see [`check_folder`].
pub fn check(project: &Project) -> Vec<Problem> {
    let mut checker = Checker {
        project,
        problems: Vec::new(),
    };
    checker.settings();
    checker.variables();
    checker.sources();
    checker.sign_in();
    checker.pages();
    checker.formulas();
    let mut problems = checker.problems;
    problems.sort_by_key(|problem| problem.severity);
    problems
}

/// Like [`check`], and also looks whether the pictures are in the folder.
pub fn check_folder(project: &Project, folder: &Path) -> Vec<Problem> {
    let mut problems = check(project);
    let mut look = |asset: &str, place: Place| {
        // A path that cannot be right is reported by `check` already.
        if store::asset_defect(asset).is_none() {
            if let Err(error) = store::asset_path(folder, asset) {
                let message = match error {
                    store::StoreError::Io { .. } => {
                        format!("The picture “{asset}” is not in the project.")
                    }
                    other => other.to_string(),
                };
                problems.push(Problem {
                    severity: Severity::Error,
                    place,
                    message,
                    fix: "Choose the picture again.".into(),
                });
            }
        }
    };
    if let Some(icon) = &project.icon {
        look(
            icon,
            Place {
                page: None,
                node: None,
                spot: Spot::Whole,
            },
        );
    }
    for page in &project.pages {
        page.root.walk(&mut |node| {
            for (key, value) in &node.props {
                let is_image = catalog::component(&node.kind)
                    .and_then(|spec| spec.prop(key))
                    .is_some_and(|prop| prop.editor == Editor::Image);
                if let (true, Some(asset)) = (is_image, value.as_text()) {
                    look(
                        asset,
                        Place {
                            page: Some(page.id.clone()),
                            node: Some(node.id.clone()),
                            spot: Spot::Prop(key.clone()),
                        },
                    );
                }
            }
        });
    }
    problems.sort_by_key(|problem| problem.severity);
    problems
}

struct Checker<'a> {
    project: &'a Project,
    problems: Vec<Problem>,
}

fn global(spot: Spot) -> Place {
    Place {
        page: None,
        node: None,
        spot,
    }
}

fn on_page(page: &Page, spot: Spot) -> Place {
    Place {
        page: Some(page.id.clone()),
        node: None,
        spot,
    }
}

fn on_node(page: &Page, node: &Node, spot: Spot) -> Place {
    Place {
        page: Some(page.id.clone()),
        node: Some(node.id.clone()),
        spot,
    }
}

impl Checker<'_> {
    fn error(&mut self, place: Place, message: impl Into<String>, fix: impl Into<String>) {
        self.add(Severity::Error, place, message, fix);
    }

    fn warn(&mut self, place: Place, message: impl Into<String>, fix: impl Into<String>) {
        self.add(Severity::Warning, place, message, fix);
    }

    fn add(
        &mut self,
        severity: Severity,
        place: Place,
        message: impl Into<String>,
        fix: impl Into<String>,
    ) {
        self.problems.push(Problem {
            severity,
            place,
            message: message.into(),
            fix: fix.into(),
        });
    }

    fn settings(&mut self) {
        let project = self.project;
        let whole = || global(Spot::Whole);
        if project.name.trim().is_empty() {
            self.error(
                whole(),
                "The application has no name.",
                "Enter a name in the settings of the application.",
            );
        }
        if !is_app_id(&project.id) {
            self.error(
                whole(),
                format!(
                    "“{}” cannot be used as the id of an application.",
                    project.id
                ),
                "Use small words with dots between them, for example com.mycompany.shop.",
            );
        } else if project.id.starts_with("com.example.") {
            self.warn(
                whole(),
                "The id of the application is still the example.",
                "Choose your own id, for example com.mycompany.shop, before you share the application.",
            );
        }
        if !is_version(&project.version) {
            self.error(
                whole(),
                format!("“{}” is not a version.", project.version),
                "Use three numbers with dots between them, for example 1.0.0.",
            );
        }
        if let Some(reason) = project.icon.as_deref().and_then(store::asset_defect) {
            self.error(
                whole(),
                format!("The icon of the application cannot be used: {reason}."),
                "Choose the icon again.",
            );
        }
        let window = &project.window;
        if window.width < window.min_width || window.height < window.min_height {
            self.warn(
                whole(),
                "The window opens smaller than its smallest size.",
                "Make the window larger or its smallest size smaller.",
            );
        }
        self.accent();
    }

    fn accent(&mut self) {
        let theme = &self.project.theme;
        let Some(accent) = &theme.accent else {
            return;
        };
        let Some(color) = style::parse_hex(accent) else {
            self.error(
                global(Spot::Whole),
                format!("“{accent}” is not a color."),
                "Choose the accent color again.",
            );
            return;
        };
        for dark in self.looks() {
            let back = style::resolve_color("surface", theme.preset, dark).unwrap_or(0xFFFF_FFFF);
            if style::contrast(color, back) < 3.0 {
                self.warn(
                    global(Spot::Whole),
                    format!(
                        "The accent color is hard to see in {}.",
                        if dark { "dark mode" } else { "light mode" }
                    ),
                    format!(
                        "Choose a {} color.",
                        if dark { "lighter" } else { "darker" }
                    ),
                );
            }
        }
    }

    /// The looks the application can have: light, dark or both.
    fn looks(&self) -> Vec<bool> {
        match self.project.theme.appearance {
            Appearance::System => vec![false, true],
            Appearance::Light => vec![false],
            Appearance::Dark => vec![true],
        }
    }

    fn variables(&mut self) {
        let mut seen = HashSet::new();
        for variable in &self.project.variables {
            let place = || global(Spot::Variable(variable.name.clone()));
            self.global_name(&variable.name, place());
            if !seen.insert(&variable.name) {
                self.duplicate(&variable.name, place());
            }
            if !variable.kind.accepts(&variable.initial) {
                self.error(
                    place(),
                    format!(
                        "The start value of “{}” is not a {}.",
                        variable.name,
                        variable.kind.title().to_lowercase()
                    ),
                    "Change the start value or the kind of the variable.",
                );
            }
            if value_has_secret(&variable.name, &variable.initial) {
                self.error(
                    place(),
                    format!(
                        "The start value of “{}” is a secret that everybody who gets the application can read.",
                        variable.name
                    ),
                    "Leave the start value empty, and let the person enter it in an input.",
                );
            }
            if variable.remember && names_secret(&variable.name) {
                self.warn(
                    place(),
                    format!(
                        "“{}” is kept on the computer as plain text, where other people may read it.",
                        variable.name
                    ),
                    "Turn off keeping the value of this variable.",
                );
            }
        }
    }

    fn global_name(&mut self, name: &str, place: Place) {
        if !is_name(name) {
            self.error(
                place,
                format!("“{name}” cannot be used as a name."),
                "Use small letters, digits and _, starting with a letter.",
            );
        }
    }

    fn duplicate(&mut self, name: &str, place: Place) {
        self.error(
            place,
            format!("The name “{name}” is used more than once."),
            "Give one of them another name, so formulas know which one is meant.",
        );
    }

    fn sources(&mut self) {
        let project = self.project;
        let mut names: HashSet<&str> = project.variables.iter().map(|v| v.name.as_str()).collect();
        let mut tables = HashSet::new();
        for source in &project.sources {
            let place = || global(Spot::Source(source.name.clone()));
            self.global_name(&source.name, place());
            if !names.insert(&source.name) {
                self.duplicate(&source.name, place());
            }
            if source.key_field.trim().is_empty() {
                self.error(
                    place(),
                    format!("“{}” has no key field.", source.name),
                    "Enter the field that is different for every row, for example id.",
                );
            }
            let rows = match &source.kind {
                SourceKind::Sample(sample) => &sample.rows[..],
                _ => &[],
            };
            let has_formula = rows
                .iter()
                .chain(&source.sample_rows)
                .flat_map(|row| row.values())
                .any(|cell| matches!(cell, Value::Formula(_)));
            if has_formula {
                self.error(
                    place(),
                    format!("The rows of “{}” have a formula in them.", source.name),
                    "Enter the value itself. Formulas work in components, not in rows.",
                );
            }
            match &source.kind {
                SourceKind::Rest(_) => self.rest(source),
                SourceKind::Table(table) => {
                    self.table(source, &table.table);
                    if !tables.insert(&table.table) {
                        self.error(
                            place(),
                            format!("Two data sources use the table “{}”.", table.table),
                            "Give one of the tables another name.",
                        );
                    }
                }
                SourceKind::Sample(_) => {}
            }
        }
    }

    fn table(&mut self, source: &DataSource, table: &str) {
        let place = || global(Spot::Source(source.name.clone()));
        let rule = "Use small letters, digits and _, starting with a letter.";
        if !is_table_name(table) {
            self.error(
                place(),
                format!("“{table}” cannot be the name of a table."),
                rule,
            );
        }
        if source.fields.is_empty() {
            self.error(
                place(),
                format!("The table “{}” has no fields.", source.name),
                "Add a field for everything you want to store.",
            );
        }
        let mut seen = HashSet::new();
        for name in std::iter::once(&source.key_field).chain(source.fields.iter().map(|f| &f.name))
        {
            if !is_table_name(name) {
                self.error(
                    place(),
                    format!(
                        "“{name}” cannot be the name of a field in “{}”.",
                        source.name
                    ),
                    rule,
                );
            }
            if !seen.insert(name) {
                self.error(
                    place(),
                    format!("“{}” has the field “{name}” twice.", source.name),
                    "Remove one of them. The key field is there by itself.",
                );
            }
        }
    }

    fn rest(&mut self, source: &DataSource) {
        let SourceKind::Rest(rest) = &source.kind else {
            return;
        };
        let place = || global(Spot::Source(source.name.clone()));
        if origin(&rest.base_url).is_none() {
            self.error(
                place(),
                format!("“{}” is not a web address.", rest.base_url),
                "Enter an address that starts with https://.",
            );
        } else if !is_private_address(&rest.base_url) {
            self.warn(
                place(),
                format!(
                    "“{}” uses an address without encryption, so others on the network can read along.",
                    source.name
                ),
                "Use an address that starts with https://.",
            );
        }
        for secret in exposed_secrets(source) {
            self.error(place(), secret.message, secret.fix);
        }
        for header in &rest.headers {
            let is_token = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
            if header.name.is_empty() || !header.name.chars().all(is_token) {
                self.error(
                    place(),
                    format!("“{}” cannot be the name of a header.", header.name),
                    "Use letters, digits and -.",
                );
            }
        }
        let mut seen = HashSet::new();
        for operation in &rest.operations {
            if operation.name.trim().is_empty() || !seen.insert(&operation.name) {
                self.error(
                    place(),
                    format!(
                        "“{}” has two operations with the same name, or one without a name.",
                        source.name
                    ),
                    "Give every operation its own name.",
                );
            }
            let path = &operation.path;
            if !(path.is_empty() || path.starts_with('/') && !path.starts_with("//")) {
                self.error(
                    place(),
                    format!(
                        "The path of “{}” does not start with one /.",
                        operation.name
                    ),
                    "Enter only what comes after the base address, for example /customers.",
                );
            }
        }
    }

    fn sign_in(&mut self) {
        let project = self.project;
        let place = || global(Spot::SignIn);
        let Some(sign_in) = &project.sign_in else {
            for page in &project.pages {
                if page.needs_sign_in || !page.roles.is_empty() {
                    self.error(
                        on_page(page, Spot::Whole),
                        format!(
                            "“{}” needs a signed-in person, but nobody can sign in.",
                            page.name
                        ),
                        "Set up signing in, or open the page to everybody.",
                    );
                }
            }
            return;
        };
        match project.source(&sign_in.source).map(|source| &source.kind) {
            Some(SourceKind::Rest(rest)) => {
                if rest.operation(&sign_in.operation).is_none() {
                    self.error(
                        place(),
                        "The operation for signing in does not exist.",
                        format!("Choose an operation of “{}”.", sign_in.source),
                    );
                }
                if !is_private_address(&rest.base_url) {
                    self.error(
                        place(),
                        "Passwords would be sent without encryption.",
                        "Use an address that starts with https://.",
                    );
                }
            }
            _ => self.error(
                place(),
                "Signing in needs a web service.",
                "Choose a data source that is a web service.",
            ),
        }
        if sign_in.token_path.trim().is_empty() {
            self.error(
                place(),
                "It is not known where the answer of the web service has the token, which proves who signed in.",
                "Enter the way to it, for example data.token.",
            );
        }
        match project.page(&sign_in.page) {
            None => self.error(
                place(),
                "The page for signing in does not exist.",
                "Choose a page with inputs for signing in.",
            ),
            Some(page) if page.needs_sign_in || !page.roles.is_empty() => self.error(
                on_page(page, Spot::Whole),
                format!(
                    "Nobody can reach “{}”, because it needs signing in itself.",
                    page.name
                ),
                "Open the page to everybody.",
            ),
            Some(_) => {}
        }
    }

    fn pages(&mut self) {
        let project = self.project;
        let reachable = reachable_pages(project);
        let mut names = HashSet::new();
        for page in &project.pages {
            let place = || on_page(page, Spot::Whole);
            if page.name.trim().is_empty() {
                self.error(place(), "A page has no name.", "Give the page a name.");
            } else if !names.insert(page.name.trim().to_lowercase()) {
                self.warn(
                    place(),
                    format!("Two pages are called “{}”.", page.name),
                    "Give one of them another name, so people can tell them apart.",
                );
            }
            if page
                .icon
                .as_deref()
                .is_some_and(|icon| !style::ICONS.contains(&icon))
            {
                self.warn(
                    place(),
                    format!("The icon of “{}” does not exist.", page.name),
                    "Choose another icon.",
                );
            }
            if !reachable.contains(page.id.as_str()) {
                self.warn(
                    place(),
                    format!("Nobody can get to “{}”.", page.name),
                    "Show it in the menu, or add a button that goes there.",
                );
            }
            self.actions(page, None, Spot::Event("on_open".into()), &page.on_open);
            self.node_names(page);
            self.nodes(page, &page.root, "background", false);
        }
    }

    fn node_names(&mut self, page: &Page) {
        let project = self.project;
        let global: HashSet<&str> = project
            .variables
            .iter()
            .map(|variable| variable.name.as_str())
            .chain(project.sources.iter().map(|source| source.name.as_str()))
            .collect();
        let mut seen = HashSet::new();
        let mut nodes = Vec::new();
        page.root.walk(&mut |node| nodes.push(node));
        for node in nodes {
            let place = on_node(page, node, Spot::Whole);
            if !is_name(&node.name) {
                self.global_name(&node.name, place);
            } else if !seen.insert(&node.name) || global.contains(node.name.as_str()) {
                self.duplicate(&node.name, place);
            }
        }
    }

    /// Checks a component and what is in it. `back` is the color behind it,
    /// and `custom` says whether the user chose that color.
    fn nodes(&mut self, page: &Page, node: &Node, back: &str, custom: bool) {
        let Some(spec) = catalog::component(&node.kind) else {
            self.error(
                on_node(page, node, Spot::Whole),
                format!("This version does not know the component “{}”.", node.kind),
                "Update Silka Studio, or remove the component.",
            );
            return;
        };
        let (back, custom) = match (&node.layout.background, node.kind.as_str()) {
            (Some(color), _) => (color.as_str(), true),
            (None, "card" | "dialog") => ("surface", false),
            (None, _) => (back, custom),
        };
        self.layout(page, node);
        self.props(page, node, spec);
        self.readable(page, node, spec, back, custom);
        for (key, actions) in &node.events {
            let place = Spot::Event(key.clone());
            if spec.event(key).is_none() {
                self.warn(
                    on_node(page, node, place),
                    format!(
                        "“{}” has actions for something that never happens.",
                        spec.title
                    ),
                    "Remove these actions.",
                );
            } else {
                self.actions(page, Some(node), place, actions);
            }
        }
        for child in &node.children {
            self.nodes(page, child, back, custom);
        }
    }

    fn layout(&mut self, page: &Page, node: &Node) {
        let layout = &node.layout;
        let place = || on_node(page, node, Spot::Layout);
        if layout
            .background
            .as_deref()
            .is_some_and(|color| !style::is_color(color))
        {
            self.error(
                place(),
                "The background is not a color.",
                "Choose the background again.",
            );
        }
        if layout
            .radius
            .as_deref()
            .is_some_and(|radius| !style::RADII.iter().any(|(name, _)| *name == radius))
        {
            self.error(
                place(),
                "The rounding of the corners does not exist.",
                "Choose the rounding again.",
            );
        }
    }

    fn props(&mut self, page: &Page, node: &Node, spec: &'static ComponentSpec) {
        let project = self.project;
        for (key, value) in &node.props {
            let place = || on_node(page, node, Spot::Prop(key.clone()));
            let Some(prop) = spec.prop(key) else {
                self.warn(
                    place(),
                    format!("“{}” has no setting “{key}”.", spec.title),
                    "It does nothing and can be removed.",
                );
                continue;
            };
            if !prop.accepts(value) {
                self.error(
                    place(),
                    format!("The value of “{}” does not fit.", prop.title),
                    "Choose or enter the value again.",
                );
                continue;
            }
            let Some(text) = value.as_text().filter(|text| !text.is_empty()) else {
                continue;
            };
            match prop.editor {
                Editor::Source if project.source(text).is_none() => self.error(
                    place(),
                    format!("There is no data source called “{text}”."),
                    "Choose a data source.",
                ),
                Editor::Variable if project.variable(text).is_none() => self.error(
                    place(),
                    format!("There is no variable called “{text}”."),
                    "Choose a variable.",
                ),
                Editor::Image => {
                    if let Some(reason) = store::asset_defect(text) {
                        self.error(
                            place(),
                            format!("The picture cannot be used: {reason}."),
                            "Choose the picture again.",
                        );
                    }
                }
                _ => {}
            }
        }
        self.missing(page, node, spec);
        self.fields(page, node, spec);
    }

    /// Things that are easy to forget.
    fn missing(&mut self, page: &Page, node: &Node, spec: &'static ComponentSpec) {
        let empty = |key: &str| spec.prop(key).is_some() && node.prop(key).is_empty();
        let place = |key: &str| on_node(page, node, Spot::Prop(key.into()));
        if spec.is_input() && empty("label") {
            self.warn(
                place("label"),
                format!("“{}” has no label.", node.name),
                "Enter a label, so everybody knows what to fill in.",
            );
        }
        if matches!(spec.kind, "button" | "icon_button" | "menu_button") && empty("label") {
            self.warn(
                place("label"),
                format!("The button “{}” has no text.", node.name),
                "Enter a text that says what the button does.",
            );
        }
        if node.prop("mode").as_text() == Some("password") {
            if node.prop("value").as_text().is_some_and(|t| !t.is_empty()) {
                self.error(
                    place("value"),
                    format!(
                        "“{}” has a password that everybody who gets the application can read.",
                        node.name
                    ),
                    "Leave the value empty.",
                );
            }
            let saved = node.prop("save_to");
            let variable = saved.as_text().and_then(|name| self.project.variable(name));
            if variable.is_some_and(|variable| variable.remember) {
                self.error(
                    place("save_to"),
                    format!(
                        "The password typed in “{}” would be kept on the computer as plain text.",
                        node.name
                    ),
                    "Choose a variable that is not kept when the application closes.",
                );
            }
        }
        if spec.kind == "image" {
            if empty("image") {
                self.warn(
                    place("image"),
                    format!("“{}” has no picture yet.", node.name),
                    "Choose a picture, or remove the component.",
                );
            }
            if empty("description") {
                self.warn(
                    place("description"),
                    format!("The picture “{}” has no description.", node.name),
                    "Describe it for people who cannot see it.",
                );
            }
        }
        for key in ["options", "items"] {
            if empty(key) {
                self.warn(
                    place(key),
                    format!("“{}” has nothing to choose from.", node.name),
                    "Add at least one option.",
                );
            }
        }
        if empty("source") {
            self.warn(
                place("source"),
                format!("“{}” has no data.", node.name),
                "Choose where the rows come from.",
            );
        }
        if spec.kind == "tabs" && node.children.is_empty() {
            self.warn(
                on_node(page, node, Spot::Whole),
                format!("“{}” has no tabs.", node.name),
                "Add a tab.",
            );
        }
    }

    /// Fields that charts and tables name must exist in their data.
    fn fields(&mut self, page: &Page, node: &Node, spec: &'static ComponentSpec) {
        let (known, open) = match node.prop("source") {
            Value::Text(name) => match self.project.source(&name) {
                Some(source) => (
                    source.known_fields(),
                    matches!(source.kind, SourceKind::Rest(_)),
                ),
                None => return,
            },
            Value::List(rows) => {
                let names: BTreeSet<String> = rows
                    .iter()
                    .filter_map(Value::as_record)
                    .flat_map(|row| row.keys().cloned())
                    .collect();
                (names.into_iter().collect(), false)
            }
            _ => return,
        };
        if known.is_empty() {
            return;
        }
        for (key, value) in &node.props {
            let used: Vec<String> = match spec.prop(key).map(|prop| prop.editor) {
                Some(Editor::Field) => value.as_text().map(str::to_string).into_iter().collect(),
                Some(Editor::Series) => Series::list_from(value)
                    .into_iter()
                    .map(|series| series.field)
                    .collect(),
                Some(Editor::Columns) => Column::list_from(value)
                    .into_iter()
                    .filter(|column| column.value.is_none())
                    .map(|column| column.field)
                    .collect(),
                _ => continue,
            };
            for field in used {
                let wanted = field.to_lowercase();
                // `address.city` is found inside `address`.
                let root = wanted.split('.').next().unwrap_or_default();
                let found = known.iter().any(|name| {
                    let name = name.to_lowercase();
                    name == wanted || name == root
                });
                if found || (field.is_empty() && key != "columns" && key != "series") {
                    continue;
                }
                let severity = if open {
                    Severity::Warning
                } else {
                    Severity::Error
                };
                self.add(
                    severity,
                    on_node(page, node, Spot::Prop(key.clone())),
                    if field.is_empty() {
                        format!("“{}” has an entry without a field.", node.name)
                    } else {
                        format!("The data of “{}” has no field “{field}”.", node.name)
                    },
                    format!("Choose one of: {}.", known.join(", ")),
                );
            }
        }
    }

    /// Text must stand out from what is behind it. The theme takes care of
    /// that, so only colors the user chose are looked at.
    fn readable(
        &mut self,
        page: &Page,
        node: &Node,
        spec: &'static ComponentSpec,
        back: &str,
        custom: bool,
    ) {
        if spec.prop("color").is_none() || !(custom || node.props.contains_key("color")) {
            return;
        }
        let color = node.prop("color");
        let Some(color) = color.as_text() else {
            return;
        };
        let theme = &self.project.theme;
        let resolve = |name: &str, dark: bool| match (&theme.accent, name) {
            (Some(accent), "accent") => style::parse_hex(accent),
            _ => style::resolve_color(name, theme.preset, dark),
        };
        for dark in self.looks() {
            let page_back = style::resolve_color("background", theme.preset, dark);
            let (Some(ink), Some(back), Some(page_back)) =
                (resolve(color, dark), resolve(back, dark), page_back)
            else {
                return;
            };
            let back = style::over(back, page_back);
            if style::contrast(style::over(ink, back), back) < 3.0 {
                self.warn(
                    on_node(page, node, Spot::Prop("color".into())),
                    format!(
                        "“{}” is hard to read in {}, because its color is too close to the background.",
                        node.name,
                        if dark { "dark mode" } else { "light mode" }
                    ),
                    "Choose another color for the text or the background. Colors of the theme fit both modes.",
                );
                return;
            }
        }
    }

    fn actions(&mut self, page: &Page, node: Option<&Node>, spot: Spot, actions: &[Action]) {
        let mut all = Vec::new();
        for action in actions {
            action.walk(&mut |action| all.push(action));
        }
        let place = || Place {
            page: Some(page.id.clone()),
            node: node.map(|node| node.id.clone()),
            spot: spot.clone(),
        };
        for action in all {
            self.step(page, &action.step, &place);
        }
    }

    fn step(&mut self, page: &Page, step: &Step, place: &dyn Fn() -> Place) {
        let project = self.project;
        let what = step.title();
        if let Some(name) = step.source() {
            match project.source(name) {
                None if name.is_empty() => self.error(
                    place(),
                    format!("“{what}” has no data source."),
                    "Choose a data source.",
                ),
                None => self.error(
                    place(),
                    format!("“{what}” uses the data source “{name}”, which does not exist."),
                    "Choose another data source.",
                ),
                Some(source) => self.source_step(source, step, place),
            }
        }
        if let Some(id) = step.node() {
            let wants_dialog = matches!(step, Step::OpenDialog { .. } | Step::CloseDialog { .. });
            match page.root.find(id) {
                None if id.is_empty() => self.error(
                    place(),
                    format!("“{what}” does not say which component."),
                    "Choose a component of this page.",
                ),
                None => self.error(
                    place(),
                    format!("“{what}” uses a component that is not on this page."),
                    "Choose a component of this page.",
                ),
                Some(node) if wants_dialog && node.kind != "dialog" => self.error(
                    place(),
                    format!("“{}” is not a dialog.", node.name),
                    "Choose a dialog of this page.",
                ),
                Some(_) => {}
            }
        }
        match step {
            Step::GoToPage { page } if project.page(page).is_none() => self.error(
                place(),
                if page.is_empty() {
                    "“Go to a page” does not say which page.".to_string()
                } else {
                    format!("The page “{page}” does not exist.")
                },
                "Choose a page.",
            ),
            Step::SetVariable { variable, .. } if project.variable(variable).is_none() => self
                .error(
                    place(),
                    if variable.is_empty() {
                        "“Set a variable” does not say which variable.".to_string()
                    } else {
                        format!("There is no variable called “{variable}”.")
                    },
                    "Choose a variable.",
                ),
            Step::OpenLink { url } => {
                if let Some(url) = url.as_text() {
                    let plain = !url.contains('{');
                    let known = ["https://", "http://", "mailto:", "tel:"]
                        .iter()
                        .any(|start| url.to_lowercase().starts_with(start));
                    if plain && (!known || url.ends_with("://")) {
                        self.error(
                            place(),
                            format!("“{url}” is not an address."),
                            "Enter an address that starts with https:// or mailto:.",
                        );
                    }
                }
            }
            Step::SignIn { .. } | Step::SignOut if project.sign_in.is_none() => self.error(
                place(),
                format!("“{what}” does nothing, because signing in is not set up."),
                "Set up signing in, or remove the action.",
            ),
            Step::If {
                then, otherwise, ..
            } if then.is_empty() && otherwise.is_empty() => self.warn(
                place(),
                "A condition has no actions.",
                "Add an action to it, or remove it.",
            ),
            _ => {}
        }
    }

    fn source_step(&mut self, source: &DataSource, step: &Step, place: &dyn Fn() -> Place) {
        let values = match step {
            Step::CreateRecord { values, .. } | Step::UpdateRecord { values, .. } => Some(values),
            _ => None,
        };
        if values.is_some_and(|values| values.is_empty()) {
            self.error(
                place(),
                format!("“{}” does not say what to store.", step.title()),
                "Add the fields and their values.",
            );
        }
        if let (SourceKind::Table(_), Some(values)) = (&source.kind, values) {
            for field in values.keys() {
                if !source.fields.iter().any(|known| known.name == *field) {
                    self.error(
                        place(),
                        format!("“{}” has no field “{field}”.", source.name),
                        "Choose a field of the table, or add this one to it.",
                    );
                }
            }
        }
        if let (SourceKind::Table(_), Step::CreateRecord { values, .. }) = (&source.kind, step) {
            for field in source.fields.iter().filter(|field| field.required) {
                if !values.contains_key(&field.name) {
                    self.error(
                        place(),
                        format!(
                            "A new record of “{}” needs the field “{}”.",
                            source.name, field.name
                        ),
                        "Add the field with its value.",
                    );
                }
            }
        }
        let key = match step {
            Step::UpdateRecord { key, .. } | Step::DeleteRecord { key, .. } => Some(key),
            _ => None,
        };
        if key.is_some_and(Value::is_empty) {
            self.error(
                place(),
                format!("“{}” does not say which record.", step.title()),
                format!(
                    "Enter its key, for example {}.selected.{}.",
                    source.name, source.key_field
                ),
            );
        }
        let SourceKind::Rest(rest) = &source.kind else {
            if let Step::CallSource { .. } = step {
                self.error(
                    place(),
                    format!("“{}” is not a web service.", source.name),
                    "Choose a web service.",
                );
            }
            return;
        };
        let purpose = match step {
            Step::CallSource { operation, .. } => {
                if rest.operation(operation).is_none() {
                    self.error(
                        place(),
                        format!("“{}” has no operation “{operation}”.", source.name),
                        "Choose an operation.",
                    );
                }
                return;
            }
            Step::CreateRecord { .. } => Purpose::Create,
            Step::UpdateRecord { .. } => Purpose::Update,
            Step::DeleteRecord { .. } => Purpose::Delete,
            Step::Refresh { .. } => Purpose::List,
            _ => return,
        };
        if rest.operation_for(purpose).is_none() {
            let job = match purpose {
                Purpose::Create => "adding a record",
                Purpose::Update => "changing a record",
                Purpose::Delete => "deleting a record",
                _ => "loading the list",
            };
            self.error(
                place(),
                format!("“{}” has no operation for {job}.", source.name),
                "Add one to the data source.",
            );
        }
    }

    /// Reads every formula and looks up its names.
    fn formulas(&mut self) {
        // The walk hands out changeable texts, because renaming needs them;
        // a copy keeps the project itself out of reach.
        let mut project = self.project.clone();
        for page in &mut project.pages {
            let id = page.id.clone();
            // The names are the same for all formulas of one component.
            let mut known: HashMap<(Option<NodeId>, bool, bool), Vec<NameInfo>> = HashMap::new();
            walk::page_texts(page, &mut |place, text| {
                let key = (place.node.cloned(), place.per_row, place.in_action);
                let names = known.entry(key).or_insert_with(|| {
                    names_at(
                        self.project,
                        NamePlace {
                            page: Some(&id),
                            node: place.node,
                            per_row: place.per_row,
                            in_action: place.in_action,
                            in_request: false,
                        },
                    )
                });
                let found = look(&text, names);
                self.report(Some(&id), place, found);
            });
        }
        let request = names_at(
            self.project,
            NamePlace {
                in_request: true,
                ..NamePlace::default()
            },
        );
        for source in &mut project.sources {
            walk::source_texts(source, &mut |place, text| {
                let found = look(&text, &request);
                self.report(None, place, found);
            });
        }
        // Variables start before anything has been loaded or typed, so only
        // functions such as TODAY() make sense there.
        for variable in &mut project.variables {
            let place = TextPlace {
                node: None,
                spot: Spot::Variable(variable.name.clone()),
                per_row: false,
                in_action: false,
            };
            walk::value_texts(&mut variable.initial, false, &place, &mut |place, text| {
                let found = look(&text, &[]);
                self.report(None, place, found);
            });
        }
    }

    fn report(&mut self, page: Option<&PageId>, place: &TextPlace<'_>, found: Vec<Found>) {
        for (severity, error) in found {
            self.add(
                severity,
                Place {
                    page: page.cloned(),
                    node: place.node.cloned(),
                    spot: place.spot.clone(),
                },
                error.message,
                "Correct the formula.",
            );
        }
    }
}

type Found = (Severity, FormulaError);

fn look(text: &TextRef<'_>, names: &[NameInfo]) -> Vec<Found> {
    let mut found = Vec::new();
    match text {
        TextRef::Formula(source) => match formula::parse(source) {
            Ok(expr) => check_names(&expr, names, &mut found),
            Err(error) => found.push((Severity::Error, error)),
        },
        TextRef::Template(template) => match formula::parse_template(template) {
            Ok(parts) => {
                for part in parts {
                    if let formula::TemplatePart::Formula(expr) = part {
                        check_names(&expr, names, &mut found);
                    }
                }
            }
            Err(error) => found.push((Severity::Error, error)),
        },
    }
    found
}

/// Finds the names and fields in a formula that do not exist.
fn check_names(expr: &Expr, names: &[NameInfo], found: &mut Vec<Found>) {
    if let Some(path) = expr.as_path() {
        if let Err(problem) = follow(&path, expr, names) {
            found.push(problem);
        }
        return;
    }
    if let ExprKind::Call {
        function: Function::FilterCount,
        args,
    } = &expr.kind
    {
        if let [list, condition] = args.as_slice() {
            check_names(list, names, found);
            // The condition is worked out for every row of the list.
            let row = list
                .as_path()
                .and_then(|path| follow(&path, list, names).ok().flatten());
            let mut inner: Vec<NameInfo> = names
                .iter()
                .filter(|info| info.name != "item")
                .cloned()
                .collect();
            inner.push(NameInfo {
                name: "item".into(),
                title: String::new(),
                kind: crate::names::NameKind::Item,
                fields: row.map(|info| info.fields.clone()).unwrap_or_default(),
                open: row.is_none_or(|info| info.open),
            });
            check_names(condition, &inner, found);
            return;
        }
    }
    for part in expr.parts() {
        check_names(part, names, found);
    }
}

/// What a path leads to; `None` when that is outside of what is known.
fn follow<'a>(
    path: &[&str],
    expr: &Expr,
    names: &'a [NameInfo],
) -> Result<Option<&'a NameInfo>, Found> {
    let error = |message: String| FormulaError::new(message, expr.start, expr.end);
    let find = |names: &'a [NameInfo], name: &str| {
        let name = name.to_lowercase();
        names.iter().find(|info| info.name.to_lowercase() == name)
    };
    let list = |names: &[NameInfo]| -> Vec<String> {
        names.iter().map(|info| info.name.clone()).collect()
    };
    let known = list(names);
    let known: Vec<&str> = known.iter().map(String::as_str).collect();
    let Some(mut info) = find(names, path[0]) else {
        return Err((
            Severity::Error,
            error(formula::eval::unknown_name(path[0], &known)),
        ));
    };
    for name in &path[1..] {
        match find(&info.fields, name) {
            Some(field) => info = field,
            None if info.fields.is_empty() && info.open => return Ok(None),
            None if info.fields.is_empty() => {
                return Err((
                    Severity::Error,
                    error(format!(
                        "“{}” is a single value and has no fields.",
                        info.name
                    )),
                ))
            }
            None => {
                let severity = if info.open {
                    Severity::Warning
                } else {
                    Severity::Error
                };
                return Err((
                    severity,
                    error(format!(
                        "“{}” has no field “{name}”. It has: {}.",
                        info.name,
                        list(&info.fields).join(", ")
                    )),
                ));
            }
        }
    }
    Ok(Some(info))
}

/// The pages somebody can get to: from the start, the menu, the sign-in page,
/// and from there through actions.
fn reachable_pages(project: &Project) -> HashSet<&str> {
    let mut open: Vec<&str> = vec![&project.start_page];
    if project.navigation != Navigation::None {
        open.extend(
            project
                .pages
                .iter()
                .filter(|p| p.in_menu)
                .map(|p| p.id.as_str()),
        );
    }
    if let Some(sign_in) = &project.sign_in {
        open.push(&sign_in.page);
    }
    let mut seen = HashSet::new();
    while let Some(id) = open.pop() {
        let Some(page) = project.page(id) else {
            continue;
        };
        if !seen.insert(page.id.as_str()) {
            continue;
        }
        let mut follow = |actions: &'_ [Action]| {
            for action in actions {
                action.walk(&mut |action| {
                    if let Step::GoToPage { page } = &action.step {
                        if let Some(page) = project.page(page) {
                            open.push(&page.id);
                        }
                    }
                });
            }
        };
        follow(&page.on_open);
        page.root.walk(&mut |node| {
            for actions in node.events.values() {
                follow(actions);
            }
        });
    }
    seen
}

/// `com.example.app`: at least two parts of letters, digits and `-`.
fn is_app_id(id: &str) -> bool {
    id.len() <= 155
        && id.split('.').count() >= 2
        && id.split('.').all(|part| {
            part.starts_with(|c: char| c.is_ascii_alphabetic())
                && !part.ends_with('-')
                && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
}

/// Three numbers. Windows keeps each in 16 bits.
fn is_version(version: &str) -> bool {
    version.split('.').count() == 3
        && version.split('.').all(|part| {
            part.bytes().all(|b| b.is_ascii_digit())
                && part.parse::<u16>().is_ok()
                && (part == "0" || !part.starts_with('0'))
        })
}

#[cfg(test)]
mod tests;
