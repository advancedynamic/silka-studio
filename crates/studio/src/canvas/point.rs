//! The pointer and the keys on the page.

use silka::core::access::AccessRole;
use silka::core::input::{KeyCode, KeyEvent, Modifiers, NamedKey};
use silka::core::tree::ViewTag;
use silka::paint::{Point, Rect};
use silka::widgets::design_surface::{SurfacePhase, SurfacePointer};
use silka::widgets::{menu, MenuEntry};
use studio_model::document::{Node, NodeId, Size};

use crate::studio::Studio;

/// A rubber band that was begun.
pub struct Band {
    from: Point,
    /// What was selected and stays so.
    kept: Vec<NodeId>,
}

fn adds(modifiers: Modifiers) -> bool {
    modifiers.contains(Modifiers::SHIFT) || modifiers.contains(Modifiers::COMMAND)
}

impl Studio {
    /// The component a press is about.
    pub(super) fn pointed(&self, p: &SurfacePointer) -> Option<NodeId> {
        if let Some(dialog) = self.open_dialog() {
            if !p.is_over(&ViewTag::from(&dialog)) {
                return None;
            }
        }
        let id = p.innermost()?.as_str().to_string();
        // One header of a tab bar stands for its tab, which may not be open.
        let Some(part) = p.part.as_ref().filter(|part| part.role == AccessRole::Tab) else {
            return Some(id);
        };
        let tab = self.peek_page(|_, page| {
            let tabs = page.root.find(&id)?;
            let named = |tab: &&Node| tab.prop("title").to_text() == part.label;
            tabs.children.iter().find(named).map(|tab| tab.id.clone())
        });
        Some(tab.flatten().unwrap_or(id))
    }

    pub(super) fn canvas_pointer(&self, p: &SurfacePointer) {
        let id = self.pointed(p);
        match p.phase {
            SurfacePhase::Down => {
                self.stop_writing();
                self.canvas_down(id, p);
            }
            SurfacePhase::Up => {
                if self.canvas.band_start.borrow_mut().take().is_some() {
                    self.canvas.band.set_if_changed(None);
                } else if let Some(id) = id.filter(|_| p.modifiers.is_empty()) {
                    if self.selection.peek_with(|s| s.len() > 1) {
                        self.select(vec![id]);
                    }
                }
            }
            SurfacePhase::DoubleClick => {
                *self.canvas.band_start.borrow_mut() = None;
                if let Some(id) = id {
                    self.open_node(&id);
                }
            }
            SurfacePhase::ContextMenu => {
                self.stop_writing();
                if let Some(id) = id {
                    self.component_menu_at(&id, p.window);
                }
            }
            SurfacePhase::Move if p.pressed => self.stretch_band(p),
            SurfacePhase::Move => {
                self.hovered.set_if_changed(id);
            }
            SurfacePhase::Leave => {
                self.hovered.set_if_changed(None);
            }
            SurfacePhase::Cancel => {
                if let Some(band) = self.canvas.band_start.borrow_mut().take() {
                    self.canvas.band.set_if_changed(None);
                    self.select(band.kept);
                }
            }
        }
    }

    fn canvas_down(&self, id: Option<NodeId>, p: &SurfacePointer) {
        let root = self.peek_page(|_, page| page.root.id.clone());
        let add = adds(p.modifiers);
        if id.is_some() && id == root {
            *self.canvas.band_start.borrow_mut() = Some(Band {
                from: p.position,
                kept: if add {
                    self.selection.peek()
                } else {
                    Vec::new()
                },
            });
            if !add {
                self.select(id.into_iter().collect());
            }
            return;
        }
        match id {
            Some(id) if add => self.toggle_selected(&id),
            // A press on one of several keeps them, so they can be dragged
            // together.
            Some(id) if self.selection.peek_with(|s| s.len() > 1 && s.contains(&id)) => {}
            id => self.select(id.into_iter().collect()),
        }
    }

    fn stretch_band(&self, p: &SurfacePointer) {
        let start = self.canvas.band_start.borrow();
        let Some(Band { from, kept }) = &*start else {
            return;
        };
        let (x, y) = (from.x.min(p.position.x), from.y.min(p.position.y));
        let area = Rect::new(
            x,
            y,
            (from.x - p.position.x).abs(),
            (from.y - p.position.y).abs(),
        );
        if self.canvas.band.peek().is_none() && area.size.width.max(area.size.height) < 4.0 {
            return;
        }
        self.canvas.band.set_if_changed(Some(area));
        let caught = self
            .peek_page(|_, page| self.caught(&page.root, area))
            .unwrap_or_default();
        let mut nodes = kept.clone();
        nodes.retain(|id| !caught.contains(id));
        nodes.extend(caught);
        self.select(nodes);
    }

