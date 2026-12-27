//! Every component there is. The palette, the inspector, the checker, the
//! runtime and the export all read this list.
//!
//! How a component behaves at run time follows from its spec:
//!
//! - **Inputs** have a `value_prop`. The prop says what the input shows until
//!   the person changes it; when it is a formula, the input follows that
//!   formula. What the person typed is read as `<name>.<value_prop>`, so
//!   `email.value`. `ClearForm` drops it, and the prop counts again. With
//!   `save_to` the input also writes into a variable.
//! - **Data components** have a `source` prop: the name of a data source, a
//!   formula that gives a list, or a list of rows typed in directly.
//! - A component that **repeats** draws its children once per row. Inside
//!   them, and in props with `per_row`, `item` is the row.
//! - Clicking a row of a `table` or `list` makes it the selected row, read as
//!   `<name>.selected`, and as `<source>.selected` when it has a data source.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use crate::document::{Align, Edges, Formula, Justify, Node, Record, Size, Value};
use crate::style;

/// A component the user can put on a page.
pub struct ComponentSpec {
    /// The key stored in [`Node::kind`].
    pub kind: &'static str,
    pub title: &'static str,
    pub group: Group,
    /// One of [`style::ICONS`].
    pub icon: &'static str,
    /// What it is for, in one sentence.
    pub summary: &'static str,
    pub accepts: Accepts,
    /// The only kinds it can be directly inside of; `None` means any that
    /// accept it.
    pub parents: Option<&'static [&'static str]>,
    pub max_children: Option<usize>,
    /// The children are drawn once per row of `source`.
    pub repeats: bool,
    pub props: &'static [PropSpec],
    pub events: &'static [EventSpec],
    /// The prop the person using the application edits.
    pub value_prop: Option<&'static str>,
    /// What formulas can read besides `value_prop`.
    pub exposes: &'static [Exposed],
    /// Not offered in the palette, because it comes by itself.
    pub hidden: bool,
    make_sample: fn() -> Node,
}

/// The sections of the palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Group {
    Layout,
    Text,
    Input,
    Data,
    Feedback,
    Navigation,
    Media,
}

impl Group {
    pub const ALL: [Self; 7] = [
        Self::Layout,
        Self::Text,
        Self::Input,
        Self::Data,
        Self::Feedback,
        Self::Navigation,
        Self::Media,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Layout => "Layout",
            Self::Text => "Text",
            Self::Input => "Input",
            Self::Data => "Data",
            Self::Feedback => "Feedback",
            Self::Navigation => "Navigation",
            Self::Media => "Media",
        }
    }
}

/// What can be put inside a component.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Accepts {
    None,
    Any,
    Only(&'static [&'static str]),
}

/// One setting of a component.
#[derive(Debug, Clone)]
pub struct PropSpec {
    pub key: &'static str,
    pub title: &'static str,
    pub help: &'static str,
    pub editor: Editor,
    pub default: Value,
    pub group: PropGroup,
    /// A formula here is worked out for every row, with `item` as the row.
    pub per_row: bool,
}

/// The sections of the inspector.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PropGroup {
    Content,
    Data,
    Look,
    /// What the person may enter.
    Rules,
}

impl PropGroup {
    pub fn title(self) -> &'static str {
        match self {
            Self::Content => "Content",
            Self::Data => "Data",
            Self::Look => "Look",
            Self::Rules => "Rules",
        }
    }
}

/// How a prop is edited. Whatever the editor, a prop can also be a formula.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Editor {
    /// One line. May embed formulas: `Hello {user.name}`.
    Text,
    /// Several lines. May embed formulas.
    LongText,
    Number {
        min: f64,
        max: f64,
        step: f64,
    },
    Switch,
    Choice(&'static [ChoiceOption]),
    /// A theme colour or `#RRGGBB`.
    Color,
    /// One of [`style::ICONS`], or nothing.
    Icon,
    /// The path of a picture inside the project.
    Image,
    /// A list of texts.
    Options,
    /// See [`Column`].
    Columns,
    /// See [`Series`].
    Series,
    /// The name of a data source, a formula, or a list of records.
    Source,
    /// The name of a field of the rows in `source`.
    Field,
    /// The name of a variable.
    Variable,
    /// Any value: typed in, or worked out by a formula.
    Formula,
}

/// `(key, title)`; the key is what the project stores.
pub type ChoiceOption = (&'static str, &'static str);

impl PropSpec {
    /// Whether a text in this prop may embed formulas in braces.
    pub fn is_template(&self) -> bool {
        matches!(self.editor, Editor::Text | Editor::LongText)
    }

    /// Whether a value fits the editor. A formula and nothing always fit.
    pub fn accepts(&self, value: &Value) -> bool {
        if matches!(value, Value::Formula(_) | Value::Empty) {
            return true;
        }
        match self.editor {
            Editor::Text | Editor::LongText | Editor::Image => matches!(value, Value::Text(_)),
            Editor::Number { min, max, .. } => value
                .as_number()
                .is_some_and(|number| (min..=max).contains(&number)),
            Editor::Switch => matches!(value, Value::Bool(_)),
            Editor::Choice(options) => value
                .as_text()
                .is_some_and(|text| options.iter().any(|(key, _)| *key == text)),
            Editor::Color => value.as_text().is_some_and(style::is_color),
            Editor::Icon => value
                .as_text()
                .is_some_and(|text| style::ICONS.contains(&text)),
            Editor::Options => value
                .as_list()
                .is_some_and(|items| items.iter().all(|item| matches!(item, Value::Text(_)))),
            Editor::Columns | Editor::Series => value
                .as_list()
                .is_some_and(|items| items.iter().all(|item| matches!(item, Value::Record(_)))),
            Editor::Source => match value {
                Value::Text(_) => true,
                Value::List(rows) => rows.iter().all(|row| matches!(row, Value::Record(_))),
                _ => false,
            },
            Editor::Field | Editor::Variable => matches!(value, Value::Text(_)),
            Editor::Formula => true,
        }
    }
}

/// Something that can happen to a component.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EventSpec {
    pub key: &'static str,
    /// The start of a sentence: `When clicked`.
    pub title: &'static str,
    /// The actions can use `item`, the row it happened to.
    pub gives_item: bool,
}

/// Something a formula can read from a component.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Exposed {
    pub name: &'static str,
    pub title: &'static str,
}

impl ComponentSpec {
    /// The component as it is dropped from the palette, with useful example
    /// content. Ids are empty and names are the kinds; the editor fills in
    /// both when it inserts.
    pub fn sample(&self) -> Node {
        let mut node = (self.make_sample)();
        node.walk_mut(&mut |node| {
            node.id.clear();
            if node.name.is_empty() {
                node.name.clone_from(&node.kind);
            }
        });
        node
    }

    pub fn prop(&self, key: &str) -> Option<&'static PropSpec> {
        self.props.iter().find(|prop| prop.key == key)
    }

    pub fn event(&self, key: &str) -> Option<&'static EventSpec> {
        self.events.iter().find(|event| event.key == key)
    }

    /// Everything a formula can read after the name of the component.
    pub fn exposed(&self) -> Vec<Exposed> {
        let value = self.value_prop.map(|name| Exposed {
            name,
            title: if name == "open" {
                "Yes while it is open"
            } else {
                "What it holds now"
            },
        });
        value
            .into_iter()
            .chain(self.exposes.iter().copied())
            .collect()
    }

    /// Whether the person using the application enters something in it.
    pub fn is_input(&self) -> bool {
        self.group == Group::Input && self.value_prop.is_some()
    }

    pub fn is_container(&self) -> bool {
        self.accepts != Accepts::None
    }
}

/// Finds a component by its kind.
pub fn component(kind: &str) -> Option<&'static ComponentSpec> {
    static BY_KIND: OnceLock<BTreeMap<&'static str, &'static ComponentSpec>> = OnceLock::new();
    BY_KIND
        .get_or_init(|| catalog().iter().map(|spec| (spec.kind, spec)).collect())
        .get(kind)
        .copied()
}

