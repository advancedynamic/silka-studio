//! A page, read once: formulas are parsed, and the names of components are
//! looked up in a table instead of by walking the tree.

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use studio_model::catalog::{component, Column, ComponentSpec, Editor, Series};
use studio_model::formula::{
    eval, eval_parts, parse, parse_template, resolve, resolve_template, Expr, FormulaError, Scope,
    TemplatePart,
};
use studio_model::{Action, Formula, Layout, Node, NodeId, Page, Value};

/// A page ready to be drawn.
pub(crate) struct Sheet {
    pub page: Page,
    pub root: Rc<Part>,
    by_name: HashMap<String, Rc<Part>>,
    by_id: HashMap<NodeId, Rc<Part>>,
}

/// One component of a page.
pub(crate) struct Part {
    pub id: NodeId,
    pub kind: String,
    pub name: String,
    pub spec: Option<&'static ComponentSpec>,
    pub layout: Layout,
    props: BTreeMap<String, Prop>,
    pub columns: Vec<TableColumn>,
    pub series: Vec<Series>,
    pub events: BTreeMap<String, Rc<Vec<Action>>>,
    pub visible: Option<Prop>,
    pub enabled: Option<Prop>,
    /// The conditions of this component and of everything around it, each with
    /// the number of lists it is in.
    pub enabled_by: Vec<(usize, Prop)>,
    pub children: Vec<Rc<Part>>,
    /// The components around it that draw it once per row, from the outside.
    pub repeated_by: Vec<NodeId>,
}

pub(crate) struct TableColumn {
    pub column: Column,
    /// Shown instead of the field, with the row as `item`.
    pub value: Option<Prop>,
}

/// The value of a prop, parsed.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Prop {
    Fixed(Value),
    Formula(Expr),
    Text(Vec<TemplatePart>),
    /// A list or record with formulas somewhere inside. Rare, so it is worked
    /// out by the model every time.
    Inner {
        value: Value,
        templates: bool,
    },
    Broken(FormulaError),
}

impl Prop {
    pub fn of(value: &Value, templates: bool) -> Self {
        match value {
            Value::Formula(formula) => Self::formula(formula),
            Value::Text(text) if templates && text.contains(['{', '}']) => {
                match parse_template(text) {
                    Ok(parts) => Self::Text(parts),
                    Err(error) => Self::Broken(error),
                }
            }
            value if has_formula(value, templates) => Self::Inner {
                value: value.clone(),
                templates,
            },
            value => Self::Fixed(value.clone()),
        }
    }

    pub fn formula(formula: &Formula) -> Self {
        match parse(&formula.0) {
            Ok(expr) => Self::Formula(expr),
            Err(error) => Self::Broken(error),
        }
    }

    pub fn get(&self, scope: &dyn Scope) -> Result<Value, FormulaError> {
        match self {
            Self::Fixed(value) => Ok(value.clone()),
            Self::Formula(expr) => eval(expr, scope),
            Self::Text(parts) => eval_parts(parts, scope).map(Value::Text),
            Self::Inner { value, templates } => {
                if *templates {
                    resolve_template(value, scope)
                } else {
                    resolve(value, scope)
                }
            }
            Self::Broken(error) => Err(error.clone()),
        }
    }

    pub fn expr(&self) -> Option<&Expr> {
        match self {
            Self::Formula(expr) => Some(expr),
            _ => None,
        }
    }
}

fn has_formula(value: &Value, templates: bool) -> bool {
    match value {
        Value::Formula(_) => true,
        Value::Text(text) => templates && text.contains(['{', '}']),
        Value::List(items) => items.iter().any(|item| has_formula(item, templates)),
        Value::Record(fields) => fields.values().any(|item| has_formula(item, templates)),
        _ => false,
    }
}

