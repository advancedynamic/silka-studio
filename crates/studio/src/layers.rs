//! The components of the page as a tree.

use std::collections::HashMap;
use std::rc::Rc;

use silka::core::input::{KeyCode, KeyEvent, NamedKey};
use silka::core::view::pad;
use silka::prelude::*;
use studio_model::catalog;
use studio_model::document::{Node, NodeId};
use studio_model::editor::Edit;

use crate::icons::{kind_icon, tool_icon, Tool};
use crate::kit::*;
use crate::rows::{row_list, Landing, Over, RowList, RowSpec};
use crate::studio::{node_title, Carried, Studio};

/// One row, with what is needed to find its place in the page.
#[derive(Clone)]
struct Line {
    id: NodeId,
    kind: String,
    depth: usize,
    parent: Option<(NodeId, usize)>,
    children: usize,
    open: bool,
}

fn lines(root: &Node, closed: &dyn Fn(&NodeId) -> bool) -> Vec<Line> {
    fn add(
        node: &Node,
        depth: usize,
        parent: Option<(NodeId, usize)>,
        closed: &dyn Fn(&NodeId) -> bool,
        out: &mut Vec<Line>,
    ) {
        let open = !closed(&node.id) || depth == 0;
        out.push(Line {
            id: node.id.clone(),
            kind: node.kind.clone(),
            depth,
            parent,
            children: node.children.len(),
            open,
        });
        if open {
            for (i, child) in node.children.iter().enumerate() {
                add(child, depth + 1, Some((node.id.clone(), i)), closed, out);
            }
        }
    }
    let mut out = Vec::new();
    add(root, 0, None, closed, &mut out);
    out
}

/// Looking every row up in the page would take long on a large one.
fn by_id(node: &Node) -> HashMap<&str, &Node> {
    fn add<'a>(node: &'a Node, into: &mut HashMap<&'a str, &'a Node>) {
        into.insert(&node.id, node);
        for child in &node.children {
            add(child, into);
        }
    }
    let mut out = HashMap::new();
    add(node, &mut out);
    out
}

/// What the component shows, to tell two buttons apart.
pub fn node_text(node: &Node) -> String {
    let Some(spec) = catalog::component(&node.kind) else {
        return String::new();
    };
    ["text", "label", "title", "placeholder"]
        .into_iter()
        .filter(|key| spec.prop(key).is_some())
        .map(|key| node.prop(key).to_typed())
        .find(|text| !text.is_empty())
        .unwrap_or_default()
}

impl Studio {
    /// The visible rows of the layers.
    fn lines(&self) -> Vec<Line> {
        let closed = self.closed.peek();
        self.peek_page(|_, page| lines(&page.root, &|id| closed.contains(id)))
            .unwrap_or_default()
    }

    /// Where `what` would go when it is let go over a row: above it, below it
    /// or into it.
    fn layer_place(&self, what: &Carried, over: Over) -> Option<(Landing, NodeId, usize)> {
        let lines = self.lines();
        let line = lines.get(over.row)?;
        let accepts = |id: &NodeId| {
            self.peek_page(|_, page| {
                let Some(parent) = page.root.find(id) else {
                    return false;
                };
                match what {
                    Carried::New(kind) => Self::takes(parent, kind),
                    Carried::Nodes(nodes) => {
                        let own = page.root.path_to(id);
                        nodes.iter().all(|n| {
                            let inside = own.iter().any(|p| p.id == *n);
                            let stays = parent.children.iter().any(|c| c.id == *n);
                            let kind = page.root.find(n).map(|n| n.kind.as_str());
                            !inside
                                && kind.is_some_and(|k| {
                                    if stays {
                                        catalog::fits(&parent.kind, k).is_ok()
                                    } else {
                                        Self::takes(parent, k)
                                    }
                                })
                        })
                    }
                    Carried::Page(_) => false,
                }
            })
            .unwrap_or(false)
        };
        let into =
            || accepts(&line.id).then(|| (Landing::Into(over.row), line.id.clone(), line.children));
        let before = || {
            let (parent, at) = line.parent.clone()?;
            accepts(&parent).then_some((
                Landing::Before {
                    row: over.row,
                    depth: line.depth,
                },
                parent,
                at,
            ))
        };
        let after = || {
            if line.open && line.children > 0 {
                // Below an open container is above its first child.
                let landing = Landing::Before {
                    row: over.row + 1,
                    depth: line.depth + 1,
                };
                return accepts(&line.id).then(|| (landing, line.id.clone(), 0));
            }
            let (parent, at) = line.parent.clone()?;
            accepts(&parent).then_some((
                Landing::Before {
                    row: over.row + 1,
                    depth: line.depth,
                },
                parent,
                at + 1,
            ))
        };
        let holds = catalog::component(&line.kind).is_some_and(|s| s.is_container());
        match over.part {
            p if p < 0.3 => before().or_else(into),
            p if p > 0.7 => after().or_else(into),
            _ if holds => into().or_else(after),
            p if p < 0.5 => before(),
            _ => after(),
        }
    }

