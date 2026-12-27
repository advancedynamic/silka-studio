//! The project document. It is plain data: the Studio edits it, the runtime
//! draws it, and nothing in here does any work.
//!
//! Every struct has an `extra` map with the fields this version does not know,
//! so opening and saving a project of a later version loses nothing.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value as Json;

use crate::action::Action;
use crate::language::{is_language_code, Languages};
use crate::source::{DataSource, SignIn};
pub use crate::value::{Formula, Record, Value};

/// The version of the file format this crate writes.
pub const FORMAT: u32 = 1;

/// The deepest nesting of components. JSON readers stop at 128 levels, and a
/// component takes two; the rest is left for actions and values.
pub const MAX_NODE_DEPTH: usize = 24;

/// The id of a page. Also its file name: small letters, digits, `-` and `_`.
pub type PageId = String;
/// The id of a component on a page, unique in the whole project.
pub type NodeId = String;
/// Fields written by a later version of the Studio.
pub type Extra = serde_json::Map<String, Json>;

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// A whole application.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub format: u32,
    /// For example `com.example.app`.
    pub id: String,
    pub name: String,
    /// Three numbers, for example `1.0.0`.
    pub version: String,
    /// Path of a picture inside the project, for example `assets/icon.png`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default)]
    pub theme: ThemeSettings,
    #[serde(default)]
    pub window: WindowSettings,
    pub start_page: PageId,
    #[serde(default)]
    pub navigation: Navigation,
    /// The sign that `FORMAT(x, "currency")` puts before an amount.
    #[serde(default = "dollar")]
    pub currency: String,
    #[serde(default, skip_serializing_if = "is_default")]
    pub languages: Languages,
    #[serde(default)]
    pub variables: Vec<Variable>,
    #[serde(default)]
    pub sources: Vec<DataSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sign_in: Option<SignIn>,
    /// In menu order. On disk every page is a file of its own and
    /// `project.json` holds the list of ids.
    pub pages: Vec<Page>,
    #[serde(flatten)]
    pub extra: Extra,
}

fn dollar() -> String {
    "$".into()
}

impl Project {
    /// An application with one empty page called Home.
    pub fn new(name: impl Into<String>) -> Self {
        let name = name.into();
        let slug: String = crate::names::clean_name(&name)
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        let slug = if slug.starts_with(|c: char| c.is_ascii_alphabetic()) {
            slug
        } else {
            format!("app{slug}")
        };
        Self {
            format: FORMAT,
            id: format!("com.example.{slug}"),
            name,
            version: "1.0.0".into(),
            icon: None,
            theme: ThemeSettings::default(),
            window: WindowSettings::default(),
            start_page: "home".into(),
            navigation: Navigation::default(),
            currency: dollar(),
            languages: Languages::default(),
            variables: Vec::new(),
            sources: Vec::new(),
            sign_in: None,
            pages: vec![Page::new("home", "Home")],
            extra: Extra::new(),
        }
    }

    pub fn page(&self, id: &str) -> Option<&Page> {
        self.pages.iter().find(|page| page.id == id)
    }

    pub fn page_mut(&mut self, id: &str) -> Option<&mut Page> {
        self.pages.iter_mut().find(|page| page.id == id)
    }

    /// The page and the component with this id.
    pub fn node(&self, id: &str) -> Option<(&Page, &Node)> {
        self.pages
            .iter()
            .find_map(|page| page.root.find(id).map(|node| (page, node)))
    }

    pub fn source(&self, name: &str) -> Option<&DataSource> {
        self.sources.iter().find(|source| source.name == name)
    }

    pub fn variable(&self, name: &str) -> Option<&Variable> {
        self.variables.iter().find(|variable| variable.name == name)
    }
}

/// How the application looks.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeSettings {
    pub preset: Preset,
    pub appearance: Appearance,
    /// `#RRGGBB`; without one the preset's own accent is used.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Preset {
    #[default]
    Cupertino,
    Tailwind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    /// Follow the computer.
    #[default]
    System,
    Light,
    Dark,
}

/// The window the application opens with, in points.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowSettings {
    /// Without a title the name of the application is shown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(serialize_with = "plain_number")]
    pub width: f64,
    #[serde(serialize_with = "plain_number")]
    pub height: f64,
    #[serde(serialize_with = "plain_number")]
    pub min_width: f64,
    #[serde(serialize_with = "plain_number")]
    pub min_height: f64,
    pub resizable: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Default for WindowSettings {
    fn default() -> Self {
        Self {
            title: None,
            width: 1100.0,
            height: 720.0,
            min_width: 640.0,
            min_height: 420.0,
            resizable: true,
            extra: Extra::new(),
        }
    }
}

