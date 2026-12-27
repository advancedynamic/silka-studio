//! What happens around a frame: which part of the window has the keyboard, and
//! copy and paste in text fields.
//!
//! The view tree can say that a panel is open, but not that it wants the
//! keyboard. Without this a shortcut is not heard after the window opens, and a
//! dialog appears without a cursor in its field.

use std::time::Duration;

use silka::core::access::{AccessAction, AccessActionRequest, AccessNode, AccessRole};
use silka::core::input::{
    Event, EventCtx, FocusPolicy, ImeEvent, KeyCode, KeyEvent, Modifiers, NamedKey, PointerButton,
    PointerEvent, PointerPhase, Response,
};
use silka::core::scheduler::Dirty;
use silka::core::tree::{Axis, LayoutCtx, NodeId, RenderNode, RenderTree, ViewTag};
use silka::core::view::{tagged, Builder, View, ViewNode};
use silka::core::AppRuntime;
use silka::paint::{Point, Size};
use silka::prelude::BoxConstraints;
use silka::widgets::overlay;
use silka::widgets::scroll_view::{self, ScrollView};
use silka::widgets::text_area::TextAreaBody;
use silka::widgets::text_field::TextFieldBox;

use crate::canvas::fitting_zoom;
use crate::studio::{Studio, TextCommand};

const ROOT: &str = "keys";

// ---------------------------------------------------------------------------
// The node every key ends at
// ---------------------------------------------------------------------------

struct KeysProps(Studio);

struct KeysBox(Studio);

impl RenderNode for KeysBox {
    fn type_name(&self) -> &'static str {
        "Keys"
    }

    fn layout(&mut self, ctx: &mut LayoutCtx<'_>, constraints: BoxConstraints) -> Size {
        let child = ctx.child(0);
        let size = ctx.layout_child(child, constraints);
        ctx.place_child(child, Point::ZERO);
        size
    }

    fn access(&self, node: &mut AccessNode) {
        node.role = AccessRole::Container;
    }

    /// Only while a menu is open: its keys come here instead of to the button
    /// that opened it.
    fn focus_policy(&self) -> FocusPolicy {
        FocusPolicy {
            focusable: self.0.popup.peek_with(|p| p.is_open()),
            ..FocusPolicy::default()
        }
    }

    fn event(&mut self, ctx: &mut EventCtx<'_>, event: &Event) {
        let Event::Key(key) = event else { return };
        if key.is_pressed() && self.0.root_key(key) {
            ctx.handled();
        }
    }
}

impl ViewNode for KeysProps {
    fn build(&self) -> Box<dyn RenderNode> {
        Box::new(KeysBox(self.0.clone()))
    }

    fn update(&self, _: &mut dyn RenderNode) -> Dirty {
        Dirty::NONE
    }
}

/// Wraps the whole window.
pub fn with_keys(studio: &Studio, child: impl Into<View>) -> View {
    tagged(ROOT, Builder::new(KeysProps(studio.clone())).child(child))
}

impl Studio {
    /// A key that no control wanted.
    fn root_key(&self, key: &KeyEvent) -> bool {
        if self.popup_key(key) {
            return true;
        }
        if self.typing_text.get() {
            let command = match &key.code {
                KeyCode::Character(c) if key.modifiers.is_exactly(Modifiers::COMMAND) => {
                    match c.to_ascii_lowercase() {
                        'c' => Some(TextCommand::Copy),
                        'x' => Some(TextCommand::Cut),
                        'v' => Some(TextCommand::Paste),
                        _ => None,
                    }
                }
                _ => None,
            };
            if command.is_some() {
                self.text_command.set(command);
                return true;
            }
        }
        if key.code.is(NamedKey::Escape) && key.modifiers.is_empty() {
            return self.escape();
        }
        // Behind a dialog nothing may change.
        if self.dialog.peek_with(Option::is_some) {
            return false;
        }
        self.run_key(key, false)
    }

    fn escape(&self) -> bool {
        if self.renaming.peek_with(Option::is_some) {
            self.renaming.set(None);
            return true;
        }
        if self.typing_text.get() && self.dialog.peek_with(Option::is_none) {
            self.draft.set(None);
            self.finish_typing();
            self.focus_on("canvas");
            return true;
        }
        false
    }
}

// ---------------------------------------------------------------------------
// Around the frame
// ---------------------------------------------------------------------------

/// The clipboard of the computer, or one of its own in a test.
pub trait TextClipboard {
    fn read(&mut self) -> Option<String>;
    fn write(&mut self, text: String);
}

impl TextClipboard for Option<String> {
    fn read(&mut self) -> Option<String> {
        self.clone()
    }

    fn write(&mut self, text: String) {
        *self = Some(text);
    }
}

pub struct SystemClipboard;

