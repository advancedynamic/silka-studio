//! The page on the canvas: real drags, resizing and typing, on the components
//! the application will have.

mod common;

use std::time::{Duration, Instant};

use common::{fresh, Camera, Drive};
use silka::core::access::AccessRole;
use silka::core::input::{Modifiers, NamedKey};
use silka::paint::{Point, Rect};
use silka::prelude::{column, expanded, row, text, View};
use silka::widgets::{drag_source, DragItem};
use silka_studio::canvas::DataItem;
use silka_studio::{Host, Studio};
use studio_model::catalog::{self, Column};
use studio_model::document::Align;
use studio_model::source::{DataSource, Field, SampleSource, SourceKind};
use studio_model::{Edit, Formula, Node, Size, Value, VariableKind};

const TEMPLATES: [&str; 4] = ["blank", "form", "dashboard", "admin"];

fn node(kind: &str) -> Node {
    catalog::component(kind).unwrap().sample()
}

impl Drive {
    /// Puts a component on the page, in `parent` or at the end of the page.
    fn put(&mut self, parent: Option<&str>, node: Node) -> String {
        let parent = parent.map_or_else(|| self.root().id, str::to_string);
        let index = self.node(&parent).children.len();
        let done = self.studio.edit(Edit::InsertNode {
            page: self.studio.page.peek(),
            parent,
            index,
            node,
        });
        self.settle();
        done.unwrap().node.unwrap()
    }

    fn selected(&self) -> Vec<String> {
        self.studio.selection.peek()
    }

    /// From the palette to a point, in steps, and without letting go.
    fn lift(&mut self, name: &str, to: Point) {
        let search = self.control("Search components");
        self.click_at(search);
        self.cmd('a');
        self.type_text(name);
        let from = self.ui.require_center(name);
        self.pull(from, to);
    }

    fn pull(&mut self, from: Point, to: Point) {
        self.ui.move_to(from);
        self.ui.press();
        for i in 1..=6 {
            let part = i as f32 / 6.0;
            self.ui.move_to(Point::new(
                from.x + (to.x - from.x) * part,
                from.y + (to.y - from.y) * part,
            ));
        }
        self.settle();
    }

    fn let_go(&mut self) {
        self.ui.release();
        self.settle();
    }

    /// Just above a component, where something goes before it.
    fn before(&self, id: &str) -> Point {
        let rect = self.on_canvas(id);
        Point::new(rect.center().x, rect.min_y() - 3.0)
    }

    fn zoom(&self) -> f32 {
        self.studio.zoom.peek()
    }

    fn set_theme(&mut self, change: impl Fn(&mut studio_model::ThemeSettings)) {
        let mut settings = self.studio.peek(studio_model::ProjectSettings::of).unwrap();
        change(&mut settings.theme);
        let settings = Box::new(settings);
        self.studio.edit(Edit::UpdateProject { settings });
        self.settle();
    }

    fn undo(&mut self) {
        self.studio.undo();
        self.settle();
    }
}

fn corner(rect: Rect) -> Point {
    Point::new(rect.max_x(), rect.max_y())
}

/// The containers of a page that are shown, the page itself first.
fn shown_containers(d: &Drive) -> Vec<Node> {
    let mut found = Vec::new();
    d.root().walk(&mut |n| {
        let holds = catalog::component(&n.kind).is_some_and(|s| s.is_container());
        if holds && d.studio.surface.rect(&n.id).is_some() {
            found.push(n.clone());
        }
    });
    found
}

#[test]
fn every_template_is_shown_with_the_real_components() {
    for template in TEMPLATES {
        let mut d = Drive::with(template);
        let pages = d.studio.peek(|p| p.pages.clone()).unwrap();
        for page in pages {
            d.studio.open_page(&page.id);
            d.settle();
            let mut hidden = 0;
            page.root.walk(&mut |n| {
                let path = page.root.path_to(&n.id);
                let closed = path
                    .iter()
                    .any(|p| matches!(p.kind.as_str(), "tab" | "dialog"));
                if d.studio.surface.rect(&n.id).is_none() {
                    assert!(closed, "{template}: {} {} is not shown", n.kind, n.id);
                    hidden += 1;
                }
            });
            let dump = d.ui.access_dump();
            assert!(!dump.contains("cannot be shown"), "{template}: {dump}");
        }
    }
}

