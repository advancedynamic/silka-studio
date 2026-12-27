//! Where something that is dragged over the page would go, and putting it there.

use silka::core::tree::ViewTag;
use silka::paint::Point;
use silka::widgets::design_surface::Insertion;
use silka::widgets::DropPhase;
use studio_model::catalog::{self, Column};
use studio_model::document::{Node, NodeId, Page, Project, Value, VariableKind};
use studio_model::editor::Edit;
use studio_model::DataSource;

use crate::studio::{Carried, Studio};

/// Something from the data of the project that can be dropped on a page: give
/// it to a `drag_source` as the payload.
///
/// A source becomes a table with its fields as columns. A field becomes an
/// input that fits it; in a list of the same source, or with Alt held, it
/// becomes a text that shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DataItem {
    /// The name of a source.
    Source(String),
    /// The name of a source and of one of its fields.
    Field { source: String, field: String },
}

/// What can be dropped on the page.
pub(super) trait Droppable {
    /// Whether it may go into `parent`.
    fn goes_into(&self, studio: &Studio, project: &Project, page: &Page, parent: &Node) -> bool;
    /// The component on the page that is dragged.
    fn moving(&self) -> Option<ViewTag> {
        None
    }
    fn put(&self, studio: &Studio, parent: NodeId, index: usize);
}

impl Droppable for Carried {
    fn goes_into(&self, _: &Studio, _: &Project, page: &Page, parent: &Node) -> bool {
        match self {
            Carried::New(kind) => Studio::takes(parent, kind),
            Carried::Nodes(nodes) => {
                let path = page.root.path_to(&parent.id);
                nodes.iter().all(|id| {
                    let Some(node) = page.root.find(id) else {
                        return false;
                    };
                    let own = parent.children.iter().any(|c| c.id == *id);
                    !path.iter().any(|p| p.id == *id)
                        && if own {
                            catalog::fits(&parent.kind, &node.kind).is_ok()
                        } else {
                            Studio::takes(parent, &node.kind)
                        }
                })
            }
            Carried::Page(_) => false,
        }
    }

    fn moving(&self) -> Option<ViewTag> {
        match self {
            Carried::Nodes(nodes) => nodes.first().map(ViewTag::from),
            _ => None,
        }
    }

    fn put(&self, studio: &Studio, parent: NodeId, index: usize) {
        studio.drop_at(self, parent, index);
    }
}

impl Droppable for DataItem {
    fn goes_into(&self, studio: &Studio, project: &Project, page: &Page, parent: &Node) -> bool {
        let as_text = studio.canvas.as_text.get();
        self.node(project, page, parent, as_text)
            .is_some_and(|node| Studio::takes(parent, &node.kind))
    }

    fn put(&self, studio: &Studio, parent: NodeId, index: usize) {
        let as_text = studio.canvas.as_text.replace(false);
        let node = studio
            .peek_page(|project, page| self.node(project, page, page.root.find(&parent)?, as_text));
        let Some(node) = node.flatten() else { return };
        studio.finish_typing();
        studio.edit(Edit::InsertNode {
            page: studio.page.peek(),
            parent,
            index,
            node,
        });
    }
}

