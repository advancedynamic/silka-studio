//! What a project becomes in Rust: the names of everything, and its types.

use std::cell::RefCell;
use std::collections::BTreeMap;

use studio_model::catalog::component;
use studio_model::{
    Action, ComponentSpec, DataSource, Header, HeaderValue, Node, Page, Project, SignIn,
    SourceKind, Step, Value, VariableKind,
};

use crate::code::Ty;
use crate::names::{pascal, singular, snake, Taken};
use crate::Todo;

pub struct Plan<'a> {
    pub project: &'a Project,
    pub pages: Vec<PagePlan<'a>>,
    pub sources: Vec<SourcePlan<'a>>,
    pub variables: Vec<VariablePlan>,
    pub todos: RefCell<Vec<Todo>>,
    /// Only for describing actions.
    pub named: Project,
}

pub struct SignInPlan<'a> {
    pub settings: &'a SignIn,
    pub source: usize,
    /// The function in the module of the source. There is none when the browser
    /// does everything.
    pub function: Option<String>,
    /// The page to sign in on.
    pub page: String,
}

pub struct VariablePlan {
    pub name: String,
    pub ident: String,
    pub kind: VariableKind,
    pub remember: bool,
}

/// A data source. Its module, its field in `Data` and its rows have names.
pub struct SourcePlan<'a> {
    pub source: &'a DataSource,
    pub ident: String,
    pub row: String,
    /// More fields can appear while formulas are translated.
    pub fields: RefCell<Vec<FieldPlan>>,
    taken: RefCell<Taken>,
    /// The functions for the operations of a web service, by name.
    pub operations: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FieldPlan {
    pub name: String,
    pub ident: String,
    pub ty: Ty,
}

pub struct PagePlan<'a> {
    pub page: &'a Page,
    pub ident: String,
    pub variant: String,
    pub nodes: Vec<NodePlan<'a>>,
}

pub struct NodePlan<'a> {
    pub node: &'a Node,
    pub spec: Option<&'static ComponentSpec>,
    pub ident: String,
    pub parent: Option<usize>,
    /// The lists around it, from the outside in.
    pub lists: Vec<usize>,
    pub dialog: Option<usize>,
}

impl<'a> Plan<'a> {
    pub fn new(project: &'a Project) -> Self {
        let mut modules = Taken::default();
        let mut variants = Taken::default();
        let pages = project
            .pages
            .iter()
            .map(|page| {
                let ident = modules.free(&snake(&page.name, "page"));
                PagePlan {
                    page,
                    variant: variants.free(&pascal(&ident)),
                    ident,
                    nodes: nodes(page),
                }
            })
            .collect();
        let mut modules = Taken::with(&[
            "app", "custom", "files", "formula", "kit", "pages", "silka", "state", "std",
        ]);
        let mut rows = Taken::default();
        let sources = project.sources.iter().map(|source| {
            let ident = modules.free(&snake(&source.name, "source"));
            let row = rows.free(&pascal(&singular(&ident)));
            SourcePlan::new(source, ident, row)
        });
        let sources = sources.collect();
        let mut names = Taken::default();
        let variables = project.variables.iter().map(|variable| VariablePlan {
            name: variable.name.clone(),
            ident: names.free(&snake(&variable.name, "variable")),
            kind: variable.kind,
            remember: variable.remember,
        });
        Self {
            project,
            pages,
            sources,
            variables: variables.collect(),
            todos: RefCell::default(),
            named: named(project),
        }
    }

    /// Something a developer has to finish. Gives the comment for the code.
    pub fn todo(&self, place: impl Into<String>, message: impl Into<String>) -> String {
        let todo = Todo {
            place: place.into(),
            message: message.into(),
        };
        let comment = format!("// TODO: {}\n", todo.message);
        let mut todos = self.todos.borrow_mut();
        if !todos.contains(&todo) {
            todos.push(todo);
        }
        comment
    }