    /// Puts what was dragged in its new place.
    pub(crate) fn drop_at(&self, what: &Carried, parent: NodeId, index: usize) {
        match what {
            Carried::New(kind) => self.insert_kind_at(kind, parent, index),
            Carried::Nodes(nodes) => self.move_nodes(nodes, &parent, index),
            Carried::Page(_) => {}
        }
    }

    pub(crate) fn toggle_branch(&self, id: &str) {
        self.closed.update(|closed| {
            if !closed.remove(id) {
                closed.insert(id.to_string());
            }
        });
    }

    /// Selects from the main component up to and including `id`.
    fn select_up_to(&self, id: &str) {
        let lines = self.lines();
        let at = |id: &str| lines.iter().position(|l| l.id == id);
        let from = self
            .selection
            .peek_with(|s| s.first().and_then(|id| at(id)));
        if let (Some(from), Some(to)) = (from, at(id)) {
            let (a, b) = (from.min(to), from.max(to));
            let mut nodes: Vec<_> = lines[a..=b].iter().map(|l| l.id.clone()).collect();
            if to < from {
                // The one it began with stays first, so it can grow again.
                nodes.reverse();
            }
            self.select(nodes);
        } else {
            self.select(vec![id.to_string()]);
        }
    }

    fn layers_key(&self, key: &KeyEvent) -> bool {
        let lines = self.lines();
        let main = self.selection.peek_with(|s| s.last().cloned());
        let at = main.and_then(|id| lines.iter().position(|l| l.id == id));
        let line = at.map(|i| &lines[i]);
        let extend = key
            .modifiers
            .is_exactly(silka::core::input::Modifiers::SHIFT);
        if !key.modifiers.is_empty() && !extend {
            return self.run_key(key, true);
        }
        let go = |i: usize| {
            if let Some(line) = lines.get(i) {
                if extend {
                    self.select_up_to(&line.id);
                } else {
                    self.select(vec![line.id.clone()]);
                }
            }
        };
        let KeyCode::Named(named) = &key.code else {
            return self.run_key(key, true);
        };
        match named {
            NamedKey::ArrowDown => go(at.map_or(0, |i| (i + 1).min(lines.len() - 1))),
            NamedKey::ArrowUp => go(at.map_or(0, |i| i.saturating_sub(1))),
            NamedKey::Home => go(0),
            NamedKey::End => go(lines.len().saturating_sub(1)),
            NamedKey::ArrowRight => match line {
                Some(l) if l.children > 0 && !l.open => self.toggle_branch(&l.id),
                Some(l) if l.children > 0 => go(at.unwrap_or(0) + 1),
                _ => {}
            },
            NamedKey::ArrowLeft => match line {
                Some(l) if l.children > 0 && l.open && l.depth > 0 => self.toggle_branch(&l.id),
                Some(l) => {
                    if let Some((parent, _)) = &l.parent {
                        self.select(vec![parent.clone()]);
                    }
                }
                None => {}
            },
            NamedKey::Enter => {
                if let Some(l) = line.filter(|l| l.depth > 0) {
                    self.start_rename_node(&l.id);
                }
            }
            _ => return self.run_key(key, true),
        }
        true
    }

    pub(crate) fn start_rename_node(&self, id: &NodeId) {
        let Some(name) = self
            .peek_page(|_, page| page.root.find(id).map(|n| n.name.clone()))
            .flatten()
        else {
            return;
        };
        self.open_left(crate::studio::LeftTab::Layers);
        self.go_to(None, Some(id));
        self.renaming.set(Some((id.clone(), name)));
        self.focus_on("rename");
    }

