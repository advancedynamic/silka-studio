//! Names in formulas: which text can be one, and which exist at a place.

use crate::catalog;
use crate::document::{Node, NodeId, PageId, Project, Value, VariableKind};
use crate::source::{DataSource, SourceKind};

/// Names with a meaning of their own.
pub const RESERVED: &[&str] = &[
    "user", "item", "result", "input", "true", "false", "yes", "no", "empty",
];

/// The name that gives the code of the language, unless something of the
/// project has that name.
pub const LANGUAGE: &str = "language";

/// Whether a text can name a variable, a data source or a component: small
/// letters, digits and `_`, starting with a letter, and not [`RESERVED`].
/// Letters of any language are fine.
pub fn is_name(name: &str) -> bool {
    clean_name(name) == name && !name.is_empty() && !RESERVED.contains(&name)
}

/// The nearest formula name to what somebody typed: `Full name` →
/// `full_name`. Empty when no letter or digit is left.
pub fn clean_name(typed: &str) -> String {
    let mut name = String::new();
    for c in typed.trim().chars().flat_map(char::to_lowercase) {
        // The separate accent of a letter such as `é`, as file names on a Mac
        // have it. It belongs to the letter before.
        if ('\u{300}'..='\u{36F}').contains(&c) {
            continue;
        }
        if c.is_alphanumeric() {
            if name.is_empty() && !c.is_alphabetic() {
                name.push_str("n_");
            }
            name.push(c);
        } else if !name.is_empty() && !name.ends_with('_') {
            name.push('_');
        }
        if name.chars().count() >= 60 {
            break;
        }
    }
    name.truncate(name.trim_end_matches('_').len());
    name
}

/// A free name: `name`, else `name_2`, `name_3` and so on.
pub fn free_name(wanted: &str, taken: &dyn Fn(&str) -> bool) -> String {
    let base = match clean_name(wanted) {
        name if name.is_empty() => "part".to_string(),
        name => name,
    };
    if !RESERVED.contains(&base.as_str()) && !taken(&base) {
        return base;
    }
    // Continue a number that is already there: `row_2` → `row_3`.
    let stem = match base.rsplit_once('_') {
        Some((stem, digits)) if !stem.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) => {
            stem.to_string()
        }
        _ => base,
    };
    // Room for the number: a name may have 60 characters.
    let stem: String = stem.chars().take(50).collect();
    let stem = stem.trim_end_matches('_').to_string();
    (2_u64..)
        .map(|number| format!("{stem}_{number}"))
        .find(|name| !taken(name))
        .unwrap_or(stem)
}

/// The word for one of them, as far as English goes: `categories` →
/// `category`.
pub(crate) fn singular(name: &str) -> String {
    let ends = |end: &str| name.len() > end.len() + 1 && name.ends_with(end);
    if ends("ies") {
        format!("{}y", &name[..name.len() - 3])
    } else if ["sses", "xes", "ches", "shes", "zes"]
        .iter()
        .any(|end| ends(end))
    {
        name[..name.len() - 2].to_string()
    } else if ends("s") && !["ss", "us", "is", "news"].iter().any(|end| ends(end)) {
        name[..name.len() - 1].to_string()
    } else {
        name.to_string()
    }
}

/// Where a name comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameKind {
    Variable,
    Source,
    /// A component of the page.
    Component,
    User,
    /// The row a list or table is drawing.
    Item,
    /// The answer of the action before.
    Result,
    /// What an action passed to an operation of a web service, or to a query.
    Input,
    /// The code of the language that is shown.
    Language,
    Field,
}

/// A name that can be used, with the fields behind its dot.
#[derive(Debug, Clone, PartialEq)]
pub struct NameInfo {
    pub name: String,
    /// For people, for example the label of an input. May be empty.
    pub title: String,
    pub kind: NameKind,
    pub fields: Vec<NameInfo>,
    /// There may be more fields than the ones listed, because the data comes
    /// from outside.
    pub open: bool,
}