fn plain_number<S: Serializer>(number: &f64, serializer: S) -> Result<S::Ok, S::Error> {
    crate::value::number_json(*number).serialize(serializer)
}

/// How people move between the pages that are in the menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Navigation {
    #[default]
    Sidebar,
    Tabs,
    None,
}

/// A value the whole application can read and change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Variable {
    /// A formula name, see [`crate::names::is_name`].
    pub name: String,
    pub kind: VariableKind,
    #[serde(default, skip_serializing_if = "is_default")]
    pub initial: Value,
    /// Keep the value on this computer when the application closes.
    #[serde(default, skip_serializing_if = "is_default")]
    pub remember: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Variable {
    /// A variable that starts with the natural empty value of its kind.
    pub fn new(name: impl Into<String>, kind: VariableKind) -> Self {
        Self {
            name: name.into(),
            kind,
            initial: kind.empty_value(),
            remember: false,
            extra: Extra::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VariableKind {
    Text,
    Number,
    YesNo,
    /// A text such as `2026-12-31`.
    Date,
    List,
    Record,
}

impl VariableKind {
    pub const ALL: [Self; 6] = [
        Self::Text,
        Self::Number,
        Self::YesNo,
        Self::Date,
        Self::List,
        Self::Record,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Text => "Text",
            Self::Number => "Number",
            Self::YesNo => "Yes or no",
            Self::Date => "Date",
            Self::List => "List",
            Self::Record => "Record",
        }
    }

    pub fn empty_value(self) -> Value {
        match self {
            Self::Text => Value::text(""),
            Self::Number => Value::Number(0.0),
            Self::YesNo => Value::Bool(false),
            Self::Date => Value::Empty,
            Self::List => Value::List(Vec::new()),
            Self::Record => Value::Record(Record::new()),
        }
    }

    /// Whether a start value fits. A formula or nothing always does.
    pub fn accepts(self, value: &Value) -> bool {
        match value {
            Value::Empty | Value::Formula(_) => true,
            Value::Text(text) => match self {
                Self::Text => true,
                Self::Date => text.is_empty() || crate::formula::is_date(text),
                _ => false,
            },
            Value::Number(_) => self == Self::Number,
            Value::Bool(_) => self == Self::YesNo,
            Value::List(_) => self == Self::List,
            Value::Record(_) => self == Self::Record,
        }
    }
}

/// One page of the application.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Page {
    pub id: PageId,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default = "yes")]
    pub in_menu: bool,
    /// Only for people who signed in.
    #[serde(default, skip_serializing_if = "is_default")]
    pub needs_sign_in: bool,
    /// Only for people with one of these roles; empty means everybody.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on_open: Vec<Action>,
    /// Always a component of kind `page`.
    pub root: Node,
    #[serde(flatten)]
    pub extra: Extra,
}

fn yes() -> bool {
    true
}

impl Page {
    /// An empty page. The root gets the id `<page id>-root`.
    pub fn new(id: impl Into<PageId>, name: impl Into<String>) -> Self {
        let id = id.into();
        let mut root = Node::new("page");
        root.id = format!("{id}-root");
        root.name = "page".into();
        root.layout = Layout {
            width: Size::Fill,
            height: Size::Fill,
            padding: Edges::all(6.0),
            gap: 4.0,
            ..Layout::default()
        };
        Self {
            id,
            name: name.into(),
            icon: None,
            in_menu: true,
            needs_sign_in: false,
            roles: Vec::new(),
            on_open: Vec::new(),
            root,
            extra: Extra::new(),
        }
    }
}