/// Whether a component may be directly inside another. The error is a sentence
/// for the user. Kinds from a later version are allowed anywhere.
pub fn fits(parent: &str, child: &str) -> Result<(), String> {
    let title = |kind: &str| component(kind).map_or(kind.to_string(), |spec| spec.title.into());
    if let Some(spec) = component(child) {
        if let Some(parents) = spec.parents {
            if component(parent).is_some() && !parents.contains(&parent) {
                let place: Vec<String> = parents.iter().map(|kind| title(kind)).collect();
                return Err(if place.is_empty() {
                    format!("“{}” cannot be inside another component.", spec.title)
                } else {
                    format!(
                        "“{}” can only be put directly inside “{}”.",
                        spec.title,
                        place.join("” or “")
                    )
                });
            }
        }
    }
    match component(parent).map(|spec| spec.accepts) {
        Some(Accepts::None) => Err(format!("Nothing can be put inside “{}”.", title(parent))),
        Some(Accepts::Only(kinds)) if !kinds.contains(&child) => {
            let kinds: Vec<String> = kinds.iter().map(|kind| title(kind)).collect();
            Err(format!(
                "Only “{}” can be put directly inside “{}”.",
                kinds.join("” or “"),
                title(parent)
            ))
        }
        _ => Ok(()),
    }
}

/// One column of a table.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Column {
    /// The field of the row it shows.
    pub field: String,
    pub title: String,
    /// A style for [`FORMAT`](crate::formula::Function::Format), such as
    /// `currency`; empty shows the value as it is.
    pub format: String,
    /// In points; without one the free space is shared.
    pub width: Option<f64>,
    pub align: ColumnAlign,
    /// Show the value as a badge instead of a text.
    pub badge: bool,
    /// Shown instead of `field`, worked out for every row with `item`.
    pub value: Option<Formula>,
    /// What this version does not understand, kept for a later one.
    pub extra: Record,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColumnAlign {
    #[default]
    Start,
    Center,
    End,
}

impl Column {
    pub fn new(field: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            field: field.into(),
            title: title.into(),
            ..Self::default()
        }
    }

    /// Reads the value of a prop with [`Editor::Columns`]. Anything that is
    /// not a column is skipped.
    pub fn list_from(value: &Value) -> Vec<Self> {
        records(value)
            .map(|row| Self {
                field: text_in(row, "field"),
                title: text_in(row, "title"),
                format: text_in(row, "format"),
                width: row.get("width").and_then(Value::as_number),
                align: match text_in(row, "align").as_str() {
                    "center" => ColumnAlign::Center,
                    "end" => ColumnAlign::End,
                    _ => ColumnAlign::Start,
                },
                badge: row.get("badge") == Some(&Value::Bool(true)),
                value: row.get("value").and_then(Value::as_formula).cloned(),
                extra: Record::new(),
            })
            .zip(records(value))
            .map(|(mut column, row)| {
                column.extra = not_in(row, &column.to_record());
                column
            })
            .collect()
    }

    /// The value to store in the prop.
    pub fn list_to(columns: &[Self]) -> Value {
        Value::List(
            columns
                .iter()
                .map(|column| Value::Record(column.to_record()))
                .collect(),
        )
    }

    fn to_record(&self) -> Record {
        let mut row = self.extra.clone();
        put_text(&mut row, "field", &self.field);
        put_text(&mut row, "title", &self.title);
        put_text(&mut row, "format", &self.format);
        if let Some(width) = self.width {
            row.insert("width".into(), width.into());
        }
        match self.align {
            ColumnAlign::Start => {}
            ColumnAlign::Center => put_text(&mut row, "align", "center"),
            ColumnAlign::End => put_text(&mut row, "align", "end"),
        }
        if self.badge {
            row.insert("badge".into(), true.into());
        }
        if let Some(value) = &self.value {
            row.insert("value".into(), value.clone().into());
        }
        row
    }
}

/// The rows of a chart with those of the same name put together: `name` is the
/// field with the name, and `numbers` are the fields to add up. The names stay
/// in the order they are first found in.
///
/// Rows whose fields are inside other fields stay as they are.
pub fn add_up(rows: Vec<Value>, name: &str, numbers: &[&str]) -> Vec<Value> {
    if name.contains('.') || numbers.iter().any(|field| field.contains('.')) {
        return rows;
    }
    let number = |row: &Record, field: &str| match row.get(field) {
        Some(Value::Number(number)) => Some(*number),
        Some(Value::Text(text)) => text.trim().parse::<f64>().ok().filter(|n| n.is_finite()),
        _ => None,
    };
    let mut places: BTreeMap<String, usize> = BTreeMap::new();
    let mut sums: Vec<Value> = Vec::new();
    for row in rows {
        let Value::Record(row) = row else { continue };
        let key = row.get(name).map(Value::to_text).unwrap_or_default();
        let place = *places.entry(key).or_insert(sums.len());
        let Some(Value::Record(sum)) = sums.get_mut(place) else {
            sums.push(Value::Record(row));
            continue;
        };
        for field in numbers {
            if let Some(more) = number(&row, field) {
                let now = number(sum, field).unwrap_or(0.0);
                sum.insert((*field).to_string(), Value::Number(now + more));
            }
        }
    }
    sums
}

/// One line, or one colour of bars, in a chart.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Series {
    /// The field of the row with the numbers.
    pub field: String,
    pub title: String,
    /// A theme colour or `#RRGGBB`; without one the chart chooses.
    pub color: Option<String>,
    /// What this version does not understand, kept for a later one.
    pub extra: Record,
}

impl Series {
    pub fn new(field: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            field: field.into(),
            title: title.into(),
            ..Self::default()
        }
    }

    /// Reads the value of a prop with [`Editor::Series`].
    pub fn list_from(value: &Value) -> Vec<Self> {
        records(value)
            .map(|row| Self {
                field: text_in(row, "field"),
                title: text_in(row, "title"),
                color: Some(text_in(row, "color")).filter(|color| !color.is_empty()),
                extra: Record::new(),
            })
            .zip(records(value))
            .map(|(mut series, row)| {
                series.extra = not_in(row, &series.to_record());
                series
            })
            .collect()
    }

    /// The value to store in the prop.
    pub fn list_to(series: &[Self]) -> Value {
        Value::List(
            series
                .iter()
                .map(|series| Value::Record(series.to_record()))
                .collect(),
        )
    }

    fn to_record(&self) -> Record {
        let mut row = self.extra.clone();
        put_text(&mut row, "field", &self.field);
        put_text(&mut row, "title", &self.title);
        put_text(&mut row, "color", self.color.as_deref().unwrap_or(""));
        row
    }
}

fn records(value: &Value) -> impl Iterator<Item = &Record> {
    value
        .as_list()
        .unwrap_or_default()
        .iter()
        .filter_map(Value::as_record)
}