impl TextClipboard for SystemClipboard {
    fn read(&mut self) -> Option<String> {
        silka::platform::clipboard().ok()?.text().ok()
    }

    fn write(&mut self, text: String) {
        let done = silka::platform::clipboard().and_then(|mut c| c.set_text(text));
        if let Err(error) = done {
            eprintln!("Silka Studio: nothing was copied: {error}");
        }
    }
}

/// Keeps the keyboard where it belongs. One per window.
pub struct Host {
    studio: Studio,
    clipboard: Box<dyn TextClipboard>,
    /// What had the keyboard before a menu opened.
    before_popup: Option<NodeId>,
    /// The dialog that is open, and what had the focus before it.
    modal: Option<(NodeId, Option<NodeId>)>,
    /// The selection the panels have been scrolled to.
    shown: Vec<studio_model::NodeId>,
    popup_was_open: bool,
    rename_had_focus: bool,
}

/// The first node in `scope` that can have the keyboard, `scope` included.
fn focusable_in(tree: &RenderTree, scope: NodeId) -> Option<NodeId> {
    let own = tree.render(scope)?.focus_policy();
    if own.skip_subtree {
        return None;
    }
    if own.focusable {
        return Some(scope);
    }
    tree.children(scope)
        .iter()
        .find_map(|child| focusable_in(tree, *child))
}

/// Where to begin in the panel at the right: a field to type in, or else the
/// first control below the title of its first section.
fn first_field(tree: &RenderTree, scope: NodeId) -> Option<NodeId> {
    let mut all = Vec::new();
    collect(tree, scope, &mut all);
    let text = all.iter().find(|n| is_text(tree, **n));
    text.or(all.get(1)).or(all.first()).copied()
}

fn tagged_in(tree: &RenderTree, scope: NodeId, tag: &ViewTag) -> Option<NodeId> {
    tree.children(scope).iter().find_map(|child| {
        if tree.tags(*child).contains(tag) {
            Some(*child)
        } else {
            tagged_in(tree, *child, tag)
        }
    })
}

/// Scrolls everything around `node`, but only when hardly any of it is in
/// sight: a page that jumps after every click is worse.
fn bring_into_view(tree: &mut RenderTree, node: NodeId) -> bool {
    const ENOUGH: f32 = 24.0;
    let mut scrolled = false;
    let mut around = scroll_view::enclosing(tree, node);
    while let Some(outer) = around {
        around = scroll_view::enclosing(tree, outer);
        let place = tree.rect_in(node, outer);
        let Some(view) = tree.node_mut_ref::<ScrollView>(outer) else {
            break;
        };
        let (start, length) = match view.axis() {
            Axis::Vertical => (place.origin.y, place.size.height),
            Axis::Horizontal => (place.origin.x, place.size.width),
        };
        let extent = view.extent();
        let in_sight = (start + length).min(extent) - start.max(0.0);
        if in_sight >= ENOUGH.min(length) {
            continue;
        }
        let from = start + view.offset();
        // The beginning is what matters of something larger than the window.
        if view.reveal(from, length.min(extent * 0.8), ENOUGH) {
            tree.mark_needs_layout(outer);
            scrolled = true;
        }
    }
    scrolled
}

/// The dialog in front, if one is open. A message or a tooltip above it does
/// not count: those never have the focus.
fn open_dialog(tree: &RenderTree) -> Option<NodeId> {
    overlay::entries(tree).into_iter().rfind(|n| {
        tree.render(*n)
            .map(|n| n.focus_policy())
            .is_some_and(|p| p.scope && p.focusable)
    })
}

/// Where to begin in a dialog: in its first field, when that is in sight, or
/// else on its last button, which is the one that says yes.
fn start_of(tree: &RenderTree, dialog: NodeId) -> Option<NodeId> {
    let mut all = Vec::new();
    collect(tree, dialog, &mut all);
    all.iter()
        .copied()
        .find(|n| is_text(tree, *n) && in_sight(tree, *n, dialog))
        .or(all.last().copied())
}

/// Not scrolled away, where somebody would type without seeing it.
fn in_sight(tree: &RenderTree, node: NodeId, dialog: NodeId) -> bool {
    let middle = tree.bounds(node).center();
    let mut at = tree.parent(node);
    while let Some(outer) = at.filter(|outer| *outer != dialog) {
        if !tree.bounds(outer).contains(middle) {
            return false;
        }
        at = tree.parent(outer);
    }
    true
}

fn collect(tree: &RenderTree, node: NodeId, into: &mut Vec<NodeId>) {
    let Some(own) = tree.render(node).map(|n| n.focus_policy()) else {
        return;
    };
    if own.skip_subtree {
        return;
    }
    if own.focusable {
        into.push(node);
    }
    for child in tree.children(node) {
        collect(tree, *child, into);
    }
}