/// A component on a page, with everything inside it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Node {
    /// Empty for a component that is not on a page yet; the editor fills it.
    pub id: NodeId,
    /// The key in the [`mod@crate::catalog`].
    pub kind: String,
    /// The formula name, unique on its page: `email` makes `email.value` work.
    pub name: String,
    /// Only what differs from the catalog; read with [`Node::prop`].
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub props: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub layout: Layout,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub events: BTreeMap<String, Vec<Action>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible_when: Option<Formula>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled_when: Option<Formula>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<Node>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Node {
    /// A bare component without id, name or props. For one with useful content
    /// use [`crate::catalog::ComponentSpec::sample`].
    pub fn new(kind: impl Into<String>) -> Self {
        Self {
            id: NodeId::new(),
            kind: kind.into(),
            name: String::new(),
            props: BTreeMap::new(),
            layout: Layout::default(),
            events: BTreeMap::new(),
            visible_when: None,
            enabled_when: None,
            children: Vec::new(),
            extra: Extra::new(),
        }
    }

    /// The value of a prop: what the user set, else the default of the catalog.
    pub fn prop(&self, key: &str) -> Value {
        self.props
            .get(key)
            .cloned()
            .or_else(|| {
                crate::catalog::component(&self.kind)?
                    .prop(key)
                    .map(|prop| prop.default.clone())
            })
            .unwrap_or_default()
    }

    pub fn find(&self, id: &str) -> Option<&Node> {
        if self.id == id {
            return Some(self);
        }
        self.children.iter().find_map(|child| child.find(id))
    }

    pub fn find_mut(&mut self, id: &str) -> Option<&mut Node> {
        if self.id == id {
            return Some(self);
        }
        self.children
            .iter_mut()
            .find_map(|child| child.find_mut(id))
    }

    /// The parent of a component and its place among the children.
    pub fn parent_of(&self, id: &str) -> Option<(&Node, usize)> {
        if let Some(index) = self.children.iter().position(|child| child.id == id) {
            return Some((self, index));
        }
        self.children.iter().find_map(|child| child.parent_of(id))
    }

    /// This component and everything around it, from the outside in. Empty when
    /// the id is not in here.
    pub fn path_to(&self, id: &str) -> Vec<&Node> {
        if self.id == id {
            return vec![self];
        }
        for child in &self.children {
            let mut path = child.path_to(id);
            if !path.is_empty() {
                path.insert(0, self);
                return path;
            }
        }
        Vec::new()
    }

    /// Visits this component and everything inside, parents first.
    pub fn walk<'a>(&'a self, visit: &mut dyn FnMut(&'a Node)) {
        visit(self);
        for child in &self.children {
            child.walk(visit);
        }
    }

    pub fn walk_mut(&mut self, visit: &mut dyn FnMut(&mut Node)) {
        visit(self);
        for child in &mut self.children {
            child.walk_mut(visit);
        }
    }

    /// How many levels this component has, itself included.
    pub fn depth(&self) -> usize {
        1 + self.children.iter().map(Node::depth).max().unwrap_or(0)
    }
}

/// Size, distance and placement of a component.
///
/// It maps onto a flexbox. A container puts its children along its main axis
/// (down for a page or column, across for a row) with `gap` between them,
/// `justify` along that axis and `align` across it.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    #[serde(skip_serializing_if = "is_default")]
    pub width: Size,
    #[serde(skip_serializing_if = "is_default")]
    pub height: Size,
    /// Never wider than this many points, for example a form in a wide window.
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "plain_option"
    )]
    pub max_width: Option<f64>,
    /// Space inside the edge, in theme steps.
    #[serde(skip_serializing_if = "is_default")]
    pub padding: Edges,
    /// Space between children, in theme steps of 4 points.
    #[serde(skip_serializing_if = "is_default", serialize_with = "plain_number")]
    pub gap: f64,
    #[serde(skip_serializing_if = "is_default")]
    pub align: Align,
    #[serde(skip_serializing_if = "is_default")]
    pub justify: Justify,
    /// A theme colour from [`crate::style::COLORS`], or `#RRGGBB`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
    /// A name from [`crate::style::RADII`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub radius: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

fn plain_option<S: Serializer>(number: &Option<f64>, serializer: S) -> Result<S::Ok, S::Error> {
    number.map(crate::value::number_json).serialize(serializer)
}

/// One side of a component. In JSON: `"hug"`, `"fill"` or a number of points.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Size {
    /// As large as the content.
    #[default]
    Hug,
    /// Along the main axis of the parent: share the free space equally with
    /// the other `Fill` children (grow 1, basis 0). Across it: stretch.
    Fill,
    /// This many points.
    Fixed(f64),
}

impl Serialize for Size {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Hug => serializer.serialize_str("hug"),
            Self::Fill => serializer.serialize_str("fill"),
            Self::Fixed(points) => plain_number(points, serializer),
        }
    }
}

impl<'de> Deserialize<'de> for Size {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let json = Json::deserialize(deserializer)?;
        match (json.as_str(), json.as_f64()) {
            (Some("hug"), _) => Ok(Self::Hug),
            (Some("fill"), _) => Ok(Self::Fill),
            (_, Some(points)) => Ok(Self::Fixed(points)),
            _ => Err(serde::de::Error::custom(
                "a size is \"hug\", \"fill\" or a number",
            )),
        }
    }
}