/// The entries of a row that `known` does not have with the same value.
fn not_in(row: &Record, known: &Record) -> Record {
    row.iter()
        // An empty text or a `false` is what leaving it out means.
        .filter(|(_, value)| !value.is_empty() && **value != Value::Bool(false))
        .filter(|(key, value)| known.get(*key) != Some(value))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

fn text_in(row: &Record, key: &str) -> String {
    row.get(key)
        .and_then(Value::as_text)
        .unwrap_or_default()
        .to_string()
}

fn put_text(row: &mut Record, key: &str, text: &str) {
    if !text.is_empty() {
        row.insert(key.into(), text.into());
    }
}

/// The names of the styles of `FORMAT`, for props that have one.
pub const FORMATS: &[ChoiceOption] = &[
    ("", "As it is"),
    ("number", "Number"),
    ("integer", "Whole number"),
    ("currency", "Currency"),
    ("percent", "Percent"),
    ("date", "Date"),
    ("long date", "Long date"),
    ("time", "Time"),
    ("date and time", "Date and time"),
];

const TONES: &[ChoiceOption] = &[
    ("neutral", "Neutral"),
    ("accent", "Accent"),
    ("success", "Success"),
    ("warning", "Warning"),
    ("danger", "Danger"),
];
const VARIANTS: &[ChoiceOption] = &[
    ("primary", "Primary"),
    ("secondary", "Secondary"),
    ("ghost", "Quiet"),
    ("destructive", "Dangerous"),
    ("link", "Link"),
];
const SIZES: &[ChoiceOption] = &[("sm", "Small"), ("md", "Medium"), ("lg", "Large")];
const DIRECTIONS: &[ChoiceOption] = &[("horizontal", "Across"), ("vertical", "Down")];
const TEXT_ALIGNS: &[ChoiceOption] = &[("start", "Start"), ("center", "Center"), ("end", "End")];

fn prop(
    key: &'static str,
    title: &'static str,
    editor: Editor,
    default: impl Into<Value>,
    group: PropGroup,
    help: &'static str,
) -> PropSpec {
    PropSpec {
        key,
        title,
        help,
        editor,
        default: default.into(),
        group,
        per_row: false,
    }
}

fn choice(
    key: &'static str,
    title: &'static str,
    options: &'static [ChoiceOption],
    default: &'static str,
    help: &'static str,
) -> PropSpec {
    prop(
        key,
        title,
        Editor::Choice(options),
        default,
        PropGroup::Look,
        help,
    )
}

fn number(min: f64, max: f64, step: f64) -> Editor {
    Editor::Number { min, max, step }
}

const ANY_NUMBER: Editor = Editor::Number {
    min: -1e12,
    max: 1e12,
    step: 1.0,
};

fn source_prop() -> PropSpec {
    prop(
        "source",
        "Data",
        Editor::Source,
        Value::Empty,
        PropGroup::Data,
        "Where the rows come from.",
    )
}

fn event(key: &'static str, title: &'static str) -> EventSpec {
    EventSpec {
        key,
        title,
        gives_item: false,
    }
}

fn row_event(key: &'static str, title: &'static str) -> EventSpec {
    EventSpec {
        key,
        title,
        gives_item: true,
    }
}

/// The props every input has, around its own ones.
fn input(value: PropSpec, own: Vec<PropSpec>) -> Vec<PropSpec> {
    use PropGroup::{Content, Data, Rules};
    let mut props = vec![
        prop(
            "label",
            "Label",
            Editor::Text,
            "",
            Content,
            "Says what to enter. Screen readers read it aloud.",
        ),
        value,
    ];
    props.extend(own);
    props.extend([
        prop(
            "help",
            "Help text",
            Editor::Text,
            "",
            Content,
            "A small line under the input.",
        ),
        prop(
            "save_to",
            "Save to variable",
            Editor::Variable,
            Value::Empty,
            Data,
            "Every change is also written to this variable.",
        ),
        prop(
            "required",
            "Required",
            Editor::Switch,
            false,
            Rules,
            "“Check the inputs” fails while this is empty.",
        ),
        prop(
            "valid_when",
            "Valid when",
            Editor::Formula,
            Value::Empty,
            Rules,
            "A condition for what was entered, for example LEN(phone.value) > 5.",
        ),
        prop(
            "invalid_message",
            "Message when wrong",
            Editor::Text,
            "",
            Rules,
            "Shown under the input when the condition is not met.",
        ),
    ]);
    props
}

fn value_prop(editor: Editor, default: impl Into<Value>) -> PropSpec {
    prop(
        "value",
        "Value",
        editor,
        default,
        PropGroup::Content,
        "What it shows until somebody changes it.",
    )
}

fn placeholder() -> PropSpec {
    prop(
        "placeholder",
        "Placeholder",
        Editor::Text,
        "",
        PropGroup::Content,
        "Shown while it is empty.",
    )
}

fn options_prop() -> PropSpec {
    prop(
        "options",
        "Options",
        Editor::Options,
        Value::List(Vec::new()),
        PropGroup::Content,
        "What can be chosen. A formula can take them from a list: categories.rows.name.",
    )
}

/// The parts of a spec that most components leave alone.
fn spec(
    kind: &'static str,
    title: &'static str,
    group: Group,
    icon: &'static str,
    summary: &'static str,
    make_sample: fn() -> Node,
) -> ComponentSpec {
    ComponentSpec {
        kind,
        title,
        group,
        icon,
        summary,
        accepts: Accepts::None,
        parents: None,
        max_children: None,
        repeats: false,
        props: &[],
        events: &[],
        value_prop: None,
        exposes: &[],
        hidden: false,
        make_sample,
    }
}

impl ComponentSpec {
    fn accepts(mut self, accepts: Accepts) -> Self {
        self.accepts = accepts;
        self
    }
    // The catalog is built once and lives as long as the program, so its
    // lists may as well be static; that gives the specs simple types.
    fn props(mut self, props: Vec<PropSpec>) -> Self {
        self.props = props.leak();
        self
    }
    fn events(mut self, events: Vec<EventSpec>) -> Self {
        self.events = events.leak();
        self
    }
    fn value(mut self, key: &'static str) -> Self {
        self.value_prop = Some(key);
        self
    }
    fn exposes(mut self, exposes: &'static [Exposed]) -> Self {
        self.exposes = exposes;
        self
    }
    fn parents(mut self, parents: &'static [&'static str]) -> Self {
        self.parents = Some(parents);
        self
    }
}

/// A component with props, for samples and templates.
pub(crate) fn node<'a>(kind: &str, props: impl IntoIterator<Item = (&'a str, Value)>) -> Node {
    let mut node = Node::new(kind);
    node.props = props
        .into_iter()
        .map(|(key, value)| (key.to_string(), value))
        .collect();
    node
}

fn wide(mut node: Node) -> Node {
    node.layout.width = Size::Fill;
    node
}

fn labelled(kind: &str, label: &str) -> Node {
    wide(node(kind, [("label", label.into())]))
}

fn texts(items: &[&str]) -> Value {
    Value::from(items.to_vec())
}

fn example_sales() -> Value {
    Value::List(
        [
            ("Jan", 12, 8),
            ("Feb", 18, 11),
            ("Mar", 15, 14),
            ("Apr", 24, 16),
            ("May", 28, 21),
        ]
        .into_iter()
        .map(|(month, sales, costs)| {
            Value::record([
                ("month", Value::text(month)),
                ("sales", sales.into()),
                ("costs", costs.into()),
            ])
        })
        .collect(),
    )
}

fn example_people() -> Value {
    Value::List(
        [
            ("Ana Putri", "ana@example.com", "Active"),
            ("Ben Carter", "ben@example.com", "Active"),
            ("Chen Wei", "chen@example.com", "Paused"),
        ]
        .into_iter()
        .map(|(name, email, status)| {
            Value::record([("name", name), ("email", email), ("status", status)])
        })
        .collect(),
    )
}

/// Every component, in the order of the palette.
pub fn catalog() -> &'static [ComponentSpec] {
    static CATALOG: OnceLock<Vec<ComponentSpec>> = OnceLock::new();
    CATALOG.get_or_init(|| {
        let mut all = layout();
        all.extend(text());
        all.extend(inputs());
        all.extend(data());
        all.extend(feedback());
        all.extend(navigation());
        all.extend(media());
        all
    })
}