    pub fn source(&self, name: &str) -> Option<usize> {
        let exact = self.sources.iter().position(|s| s.source.name == name);
        exact.or_else(|| {
            let same = |s: &SourcePlan<'_>| s.source.name.eq_ignore_ascii_case(name);
            self.sources.iter().position(same)
        })
    }

    pub fn variable(&self, name: &str) -> Option<&VariablePlan> {
        let same = |v: &&VariablePlan| v.name.eq_ignore_ascii_case(name);
        self.variables.iter().find(same)
    }

    pub fn page(&self, id: &str) -> Option<&PagePlan<'a>> {
        self.pages.iter().find(|page| page.page.id == id)
    }

    /// How people sign in, when the project says it completely.
    pub fn sign_in(&self) -> Option<SignInPlan<'a>> {
        let settings = self.project.sign_in.as_ref()?;
        let source = self.source(&settings.source)?;
        let function = self.sources[source].operations.get(&settings.operation);
        if function.is_none() && (settings.oauth.is_none() || !settings.operation.is_empty()) {
            return None;
        }
        Some(SignInPlan {
            settings,
            source,
            function: function.cloned(),
            page: self.page(&settings.page)?.variant.clone(),
        })
    }

    /// Whether an action or the sign-in calls this operation by its name.
    pub fn is_called(&self, source: &SourcePlan<'_>, operation: &str) -> bool {
        let settings = self.project.sign_in.as_ref();
        if settings.is_some_and(|s| s.source == source.source.name && s.operation == operation) {
            return true;
        }
        let mut called = false;
        let mut look = |action: &'a Action| {
            if let Step::CallSource {
                source: name,
                operation: wanted,
                ..
            } = &action.step
            {
                called |= *name == source.source.name && wanted == operation;
            }
        };
        for page in &self.project.pages {
            page.on_open
                .iter()
                .for_each(|action| action.walk(&mut look));
            page.root.walk(&mut |node| {
                for action in node.events.values().flatten() {
                    action.walk(&mut look);
                }
            });
        }
        called
    }

    pub fn has_secrets(&self) -> bool {
        self.project
            .sources
            .iter()
            .any(|source| match &source.kind {
                SourceKind::Rest(rest) => {
                    rest.headers.iter().any(|header| {
                        matches!(header.value, HeaderValue::Secret { .. })
                            || crate::data::is_exposed_header(header)
                    }) || rest
                        .operations
                        .iter()
                        .flat_map(|operation| &operation.query)
                        .any(crate::data::is_secret_item)
                }
                SourceKind::Database(_) => true,
                _ => false,
            })
    }

    pub fn has_databases(&self) -> bool {
        self.project
            .sources
            .iter()
            .any(|source| matches!(source.kind, SourceKind::Database(_)))
    }
}

/// Whether a value under this name is a password, token or key.
pub fn is_secret(name: &str, value: &Value) -> bool {
    let Value::Text(text) = value else {
        return false;
    };
    crate::data::is_exposed_header(&Header::new(name, HeaderValue::text(text.as_str())))
}

/// What the functions and the state of a page are called themselves.
const OWN_NAMES: &[&str] = &[
    "State",
    "app",
    "load",
    "left",
    "new",
    "view",
    "overlays",
    "opened",
    "when_opened",
    "item",
    "row",
    "rows",
    "rt",
    "index",
    "input",
    "value",
    "formula",
    "silka",
    "text",
    "result",
    "error",
    "shown",
    "body",
    "std",
    "crate",
    "main",
    "chosen",
    "columns",
    "names",
    "options",
    "part",
    "place",
];

/// The endings and beginnings of functions that belong to a component.
const OWN_ENDS: &[&str] = &[
    "_value",
    "_problem",
    "_rows",
    "_list",
    "_calendar",
    "_menu",
    "_clicked",
    "_changed",
    "_submitted",
    "_selected",
    "_opened",
    "_closed",
];
const OWN_STARTS: &[&str] = &["clear_", "open_", "close_"];