impl NameInfo {
    fn new(name: impl Into<String>, title: impl Into<String>, kind: NameKind) -> Self {
        Self {
            name: name.into(),
            title: title.into(),
            kind,
            fields: Vec::new(),
            open: false,
        }
    }

    fn field(name: impl Into<String>, title: impl Into<String>) -> Self {
        Self::new(name, title, NameKind::Field)
    }

    fn open(mut self) -> Self {
        self.open = true;
        self
    }

    fn with(mut self, fields: Vec<NameInfo>) -> Self {
        self.fields = fields;
        self
    }

    /// One line for a list of suggestions.
    pub fn detail(&self) -> String {
        let kind = match self.kind {
            NameKind::Variable => "Variable",
            NameKind::Source => "Data source",
            NameKind::Component => "Component",
            NameKind::User => "The person who signed in",
            NameKind::Item => "The current row",
            NameKind::Result => "The answer of the action before",
            NameKind::Input => "What the action passed in",
            NameKind::Language => "The language that is shown, such as en",
            NameKind::Field => "Field",
        };
        if self.title.is_empty() || self.title.to_lowercase() == self.name {
            kind.into()
        } else if self.kind == NameKind::Field {
            self.title.clone()
        } else {
            format!("{kind} · {}", self.title)
        }
    }
}

/// A place where a formula is written.
#[derive(Debug, Clone, Copy, Default)]
pub struct NamePlace<'a> {
    pub page: Option<&'a PageId>,
    pub node: Option<&'a NodeId>,
    /// The formula is worked out for every row of this very component: a prop
    /// with `per_row`, or an event with `gives_item`.
    pub per_row: bool,
    /// The formula is in a list of actions.
    pub in_action: bool,
    /// The formula is in a request of a web service or a query of a database.
    pub in_request: bool,
}

/// Every name that can be used at a place. The checker and the suggestions
/// both use this list, so what is offered is also accepted.
pub fn names_at(project: &Project, place: NamePlace<'_>) -> Vec<NameInfo> {
    let mut names = Vec::new();
    let page = place.page.and_then(|id| project.page(id));
    if let Some(page) = page {
        let path = place
            .node
            .map(|id| page.root.path_to(id))
            .unwrap_or_default();
        // The innermost row wins. Inside a list its own source is the row of
        // the children, not of the list itself.
        let inside = path.len().saturating_sub(1);
        let row_owner = path
            .iter()
            .enumerate()
            .rev()
            .find(|(at, node)| {
                let last = *at == inside;
                (last && place.per_row)
                    || (!last && catalog::component(&node.kind).is_some_and(|spec| spec.repeats))
            })
            .map(|(_, node)| *node);
        if let Some(owner) = row_owner {
            names.push(row_info(project, owner));
        }
        let around: Vec<&str> = path.iter().map(|node| node.id.as_str()).collect();
        components(&page.root, project, &around, &mut names);
    }
    for variable in &project.variables {
        names.push(variable_info(
            &variable.name,
            variable.kind,
            &variable.initial,
        ));
    }
    for source in &project.sources {
        names.push(source_info(source));
    }
    if project.sign_in.is_some() {
        names.push(user_info());
    }
    if !project.languages.others.is_empty() && !names.iter().any(|info| info.name == LANGUAGE) {
        names.push(NameInfo::new(LANGUAGE, "", NameKind::Language));
    }
    if place.in_action {
        names.push(NameInfo::new("result", "", NameKind::Result).open());
    }
    if place.in_request {
        names.push(NameInfo::new("input", "", NameKind::Input).open());
    }
    names.retain(|info| !info.name.is_empty());
    names
}

fn user_info() -> NameInfo {
    NameInfo::new("user", "", NameKind::User)
        .with(vec![
            NameInfo::field("signed_in", "Yes when somebody is signed in"),
            NameInfo::field("name", "Name"),
            NameInfo::field("email", "Email"),
            NameInfo::field("roles", "List of roles"),
        ])
        .open()
}

fn variable_info(name: &str, kind: VariableKind, initial: &Value) -> NameInfo {
    let info = NameInfo::new(name, kind.title(), NameKind::Variable);
    match kind {
        VariableKind::Record => info.with(value_fields(initial)).open(),
        VariableKind::List => info
            .with(match initial.as_list().and_then(<[Value]>::first) {
                Some(row) => value_fields(row),
                None => Vec::new(),
            })
            .open(),
        _ => info,
    }
}