fn layout() -> Vec<ComponentSpec> {
    use Group::Layout as G;
    use PropGroup::{Content, Look};
    let page = ComponentSpec {
        hidden: true,
        ..spec(
            "page",
            "Page",
            G,
            "menu",
            "The page itself. Its content goes from top to bottom.",
            || crate::document::Page::new("", "").root,
        )
    }
    .accepts(Accepts::Any)
    .parents(&[]);
    let tab = spec("tab", "Tab", G, "plus", "One tab with its content.", || {
        let mut tab = wide(node("tab", [("title", "New tab".into())]));
        tab.layout.gap = 3.0;
        tab
    })
    .accepts(Accepts::Any)
    .parents(&["tabs"])
    .props(vec![prop(
        "title",
        "Title",
        Editor::Text,
        "Tab",
        Content,
        "The text on the tab.",
    )]);
    let split = ComponentSpec {
        max_children: Some(2),
        ..spec(
            "split",
            "Split view",
            G,
            "menu",
            "Two parts with a line between them that can be dragged.",
            || {
                let mut split = wide(Node::new("split"));
                split.layout.height = Size::Fixed(320.0);
                split.children = ["First part", "Second part"]
                    .map(|text| {
                        let mut column = wide(Node::new("column"));
                        column.layout.height = Size::Fill;
                        column.layout.padding = Edges::all(4.0);
                        column.children = vec![node("text", [("text", text.into())])];
                        column
                    })
                    .into();
                split
            },
        )
    }
    .accepts(Accepts::Any)
    .props(vec![
        choice(
            "direction",
            "Direction",
            DIRECTIONS,
            "horizontal",
            "Side by side, or one above the other.",
        ),
        prop(
            "fraction",
            "Share of the first part",
            number(0.05, 0.95, 0.05),
            0.3,
            Look,
            "0.3 gives the first part 30 percent.",
        ),
    ]);

    vec![
        page,
        spec(
            "row",
            "Row",
            G,
            "ellipsis",
            "Puts components next to each other.",
            || {
                let mut row = wide(Node::new("row"));
                row.layout.gap = 3.0;
                row.layout.align = Align::Center;
                row.children = vec![
                    node("button", [("label", "Save".into())]),
                    node(
                        "button",
                        [("label", "Cancel".into()), ("variant", "secondary".into())],
                    ),
                ];
                row
            },
        )
        .accepts(Accepts::Any)
        .props(vec![prop(
            "wrap",
            "Wrap",
            Editor::Switch,
            false,
            Look,
            "Continue on a new line when there is no room.",
        )]),
        spec(
            "column",
            "Column",
            G,
            "menu",
            "Puts components below each other.",
            || {
                let mut column = wide(Node::new("column"));
                column.layout.gap = 3.0;
                column.children = vec![
                    node(
                        "heading",
                        [("text", "Title".into()), ("level", "title3".into())],
                    ),
                    node("text", [("text", "Write something here.".into())]),
                ];
                column
            },
        )
        .accepts(Accepts::Any),
        spec(
            "grid",
            "Grid",
            G,
            "menu",
            "Puts components in columns of the same width.",
            || {
                let mut grid = wide(node("grid", [("columns", 2.into())]));
                grid.layout.gap = 4.0;
                grid.children = ["Orders", "Revenue", "Customers", "Returns"]
                    .into_iter()
                    .zip([128, 4200, 56, 3])
                    .map(|(label, value)| {
                        let mut stat = wide(node(
                            "stat",
                            [("label", label.into()), ("value", value.into())],
                        ));
                        if label == "Revenue" {
                            stat.props.insert("format".into(), "currency".into());
                        }
                        stat
                    })
                    .collect();
                grid
            },
        )
        .accepts(Accepts::Any)
        .props(vec![
            prop(
                "columns",
                "Columns",
                number(1.0, 12.0, 1.0),
                2,
                Look,
                "How many components fit next to each other.",
            ),
            prop(
                "min_column_width",
                "Narrowest column",
                number(0.0, 1000.0, 10.0),
                0,
                Look,
                "In points. In a small window there are fewer columns, so none gets narrower than this.",
            ),
        ]),
        spec(
            "card",
            "Card",
            G,
            "info",
            "A box that holds things together.",
            || {
                let mut card = wide(node("card", [("title", "Card title".into())]));
                card.layout.padding = Edges::all(4.0);
                card.layout.gap = 3.0;
                card.children = vec![node("text", [("text", "Put anything in here.".into())])];
                card
            },
        )
        .accepts(Accepts::Any)
        .props(vec![
            prop(
                "title",
                "Title",
                Editor::Text,
                "",
                Content,
                "Shown at the top. Leave it empty for none.",
            ),
            prop(
                "subtitle",
                "Subtitle",
                Editor::Text,
                "",
                Content,
                "A smaller line below the title.",
            ),
        ])
        .events(vec![event("click", "When clicked")]),
        split,
        spec(
            "tabs",
            "Tabs",
            G,
            "menu",
            "Several parts in one place, one visible at a time.",
            || {
                let mut tabs = wide(Node::new("tabs"));
                tabs.children = ["General", "Details"]
                    .map(|title| {
                        let mut tab = wide(node("tab", [("title", title.into())]));
                        tab.layout.gap = 3.0;
                        let text = format!("The content of {title}.");
                        tab.children = vec![node("text", [("text", text.into())])];
                        tab
                    })
                    .into();
                tabs
            },
        )
        .accepts(Accepts::Only(&["tab"]))
        .props(vec![
            prop(
                "value",
                "Open tab",
                number(1.0, 99.0, 1.0),
                1,
                Content,
                "The first tab is number 1.",
            ),
            choice(
                "variant",
                "Style",
                &[
                    ("underline", "Underline"),
                    ("segmented", "Segments"),
                    ("enclosed", "Enclosed"),
                ],
                "underline",
                "How the tabs look.",
            ),
        ])
        .events(vec![event("change", "When another tab opens")])
        .value("value"),
        tab,
        spec(
            "scroll",
            "Scroll area",
            G,
            "chevron.down",
            "Scrolls when its content does not fit.",
            || {
                let mut scroll = wide(Node::new("scroll"));
                scroll.layout.height = Size::Fixed(240.0);
                scroll.layout.gap = 3.0;
                scroll.children = vec![node(
                    "text",
                    [("text", "Long content goes in here.".into())],
                )];
                scroll
            },
        )
        .accepts(Accepts::Any)
        .props(vec![choice(
            "direction",
            "Direction",
            &[
                ("vertical", "Down"),
                ("horizontal", "Across"),
                ("both", "Both"),
            ],
            "vertical",
            "Which way it scrolls.",
        )]),
        spec(
            "divider",
            "Divider",
            G,
            "minus",
            "A thin line between things.",
            || wide(Node::new("divider")),
        )
        .props(vec![choice(
            "direction",
            "Direction",
            DIRECTIONS,
            "horizontal",
            "Across, or down between the parts of a row.",
        )]),
        spec(
            "spacer",
            "Space",
            G,
            "ellipsis",
            "Takes the free room and pushes other things apart.",
            || {
                let mut spacer = wide(Node::new("spacer"));
                spacer.layout.height = Size::Fill;
                spacer
            },
        ),
    ]
}

fn text() -> Vec<ComponentSpec> {
    use Group::Text as G;
    use PropGroup::{Content, Look};
    let color = |default: &'static str| {
        prop(
            "color",
            "Color",
            Editor::Color,
            default,
            Look,
            "A color of the theme fits light and dark.",
        )
    };
    let align = || {
        choice(
            "text_align",
            "Alignment",
            TEXT_ALIGNS,
            "start",
            "Where the lines begin.",
        )
    };
    vec![
        spec(
            "heading",
            "Heading",
            G,
            "menu",
            "A title above a page or a part of it.",
            || node("heading", [("text", "Heading".into())]),
        )
        .props(vec![
            prop("text", "Text", Editor::Text, "", Content, "What it says."),
            choice(
                "level",
                "Size",
                &[
                    ("large_title", "Largest"),
                    ("title1", "Very large"),
                    ("title2", "Large"),
                    ("title3", "Medium"),
                    ("headline", "Small"),
                ],
                "title2",
                "Use one large heading on a page.",
            ),
            color("label"),
            align(),
        ]),
        spec(
            "text",
            "Text",
            G,
            "menu",
            "One or more lines of text.",
            || node("text", [("text", "Write something helpful here.".into())]),
        )
        .props(vec![
            prop(
                "text",
                "Text",
                Editor::LongText,
                "",
                Content,
                "What it says. {user.name} puts a value in the text.",
            ),
            choice(
                "size",
                "Size",
                &[
                    ("body", "Normal"),
                    ("callout", "Slightly smaller"),
                    ("subheadline", "Small"),
                    ("footnote", "Smaller"),
                    ("caption1", "Smallest"),
                ],
                "body",
                "How large the letters are.",
            ),
            choice(
                "weight",
                "Weight",
                &[
                    ("regular", "Normal"),
                    ("medium", "Medium"),
                    ("semibold", "Semibold"),
                    ("bold", "Bold"),
                ],
                "regular",
                "How thick the letters are.",
            ),
            color("label"),
            align(),
            prop(
                "max_lines",
                "Longest, in lines",
                number(0.0, 100.0, 1.0),
                0,
                Look,
                "Longer text ends in an ellipsis. 0 shows everything.",
            ),
        ]),
        spec(
            "badge",
            "Badge",
            G,
            "check",
            "A small label for a state or a number.",
            || node("badge", [("text", "New".into()), ("tone", "accent".into())]),
        )
        .props(vec![
            prop("text", "Text", Editor::Text, "", Content, "What it says."),
            choice(
                "tone",
                "Tone",
                TONES,
                "neutral",
                "The meaning of its color.",
            ),
            choice(
                "variant",
                "Style",
                &[
                    ("soft", "Soft"),
                    ("solid", "Filled"),
                    ("outline", "Outline"),
                ],
                "soft",
                "How strong it looks.",
            ),
        ]),
        spec(
            "link",
            "Link",
            G,
            "chevron.right",
            "Text that opens a web page or does something.",
            || {
                node(
                    "link",
                    [
                        ("text", "Learn more".into()),
                        ("url", "https://example.com".into()),
                    ],
                )
            },
        )
        .props(vec![
            prop("text", "Text", Editor::Text, "", Content, "What it says."),
            prop(
                "url",
                "Address",
                Editor::Text,
                "",
                Content,
                "Opens in the browser. Leave it empty to use actions instead.",
            ),
        ])
        .events(vec![event("click", "When clicked")]),
    ]
}