#[test]
fn something_from_the_palette_is_dropped_in_every_template() {
    for template in TEMPLATES {
        let mut d = Drive::with(template);
        if template == "blank" {
            let to = d.on_canvas(&d.root().id).center();
            d.lift("Badge", to);
            assert_eq!(
                d.studio.target.peek().unwrap().parent,
                d.root().id.as_str().into()
            );
            d.let_go();
            assert_eq!(d.kinds(), ["badge"]);
            continue;
        }
        // Before the second component of the page, whatever it is.
        let before = d.root().children.clone();
        let (to, index) = match before.get(1) {
            Some(second) => (d.before(&second.id), 1),
            None => (d.before(&before[0].id), 0),
        };
        d.lift("Badge", to);
        let target = d.studio.target.peek().expect("a place for it");
        assert_eq!(target.parent.as_str(), d.root().id, "{template}");
        d.let_go();
        assert!(d.studio.target.peek().is_none());
        assert_eq!(d.kinds()[index], "badge", "{template}: {:?}", d.kinds());
        assert_eq!(d.root().children.len(), before.len() + 1);
        d.undo();
        assert_eq!(d.root().children, before, "{template}");
    }
}

#[test]
fn a_component_moves_into_and_out_of_every_container_of_a_template() {
    for template in ["form", "dashboard", "admin"] {
        let mut d = Drive::with(template);
        let badge = d.put(None, node("badge"));
        let mut tried = 0;
        for container in shown_containers(&d) {
            let into = d.node(&container.id);
            let fits = catalog::fits(&into.kind, "badge").is_ok()
                && catalog::component(&into.kind)
                    .unwrap()
                    .max_children
                    .is_none();
            let Some(first) = into.children.first().filter(|_| fits) else {
                continue;
            };
            if first.id == badge || into.kind == "page" || into.kind == "list" {
                continue;
            }
            // Bring both into sight: the badge at the end of a long page.
            d.studio.set_zoom(0.4);
            d.settle();
            let (from, rect) = (d.on_canvas(&badge), d.on_canvas(&first.id));
            let axis = d.studio.surface.axis(&into.id).unwrap();
            let to = if axis == silka::core::tree::Axis::Vertical {
                Point::new(rect.center().x, rect.min_y() + 1.5)
            } else {
                Point::new(rect.min_x() + 1.5, rect.center().y)
            };
            let desk = d.tag("desk");
            if !desk.contains(to) || !desk.contains(from.center()) {
                continue;
            }
            let before = d.root();
            d.pull(from.center(), to);
            let target = d.studio.target.peek();
            d.let_go();
            let parent = d.root().parent_of(&badge).unwrap().0.id.clone();
            assert_eq!(
                Some(parent.as_str()),
                target.as_ref().map(|t| t.parent.as_str()),
                "{template}: it goes where the line was"
            );
            if parent == into.id {
                tried += 1;
            }
            assert_eq!(d.selected(), std::slice::from_ref(&badge));
            if d.root() != before {
                d.undo();
            }
            assert_eq!(d.root(), before);
        }
        assert!(tried > 0, "{template}: no container took it");
    }
}

#[test]
fn an_escape_calls_a_drag_off() {
    let mut d = Drive::with("form");
    let before = d.root();
    let at = d.on_canvas(&before.children[0].id).center();
    d.lift("Badge", at);
    assert!(d.studio.target.peek().is_some());
    d.key(NamedKey::Escape);
    assert!(d.studio.target.peek().is_none());
    d.let_go();
    assert_eq!(d.root(), before);
}

#[test]
fn a_page_scrolls_while_something_is_held_at_its_edge() {
    let mut d = Drive::with("blank");
    for _ in 0..40 {
        d.studio.edit(Edit::InsertNode {
            page: d.studio.page.peek(),
            parent: d.root().id,
            index: 0,
            node: node("button"),
        });
    }
    d.studio.set_zoom(1.0);
    d.settle();
    let last = d.root().children[39].id.clone();
    let desk = d.tag("desk");
    let first = d.root().children[0].id.clone();
    let from = d.on_canvas(&first).center();
    let before = d.on_canvas(&last).min_y();
    assert!(before > desk.max_y(), "out of sight");
    d.ui.move_to(from);
    d.ui.press();
    d.ui.move_to(Point::new(from.x, from.y + 20.0));
    d.ui.move_to(Point::new(from.x, desk.max_y() - 6.0));
    d.ui.advance(120);
    let after = d.on_canvas(&last).min_y();
    assert!(after < before - 100.0, "{before} -> {after}");
    d.ui.release();
    d.settle();
    let at = d
        .root()
        .children
        .iter()
        .position(|n| n.id == first)
        .unwrap();
    assert!(at > 10, "dropped far below: {at}");
}

// -- selecting --------------------------------------------------------------