    /// Takes over the name that is being typed.
    pub(crate) fn finish_rename(&self) {
        let Some((id, name)) = self.renaming.replace(None) else {
            return;
        };
        let page = self.peek(|p| p.page(&id).is_some()) == Some(true);
        if page {
            self.rename_page(&id, name.trim());
            self.focus_on("pages");
        } else {
            self.finish_typing();
            self.edit(Edit::RenameNode {
                page: self.page.peek(),
                node: id,
                name: name.trim().to_string(),
            });
            self.focus_on("layers");
        }
    }
}

pub fn layers(cx: &BuildCtx) -> View {
    let studio: Studio = cx.expect_env();
    let closed = studio.closed.get();
    let selection = studio.selection.get();
    let rows = studio
        .read_page(|_, page| {
            let nodes = by_id(&page.root);
            lines(&page.root, &|id| closed.contains(id))
                .into_iter()
                .filter_map(|line| {
                    let node = *nodes.get(line.id.as_str())?;
                    let mut marks = Vec::new();
                    let conditional = node.visible_when.is_some();
                    if conditional {
                        marks.push((tool_icon(Tool::Hidden), "Only shown sometimes"));
                    }
                    if !node.events.is_empty() {
                        marks.push((small_icon(IconName::ChevronRight), "Does something"));
                    }
                    Some(RowSpec {
                        depth: line.depth,
                        open: (line.children > 0 && line.depth > 0).then_some(line.open),
                        picture: kind_icon(&node.kind),
                        title: if line.depth == 0 {
                            page.name.clone()
                        } else {
                            node_title(node)
                        },
                        detail: node_text(node).chars().take(60).collect(),
                        marks,
                        selected: selection.contains(&line.id),
                        faded: conditional,
                        id: line.id,
                    })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let s = || studio.clone();
    let (press, open, toggle, menu, hover, key, carry, aim, drop) =
        (s(), s(), s(), s(), s(), s(), s(), s(), s());
    let list = row_list(
        &studio,
        RowList {
            tag: "layers",
            label: "Layers",
            rows,
            on_press: Rc::new(move |id, modifiers| {
                use silka::core::input::Modifiers;
                let id = id.to_string();
                if modifiers.contains(Modifiers::SHIFT) {
                    press.select_up_to(&id);
                } else if modifiers.contains(Modifiers::COMMAND) {
                    press.toggle_selected(&id);
                } else {
                    press.select(vec![id]);
                }
            }),
            on_open: Rc::new(move |id, ()| open.start_rename_node(&id.to_string())),
            on_toggle: Rc::new(move |id, ()| toggle.toggle_branch(id)),
            on_menu: Rc::new(move |id, at| menu.component_menu_at(id, at)),
            on_hover: Rc::new(move |id| {
                hover.hovered.set_if_changed(id);
            }),
            on_key: Rc::new(move |k| key.layers_key(k)),
            carry: Rc::new(move |id| carry.carry_node(id)),
            aim: Rc::new(move |what, over| Some(aim.layer_place(what, over)?.0)),
            on_drop: Rc::new(move |what, over| {
                if let Some((_, parent, index)) = drop.layer_place(what, over) {
                    drop.drop_at(what, parent, index);
                }
            }),
        },
    );
    expanded(scroll_view(pad(edges(4.0, 0.0, 12.0, 0.0), list)).focusable(false)).into()
}

impl Studio {
    /// The menu for a component, which is selected first when it was not.
    pub(crate) fn component_menu_at(&self, id: &str, at: silka::paint::Point) {
        if !self.selection.peek_with(|s| s.iter().any(|n| n == id)) {
            self.select(vec![id.to_string()]);
        }
        let (studio, node) = (self.clone(), id.to_string());
        let mut entries = self.canvas_menu(id);
        entries.extend(self.component_menu());
        self.popup_at(at, entries, move |id| {
            if !studio.run_canvas_menu(id, &node) {
                studio.run(id);
            }
        });
    }

    /// What is dragged from a component: it, or the whole selection when it is
    /// part of that.
    pub(crate) fn carry_node(&self, id: &str) -> Option<DragItem> {
        let is_root = self.peek_page(|_, page| page.root.id == id)?;
        if is_root {
            return None;
        }
        let nodes = if self.selection.peek_with(|s| s.iter().any(|n| n == id)) {
            self.selected_roots()
        } else {
            vec![id.to_string()]
        };
        let label = if nodes.len() == 1 {
            self.peek_page(|_, page| page.root.find(id).map(node_title))??
        } else {
            format!("{} components", nodes.len())
        };
        Some(DragItem::new(Carried::Nodes(nodes)).label(label))
    }
}