fn inputs() -> Vec<ComponentSpec> {
    use Group::Input as G;
    use PropGroup::{Content, Look, Rules};
    let click = || vec![event("click", "When clicked")];
    let change = || vec![event("change", "When changed")];
    let change_submit = || {
        vec![
            event("change", "When changed"),
            event("submit", "When Enter is pressed"),
        ]
    };
    vec![
        spec(
            "button",
            "Button",
            G,
            "plus",
            "Does something when it is clicked.",
            || node("button", [("label", "Button".into())]),
        )
        .props(vec![
            prop(
                "label",
                "Text",
                Editor::Text,
                "Button",
                Content,
                "Say what happens, for example “Save customer”.",
            ),
            prop(
                "icon",
                "Icon",
                Editor::Icon,
                Value::Empty,
                Content,
                "Shown before the text.",
            ),
            choice(
                "variant",
                "Style",
                VARIANTS,
                "primary",
                "Use one primary button in a place.",
            ),
            choice("size", "Size", SIZES, "md", "How large it is."),
            prop(
                "busy",
                "Busy",
                Editor::Switch,
                false,
                Look,
                "Shows that something is going on and cannot be clicked meanwhile. customers.loading fits here.",
            ),
        ])
        .events(click()),
        spec(
            "icon_button",
            "Icon button",
            G,
            "star",
            "A small button with only an icon.",
            || {
                node(
                    "icon_button",
                    [("icon", "plus".into()), ("label", "Add".into())],
                )
            },
        )
        .props(vec![
            prop("icon", "Icon", Editor::Icon, "plus", Content, "The picture on it."),
            prop(
                "label",
                "Name",
                Editor::Text,
                "",
                Content,
                "Not visible, but read aloud and shown when the pointer rests on it.",
            ),
            choice("variant", "Style", VARIANTS, "ghost", "How strong it looks."),
            choice("size", "Size", SIZES, "md", "How large it is."),
        ])
        .events(click()),
        spec(
            "text_field",
            "Text field",
            G,
            "minus",
            "One line to type in.",
            || {
                let mut field = labelled("text_field", "Name");
                field
                    .props
                    .insert("placeholder".into(), "Your name".into());
                field
            },
        )
        .props(input(
            value_prop(Editor::Text, ""),
            vec![
                placeholder(),
                choice(
                    "mode",
                    "Kind",
                    &[
                        ("text", "Text"),
                        ("email", "Email address"),
                        ("password", "Password"),
                        ("search", "Search"),
                        ("phone", "Phone number"),
                        ("url", "Web address"),
                    ],
                    "text",
                    "“Check the inputs” also checks email and web addresses.",
                ),
                prop(
                    "max_length",
                    "Longest, in characters",
                    number(0.0, 100_000.0, 1.0),
                    0,
                    Rules,
                    "0 means no limit.",
                ),
            ],
        ))
        .events(change_submit())
        .value("value"),
        spec(
            "text_area",
            "Text area",
            G,
            "menu",
            "Several lines to type in.",
            || labelled("text_area", "Notes"),
        )
        .props(input(
            value_prop(Editor::LongText, ""),
            vec![
                placeholder(),
                prop(
                    "rows",
                    "Visible lines",
                    number(1.0, 50.0, 1.0),
                    4,
                    Look,
                    "How tall it is.",
                ),
                prop(
                    "max_length",
                    "Longest, in characters",
                    number(0.0, 1_000_000.0, 1.0),
                    0,
                    Rules,
                    "0 means no limit.",
                ),
            ],
        ))
        .events(change())
        .value("value"),
        spec(
            "number_field",
            "Number field",
            G,
            "plus",
            "A number, typed or changed in steps.",
            || {
                let mut field = labelled("number_field", "Amount");
                field.props.insert("value".into(), 1.into());
                field
            },
        )
        .props(input(
            value_prop(ANY_NUMBER, Value::Empty),
            vec![
                prop("min", "Smallest", ANY_NUMBER, Value::Empty, Rules, "Leave it empty for no limit."),
                prop("max", "Largest", ANY_NUMBER, Value::Empty, Rules, "Leave it empty for no limit."),
                prop(
                    "step",
                    "Step",
                    number(0.000_001, 1e9, 1.0),
                    1,
                    Rules,
                    "How much one click adds.",
                ),
                prop(
                    "decimals",
                    "Digits after the point",
                    number(0.0, 6.0, 1.0),
                    0,
                    Look,
                    "0 for whole numbers.",
                ),
            ],
        ))
        .events(change_submit())
        .value("value"),
        spec(
            "checkbox",
            "Checkbox",
            G,
            "check",
            "Something to tick, for example to agree.",
            || node("checkbox", [("label", "I agree".into())]),
        )
        .props(input(value_prop(Editor::Switch, false), vec![]))
        .events(change())
        .value("value"),
        spec(
            "switch",
            "Switch",
            G,
            "check",
            "Turns something on or off at once.",
            || node("switch", [("label", "Send notifications".into())]),
        )
        .props(input(value_prop(Editor::Switch, false), vec![]))
        .events(change())
        .value("value"),
        spec(
            "radio",
            "Radio buttons",
            G,
            "check",
            "A few options, all visible, one can be chosen.",
            || {
                let mut radio = labelled("radio", "Size");
                radio
                    .props
                    .insert("options".into(), texts(&["Small", "Medium", "Large"]));
                radio.props.insert("value".into(), "Medium".into());
                radio
            },
        )
        .props(input(
            value_prop(Editor::Text, ""),
            vec![
                options_prop(),
                choice(
                    "direction",
                    "Direction",
                    &[("vertical", "Down"), ("horizontal", "Across")],
                    "vertical",
                    "How the options are placed.",
                ),
            ],
        ))
        .events(change())
        .value("value"),
        spec(
            "select",
            "Dropdown",
            G,
            "chevron.down",
            "Chooses one option from a list that opens.",
            || {
                let mut select = labelled("select", "Status");
                select
                    .props
                    .insert("options".into(), texts(&["Active", "Paused", "Closed"]));
                select
                    .props
                    .insert("placeholder".into(), "Choose a status".into());
                select
            },
        )
        .props(input(
            value_prop(Editor::Text, ""),
            vec![options_prop(), placeholder()],
        ))
        .events(change())
        .value("value"),
        spec(
            "combo_box",
            "Searchable dropdown",
            G,
            "search",
            "Chooses from a long list by typing.",
            || {
                let mut combo = labelled("combo_box", "City");
                combo.props.insert(
                    "options".into(),
                    texts(&["Amsterdam", "Jakarta", "London", "New York", "Tokyo"]),
                );
                combo
                    .props
                    .insert("placeholder".into(), "Type to search".into());
                combo
            },
        )
        .props(input(
            value_prop(Editor::Text, ""),
            vec![
                options_prop(),
                placeholder(),
                prop(
                    "allow_other",
                    "Allow other values",
                    Editor::Switch,
                    false,
                    Rules,
                    "Accept a text that is not in the list.",
                ),
            ],
        ))
        .events(change())
        .value("value"),
        spec(
            "slider",
            "Slider",
            G,
            "minus",
            "A number chosen by dragging.",
            || {
                let mut slider = labelled("slider", "Volume");
                slider.props.insert("value".into(), 50.into());
                slider
            },
        )
        .props(input(
            value_prop(ANY_NUMBER, 0),
            vec![
                prop("min", "Smallest", ANY_NUMBER, 0, Rules, "The value at the start."),
                prop("max", "Largest", ANY_NUMBER, 100, Rules, "The value at the end."),
                prop(
                    "step",
                    "Step",
                    number(0.000_001, 1e9, 1.0),
                    1,
                    Rules,
                    "The distance between two values.",
                ),
                prop(
                    "show_value",
                    "Show the value",
                    Editor::Switch,
                    true,
                    Look,
                    "Shows the number next to the slider.",
                ),
            ],
        ))
        .events(change())
        .value("value"),
        spec(
            "date_picker",
            "Date picker",
            G,
            "calendar",
            "Chooses a date from a calendar.",
            || {
                let mut date = labelled("date_picker", "Date");
                date.props
                    .insert("value".into(), Value::formula("TODAY()"));
                date
            },
        )
        .props(input(
            value_prop(Editor::Text, ""),
            vec![
                placeholder(),
                prop(
                    "min",
                    "Earliest",
                    Editor::Text,
                    "",
                    Rules,
                    "A date such as 2026-01-31, or a formula such as TODAY().",
                ),
                prop(
                    "max",
                    "Latest",
                    Editor::Text,
                    "",
                    Rules,
                    "A date such as 2026-12-31, or a formula.",
                ),
            ],
        ))
        .events(change())
        .value("value"),
        spec(
            "file_picker",
            "File picker",
            G,
            "upload",
            "Chooses a file from the computer.",
            || labelled("file_picker", "Attachment"),
        )
        .props(input(
            value_prop(Editor::Text, ""),
            vec![
                prop(
                    "button_label",
                    "Button text",
                    Editor::Text,
                    "Choose a file",
                    Content,
                    "The text on its button.",
                ),
                prop(
                    "extensions",
                    "Kinds of file",
                    Editor::Options,
                    Value::List(Vec::new()),
                    Rules,
                    "Endings such as pdf or png. Leave it empty for every file.",
                ),
            ],
        ))
        .events(change())
        .value("value")
        .exposes(&[Exposed {
            name: "file_name",
            title: "The name without its folder",
        }]),
    ]
}