/// The project as sentences call it: a dialog whose title is a formula goes by
/// its name.
fn named(project: &Project) -> Project {
    fn visit(node: &mut Node) {
        let name = Value::text(node.name.as_str());
        for value in node.props.values_mut() {
            match value {
                Value::Formula(_) => *value = name.clone(),
                Value::Text(text) if text.contains('{') => *value = name.clone(),
                _ => {}
            }
        }
        node.children.iter_mut().for_each(visit);
    }
    let mut project = project.clone();
    for page in &mut project.pages {
        visit(&mut page.root);
    }
    project
}

/// A short text a component shows, as a name.
fn shown_name(node: &Node) -> Option<String> {
    let shown = ["label", "title", "text"].into_iter().find_map(|key| {
        let value = node.props.get(key)?;
        value
            .as_text()
            .map(str::to_string)
            .filter(|text| !text.is_empty())
    })?;
    let short = shown.len() <= 30 && !shown.contains('{');
    let name = short
        .then(|| snake(&shown, ""))
        .filter(|name| !name.is_empty())?;
    name.starts_with(|c: char| c.is_ascii_lowercase())
        .then_some(name)
}

fn nodes(page: &Page) -> Vec<NodePlan<'_>> {
    fn add<'a>(
        node: &'a Node,
        parent: Option<usize>,
        lists: &[usize],
        dialog: Option<usize>,
        out: &mut Vec<NodePlan<'a>>,
    ) {
        let index = out.len();
        let spec = component(&node.kind);
        out.push(NodePlan {
            node,
            spec,
            ident: String::new(),
            parent,
            lists: lists.to_vec(),
            dialog,
        });
        let mut lists = lists.to_vec();
        if spec.is_some_and(|spec| spec.repeats) {
            lists.push(index);
        }
        let dialog = if node.kind == "dialog" {
            Some(index)
        } else {
            dialog
        };
        for child in &node.children {
            add(child, Some(index), &lists, dialog, out);
        }
    }
    let mut out = Vec::new();
    add(&page.root, None, &[], None, &mut out);
    let mut names = Taken::with(OWN_NAMES);
    let free = |names: &mut Taken, wanted: String| {
        // A function called `button` would hide the one of silka.
        let hides = crate::imports::functions().any(|known| known == wanted);
        match hides || OWN_NAMES.contains(&wanted.as_str()) {
            true => names.free(&format!("{wanted}_part")),
            false => names.free(&wanted),
        }
    };
    // Names somebody chose come first. `button_3` says little, so a component
    // that still has such a name goes by what it shows.
    for usual in [false, true] {
        for part in &mut out {
            let kind = snake(&part.node.kind, "part");
            let name = snake(&part.node.name, &kind);
            let is_usual = name
                .strip_prefix(&kind)
                .is_some_and(|rest| rest.chars().all(|c| c.is_ascii_digit() || c == '_'));
            if is_usual == usual {
                let shown = shown_name(part.node).filter(|_| usual);
                part.ident = free(&mut names, shown.unwrap_or(name));
            }
        }
    }
    // `email_value` is what the component `email` holds, so another component
    // cannot have that name.
    for at in 0..out.len() {
        let ident = out[at].ident.clone();
        let owner = OWN_ENDS
            .iter()
            .filter_map(|end| ident.strip_suffix(end))
            .chain(
                OWN_STARTS
                    .iter()
                    .filter_map(|start| ident.strip_prefix(start)),
            );
        if owner
            .into_iter()
            .any(|owner| out.iter().any(|node| node.ident == owner))
        {
            out[at].ident = names.free(&format!("{ident}_part"));
        }
    }
    out
}

impl<'a> PagePlan<'a> {
    pub fn find(&self, id: &str) -> Option<usize> {
        self.nodes.iter().position(|node| node.node.id == id)
    }

    /// A component by the name formulas use.
    pub fn named(&self, name: &str) -> Option<usize> {
        let readable =
            |node: &NodePlan<'_>| node.spec.is_some_and(|spec| !spec.exposed().is_empty());
        let exact = |node: &NodePlan<'_>| node.node.name == name && readable(node);
        let same =
            |node: &NodePlan<'_>| node.node.name.eq_ignore_ascii_case(name) && readable(node);
        self.nodes
            .iter()
            .position(exact)
            .or_else(|| self.nodes.iter().position(same))
    }