fn is_inside(tree: &RenderTree, node: NodeId, outer: NodeId) -> bool {
    let mut at = Some(node);
    while let Some(id) = at {
        if id == outer {
            return true;
        }
        at = tree.parent(id);
    }
    false
}

/// The text of the field `node` and what is selected in it.
fn selected_text(tree: &RenderTree, node: NodeId) -> Option<String> {
    let render = tree.render(node)?;
    let (text, selection) = if let Some(field) = render.downcast_ref::<TextFieldBox>() {
        (field.text(), field.selection())
    } else {
        let area = render.downcast_ref::<TextAreaBody>()?;
        (area.text(), area.selection())
    };
    let (from, to) = (
        selection.anchor.min(selection.focus),
        selection.anchor.max(selection.focus),
    );
    text.get(from..to)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn is_text(tree: &RenderTree, node: NodeId) -> bool {
    tree.render(node).is_some_and(|n| {
        n.downcast_ref::<TextFieldBox>().is_some() || n.downcast_ref::<TextAreaBody>().is_some()
    })
}

impl Host {
    pub fn new(studio: Studio, clipboard: impl TextClipboard + 'static) -> Self {
        Self {
            studio,
            clipboard: Box::new(clipboard),
            before_popup: None,
            modal: None,
            shown: Vec::new(),
            popup_was_open: false,
            rename_had_focus: false,
        }
    }

    /// Before a frame: news from outside the window.
    pub fn before_frame(&self) {
        self.studio.poll_disk();
    }

    /// After an event: copy and paste in a text field.
    pub fn after_event(&mut self, ui: &mut AppRuntime) -> Option<Response> {
        let command = self.studio.text_command.take()?;
        let node = ui.focused().filter(|n| is_text(ui.tree(), *n))?;
        match command {
            TextCommand::Copy | TextCommand::Cut => {
                let text = selected_text(ui.tree(), node)?;
                self.clipboard.write(text);
                (command == TextCommand::Cut).then(|| {
                    let key = KeyCode::Named(NamedKey::Backspace);
                    ui.dispatch(&Event::Key(KeyEvent::pressed(key, Duration::ZERO)))
                })
            }
            TextCommand::Paste => {
                let text = self.clipboard.read()?;
                Some(ui.dispatch(&Event::Ime(ImeEvent::Commit(text))))
            }
        }
    }

    /// Scrolls to what was selected when it is out of sight, on the page as
    /// well as in the layers.
    fn show_selection(&mut self, ui: &mut AppRuntime) -> bool {
        let now = self.studio.selection.peek();
        if self.shown == now {
            return false;
        }
        self.shown = now;
        let Some(tag) = self.shown.last().map(ViewTag::from) else {
            return false;
        };
        let mut scrolled = false;
        ui.animate(|tree, _| {
            for panel in ["canvas", "layers"] {
                let node = tree
                    .find_tag(&panel.into())
                    .and_then(|panel| tagged_in(tree, panel, &tag));
                if let Some(node) = node {
                    scrolled |= bring_into_view(tree, node);
                }
            }
            if scrolled {
                Dirty::LAYOUT | Dirty::PAINT
            } else {
                Dirty::NONE
            }
        });
        scrolled
    }

    /// Keeps the whole width of the page in sight, until the user chooses a
    /// zoom. Only after a frame is it known how much room there is.
    fn fit_page(&self, ui: &AppRuntime) -> bool {
        let studio = &self.studio;
        if !studio.fit.peek() {
            return false;
        }
        let tree = ui.tree();
        let (Some(desk), Some(page)) = (
            tree.find_tag(&"desk".into()),
            studio.peek(|p| studio.device.peek().size(p).0),
        ) else {
            return false;
        };
        let zoom = fitting_zoom(tree.bounds(desk).size.width, page);
        studio.zoom.set_if_changed(zoom)
    }

    /// Moves the focus into a dialog that opened, and back when it is gone.
    fn follow_dialog(&mut self, ui: &mut AppRuntime, before: Option<NodeId>) {
        let tree = ui.tree();
        let top = open_dialog(tree);
        let known = self.modal.map(|(dialog, _)| dialog);
        if top == known {
            return;
        }
        if let Some(top) = top {
            let outside = before.is_none_or(|n| !is_inside(tree, n, top) || n == top);
            let back = self.modal.map_or(before, |(_, back)| back);
            let start = start_of(tree, top);
            self.modal = Some((top, back));
            if outside {
                ui.focus_node(start);
            }
        } else if let Some((_, back)) = self.modal.take() {
            let back = back.filter(|n| tree.render(*n).is_some_and(|n| n.focus_policy().focusable));
            ui.focus_node(back);
        }
    }

    /// After a frame: gives the keyboard to what asked for it, or to what is
    /// the natural place for it. `true` when that needs another frame.
    pub fn after_frame(&mut self, ui: &mut AppRuntime) -> bool {
        let before = ui.focused();
        let open = self.studio.popup.peek_with(|p| p.is_open());
        if open && !self.popup_was_open {
            self.before_popup = before;
            let root = ui.tree().find_tag(&ROOT.into());
            ui.focus_node(root);
        } else if !open && self.popup_was_open {
            let back = self.before_popup.take().filter(|n| {
                ui.tree()
                    .render(*n)
                    .is_some_and(|n| n.focus_policy().focusable)
            });
            ui.focus_node(back);
        }
        self.popup_was_open = open;
        if !open {
            self.follow_dialog(ui, before);
        }

        if !open {
            let wanted = self.studio.focus.borrow().clone();
            if let Some(tag) = wanted {
                let tree = ui.tree();
                let find = if tag == "first field".into() {
                    first_field
                } else {
                    focusable_in
                };
                if let Some(node) = tree.find_tag(&tag).and_then(|scope| find(tree, scope)) {
                    ui.focus_node(Some(node));
                    *self.studio.focus.borrow_mut() = None;
                } else if ui.is_idle() {
                    // It is not coming any more.
                    *self.studio.focus.borrow_mut() = None;
                }
            }
            self.watch_rename(ui);
        }
        let zoomed = self.fit_page(ui);
        let scrolled = self.show_selection(ui);
        if ui.focused().is_none() {
            let tree = ui.tree();
            let tag = if self.studio.folder.peek_with(Option::is_some) {
                "canvas"
            } else {
                "start"
            };
            let node = open_dialog(tree)
                .and_then(|top| focusable_in(tree, top))
                .or_else(|| focusable_in(tree, tree.find_tag(&tag.into())?));
            if node.is_some() {
                ui.focus_node(node);
            }
        }
        let typing = ui.focused().is_some_and(|n| is_text(ui.tree(), n));
        self.studio.typing_text.set(typing);
        zoomed || scrolled || ui.focused() != before
    }

    /// A name that is being typed is taken over when the user goes on with
    /// something else.
    fn watch_rename(&mut self, ui: &AppRuntime) {
        let tree = ui.tree();
        let inside = tree
            .find_tag(&"rename".into())
            .zip(ui.focused())
            .is_some_and(|(scope, node)| is_inside(tree, node, scope));
        if self.rename_had_focus && !inside {
            self.studio.finish_rename();
        }
        self.rename_had_focus = inside;
    }

    /// Something a screen reader asks for.
    pub fn access_action(&mut self, ui: &mut AppRuntime, request: &AccessActionRequest) {
        match request.action {
            // A component on the canvas or a row can lie below something else.
            AccessAction::Click
                if silka::widgets::design_surface::apply_access_action(ui.tree(), request) => {}
            AccessAction::Click | AccessAction::ShowContextMenu => {
                let Some(at) = visible_center(ui, request.target) else {
                    return;
                };
                let button = if request.action == AccessAction::Click {
                    PointerButton::Primary
                } else {
                    PointerButton::Secondary
                };
                for phase in [PointerPhase::Move, PointerPhase::Down, PointerPhase::Up] {
                    let event = PointerEvent::new(phase, at, Duration::ZERO).button(button);
                    ui.dispatch(&Event::Pointer(event));
                }
            }
            AccessAction::Focus => {
                ui.focus_node(Some(request.target));
            }
            AccessAction::SetValue => {
                ui.animate(|tree, _| {
                    let changed = silka::widgets::text_field::apply_access_action(tree, request)
                        || silka::widgets::text_area::apply_access_action(tree, request);
                    if changed {
                        Dirty::LAYOUT | Dirty::PAINT
                    } else {
                        Dirty::NONE
                    }
                });
            }
            AccessAction::ScrollIntoView => {
                ui.animate(|tree, _| {
                    silka::widgets::scroll_view::scroll_into_view(tree, request.target, 8.0);
                    Dirty::PAINT
                });
            }
            _ => {}
        }
    }
}

/// Where a press on `target` lands. A target that is scrolled away comes into
/// view first: a press where it would be hits something else, and next to a
/// dialog it closes the dialog.
fn visible_center(ui: &mut AppRuntime, target: NodeId) -> Option<Point> {
    if !ui.tree().contains(target) {
        return None;
    }
    let mut moved = false;
    ui.animate(|tree, _| {
        moved = scroll_view::scroll_into_view(tree, target, 8.0);
        if !moved {
            return Dirty::NONE;
        }
        scroll_view::settle(tree);
        Dirty::LAYOUT | Dirty::PAINT
    });
    if moved {
        ui.frame();
    }
    let tree = ui.tree();
    if !tree.contains(target) {
        return None;
    }
    let at = tree.bounds(target).center();
    let seen =
        scroll_view::enclosing(tree, target).is_none_or(|area| tree.bounds(area).contains(at));
    seen.then_some(at)
}