const SELECTED: Exposed = Exposed {
    name: "selected",
    title: "The selected row",
};
const SHOWN: Exposed = Exposed {
    name: "count",
    title: "How many rows are shown",
};

fn data() -> Vec<ComponentSpec> {
    use Group::Data as G;
    use PropGroup::{Content, Data, Look};
    let search = || {
        prop(
            "search",
            "Search for",
            Editor::Formula,
            Value::Empty,
            Data,
            "Shows only rows that contain this text, for example search.value.",
        )
    };
    let filter = || PropSpec {
        per_row: true,
        ..prop(
            "filter",
            "Show only rows where",
            Editor::Formula,
            Value::Empty,
            Data,
            "A condition for every row, for example item.status = \"Active\".",
        )
    };
    let sort = || {
        [
            prop(
                "sort_by",
                "Sort by",
                Editor::Field,
                "",
                Data,
                "Leave it empty to keep the order of the data.",
            ),
            prop(
                "descending",
                "Largest first",
                Editor::Switch,
                false,
                Data,
                "Turns the order around.",
            ),
        ]
    };
    let empty_text = || {
        prop(
            "empty_text",
            "Text when empty",
            Editor::Text,
            "Nothing here yet",
            Content,
            "Shown when there are no rows.",
        )
    };
    let title = || {
        prop(
            "title",
            "Title",
            Editor::Text,
            "",
            Content,
            "Shown above, and read aloud.",
        )
    };
    let format = || {
        prop(
            "format",
            "Show numbers as",
            Editor::Choice(FORMATS),
            "",
            Look,
            "How numbers are written.",
        )
    };
    let category =
        |help: &'static str| prop("category", "Names from", Editor::Field, "", Data, help);
    let series = || {
        prop(
            "series",
            "Values from",
            Editor::Series,
            Value::List(Vec::new()),
            Data,
            "One line or color for every field.",
        )
    };
    let legend = || {
        prop(
            "legend",
            "Legend",
            Editor::Switch,
            true,
            Look,
            "Explains the colors.",
        )
    };

    let table = spec(
        "table",
        "Table",
        G,
        "menu",
        "Rows and columns that can be sorted and selected.",
        || {
            let mut table = wide(node(
                "table",
                [
                    ("source", example_people()),
                    (
                        "columns",
                        Column::list_to(&[
                            Column::new("name", "Name"),
                            Column::new("email", "Email"),
                            Column {
                                badge: true,
                                ..Column::new("status", "Status")
                            },
                        ]),
                    ),
                ],
            ));
            table.layout.height = Size::Fixed(300.0);
            table
        },
    )
    .props(
        [
            vec![
                source_prop(),
                prop(
                    "columns",
                    "Columns",
                    Editor::Columns,
                    Value::List(Vec::new()),
                    Data,
                    "Without any, every field gets a column.",
                ),
                search(),
                filter(),
            ],
            sort().into(),
            vec![
                prop(
                    "page_size",
                    "Rows on one page",
                    number(0.0, 1000.0, 1.0),
                    0,
                    Look,
                    "0 shows all rows and scrolls.",
                ),
                empty_text(),
            ],
        ]
        .concat(),
    )
    .events(vec![
        row_event("select", "When a row is clicked"),
        row_event("open", "When a row is double-clicked"),
    ])
    .exposes(&[SELECTED, SHOWN]);

    let list = ComponentSpec {
        repeats: true,
        ..spec(
            "list",
            "List",
            G,
            "menu",
            "Repeats what you put in it for every row of data.",
            || {
                let mut list = wide(node("list", [("source", example_people())]));
                list.layout.height = Size::Fixed(260.0);
                let mut row = wide(Node::new("row"));
                row.layout.gap = 3.0;
                row.layout.padding = Edges::sides(3.0, 2.0);
                row.layout.align = Align::Center;
                row.layout.justify = Justify::SpaceBetween;
                row.children = vec![
                    node("text", [("text", "{item.name}".into())]),
                    node("badge", [("text", "{item.status}".into())]),
                ];
                list.children = vec![row];
                list
            },
        )
    }
    .accepts(Accepts::Any)
    .props(
        [
            vec![source_prop(), search(), filter()],
            sort().into(),
            vec![
                prop(
                    "dividers",
                    "Lines between rows",
                    Editor::Switch,
                    true,
                    Look,
                    "A thin line below every row.",
                ),
                empty_text(),
            ],
        ]
        .concat(),
    )
    .events(vec![row_event("select", "When a row is clicked")])
    .exposes(&[SELECTED, SHOWN]);

    vec![
        table,
        list,
        spec(
            "line_chart",
            "Line chart",
            G,
            "menu",
            "Shows how numbers change over time.",
            || sales_chart("line_chart"),
        )
        .props(vec![
            title(),
            source_prop(),
            category("The field below the chart, for example the month."),
            series(),
            add_up_prop(),
            format(),
            legend(),
            prop(
                "area",
                "Fill below the line",
                Editor::Switch,
                false,
                Look,
                "Colors the area under every line.",
            ),
        ]),
        spec(
            "bar_chart",
            "Bar chart",
            G,
            "menu",
            "Compares amounts.",
            || sales_chart("bar_chart"),
        )
        .props(vec![
            title(),
            source_prop(),
            category("The field with the name of every bar."),
            series(),
            add_up_prop(),
            format(),
            legend(),
            prop(
                "stacked",
                "Stacked",
                Editor::Switch,
                false,
                Look,
                "Puts the colors on top of each other.",
            ),
        ]),
        spec(
            "pie_chart",
            "Pie chart",
            G,
            "menu",
            "Shows the parts of a whole.",
            || {
                let mut pie = sales_chart("pie_chart");
                pie.props.remove("series");
                pie.props.insert("value".into(), "sales".into());
                pie
            },
        )
        .props(vec![
            title(),
            source_prop(),
            category("The field with the name of every part."),
            prop(
                "value",
                "Values from",
                Editor::Field,
                "",
                Data,
                "The field with the size of every part.",
            ),
            add_up_prop(),
            format(),
            legend(),
            prop(
                "donut",
                "Hole in the middle",
                Editor::Switch,
                false,
                Look,
                "Draws a ring instead of a pie.",
            ),
        ]),
        spec(
            "gauge",
            "Gauge",
            G,
            "info",
            "One number between a lowest and a highest value.",
            || {
                node(
                    "gauge",
                    [("label", "Storage used".into()), ("value", 68.into())],
                )
            },
        )
        .props(vec![
            prop(
                "label",
                "Label",
                Editor::Text,
                "",
                Content,
                "Says what the number is.",
            ),
            prop("value", "Value", ANY_NUMBER, 0, Data, "The number to show."),
            prop(
                "min",
                "Lowest",
                ANY_NUMBER,
                0,
                Data,
                "Where the gauge starts.",
            ),
            prop(
                "max",
                "Highest",
                ANY_NUMBER,
                100,
                Data,
                "Where the gauge ends.",
            ),
            format(),
        ]),
        spec(
            "stat",
            "Key figure",
            G,
            "star",
            "One important number with a label.",
            || {
                wide(node(
                    "stat",
                    [
                        ("label", "Revenue".into()),
                        ("value", 4200.into()),
                        ("format", "currency".into()),
                        ("change", "+12% this month".into()),
                        ("trend", "up".into()),
                    ],
                ))
            },
        )
        .props(vec![
            prop(
                "label",
                "Label",
                Editor::Text,
                "",
                Content,
                "Says what the number is.",
            ),
            prop(
                "value",
                "Value",
                Editor::Formula,
                Value::Empty,
                Data,
                "For example COUNT(customers.rows).",
            ),
            format(),
            prop(
                "change",
                "Change",
                Editor::Text,
                "",
                Content,
                "A small line below, for example “+12% this month”.",
            ),
            choice(
                "trend",
                "Trend",
                &[("none", "None"), ("up", "Good"), ("down", "Bad")],
                "none",
                "The color and arrow of the change.",
            ),
            prop(
                "icon",
                "Icon",
                Editor::Icon,
                Value::Empty,
                Look,
                "Shown next to the label.",
            ),
        ]),
    ]
}