impl DataItem {
    /// The component it becomes in `parent`.
    fn node(&self, project: &Project, page: &Page, parent: &Node, as_text: bool) -> Option<Node> {
        let (DataItem::Source(name) | DataItem::Field { source: name, .. }) = self;
        let source = project.sources.iter().find(|s| s.name == *name)?;
        let field = match self {
            DataItem::Source(_) => {
                let mut table = catalog::component("table")?.sample();
                table.name.clone_from(name);
                table.props.insert("source".into(), Value::text(name));
                table
                    .props
                    .insert("columns".into(), Column::list_to(&columns_of(source)));
                return Some(table);
            }
            DataItem::Field { field, .. } => field,
        };
        let in_its_list = page.root.path_to(&parent.id).iter().any(|node| {
            node.kind == "list" && node.prop("source").as_text() == Some(name.as_str())
        });
        let kind = source.fields.iter().find(|f| f.name == *field);
        let kind = kind.map_or(VariableKind::Text, |f| f.kind);
        let input = match kind {
            VariableKind::Text => Some("text_field"),
            VariableKind::Number => Some("number_field"),
            VariableKind::YesNo => Some("switch"),
            VariableKind::Date => Some("date_picker"),
            VariableKind::List | VariableKind::Record => None,
        };
        let Some(input) = input.filter(|_| !in_its_list && !as_text) else {
            let mut text = catalog::component("text")?.sample();
            text.name.clone_from(field);
            let row = if in_its_list {
                format!("{{item.{field}}}")
            } else {
                format!("{{{name}.selected.{field}}}")
            };
            text.props.insert("text".into(), Value::text(row));
            return Some(text);
        };
        let mut node = catalog::component(input)?.sample();
        node.name.clone_from(field);
        // The examples of the catalog have nothing to do with this field.
        node.props.remove("value");
        node.props.remove("placeholder");
        let label = title_of(source, field);
        node.props.insert("label".into(), Value::text(label));
        Some(node)
    }
}

/// The columns of a table that shows a source for the first time.
pub(crate) fn columns_of(source: &DataSource) -> Vec<Column> {
    source
        .known_fields()
        .into_iter()
        // The number of a row says nothing to the reader.
        .filter(|f| *f != source.key_field || source.fields.iter().any(|o| o.name == *f))
        .map(|field| {
            let title = title_of(source, &field);
            Column::new(field, title)
        })
        .collect()
}

/// What a field is called on a page.
fn title_of(source: &DataSource, field: &str) -> String {
    let given = source.fields.iter().find(|f| f.name == field);
    if let Some(title) = given.map(|f| &f.title).filter(|t| !t.is_empty()) {
        return title.clone();
    }
    let words = field.replace('_', " ");
    let mut letters = words.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => words,
    }
}

impl Studio {
    /// Where something dragged to `at` on the canvas would go.
    fn aim(&self, what: &dyn Droppable, at: Point) -> Option<Insertion> {
        let dialog = self.open_dialog();
        self.surface.place(at, what.moving().as_ref(), |tag| {
            self.peek_page(|project, page| {
                let Some(parent) = page.root.find(tag.as_str()) else {
                    return false;
                };
                // What lies behind a dialog cannot be reached.
                let in_front = dialog.as_ref().is_none_or(|dialog| {
                    let path = page.root.path_to(&parent.id);
                    path.iter().any(|node| node.id == *dialog)
                });
                in_front && what.goes_into(self, project, page, parent)
            })
            .unwrap_or(false)
        })
    }

    /// The place in the project for one on the canvas. They differ where the
    /// canvas shows less (one tab of several, no dialogs) or more (the rows of
    /// a list).
    fn place_in(&self, at: &Insertion) -> Option<(NodeId, usize)> {
        let shown = self.surface.children(at.parent.clone());
        let beside = match at.index.checked_sub(1) {
            Some(before) => shown.get(before).map(|tag| (tag, 1)),
            None => shown.first().map(|tag| (tag, 0)),
        };
        self.peek_page(|_, page| {
            let parent = page.root.find(at.parent.as_str())?;
            let known = beside.and_then(|(tag, after)| {
                let own = |node: &Node| node.id == tag.as_str();
                Some(parent.children.iter().position(own)? + after)
            });
            let index = known.unwrap_or(parent.children.len());
            Some((parent.id.clone(), index))
        })?
    }

    pub(super) fn dragged(&self, what: &dyn Droppable, phase: DropPhase, at: Point) {
        match phase {
            DropPhase::Enter | DropPhase::Move => {
                self.stop_writing();
                self.target.set_if_changed(self.aim(what, at));
            }
            DropPhase::Leave => self.target.set(None),
            DropPhase::Drop => {
                self.target.set(None);
                let place = self.aim(what, at).and_then(|at| self.place_in(&at));
                if let Some((parent, index)) = place {
                    what.put(self, parent, index);
                }
                self.focus_on("canvas");
            }
        }
    }
}