impl Sheet {
    pub fn read(page: &Page) -> Self {
        let root = Part::read(&page.root, &[], &[]);
        let mut by_name = HashMap::new();
        let mut by_id = HashMap::new();
        root.each(&mut |part| {
            // The first one keeps the name; the checker reports the second.
            if !part.name.is_empty() {
                by_name
                    .entry(part.name.to_lowercase())
                    .or_insert_with(|| part.clone());
            }
            by_id.insert(part.id.clone(), part.clone());
        });
        Self {
            page: page.clone(),
            root,
            by_name,
            by_id,
        }
    }

    pub fn named(&self, name: &str) -> Option<&Rc<Part>> {
        self.by_name.get(name)
    }

    pub fn part(&self, id: &str) -> Option<&Rc<Part>> {
        self.by_id.get(id)
    }

    /// A component with everything around it, from the page inwards.
    pub fn path(&self, id: &str) -> Vec<Rc<Part>> {
        fn find(part: &Rc<Part>, id: &str, path: &mut Vec<Rc<Part>>) -> bool {
            path.push(part.clone());
            if part.id == id || part.children.iter().any(|child| find(child, id, path)) {
                return true;
            }
            path.pop();
            false
        }
        let mut path = Vec::new();
        find(&self.root, id, &mut path);
        path
    }

    pub fn names(&self) -> impl Iterator<Item = &String> {
        self.by_name.keys()
    }

    /// The dialogs of the page. They are drawn above it, not in it.
    pub fn dialogs(&self) -> impl Iterator<Item = &Rc<Part>> {
        self.root
            .children
            .iter()
            .filter(|part| part.kind == "dialog")
    }
}

impl Part {
    fn read(node: &Node, repeated_by: &[NodeId], around: &[(usize, Prop)]) -> Rc<Self> {
        let spec = component(&node.kind);
        let mut props = BTreeMap::new();
        if let Some(spec) = spec {
            for prop in spec.props {
                // Columns and series are read as a whole below, because the
                // formulas in them are for a row.
                if matches!(prop.editor, Editor::Columns | Editor::Series) {
                    continue;
                }
                let value = node.props.get(prop.key).unwrap_or(&prop.default);
                props.insert(prop.key.to_string(), Prop::of(value, prop.is_template()));
            }
        }
        let columns = Column::list_from(&node.prop("columns"))
            .into_iter()
            .map(|column| TableColumn {
                value: column.value.as_ref().map(Prop::formula),
                column,
            })
            .collect();
        let mut inner = repeated_by.to_vec();
        if spec.is_some_and(|spec| spec.repeats) {
            inner.push(node.id.clone());
        }
        let enabled = node.enabled_when.as_ref().map(Prop::formula);
        let mut enabled_by = around.to_vec();
        enabled_by.extend(enabled.iter().map(|prop| (repeated_by.len(), prop.clone())));
        Rc::new(Self {
            id: node.id.clone(),
            kind: node.kind.clone(),
            name: node.name.clone(),
            spec,
            layout: node.layout.clone(),
            props,
            columns,
            series: Series::list_from(&node.prop("series")),
            events: node
                .events
                .iter()
                .filter(|(_, actions)| !actions.is_empty())
                .map(|(key, actions)| (key.clone(), Rc::new(actions.clone())))
                .collect(),
            visible: node.visible_when.as_ref().map(Prop::formula),
            children: node
                .children
                .iter()
                .map(|child| Self::read(child, &inner, &enabled_by))
                .collect(),
            enabled,
            enabled_by,
            repeated_by: repeated_by.to_vec(),
        })
    }

    pub fn each(self: &Rc<Self>, visit: &mut dyn FnMut(&Rc<Self>)) {
        visit(self);
        for child in &self.children {
            child.each(visit);
        }
    }

    pub fn prop(&self, key: &str) -> Option<&Prop> {
        self.props.get(key)
    }

    pub fn value_key(&self) -> Option<&'static str> {
        self.spec?.value_prop
    }

    pub fn is_input(&self) -> bool {
        self.spec.is_some_and(ComponentSpec::is_input)
    }
}