fn add_up_prop() -> PropSpec {
    prop(
        "add_up",
        "Add up same names",
        Editor::Switch,
        false,
        PropGroup::Data,
        "Rows with the same name become one, with their numbers added up. For example all orders \
         of one city.",
    )
}

fn sales_chart(kind: &str) -> Node {
    let mut chart = wide(node(
        kind,
        [
            ("title", "Sales".into()),
            ("source", example_sales()),
            ("category", "month".into()),
            (
                "series",
                Series::list_to(&[Series::new("sales", "Sales"), Series::new("costs", "Costs")]),
            ),
        ],
    ));
    chart.layout.height = Size::Fixed(260.0);
    chart
}

fn feedback() -> Vec<ComponentSpec> {
    use Group::Feedback as G;
    use PropGroup::{Content, Look};
    vec![
        spec(
            "progress",
            "Progress bar",
            G,
            "minus",
            "Shows how far something is.",
            || {
                wide(node(
                    "progress",
                    [("label", "Uploading".into()), ("value", 60.into())],
                ))
            },
        )
        .props(vec![
            prop(
                "label",
                "Label",
                Editor::Text,
                "",
                Content,
                "Says what is going on.",
            ),
            prop(
                "value",
                "Percent done",
                number(0.0, 100.0, 1.0),
                Value::Empty,
                Content,
                "From 0 to 100. Leave it empty when nobody knows how long it takes.",
            ),
        ]),
        spec(
            "spinner",
            "Spinner",
            G,
            "ellipsis",
            "Shows that something is going on.",
            || node("spinner", [("label", "Loading".into())]),
        )
        .props(vec![
            prop(
                "label",
                "Label",
                Editor::Text,
                "Loading",
                Content,
                "Says what is going on.",
            ),
            choice("size", "Size", SIZES, "md", "How large it is."),
        ]),
        spec(
            "alert",
            "Notice",
            G,
            "warning",
            "A message in the page that stands out.",
            || {
                wide(node(
                    "alert",
                    [
                        ("title", "Good to know".into()),
                        ("text", "Changes are saved automatically.".into()),
                    ],
                ))
            },
        )
        .props(vec![
            prop("title", "Title", Editor::Text, "", Content, "A few words."),
            prop(
                "text",
                "Text",
                Editor::LongText,
                "",
                Content,
                "What happened, and what to do.",
            ),
            choice(
                "tone",
                "Tone",
                &[
                    ("info", "Information"),
                    ("success", "Success"),
                    ("warning", "Warning"),
                    ("error", "Error"),
                ],
                "info",
                "The meaning of its color.",
            ),
        ]),
        spec(
            "dialog",
            "Dialog",
            G,
            "info",
            "A window in front of the page. An action opens it.",
            || {
                let mut dialog = node("dialog", [("title", "Dialog title".into())]);
                dialog.layout.gap = 4.0;
                dialog.children = vec![node("text", [("text", "Put anything in here.".into())])];
                dialog
            },
        )
        .accepts(Accepts::Any)
        .parents(&["page"])
        .props(vec![
            prop(
                "title",
                "Title",
                Editor::Text,
                "",
                Content,
                "Says what the dialog is for.",
            ),
            prop(
                "description",
                "Description",
                Editor::LongText,
                "",
                Content,
                "A line below the title.",
            ),
            prop(
                "open",
                "Open",
                Editor::Switch,
                false,
                Content,
                "Whether it is open when the page opens.",
            ),
            choice("size", "Width", SIZES, "md", "How wide it is."),
            prop(
                "dismissible",
                "Close by clicking outside",
                Editor::Switch,
                true,
                Look,
                "Turn it off when an answer is needed.",
            ),
        ])
        .events(vec![
            event("open", "When opened"),
            event("close", "When closed"),
        ])
        .value("open"),
    ]
}

const CHOSEN: Exposed = Exposed {
    name: "value",
    title: "The item that was clicked",
};

fn navigation() -> Vec<ComponentSpec> {
    use Group::Navigation as G;
    use PropGroup::Content;
    vec![
        spec(
            "menu_button",
            "Menu button",
            G,
            "ellipsis",
            "A button that opens a small menu.",
            || {
                node(
                    "menu_button",
                    [
                        ("label", "More".into()),
                        ("items", texts(&["Edit", "Duplicate", "Delete"])),
                    ],
                )
            },
        )
        .props(vec![
            prop(
                "label",
                "Text",
                Editor::Text,
                "Menu",
                Content,
                "The text on the button.",
            ),
            prop(
                "icon",
                "Icon",
                Editor::Icon,
                Value::Empty,
                Content,
                "Shown before the text.",
            ),
            prop(
                "items",
                "Items",
                Editor::Options,
                Value::List(Vec::new()),
                Content,
                "What the menu offers.",
            ),
            choice(
                "variant",
                "Style",
                VARIANTS,
                "secondary",
                "How strong it looks.",
            ),
        ])
        .events(vec![event("select", "When an item is clicked")])
        .exposes(&[CHOSEN]),
        spec(
            "breadcrumb",
            "Breadcrumb",
            G,
            "chevron.right",
            "Shows where the person is, with the way back.",
            || {
                node(
                    "breadcrumb",
                    [("items", texts(&["Home", "Customers", "Ana Putri"]))],
                )
            },
        )
        .props(vec![prop(
            "items",
            "Items",
            Editor::Options,
            Value::List(Vec::new()),
            Content,
            "From the outside in. The last one is the current place.",
        )])
        .events(vec![event("select", "When an item is clicked")])
        .exposes(&[CHOSEN]),
        spec(
            "pagination",
            "Page numbers",
            G,
            "chevron.right",
            "Moves through a long list in parts.",
            || node("pagination", [("pages", 5.into())]),
        )
        .props(vec![
            prop(
                "value",
                "Current part",
                number(1.0, 1e9, 1.0),
                1,
                Content,
                "The first one is number 1.",
            ),
            prop(
                "pages",
                "Number of parts",
                number(1.0, 1e9, 1.0),
                1,
                Content,
                "A formula can work it out, for example ROUND(orders.count / 20 + 0.49).",
            ),
        ])
        .events(vec![event("change", "When another part is chosen")])
        .value("value"),
    ]
}