    /// Everything inside a node, and the node itself.
    pub fn inside(&self, index: usize) -> impl Iterator<Item = usize> + '_ {
        (index..self.nodes.len()).filter(move |at| {
            let mut at = Some(*at);
            while let Some(now) = at {
                if now == index {
                    return true;
                }
                at = self.nodes[now].parent;
            }
            false
        })
    }
}

impl<'a> SourcePlan<'a> {
    fn new(source: &'a DataSource, ident: String, row: String) -> Self {
        let mut operations = BTreeMap::new();
        let named: Vec<&String> = match &source.kind {
            SourceKind::Rest(rest) => rest.operations.iter().map(|one| &one.name).collect(),
            SourceKind::Database(base) => base.queries.iter().map(|one| &one.name).collect(),
            _ => Vec::new(),
        };
        let mut names = Taken::with(&["app", "input", "authorized", "base", "address"]);
        for named in named {
            let name = names.free(&snake(named, "operation"));
            operations.entry(named.clone()).or_insert(name);
        }
        let plan = Self {
            source,
            ident,
            row,
            fields: RefCell::default(),
            taken: RefCell::new(Taken::with(&["fields"])),
            operations,
        };
        for name in std::iter::once(&source.key_field).chain(&source.known_fields()) {
            plan.field(name);
        }
        plan
    }

    /// A field of a row. One nobody declared is added, with any kind of value.
    pub fn field(&self, name: &str) -> FieldPlan {
        let known = |field: &&FieldPlan| {
            field.name == name || field.name.to_lowercase() == name.to_lowercase()
        };
        if let Some(field) = self.fields.borrow().iter().find(known) {
            return field.clone();
        }
        let field = FieldPlan {
            name: name.to_string(),
            ident: self.taken.borrow_mut().free(&snake(name, "field")),
            ty: self.kind_of(name),
        };
        self.fields.borrow_mut().push(field.clone());
        field
    }

    pub fn key(&self) -> FieldPlan {
        self.field(&self.source.key_field)
    }

    fn kind_of(&self, name: &str) -> Ty {
        let is_key = name == self.source.key_field;
        if is_key && matches!(self.source.kind, SourceKind::Table(_)) {
            return Ty::OptInt;
        }
        let rows = self.source.design_rows();
        let values: Vec<&Value> = rows.iter().filter_map(|row| row.get(name)).collect();
        let whole = |value: &Value| value.as_number().is_some_and(|n| n.fract() == 0.0);
        let declared = self.source.fields.iter().find(|field| field.name == name);
        match declared.map(|field| field.kind) {
            Some(VariableKind::Text | VariableKind::Date) => return Ty::Str,
            // A number a computer cannot count exactly comes as a text.
            Some(VariableKind::Number) if matches!(self.source.kind, SourceKind::Database(_)) => {
                return Ty::Val;
            }
            Some(VariableKind::Number) => {
                let ids = is_key && !values.is_empty() && values.iter().all(|value| whole(value));
                return if ids { Ty::OptInt } else { Ty::OptNum };
            }
            Some(VariableKind::YesNo) => return Ty::OptBool,
            Some(VariableKind::List | VariableKind::Record) => return Ty::Val,
            None => {}
        }
        // The rows of a sample are all there are, so they say what a field is.
        let sample = matches!(self.source.kind, SourceKind::Sample(_)) && !values.is_empty();
        let all = |fits: &dyn Fn(&Value) -> bool| sample && values.iter().all(|value| fits(value));
        if all(&|value| value.as_text().is_some()) {
            Ty::Str
        } else if is_key && all(&whole) {
            Ty::OptInt
        } else if all(&|value| value.as_number().is_some()) {
            Ty::OptNum
        } else if all(&|value| value.as_bool().is_some()) {
            Ty::OptBool
        } else {
            Ty::Val
        }
    }
}