/// Space on the four sides, in theme steps. In JSON one number when all sides
/// are the same.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Edges {
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub left: f64,
}

impl Edges {
    pub const fn all(steps: f64) -> Self {
        Self {
            top: steps,
            right: steps,
            bottom: steps,
            left: steps,
        }
    }

    /// The same left and right, and the same above and below.
    pub const fn sides(across: f64, down: f64) -> Self {
        Self {
            top: down,
            right: across,
            bottom: down,
            left: across,
        }
    }
}

impl Serialize for Edges {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if *self == Self::all(self.top) {
            return plain_number(&self.top, serializer);
        }
        let mut map = Extra::new();
        for (key, steps) in [
            ("top", self.top),
            ("right", self.right),
            ("bottom", self.bottom),
            ("left", self.left),
        ] {
            map.insert(key.into(), crate::value::number_json(steps));
        }
        map.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Edges {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let json = Json::deserialize(deserializer)?;
        if let Some(steps) = json.as_f64() {
            return Ok(Self::all(steps));
        }
        if !json.is_object() {
            return Err(serde::de::Error::custom(
                "padding is a number or has top, right, bottom and left",
            ));
        }
        let side = |key: &str| json.get(key).and_then(Json::as_f64).unwrap_or(0.0);
        Ok(Self {
            top: side("top"),
            right: side("right"),
            bottom: side("bottom"),
            left: side("left"),
        })
    }
}

/// Placement across the main axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    #[default]
    Start,
    Center,
    End,
    Stretch,
}

/// Placement along the main axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Justify {
    #[default]
    Start,
    Center,
    End,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

/// Something that makes a document impossible to use, as opposed to a mistake
/// the user can fix later (those are found by [`mod@crate::check`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Broken(pub String);

impl std::fmt::Display for Broken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Broken {}

fn broken<T>(message: impl Into<String>) -> Result<T, Broken> {
    Err(Broken(message.into()))
}

/// Checks the structure of a project. Loading and every edit go through this,
/// so the rest of the code may rely on it:
///
/// - there is a page, the start page exists, page ids are usable file names;
/// - the ids of all components are filled in and unique;
/// - the root of a page is a `page`, and components are only where the catalog
///   allows them (a kind this version does not know is left alone);
/// - nothing is nested too deeply, and every number is finite.
pub fn validate(project: &Project) -> Result<(), Broken> {
    if project.pages.is_empty() {
        return broken("The project has no pages.");
    }
    let mut page_ids = std::collections::HashSet::new();
    let mut node_ids = std::collections::HashSet::new();
    for page in &project.pages {
        if !crate::paths::is_page_id(&page.id) {
            return broken(format!("“{}” cannot be used as a page id.", page.id));
        }
        if !page_ids.insert(page.id.as_str()) {
            return broken(format!("Two pages have the id “{}”.", page.id));
        }
        validate_page(page)?;
        let mut twice = None;
        page.root.walk(&mut |node| {
            if !node_ids.insert(node.id.as_str()) {
                twice = Some(node.id.clone());
            }
        });
        if let Some(id) = twice {
            return broken(format!("Two components have the id “{id}”."));
        }
    }
    if !page_ids.contains(project.start_page.as_str()) {
        return broken(format!(
            "The start page “{}” does not exist.",
            project.start_page
        ));
    }
    validate_settings(project)
}

pub(crate) fn validate_settings(project: &Project) -> Result<(), Broken> {
    let window = &project.window;
    for size in [
        window.width,
        window.height,
        window.min_width,
        window.min_height,
    ] {
        if !size.is_finite() || size < 0.0 {
            return broken("A window size is not a usable number.");
        }
    }
    let codes = project.languages.codes();
    for (at, code) in codes.iter().enumerate() {
        if !is_language_code(code) {
            return broken(format!("“{code}” is not the code of a language."));
        }
        if codes[..at].contains(code) {
            return broken(format!("The language “{code}” is there twice."));
        }
    }
    for variable in &project.variables {
        if let Some(defect) = variable.initial.defect() {
            return broken(format!("In the variable “{}” {defect}.", variable.name));
        }
    }
    for source in &project.sources {
        if let Some(defect) = source.defect() {
            return broken(format!("In the data source “{}” {defect}.", source.name));
        }
    }
    Ok(())
}