fn value_fields(value: &Value) -> Vec<NameInfo> {
    value
        .as_record()
        .map(|fields| {
            fields
                .iter()
                .map(|(key, value)| NameInfo::field(key, "").with(value_fields(value)).open())
                .collect()
        })
        .unwrap_or_default()
}

/// The fields of a row of a source, and whether there may be others.
fn row_fields(source: &DataSource) -> (Vec<NameInfo>, bool) {
    let fields: Vec<NameInfo> = source
        .known_fields()
        .into_iter()
        .map(|name| {
            let listed = source.fields.iter().find(|field| field.name == name);
            let example = source.design_rows().iter().find_map(|row| row.get(&name));
            let title = listed.map(|field| field.title.clone()).unwrap_or_default();
            let mut info = NameInfo::field(name, title);
            let nested = matches!(example, Some(Value::Record(_) | Value::List(_)))
                || listed.is_some_and(|field| {
                    matches!(field.kind, VariableKind::Record | VariableKind::List)
                });
            if nested {
                info.fields = example.map(value_fields).unwrap_or_default();
                info.open = true;
            }
            info
        })
        .collect();
    let open = matches!(source.kind, SourceKind::Rest(_)) || fields.is_empty();
    (fields, open)
}

fn source_info(source: &DataSource) -> NameInfo {
    let (fields, open) = row_fields(source);
    let rows = |name: &str, title: &str| NameInfo {
        open,
        ..NameInfo::field(name, title).with(fields.clone())
    };
    let title = match source.kind {
        SourceKind::Rest(_) => "Web service",
        SourceKind::Table(_) => "Table on this computer",
        SourceKind::Sample(_) => "Typed-in rows",
        SourceKind::Database(_) => "Database",
    };
    NameInfo::new(&source.name, title, NameKind::Source).with(vec![
        rows("rows", "The list"),
        rows("selected", "The selected row"),
        NameInfo::field("count", "How many rows there are"),
        NameInfo::field("loading", "Yes while the list is loading"),
        NameInfo::field("error", "What went wrong, or empty"),
    ])
}

fn row_info(project: &Project, owner: &Node) -> NameInfo {
    let info = NameInfo::new("item", "", NameKind::Item);
    match owner.prop("source") {
        Value::Text(name) => match project.source(&name) {
            Some(source) => {
                let (fields, open) = row_fields(source);
                NameInfo {
                    open,
                    ..info.with(fields)
                }
            }
            None => info.open(),
        },
        Value::List(rows) => {
            let fields = rows.first().map(value_fields).unwrap_or_default();
            NameInfo {
                open: fields.is_empty(),
                ..info.with(fields)
            }
        }
        Value::Formula(formula) => {
            // `=orders.rows` has the rows of the source `orders`.
            let source = crate::formula::parse(&formula.0).ok().and_then(|expr| {
                let path = expr.as_path()?;
                match path.as_slice() {
                    [name, "rows"] => project.source(name),
                    _ => None,
                }
            });
            match source {
                Some(source) => {
                    let (fields, open) = row_fields(source);
                    NameInfo {
                        open,
                        ..info.with(fields)
                    }
                }
                None => info.open(),
            }
        }
        _ => info.open(),
    }
}