    /// The components under a rubber band: those in the innermost container
    /// that it does not reach out of.
    fn caught(&self, around: &Node, area: Rect) -> Vec<NodeId> {
        let hit = |node: &&Node| {
            let rect = self.surface.rect(&node.id);
            rect.is_some_and(|r| r.intersect(area).is_some())
        };
        let hits: Vec<_> = around.children.iter().filter(hit).collect();
        if let [only] = hits[..] {
            let own = self.surface.rect(&only.id).unwrap_or_default();
            let whole = own.min_x() >= area.min_x()
                && own.max_x() <= area.max_x()
                && own.min_y() >= area.min_y()
                && own.max_y() <= area.max_y();
            if !whole && !only.children.is_empty() {
                return self.caught(only, area);
            }
        }
        hits.iter().map(|node| node.id.clone()).collect()
    }

    /// What a double click or Enter does: type in the text, or else go to the
    /// first property.
    fn open_node(&self, id: &NodeId) {
        if !self.write_in(id) {
            self.focus_on("first field");
        }
    }

    pub(super) fn canvas_key(&self, key: &KeyEvent) -> bool {
        let back = key.modifiers.is_exactly(Modifiers::SHIFT) && key.code.is(NamedKey::Tab);
        if !key.modifiers.is_empty() && !back {
            return self.run_key(key, true);
        }
        let KeyCode::Named(named) = &key.code else {
            return self.run_key(key, true);
        };
        let main = self.selection.peek_with(|s| s.last().cloned());
        let of_page = |f: &dyn Fn(&Node, &NodeId) -> Option<NodeId>| {
            let id = main.as_ref()?;
            self.peek_page(|_, page| f(&page.root, id))?
        };
        match named {
            NamedKey::ArrowDown
            | NamedKey::ArrowRight
            | NamedKey::ArrowUp
            | NamedKey::ArrowLeft => {
                let root = self.peek_page(|_, page| page.root.id.clone());
                if main.is_none() || main == root {
                    // Nothing to move yet: begin with the first component.
                    let first = self.peek_page(|_, page| page.root.children.first().cloned());
                    if let Some(first) = first.flatten() {
                        self.select(vec![first.id]);
                    }
                } else {
                    self.nudge(matches!(named, NamedKey::ArrowDown | NamedKey::ArrowRight));
                }
                true
            }
            // Through the components in their order. At the end, and with
            // nothing selected, the keyboard goes on to the next panel.
            NamedKey::Tab => {
                let next = of_page(&|root, id| {
                    let mut all = Vec::new();
                    root.walk(&mut |node| all.push(node.id.clone()));
                    let at = all.iter().position(|other| other == id)?;
                    let to = if back { at.checked_sub(1)? } else { at + 1 };
                    all.get(to).cloned()
                });
                match next {
                    Some(next) => self.select(vec![next]),
                    None => return false,
                }
                true
            }
            NamedKey::Enter => {
                let Some(id) = &main else {
                    let root = self.peek_page(|_, page| page.root.id.clone());
                    self.select(root.into_iter().collect());
                    return true;
                };
                let inside = of_page(&|root, id| Some(root.find(id)?.children.first()?.id.clone()));
                match inside {
                    Some(first) => self.select(vec![first]),
                    None => self.open_node(id),
                }
                true
            }
            NamedKey::Escape => {
                let around = of_page(&|root, id| Some(root.parent_of(id)?.0.id.clone()));
                self.select(around.into_iter().collect());
                true
            }
            _ => self.run_key(key, true),
        }
    }

    // -- the menu -----------------------------------------------------------

    /// What the menu of a component begins with, before the commands that are
    /// everywhere.
    pub(crate) fn canvas_menu(&self, id: &str) -> Vec<MenuEntry> {
        let about = self.peek_page(|_, page| {
            let node = page.root.find(id)?;
            Some((page.root.id == id, node.kind.clone(), node.layout.clone()))
        });
        let Some((false, kind, layout)) = about.flatten() else {
            return Vec::new();
        };
        let mut entries: Vec<MenuEntry> = Vec::new();
        if self.can_write(id) && self.surface.rect(id).is_some() {
            entries.push(menu::item("canvas.write", "Edit text").into());
        }
        entries.push(menu::item("canvas.around", "Select what is around it").into());
        if super::size::is_resizable(&kind) {
            entries.push(menu::separator());
            for (key, title, now) in [
                (
                    "canvas.width_content",
                    "As wide as its content",
                    layout.width == Size::Hug,
                ),
                (
                    "canvas.width_fill",
                    "As wide as there is room",
                    layout.width == Size::Fill,
                ),
            ] {
                entries.push(menu::item(key, title).enabled(!now).into());
            }
        }
        entries.push(menu::separator());
        entries
    }

    /// Whether `command` is one of [`Studio::canvas_menu`], which is then done.
    pub(crate) fn run_canvas_menu(&self, command: &str, id: &str) -> bool {
        match command {
            "canvas.write" => {
                self.write_in(id);
            }
            "canvas.around" => {
                let around = self.peek_page(|_, page| Some(page.root.parent_of(id)?.0.id.clone()));
                self.select(around.flatten().into_iter().collect());
            }
            "canvas.width_content" => self.set_sizes(id, Some(Size::Hug), None),
            "canvas.width_fill" => self.set_sizes(id, Some(Size::Fill), None),
            _ => return false,
        }
        true
    }
}