#[test]
fn a_click_goes_to_the_innermost_and_escape_around_it() {
    let mut d = Drive::with("form");
    let card = d.root().children[0].clone();
    let field = card.children[1].id.clone();
    let at = d.on_canvas(&field).center();
    d.click_at(at);
    assert_eq!(d.selected(), std::slice::from_ref(&field));
    d.key(NamedKey::Escape);
    let around = d.root().parent_of(&field).unwrap().0.id.clone();
    assert_eq!(d.selected(), [around]);
    d.key(NamedKey::Enter);
    assert_eq!(d.selected(), [d.node(&card.id).children[0].id.clone()]);
    d.key(NamedKey::Tab);
    assert_eq!(d.selected(), std::slice::from_ref(&field));
    d.ui.set_modifiers(Modifiers::SHIFT);
    d.key(NamedKey::Tab);
    d.ui.set_modifiers(Modifiers::NONE);
    assert_eq!(d.selected(), [card.children[0].id.clone()]);
    for _ in 0..3 {
        d.key(NamedKey::Escape);
    }
    assert!(d.selected().is_empty());
    assert!(d.has_focus("canvas"));
    d.key(NamedKey::Tab);
    assert!(
        !d.has_focus("canvas"),
        "Tab leaves when nothing is selected"
    );
}

#[test]
fn a_rubber_band_selects_what_it_touches() {
    let mut d = Drive::with("blank");
    let ids: Vec<_> = (0..3).map(|_| d.put(None, node("button"))).collect();
    let (a, b) = (d.on_canvas(&ids[0]), d.on_canvas(&ids[1]));
    let page = d.on_canvas(&d.root().id);
    let from = Point::new(page.max_x() - 20.0, a.min_y() + 2.0);
    let to = Point::new(b.min_x() + 4.0, b.min_y() + 4.0);
    d.pull(from, to);
    assert_eq!(d.selected(), ids[..2], "while it is drawn");
    d.let_go();
    assert_eq!(d.selected(), ids[..2]);
    let third = d.on_canvas(&ids[2]);
    d.ui.set_modifiers(Modifiers::SHIFT);
    d.pull(Point::new(from.x, third.max_y() + 8.0), third.center());
    d.let_go();
    d.ui.set_modifiers(Modifiers::NONE);
    assert_eq!(d.selected(), ids, "Shift adds");
    let empty = Point::new(page.max_x() - 20.0, page.max_y() - 20.0);
    d.click_at(empty);
    assert_eq!(
        d.selected(),
        [d.root().id],
        "a click there is about the page"
    );
    let desk = d.tag("desk");
    d.click_at(Point::new(desk.min_x() + 6.0, desk.max_y() - 6.0));
    assert!(d.selected().is_empty(), "and beside it about nothing");
}

#[test]
fn the_arrows_put_a_component_in_another_place() {
    let mut d = Drive::with("blank");
    let ids: Vec<_> = ["button", "badge", "divider"]
        .map(|kind| d.put(None, node(kind)))
        .into();
    let at = d.on_canvas(&ids[0]).center();
    d.click_at(at);
    d.key(NamedKey::ArrowDown);
    assert_eq!(d.kinds(), ["badge", "button", "divider"]);
    d.key(NamedKey::ArrowDown);
    d.key(NamedKey::ArrowDown);
    assert_eq!(d.kinds(), ["badge", "divider", "button"]);
    d.key(NamedKey::ArrowUp);
    assert_eq!(d.kinds(), ["badge", "button", "divider"]);
    assert_eq!(d.selected(), [ids[0].clone()]);
}

// -- resizing ---------------------------------------------------------------

#[test]
fn a_handle_resizes_and_snaps_to_the_content_and_the_room() {
    let mut d = Drive::with("blank");
    let id = d.put(None, node("button"));
    d.studio.select(vec![id.clone()]);
    d.settle();
    let own = d.on_canvas(&id);
    let zoom = d.zoom();
    let handle = Point::new(own.max_x(), own.center().y);

    d.pull(handle, Point::new(handle.x + 80.0 * zoom, handle.y));
    let want = (own.size.width / zoom + 80.0).round();
    let Size::Fixed(width) = d.node(&id).layout.width else {
        panic!("{:?}", d.node(&id).layout);
    };
    assert!((width as f32 - want).abs() <= 1.0, "{width} for {want}");
    assert!((d.on_canvas(&id).size.width / zoom - want).abs() <= 1.0);
    // Back to nearly what it was.
    d.ui.move_to(Point::new(handle.x + 3.0, handle.y));
    d.settle();
    assert_eq!(d.node(&id).layout.width, Size::Hug);
    // To the inside of the page.
    let page = d.on_canvas(&d.root().id);
    let steps = d.root().layout.padding.right as f32;
    let inside = page.max_x() - steps * 4.0 * zoom;
    d.ui.move_to(Point::new(inside - 2.0, handle.y));
    d.settle();
    assert_eq!(d.node(&id).layout.width, Size::Fill);
    d.let_go();
    assert_eq!(d.node(&id).layout.width, Size::Fill);
    assert!((d.on_canvas(&id).max_x() - inside).abs() < 1.5);
    d.undo();
    assert_eq!(d.node(&id).layout.width, Size::Hug, "one step to undo");
}