/// Components that have something to read. What is inside a list exists once
/// per row, so it is known only within the same row.
fn components(node: &Node, project: &Project, around: &[&str], names: &mut Vec<NameInfo>) {
    if let Some(spec) = catalog::component(&node.kind) {
        let exposed = spec.exposed();
        if !exposed.is_empty() && !node.name.is_empty() {
            let title = ["label", "title"]
                .iter()
                .find_map(|key| match node.prop(key) {
                    Value::Text(text) if !text.is_empty() => Some(text),
                    _ => None,
                })
                .unwrap_or_else(|| spec.title.to_string());
            let fields = exposed
                .iter()
                .map(|exposed| {
                    let field = NameInfo::field(exposed.name, exposed.title);
                    if exposed.name == "selected" {
                        let row = row_info(project, node);
                        NameInfo {
                            open: row.open,
                            ..field.with(row.fields)
                        }
                    } else {
                        field
                    }
                })
                .collect();
            names.push(NameInfo::new(&node.name, title, NameKind::Component).with(fields));
        }
        if spec.repeats
            && !(around.contains(&node.id.as_str()) && around.last() != Some(&node.id.as_str()))
        {
            return;
        }
    }
    for child in &node.children {
        components(child, project, around, names);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::{Field, SampleSource};

    #[test]
    fn names_are_cleaned() {
        for (typed, name) in [
            ("Full name", "full_name"),
            ("  E-mail!  ", "e_mail"),
            ("Größe", "größe"),
            ("2nd", "n_2nd"),
            ("客户", "客户"),
            ("Cafe\u{301}", "cafe"),
            ("İstanbul", "istanbul"),
            ("...", ""),
        ] {
            assert_eq!(clean_name(typed), name);
            assert_eq!(clean_name(name), name, "cleaning twice changes nothing");
        }
        assert!(is_name("full_name"));
        for bad in ["", "Full", "a b", "user", "a__b", "_a", "1a", "a.b"] {
            assert!(!is_name(bad), "{bad}");
        }
        assert!(is_name(&clean_name(&"long name ".repeat(40))));
    }

    #[test]
    fn free_names_count_up() {
        let taken = |name: &str| ["row", "row_2"].contains(&name);
        assert_eq!(free_name("Row", &taken), "row_3");
        assert_eq!(free_name("row_2", &taken), "row_3");
        assert_eq!(free_name("user", &taken), "user_2");
        assert_eq!(free_name("?", &taken), "part");
        let long = clean_name(&"long name ".repeat(20));
        let next = free_name(&long, &|name| name == long);
        assert!(next != long && is_name(&next), "{next}");
    }

    fn project() -> Project {
        let mut project = Project::new("Shop");
        let mut source = DataSource::new("orders", SourceKind::Sample(SampleSource::default()));
        source.fields = vec![Field::new("total", "Total", VariableKind::Number)];
        project.sources.push(source);
        let mut list = catalog::component("list").unwrap().sample();
        list.id = "list".into();
        list.name = "order_list".into();
        list.props.insert("source".into(), "orders".into());
        let mut inner = catalog::component("text_field").unwrap().sample();
        inner.id = "inner".into();
        inner.name = "note".into();
        list.children = vec![inner];
        let mut outer = catalog::component("text_field").unwrap().sample();
        outer.id = "outer".into();
        outer.name = "search".into();
        project.pages[0].root.children = vec![list, outer];
        project
    }

    fn known(project: &Project, node: &str, per_row: bool) -> Vec<String> {
        let page = "home".to_string();
        let node = node.to_string();
        let names = names_at(
            project,
            NamePlace {
                page: Some(&page),
                node: Some(&node),
                per_row,
                ..NamePlace::default()
            },
        );
        names.into_iter().map(|info| info.name).collect()
    }

    #[test]
    fn a_row_is_known_only_inside_its_list() {
        let project = project();
        assert_eq!(
            known(&project, "inner", false),
            ["item", "order_list", "note", "search", "orders"]
        );
        assert_eq!(
            known(&project, "outer", false),
            ["order_list", "search", "orders"]
        );
        assert_eq!(
            known(&project, "list", false),
            ["order_list", "search", "orders"]
        );
        assert_eq!(
            known(&project, "list", true),
            ["item", "order_list", "search", "orders"]
        );
    }

    #[test]
    fn rows_and_selection_have_the_fields_of_the_source() {
        let project = project();
        let names = names_at(&project, NamePlace::default());
        let orders = names.iter().find(|info| info.name == "orders").unwrap();
        let selected = orders.fields.iter().find(|f| f.name == "selected").unwrap();
        let fields: Vec<&str> = selected.fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(fields, ["id", "total"]);
        assert!(!selected.open);
    }
}