/// The part of [`validate`] that concerns one page on its own.
pub(crate) fn validate_page(page: &Page) -> Result<(), Broken> {
    if page.root.kind != "page" {
        return broken(format!(
            "The page “{}” does not start with a page.",
            page.name
        ));
    }
    if page.root.depth() > MAX_NODE_DEPTH {
        return broken(format!(
            "Components can be inside each other at most {MAX_NODE_DEPTH} levels deep."
        ));
    }
    if let Some(defect) = crate::action::defect(&page.on_open) {
        return broken(format!("When “{}” opens, {defect}.", page.name));
    }
    let mut ids = std::collections::HashSet::new();
    validate_node(&page.root, &mut ids)
}

fn validate_node<'a>(
    node: &'a Node,
    ids: &mut std::collections::HashSet<&'a str>,
) -> Result<(), Broken> {
    if node.id.is_empty() {
        return broken(format!("The component “{}” has no id.", node.name));
    }
    if !ids.insert(&node.id) {
        return broken(format!("Two components have the id “{}”.", node.id));
    }
    if let Some(defect) = node
        .props
        .values()
        .find_map(Value::defect)
        .or_else(|| {
            node.events
                .values()
                .find_map(|list| crate::action::defect(list))
        })
        .or_else(|| layout_defect(&node.layout))
    {
        return broken(format!("In “{}” {defect}.", node.name));
    }
    for child in &node.children {
        crate::catalog::fits(&node.kind, &child.kind).map_err(Broken)?;
        validate_node(child, ids)?;
    }
    if let Some(most) = crate::catalog::component(&node.kind).and_then(|spec| spec.max_children) {
        if node.children.len() > most {
            return broken(format!(
                "“{}” has room for {most} components only.",
                node.name
            ));
        }
    }
    Ok(())
}

fn layout_defect(layout: &Layout) -> Option<&'static str> {
    let size = |size: Size| match size {
        Size::Fixed(points) => points,
        _ => 0.0,
    };
    let numbers = [
        size(layout.width),
        size(layout.height),
        layout.max_width.unwrap_or(0.0),
        layout.gap,
        layout.padding.top,
        layout.padding.right,
        layout.padding.bottom,
        layout.padding.left,
    ];
    numbers
        .iter()
        .any(|number| !number.is_finite() || *number < 0.0)
        .then_some("a size or distance is not a usable number")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_edges_are_short_in_json() {
        let layout = Layout {
            width: Size::Fill,
            height: Size::Fixed(120.0),
            padding: Edges::all(4.0),
            max_width: Some(480.5),
            ..Layout::default()
        };
        let json = serde_json::to_string(&layout).unwrap();
        assert_eq!(
            json,
            r#"{"width":"fill","height":120,"max_width":480.5,"padding":4}"#
        );
        assert_eq!(serde_json::from_str::<Layout>(&json).unwrap(), layout);
        let edges = Edges::sides(2.0, 1.0);
        let json = serde_json::to_string(&edges).unwrap();
        assert_eq!(serde_json::from_str::<Edges>(&json).unwrap(), edges);
        assert!(serde_json::from_str::<Size>("\"wide\"").is_err());
    }

    #[test]
    fn unknown_fields_are_kept() {
        let mut json = serde_json::to_value(Project::new("Shop")).unwrap();
        json["later"] = serde_json::json!({"a": [1, null]});
        json["window"]["shadow"] = true.into();
        json["pages"][0]["root"]["layout"]["tilt"] = 3.into();
        json["pages"][0]["root"]["note"] = "hi".into();
        let project: Project = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(serde_json::to_value(&project).unwrap(), json);
    }

    #[test]
    fn structure_is_checked() {
        let good = Project::new("Shop");
        assert_eq!(validate(&good), Ok(()));
        let damage: [fn(&mut Project); 8] = [
            |p| p.pages.clear(),
            |p| p.start_page = "nowhere".into(),
            |p| p.pages[0].id = "../home".into(),
            |p| p.pages[0].root.kind = "row".into(),
            |p| p.pages[0].root.id.clear(),
            |p| p.pages[0].root.layout.gap = f64::NAN,
            |p| {
                let page = p.pages[0].clone();
                p.pages.push(page);
            },
            |p| {
                let mut node = Node::new("tab");
                node.id = "t".into();
                p.pages[0].root.children.push(node);
            },
        ];
        for (index, change) in damage.iter().enumerate() {
            let mut project = good.clone();
            change(&mut project);
            assert!(validate(&project).is_err(), "damage {index} was not seen");
        }
    }

    #[test]
    fn a_kind_from_a_later_version_is_not_structural_damage() {
        let mut project = Project::new("Shop");
        let mut node = Node::new("hologram");
        node.id = "h".into();
        project.pages[0].root.children.push(node);
        assert_eq!(validate(&project), Ok(()));
    }
}