#[test]
fn a_resize_is_called_off_with_escape() {
    let mut d = Drive::with("blank");
    let id = d.put(None, node("card"));
    d.studio.select(vec![id.clone()]);
    d.settle();
    let before = d.node(&id);
    let from = corner(d.on_canvas(&id));
    d.pull(from, Point::new(from.x - 60.0, from.y + 40.0));
    assert_ne!(d.node(&id).layout, before.layout);
    d.key(NamedKey::Escape);
    d.let_go();
    assert_eq!(d.node(&id).layout, before.layout);
}

#[test]
fn a_double_click_on_a_handle_fits_the_content() {
    let mut d = Drive::with("blank");
    let mut wide = node("button");
    wide.layout.width = Size::Fixed(300.0);
    let id = d.put(None, wide);
    d.studio.select(vec![id.clone()]);
    d.settle();
    let own = d.on_canvas(&id);
    d.double_click(Point::new(own.max_x(), own.center().y));
    assert_eq!(d.node(&id).layout.width, Size::Hug);
}

#[test]
fn the_menu_of_a_component_has_what_can_be_done_with_it() {
    let mut d = Drive::with("blank");
    let card = d.put(None, node("card"));
    let id = d.put(Some(&card), node("button"));
    let at = d.on_canvas(&id).center();
    d.right_click(at);
    d.choose("As wide as there is room");
    assert_eq!(d.node(&id).layout.width, Size::Fill);
    let at = d.on_canvas(&id).center();
    d.right_click(at);
    d.choose("Select what is around it");
    let around = d.root().parent_of(&id).unwrap().0.id.clone();
    assert_eq!(d.selected(), [around]);
    d.right_click(at);
    d.choose("Edit text");
    assert!(d.ui_typing());
    d.key(NamedKey::Escape);
    let layout = d.node(&id).layout.width;
    d.right_click(at);
    d.choose("As wide as its content");
    assert_ne!(d.node(&id).layout.width, layout);
}

// -- typing on the page -----------------------------------------------------

#[test]
fn a_text_is_typed_where_it_stands() {
    let mut d = Drive::with("blank");
    let id = d.put(None, node("heading"));
    let at = d.on_canvas(&id).center();
    d.double_click(at);
    assert!(d.ui_typing(), "the keyboard is in the text");
    let (field, text) = (d.tag("canvas text"), d.on_canvas(&id));
    assert!(
        (field.min_x() - text.min_x()).abs() < 2.0,
        "{field:?} {text:?}"
    );
    assert!(
        (field.min_y() - text.min_y()).abs() < 2.0,
        "{field:?} {text:?}"
    );
    d.cmd('a');
    d.type_text("Hello");
    assert_eq!(d.node(&id).prop("text"), Value::text("Hello"));
    d.key(NamedKey::Backspace);
    assert_eq!(d.node(&id).prop("text"), Value::text("Hell"));
    d.key(NamedKey::Escape);
    assert!(d.has_focus("canvas") && !d.ui_typing());
    assert_eq!(d.selected(), std::slice::from_ref(&id));
    d.undo();
    assert_eq!(d.node(&id).prop("text"), node("heading").prop("text"));

    // The same with Enter, and it ends with a click somewhere else.
    let at = d.on_canvas(&id).center();
    d.click_at(at);
    d.key(NamedKey::Enter);
    assert!(d.ui_typing());
    d.cmd('a');
    d.type_text("Again");
    let page = d.on_canvas(&d.root().id);
    d.click_at(Point::new(page.max_x() - 20.0, page.max_y() - 20.0));
    assert!(!d.ui_typing());
    assert_eq!(d.node(&id).prop("text"), Value::text("Again"));
}

#[test]
fn a_formula_is_changed_in_the_panel_and_not_on_the_page() {
    let mut d = Drive::with("blank");
    let mut heading = node("heading");
    heading
        .props
        .insert("text".into(), Value::Formula(Formula("1 + 1".into())));
    let id = d.put(None, heading);
    let at = d.on_canvas(&id).center();
    d.double_click(at);
    assert!(!d.has_focus("canvas"), "the panel has the keyboard");
    assert_eq!(
        d.node(&id).prop("text"),
        Value::Formula(Formula("1 + 1".into()))
    );
}

// -- tabs and dialogs -------------------------------------------------------