fn media() -> Vec<ComponentSpec> {
    use Group::Media as G;
    use PropGroup::{Content, Look};
    vec![
        spec(
            "image",
            "Image",
            G,
            "sun",
            "A picture from your computer.",
            || {
                let mut image = node("image", [("description", "Describe the picture".into())]);
                image.layout.width = Size::Fixed(240.0);
                image.layout.height = Size::Fixed(160.0);
                image
            },
        )
        .props(vec![
            prop(
                "image",
                "Picture",
                Editor::Image,
                Value::Empty,
                Content,
                "Choose a file; it is copied into the project.",
            ),
            prop(
                "description",
                "Description",
                Editor::Text,
                "",
                Content,
                "Read aloud for people who cannot see the picture.",
            ),
            choice(
                "fit",
                "Fit",
                &[
                    ("contain", "Show all of it"),
                    ("cover", "Fill the box"),
                    ("fill", "Stretch"),
                    ("none", "Real size"),
                ],
                "contain",
                "What happens when the box has another shape.",
            ),
        ]),
        spec("icon", "Icon", G, "star", "A small symbol.", || {
            node("icon", [("icon", "star".into())])
        })
        .props(vec![
            prop(
                "icon",
                "Icon",
                Editor::Icon,
                "star",
                Content,
                "Which symbol.",
            ),
            prop(
                "size",
                "Size",
                number(8.0, 256.0, 2.0),
                24,
                Look,
                "In points.",
            ),
            prop(
                "color",
                "Color",
                Editor::Color,
                "label",
                Look,
                "A color of the theme fits light and dark.",
            ),
            prop(
                "label",
                "Name",
                Editor::Text,
                "",
                Content,
                "Read aloud. Leave it empty when the icon is only decoration.",
            ),
        ]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONTRACT: &str = "page, row, column, grid, card, split, tabs, scroll, divider, spacer, \
        heading, text, badge, icon, image, link, button, icon_button, text_field, text_area, \
        number_field, checkbox, switch, radio, select, combo_box, slider, date_picker, \
        file_picker, table, list, line_chart, bar_chart, pie_chart, gauge, stat, progress, \
        spinner, alert, dialog, menu_button, breadcrumb, pagination";

    #[test]
    fn rows_of_the_same_name_are_added_up() {
        let row = |state: &str, total: Value| {
            Value::record([("state", state.into()), ("total", total), ("id", 1.into())])
        };
        let rows = vec![
            row("Paid", 10.into()),
            row("Open", 1.into()),
            row("Paid", Value::text("2.5")),
            row("Paid", Value::Empty),
        ];
        let sums = add_up(rows.clone(), "state", &["total"]);
        assert_eq!(sums.len(), 2);
        assert_eq!(sums[0].field("total"), Some(&Value::Number(12.5)));
        assert_eq!(sums[0].field("state"), Some(&Value::text("Paid")));
        assert_eq!(add_up(rows.clone(), "a.b", &["total"]), rows);
    }

    #[test]
    fn every_kind_of_the_contract_is_there_once() {
        for kind in CONTRACT.split(',').map(str::trim) {
            let count = catalog().iter().filter(|spec| spec.kind == kind).count();
            assert_eq!(count, 1, "{kind}");
            assert_eq!(component(kind).unwrap().kind, kind);
        }
        assert!(component("hologram").is_none());
    }

    #[test]
    fn specs_are_complete_and_consistent() {
        for spec in catalog() {
            let kind = spec.kind;
            assert!(
                !spec.title.is_empty() && spec.summary.ends_with('.'),
                "{kind}"
            );
            assert!(style::ICONS.contains(&spec.icon), "{kind}: {}", spec.icon);
            if let Some(key) = spec.value_prop {
                assert!(spec.prop(key).is_some(), "{kind} has no prop {key}");
            }
            for (index, prop) in spec.props.iter().enumerate() {
                let key = prop.key;
                assert!(
                    spec.props[index + 1..].iter().all(|other| other.key != key),
                    "{kind}.{key} is there twice"
                );
                assert!(
                    !prop.title.is_empty() && prop.help.ends_with(['.', '”']),
                    "{kind}.{key}"
                );
                assert!(
                    prop.accepts(&prop.default),
                    "{kind}.{key} refuses its default"
                );
            }
            for kinds in [
                spec.parents,
                match spec.accepts {
                    Accepts::Only(kinds) => Some(kinds),
                    _ => None,
                },
            ]
            .into_iter()
            .flatten()
            {
                assert!(kinds.iter().all(|kind| component(kind).is_some()));
            }
        }
    }

    #[test]
    fn samples_use_only_what_the_catalog_has() {
        for spec in catalog() {
            let sample = spec.sample();
            assert_eq!(sample.kind, spec.kind);
            sample.walk(&mut |node| {
                let spec = component(&node.kind).unwrap();
                assert!(node.id.is_empty() && !node.name.is_empty());
                for (key, value) in &node.props {
                    let prop = spec
                        .prop(key)
                        .unwrap_or_else(|| panic!("{} has no {key}", spec.kind));
                    assert!(prop.accepts(value), "{}.{key} = {value:?}", spec.kind);
                }
                for child in &node.children {
                    assert_eq!(fits(&node.kind, &child.kind), Ok(()));
                }
            });
        }
    }

    #[test]
    fn placement_rules() {
        assert!(fits("page", "dialog").is_ok());
        assert!(fits("row", "dialog").is_err());
        assert!(fits("tabs", "button").is_err());
        assert!(fits("column", "tab").is_err());
        assert!(fits("column", "page").is_err());
        assert!(fits("button", "text").is_err());
        assert!(fits("hologram", "text").is_ok());
        assert!(fits("column", "hologram").is_ok());
    }

    #[test]
    fn columns_and_series_round_trip() {
        let columns = vec![
            Column {
                format: "currency".into(),
                width: Some(120.0),
                align: ColumnAlign::End,
                badge: true,
                value: Some(crate::document::Formula::new("item.a * 2")),
                ..Column::new("total", "Total")
            },
            Column::new("name", "Name"),
        ];
        assert_eq!(Column::list_from(&Column::list_to(&columns)), columns);
        let series = vec![Series {
            color: Some("accent".into()),
            ..Series::new("sales", "Sales")
        }];
        assert_eq!(Series::list_from(&Series::list_to(&series)), series);
        assert!(Column::list_from(&Value::text("nonsense")).is_empty());

        // A later version may write more, or a formula where we expect a text.
        let later = Value::List(vec![Value::record([
            ("field", Value::text("total")),
            ("title", Value::formula("region")),
            ("sticky", true.into()),
        ])]);
        let mut columns = Column::list_from(&later);
        assert_eq!(Column::list_to(&columns), later);
        columns[0].title = "Total".into();
        let row = Column::list_to(&columns);
        let row = &row.as_list().unwrap()[0];
        assert_eq!(row.field("title"), Some(&"Total".into()));
        assert_eq!(row.field("sticky"), Some(&true.into()));
        assert_eq!(Series::list_to(&Series::list_from(&later)), later);
    }
}