#[test]
fn a_tab_is_opened_with_a_click_on_its_title_and_takes_a_drop() {
    let mut d = Drive::with("blank");
    let tabs = d.put(None, node("tabs"));
    let [first, second] = &d.node(&tabs).children[..2] else {
        panic!("two tabs in the example");
    };
    assert!(d.studio.surface.rect(&first.id).is_some());
    assert!(d.studio.surface.rect(&second.id).is_none());
    let title = second.prop("title").to_text();
    let header = d.ui.require_center(&title);
    d.click_at(header);
    assert_eq!(d.selected(), std::slice::from_ref(&second.id));
    assert!(d.studio.surface.rect(&second.id).is_some(), "it is open");

    let to = d.on_canvas(&second.id).center();
    d.lift("Badge", to);
    d.let_go();
    let inside = d.node(&second.id);
    assert!(
        inside.children.iter().any(|n| n.kind == "badge"),
        "{inside:?}"
    );
    // It stays open while something else is selected.
    d.studio.select(vec![d.root().id]);
    d.settle();
    assert!(d.studio.surface.rect(&second.id).is_some());
}

#[test]
fn a_dialog_is_opened_above_the_page_and_closed_beside_it() {
    let mut d = Drive::with("blank");
    let behind = d.put(None, node("button"));
    let mut dialog = node("dialog");
    dialog.name = "ask".into();
    let id = d.put(None, dialog);
    d.studio.select(Vec::new());
    d.settle();
    assert!(d.studio.surface.rect(&id).is_none());
    d.click("Edit the dialog ask");
    assert_eq!(d.selected(), std::slice::from_ref(&id));
    let panel = d.on_canvas(&id);

    d.lift("Badge", panel.center());
    let target = d.studio.target.peek().expect("into the dialog");
    assert!(d.node(&id).find(target.parent.as_str()).is_some());
    d.let_go();
    let mut kinds = Vec::new();
    d.node(&id).walk(&mut |n| kinds.push(n.kind.clone()));
    assert!(kinds.contains(&"badge".to_string()), "{kinds:?}");

    // What is behind it cannot be hit.
    let at = d.on_canvas(&behind).center();
    assert!(!d.on_canvas(&id).contains(at));
    d.click_at(at);
    assert!(d.selected().is_empty());
    assert!(d.studio.surface.rect(&id).is_none(), "it is closed");
    let at = d.on_canvas(&behind).center();
    d.click_at(at);
    assert_eq!(d.selected(), [behind]);
}

// -- the window and the zoom ------------------------------------------------

#[test]
fn the_zoom_keeps_what_is_under_the_pointer() {
    let mut d = Drive::with("admin");
    let shown: Vec<_> = d.root().children.iter().map(|n| n.id.clone()).collect();
    let id = shown[0].clone();
    d.studio.set_zoom(1.0);
    d.settle();
    let at = d.on_canvas(&id).center();
    d.ui.move_to(at);
    d.ui.pinch(0.5);
    d.settle();
    assert!((d.zoom() - 1.5).abs() < 0.001);
    let now = d.on_canvas(&id).center();
    assert!(
        (now.x - at.x).abs() < 2.0 && (now.y - at.y).abs() < 2.0,
        "{at:?} {now:?}"
    );
    d.ui.set_modifiers(Modifiers::COMMAND);
    d.ui.scroll_by(0.0, -120.0);
    d.ui.set_modifiers(Modifiers::NONE);
    d.settle();
    assert!(d.zoom() < 1.5, "Command and the wheel");
    let before = d.zoom();
    d.cmd('=');
    assert!(d.zoom() > before, "Command and plus");
}

#[test]
fn the_window_around_the_page_can_have_any_size() {
    let mut d = Drive::with("dashboard");
    let id = d.root().id;
    let before = d.on_canvas(&id).size.width / d.zoom();
    let grip = d.control("Window width");
    d.pull(grip, Point::new(grip.x - 80.0, grip.y));
    d.let_go();
    let after = d.on_canvas(&id).size.width / d.zoom();
    assert!(after < before - 60.0, "{before} -> {after}");
    let edge = d.on_canvas(&id).max_x();
    assert!(
        (edge - (grip.x - 80.0)).abs() < 12.0,
        "under the pointer: {edge} for {grip:?} in {:?}",
        d.tag("desk")
    );
    d.click("Back to the size of the window");
    let again = d.on_canvas(&id).size.width / d.zoom();
    assert!((again - before).abs() < 1.0);
}

/// The colour that is drawn last below everything small at a place.
fn color_at(d: &Drive, at: Point) -> silka::paint::Color {
    let quads = d.ui.scene().commands().iter().filter_map(|c| match c {
        silka::paint::Command::Quad(q) => Some(q),
        _ => None,
    });
    let mut there = quads.filter(|q| q.rect.contains(at) && q.background.a > 0.99);
    there
        .next_back()
        .expect("something is drawn there")
        .background
}

#[test]
fn the_page_has_its_own_theme() {
    let mut d = Drive::with("blank");
    d.studio
        .change_settings(|s| s.look = silka_studio::settings::Look::Light);
    d.set_theme(|theme| theme.appearance = studio_model::Appearance::Dark);
    let page = d.on_canvas(&d.root().id);
    let inside = Point::new(page.min_x() + 5.0, page.max_y() - 5.0);
    let desk = Point::new(d.tag("desk").min_x() + 5.0, page.center().y);
    let is_dark = |d: &Drive, at: Point| color_at(d, at).r < 0.5;
    assert!(is_dark(&d, inside) && !is_dark(&d, desk));
    d.set_theme(|theme| theme.appearance = studio_model::Appearance::Light);
    d.studio
        .change_settings(|s| s.look = silka_studio::settings::Look::Dark);
    d.settle();
    assert!(!is_dark(&d, inside) && is_dark(&d, desk));

    // One that follows the computer can be looked at both ways.
    d.set_theme(|theme| theme.appearance = studio_model::Appearance::System);
    assert!(is_dark(&d, inside));
    d.click("Show the page in the dark look");
    assert!(!is_dark(&d, inside) && is_dark(&d, desk));
}

// -- data -------------------------------------------------------------------

fn people() -> DataSource {
    DataSource {
        name: "people".into(),
        kind: SourceKind::Sample(SampleSource::default()),
        key_field: "id".into(),
        fields: vec![
            Field::new("name", "Full name", VariableKind::Text),
            Field::new("age", "", VariableKind::Number),
            Field::new("member", "Member", VariableKind::YesNo),
            Field::new("since", "Since", VariableKind::Date),
        ],
        sample_rows: vec![studio_model::Record::from([(
            "name".to_string(),
            Value::text("Ada"),
        )])],
        extra: Default::default(),
    }
}

/// The Studio with a column of things from the data beside it, as a panel
/// would show them.
struct WithData {
    ui: silka::testing::Simulator,
    studio: Studio,
    host: Host,
}

impl WithData {
    fn new(items: Vec<(&'static str, DataItem)>) -> Self {
        let base = fresh();
        let ui = silka_studio::app(common::places(&base))
            .test(move |cx| {
                let studio: Studio = cx.expect_env();
                let sources = items.iter().map(|(name, item)| {
                    let item = DragItem::new(item.clone()).label(*name);
                    View::from(drag_source(&studio.drag, item, text(*name)))
                });
                let panel = column(sources).spacing(8.0);
                row([View::from(expanded(silka_studio::view(cx))), panel.into()]).into()
            })
            .size(1600.0, 900.0);
        let studio: Studio = ui.ui().env().unwrap();
        studio.autosave_after.set(Duration::ZERO);
        let host = Host::new(studio.clone(), None::<String>);
        let place = base.join("projects").display().to_string();
        studio.create("blank", "Test", &place).unwrap();
        let sources = vec![people()];
        studio.edit(Edit::SetSources { sources }).unwrap();
        let mut own = Self { ui, studio, host };
        own.settle();
        own
    }

    fn settle(&mut self) {
        for _ in 0..50 {
            self.host.after_event(self.ui.ui_mut());
            self.host.before_frame();
            self.ui.settle();
            if !self.host.after_frame(self.ui.ui_mut()) && self.ui.ui().is_idle() {
                return;
            }
        }
        panic!("the window never comes to rest");
    }

    fn root(&self) -> Node {
        self.studio.peek_page(|_, page| page.root.clone()).unwrap()
    }

    fn drop(&mut self, name: &str, at: Point) {
        let from = self.ui.require_center(name);
        self.ui.drag(from, at, 8);
        self.settle();
    }
}

#[test]
fn a_source_becomes_a_table_and_a_field_what_fits_it() {
    let field = |name: &str| DataItem::Field {
        source: "people".into(),
        field: name.into(),
    };
    let mut d = WithData::new(vec![
        ("All people", DataItem::Source("people".into())),
        ("Their name", field("name")),
        ("Their age", field("age")),
        ("Their membership", field("member")),
        ("Their start", field("since")),
    ]);
    let page = d.studio.surface.window_rect(&d.root().id).unwrap();
    d.drop("All people", page.center());
    let table = d.root().children[0].clone();
    assert_eq!(table.kind, "table");
    assert_eq!(table.prop("source"), Value::text("people"));
    let columns = Column::list_from(&table.prop("columns"));
    let titles: Vec<_> = columns.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, ["Full name", "Age", "Member", "Since"]);
    for (name, kind, field) in [
        ("Their name", "text_field", "name"),
        ("Their age", "number_field", "age"),
        ("Their membership", "switch", "member"),
        ("Their start", "date_picker", "since"),
    ] {
        let first = d.studio.surface.window_rect(&d.root().children[0].id);
        let first = first.unwrap();
        d.drop(name, Point::new(first.center().x, first.min_y() - 3.0));
        let new = d.root().children[0].clone();
        assert_eq!((new.kind.as_str(), new.name.as_str()), (kind, field));
    }

    // In a list of the same source it is a text of the row.
    let mut list = node("list");
    list.props.insert("source".into(), Value::text("people"));
    let row = list.children[0].clone();
    list.children = vec![Node {
        children: vec![node("badge")],
        ..row
    }];
    let done = d.studio.edit(Edit::InsertNode {
        page: d.studio.page.peek(),
        parent: d.root().id,
        index: 0,
        node: list,
    });
    d.settle();
    let list = done.unwrap().node.unwrap();
    let badge = d.root().find(&list).unwrap().children[0].children[0].clone();
    let at = d.studio.surface.window_rect(&badge.id).unwrap();
    d.drop("Their name", Point::new(at.min_x() + 1.0, at.center().y));
    let list = d.root().find(&list).unwrap().clone();
    let mut texts = Vec::new();
    list.walk(&mut |n| {
        if n.kind == "text" {
            texts.push(n.prop("text").to_text());
        }
    });
    assert_eq!(texts, ["{item.name}"]);
}

// -- what is heard and what is pale ------------------------------------------

#[test]
fn a_screen_reader_hears_every_component_on_the_page() {
    let mut d = Drive::with("form");
    let mut field = None;
    d.root().walk(&mut |n| {
        if n.kind == "text_field" && field.is_none() {
            field = Some(n.clone());
        }
    });
    let field = field.unwrap();
    let label = field.prop("label").to_text();
    let page = d.on_canvas(&d.root().id);
    let tree = d.ui.access_tree();
    let heard = |role: AccessRole, label: &str| {
        let on_page = tree.entries().iter().find(|e| {
            page.contains(e.bounds.center())
                && e.node.role == role
                && e.node.label.as_deref() == Some(label)
        });
        on_page
            .unwrap_or_else(|| panic!("no {role:?} “{label}”:\n{}", d.ui.access_dump()))
            .clone()
    };
    heard(AccessRole::TextInput, &label);
    // The component around it is what can be selected.
    let entry = heard(AccessRole::Group, &field.name);
    let request = silka::core::access::AccessActionRequest {
        target: entry.id,
        action: silka::core::access::AccessAction::Click,
        value: None,
    };
    let surface = silka::widgets::design_surface::apply_access_action(d.ui.tree(), &request);
    assert!(surface);
    d.settle();
    assert_eq!(d.selected(), [field.id]);
}

// -- pictures ---------------------------------------------------------------

/// Only with `STUDIO_PICTURES=<folder>`.
#[test]
fn pictures_of_the_canvas() {
    let mut see = Camera::new();
    if !see.is_on() {
        return;
    }
    for template in TEMPLATES {
        for preset in [
            studio_model::Preset::Cupertino,
            studio_model::Preset::Tailwind,
        ] {
            let mut d = Drive::with(template);
            d.set_theme(|theme| theme.preset = preset);
            let name = |what: &str| format!("canvas-{template}-{preset:?}-{what}");
            if let Some(first) = d.root().children.last().cloned() {
                d.studio.select(vec![first.id.clone()]);
                d.settle();
                see.shoot(&mut d, &name("container"));
                let to = d.before(&first.id);
                d.lift("Badge", to);
                see.shoot(&mut d, &name("dragging"));
                d.key(NamedKey::Escape);
                d.let_go();
            } else {
                see.shoot(&mut d, &name("empty"));
            }
        }
    }
    // The special states, on one page.
    let mut d = Drive::with("blank");
    let heading = d.put(None, node("heading"));
    let mut hidden = node("alert");
    hidden.visible_when = Some(Formula("false".into()));
    d.put(None, hidden);
    let mut row = node("row");
    row.children = vec![node("button"), node("column"), node("text_field")];
    row.layout.align = Align::Center;
    let row = d.put(None, row);
    let tabs = d.put(None, node("tabs"));
    let dialog = d.put(None, node("dialog"));
    d.studio.select(vec![row.clone()]);
    d.settle();
    see.shoot(&mut d, "canvas-states");
    let button = d.node(&row).children[0].id.clone();
    d.studio.select(vec![button.clone()]);
    d.settle();
    let from = corner(d.on_canvas(&button));
    d.pull(from, Point::new(from.x + 50.0, from.y + 20.0));
    see.shoot(&mut d, "canvas-resizing");
    d.let_go();
    let at = d.on_canvas(&heading).center();
    d.double_click(at);
    see.shoot(&mut d, "canvas-writing");
    d.key(NamedKey::Escape);
    let second = d.node(&tabs).children[1].id.clone();
    d.studio.select(vec![second]);
    d.settle();
    see.shoot(&mut d, "canvas-tab");
    d.studio.select(vec![dialog]);
    d.settle();
    see.shoot(&mut d, "canvas-dialog");
}

// -- speed ------------------------------------------------------------------

/// A page of 300 components, in cards as somebody would make it.
fn large(d: &mut Drive) -> Vec<String> {
    let kinds = ["text", "button", "text_field", "badge", "switch"];
    let mut edits = Vec::new();
    let (page, root) = (d.studio.page.peek(), d.root().id);
    for i in 0..30 {
        let mut card = node("card");
        card.children = (0..9).map(|k| node(kinds[(i + k) % kinds.len()])).collect();
        edits.push(Edit::InsertNode {
            page: page.clone(),
            parent: root.clone(),
            index: i,
            node: card,
        });
    }
    d.studio.edit_all("Many", edits).unwrap();
    d.settle();
    d.wait();
    let mut all = Vec::new();
    d.root().walk(&mut |n| all.push(n.id.clone()));
    assert!(all.len() >= 300, "{}", all.len());
    all
}

/// The middle one of many, which is what a person feels.
fn typical(mut times: Vec<Duration>) -> Duration {
    times.sort();
    times[times.len() / 2]
}

/// Measured with `cargo test --release`; elsewhere the numbers mean nothing.
#[test]
fn a_page_of_300_components_stays_fluid() {
    let mut d = Drive::with("blank");
    let all = large(&mut d);
    d.studio.set_zoom(0.5);
    d.settle();
    let card = d.root().children[3].clone();
    let one = card.children[0].id.clone();
    let runs = 30;

    let mut select = Vec::new();
    for i in 0..runs {
        let id = card.children[i % card.children.len()].id.clone();
        let start = Instant::now();
        d.studio.select(vec![id]);
        d.ui.frame();
        select.push(start.elapsed());
        d.settle();
    }

    d.studio.select(vec![one.clone()]);
    d.settle();
    let mut edit = Vec::new();
    for i in 0..runs {
        let start = Instant::now();
        d.studio
            .set_prop("text", Some(Value::text(format!("Number {i}"))), true)
            .unwrap();
        d.ui.frame();
        edit.push(start.elapsed());
        d.settle();
    }
    d.studio.finish_typing();

    // The page is drawn twice more, out of sight, to know the sizes that an
    // edge jumps to. That happens once, when the drag begins.
    let button = card.children.iter().find(|n| n.kind == "button").unwrap();
    d.studio.select(vec![button.id.clone()]);
    d.settle();
    let own = d.on_canvas(&button.id);
    d.ui.move_to(corner(own));
    d.ui.press();
    let start = Instant::now();
    d.ui.move_to(Point::new(own.max_x() + 20.0, own.max_y()));
    d.ui.frame();
    let begin = start.elapsed();
    let mut resize = Vec::new();
    for i in 0..runs {
        let start = Instant::now();
        d.ui.move_to(Point::new(own.max_x() + 21.0 + i as f32 * 3.0, own.max_y()));
        d.ui.frame();
        resize.push(start.elapsed());
    }
    d.key(NamedKey::Escape);
    d.let_go();
    eprintln!("the first move of a resize: {begin:?}");

    let from = d.on_canvas(&one).center();
    let to = d.on_canvas(&d.root().children[5].id.clone()).center();
    d.ui.move_to(from);
    d.ui.press();
    d.ui.move_to(Point::new(from.x + 10.0, from.y + 10.0));
    d.settle();
    let mut drag = Vec::new();
    for i in 0..runs {
        let part = i as f32 / runs as f32;
        let at = Point::new(
            from.x + (to.x - from.x) * part,
            from.y + (to.y - from.y) * part,
        );
        let start = Instant::now();
        d.ui.move_to(at);
        d.ui.frame();
        drag.push(start.elapsed());
    }
    d.let_go();

    let times = [
        ("selecting", typical(select)),
        ("changing a property", typical(edit)),
        ("one move of a drag", typical(drag)),
        ("one move of a resize", typical(resize)),
    ];
    eprintln!("{} components: {times:?}", all.len());
    if !cfg!(debug_assertions) {
        for (what, time) in times {
            assert!(time < Duration::from_millis(8), "{what}: {time:?}");
        }
    }
}
