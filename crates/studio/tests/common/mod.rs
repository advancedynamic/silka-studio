//! The real application without a window, driven like a person would.
#![allow(dead_code)]

#[cfg(unix)]
mod player;
mod service;

#[cfg(unix)]
#[allow(unused_imports)]
pub use player::*;
#[allow(unused_imports)]
pub use service::*;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use silka::core::access::{AccessAction, AccessActionRequest, AccessRole};
use silka::core::input::{KeyCode, Modifiers, NamedKey, PointerButton};
use silka::paint::{Point, Rect};
use silka::testing::{png, Headless, Simulator};
use silka::widgets::{active_fonts, active_images};
use silka_studio::settings::Look;
use silka_studio::{app, view, Host, Places, Studio};
use studio_model::Node;

pub struct Drive {
    pub ui: Simulator,
    pub studio: Studio,
    host: Host,
    pub base: PathBuf,
}

static NEXT: AtomicU32 = AtomicU32::new(0);

/// An empty folder that no other test uses.
pub fn fresh() -> PathBuf {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let base = std::env::temp_dir().join(format!(
        "silka-studio-test-{}-{n}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(base.join("projects")).unwrap();
    std::fs::canonicalize(base).unwrap()
}

pub fn places(base: &Path) -> Places {
    Places {
        data: base.join("data"),
        projects: base.join("projects"),
    }
}

impl Drive {
    pub fn start() -> Self {
        Self::start_in(fresh(), 1440.0, 900.0)
    }

    pub fn start_in(base: PathBuf, width: f32, height: f32) -> Self {
        Self::start_with(app(places(&base)), base, width, height)
    }

    pub fn start_with(app: silka::App, base: PathBuf, width: f32, height: f32) -> Self {
        let ui = app.test(view).size(width, height);
        let studio: Studio = ui.ui().env().unwrap();
        studio.autosave_after.set(Duration::ZERO);
        let host = Host::new(studio.clone(), None::<String>);
        let mut drive = Self {
            ui,
            studio,
            host,
            base,
        };
        drive.settle();
        drive
    }

    /// Opens a new project from a template without the dialogs.
    pub fn with(template: &str) -> Self {
        let mut drive = Self::start();
        drive.create(template);
        drive
    }

    pub fn create(&mut self, template: &str) {
        let place = self.base.join("projects").display().to_string();
        self.studio.create(template, "Test", &place).unwrap();
        self.settle();
    }

    pub fn folder(&self) -> PathBuf {
        self.base.join("projects/Test")
    }

    /// Frames until nothing moves, with what the window does around them.
    pub fn settle(&mut self) {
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

    /// Lets work in the background finish.
    pub fn wait(&mut self) {
        for _ in 0..4 {
            self.ui.ui().tasks().wait_for_idle();
            self.settle();
        }
    }

    pub fn click(&mut self, label: &str) {
        assert!(
            self.ui.has_label(label),
            "“{label}” is not there:\n{}",
            self.ui.access_dump()
        );
        self.ui.click_label(label);
        self.settle();
    }

    /// A press by a screen reader, which knows the control and not its place.
    pub fn access_click(&mut self, label: &str) {
        let tree = self.ui.access_tree();
        let found = tree.entries().iter().rev().find(|e| {
            e.node.label.as_deref() == Some(label)
                && e.node.actions.contains(AccessAction::Click.capability())
        });
        let request = AccessActionRequest {
            target: found.unwrap_or_else(|| panic!("no “{label}” to press")).id,
            action: AccessAction::Click,
            value: None,
        };
        self.host.access_action(self.ui.ui_mut(), &request);
        self.settle();
    }

    pub fn click_at(&mut self, at: Point) {
        self.ui.click(at);
        self.settle();
    }

    pub fn click_with(&mut self, at: Point, modifiers: Modifiers) {
        self.ui.set_modifiers(modifiers);
        self.ui.click(at);
        self.ui.set_modifiers(Modifiers::NONE);
        self.settle();
    }

    /// Chooses from the menu that is open.
    pub fn choose(&mut self, title: &str) {
        let tree = self.ui.access_tree();
        let found = tree
            .entries()
            .iter()
            .rev()
            .find(|e| e.node.role == AccessRole::MenuItem && e.node.label.as_deref() == Some(title))
            .map(|e| e.bounds.center());
        let at = found
            .unwrap_or_else(|| panic!("“{title}” is not in a menu:\n{}", self.ui.access_dump()));
        self.click_at(at);
    }

    pub fn double_click(&mut self, at: Point) {
        self.ui.double_click(at);
        self.settle();
    }

    pub fn hover(&mut self, at: Point) {
        self.ui.move_to(at);
        self.settle();
    }

    pub fn right_click(&mut self, at: Point) {
        self.ui.move_to(at);
        self.ui.press_button(PointerButton::Secondary);
        self.ui.release_button(PointerButton::Secondary);
        self.settle();
    }

    pub fn drag(&mut self, from: Point, to: Point) {
        self.ui.drag(from, to, 8);
        self.settle();
    }

    pub fn key(&mut self, key: NamedKey) {
        self.ui.key(key);
        self.settle();
    }

    pub fn press(&mut self, modifiers: Modifiers, c: char) {
        self.ui.set_modifiers(modifiers);
        self.ui.key_code(KeyCode::Character(c));
        self.ui.set_modifiers(Modifiers::NONE);
        self.settle();
    }

    pub fn cmd(&mut self, c: char) {
        self.press(Modifiers::COMMAND, c);
    }

    pub fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            self.ui.type_text(&c.to_string());
            self.settle();
        }
    }

    /// Where the control with this name is, and not the words in front of it
    /// or something of the same name in another panel.
    pub fn control(&self, label: &str) -> Point {
        let tree = self.ui.access_tree();
        let found = tree.entries().iter().rev().find(|e| {
            e.node.label.as_deref() == Some(label)
                && !matches!(e.node.role, AccessRole::Label | AccessRole::Container)
        });
        found
            .unwrap_or_else(|| panic!("no control “{label}”:\n{}", self.ui.access_dump()))
            .bounds
            .center()
    }

    /// Replaces the text of a field.
    pub fn fill(&mut self, label: &str, text: &str) {
        let at = self.control(label);
        self.click_at(at);
        self.cmd('a');
        self.key(NamedKey::Backspace);
        self.type_text(text);
    }

    /// Where the view with this tag is in the window.
    pub fn tag(&self, tag: &str) -> Rect {
        let tree = self.ui.tree();
        let node = tree
            .find_tag(&tag.into())
            .unwrap_or_else(|| panic!("no view with the tag “{tag}”"));
        tree.bounds(node)
    }

    /// Where a component is on the canvas.
    pub fn on_canvas(&self, id: &str) -> Rect {
        self.studio.surface.window_rect(id).expect("on the canvas")
    }

    pub fn has_focus(&self, tag: &str) -> bool {
        let tree = self.ui.tree();
        let Some(scope) = tree.find_tag(&tag.into()) else {
            return false;
        };
        let mut at = self.ui.ui().focused();
        while let Some(node) = at {
            if node == scope {
                return true;
            }
            at = tree.parent(node);
        }
        false
    }

    /// The name of what has the keyboard.
    pub fn focus_label(&self) -> Option<String> {
        let focused = self.ui.ui().focused()?;
        let tree = self.ui.access_tree();
        let entry = tree.entries().iter().find(|e| e.id == focused)?;
        entry.node.label.clone()
    }

    /// Whether the keyboard is in a field to type in.
    pub fn ui_typing(&self) -> bool {
        let focused = self.ui.ui().focused();
        let tree = self.ui.access_tree();
        tree.entries().iter().any(|e| {
            Some(e.id) == focused
                && matches!(
                    e.node.role,
                    AccessRole::TextInput | AccessRole::MultilineTextInput
                )
        })
    }

    /// The root component of the page that is shown.
    pub fn root(&self) -> Node {
        self.studio.peek_page(|_, page| page.root.clone()).unwrap()
    }

    pub fn kinds(&self) -> Vec<String> {
        self.root()
            .children
            .iter()
            .map(|n| n.kind.clone())
            .collect()
    }

    /// The first component of this kind on the page.
    pub fn first(&self, kind: &str) -> Node {
        let mut found = None;
        self.root().walk(&mut |n| {
            if found.is_none() && n.kind == kind {
                found = Some(n.clone());
            }
        });
        found.unwrap_or_else(|| panic!("no {kind} on the page"))
    }

    pub fn node(&self, id: &str) -> Node {
        self.root().find(id).expect("on the page").clone()
    }
}

/// Takes pictures of the window when `STUDIO_PICTURES=<folder>` is set, because
/// nothing in a test can decide whether a picture looks good.
pub struct Camera {
    gpu: Option<Headless>,
}

impl Camera {
    pub fn new() -> Self {
        Self {
            gpu: std::env::var_os("STUDIO_PICTURES")
                .map(|_| Headless::try_new().expect("a graphics adapter")),
        }
    }

    pub fn is_on(&self) -> bool {
        self.gpu.is_some()
    }

    /// The window as it is now, light and dark.
    pub fn shoot(&mut self, drive: &mut Drive, name: &str) {
        let Some(gpu) = &mut self.gpu else { return };
        let folder = PathBuf::from(std::env::var_os("STUDIO_PICTURES").unwrap());
        for (look, suffix) in [(Look::Light, "light"), (Look::Dark, "dark")] {
            drive.studio.change_settings(|s| s.look = look);
            let scale = drive
                .ui
                .ui()
                .env::<silka::core::signals::Signal<silka::core::ScaleFactor>>();
            scale.unwrap().set(silka::core::ScaleFactor(2.0));
            drive.settle();
            let size = drive.ui.viewport();
            let fonts = active_fonts().shared();
            let images = active_images().shared();
            let picture = gpu.capture_with_sources(
                drive.ui.scene(),
                size,
                2.0,
                &mut *fonts.borrow_mut(),
                &mut *images.borrow_mut(),
            );
            let file = folder.join(format!("{name}-{}-{suffix}.png", size.width));
            std::fs::write(&file, png::encode(&picture)).unwrap();
        }
    }
}

// -- what a test does with the controls ---------------------------------------

/// Every control that can be used has a name.
pub fn assert_named(d: &Drive, at: &str) {
    for entry in d.ui.access_tree().entries() {
        let used = matches!(
            entry.node.role,
            AccessRole::Button
                | AccessRole::TextInput
                | AccessRole::MultilineTextInput
                | AccessRole::Switch
                | AccessRole::CheckBox
        );
        let named = entry.node.label.as_deref().is_some_and(|l| !l.is_empty());
        assert!(!used || named, "{at}: no name for {:?}", entry.node);
    }
}

pub fn has_text(d: &Drive, words: &str) -> bool {
    let tree = d.ui.access_tree();
    let found = tree.entries().iter().any(|e| {
        let is = |t: &Option<String>| t.as_deref().is_some_and(|t| t.contains(words));
        is(&e.node.label) || is(&e.node.value)
    });
    found
}

/// Scrolls until a control can be clicked, then clicks it.
pub fn press(d: &mut Drive, label: &str) {
    reach(d, label);
    let at = d.control(label);
    d.click_at(at);
}

pub fn write(d: &mut Drive, label: &str, text: &str) {
    reach(d, label);
    d.fill(label, text);
}

/// Turns the wheel over the list around a control until the control is seen.
pub fn reach(d: &mut Drive, label: &str) {
    for _ in 0..30 {
        let at = d.control(label);
        let tree = d.ui.access_tree();
        let entries = tree.entries();
        let mut own = entries
            .iter()
            .rev()
            .find(|e| e.node.label.as_deref() == Some(label) && e.bounds.center() == at);
        let mut around = None;
        while let Some(entry) = own {
            if entry.node.role == AccessRole::ScrollView {
                around = Some(entry.bounds);
                break;
            }
            own = entries.iter().find(|e| Some(e.id) == entry.parent);
        }
        let Some(around) = around else { return };
        let (top, bottom) = (around.origin.y + 14.0, around.max_y() - 14.0);
        let by = if at.y < top {
            (top - at.y).max(40.0)
        } else if at.y > bottom {
            -(at.y - bottom).max(40.0)
        } else {
            return;
        };
        d.ui.move_to(Point::new(around.origin.x + 4.0, around.center().y));
        d.ui.scroll_by(0.0, by);
        d.settle();
        if d.control(label) == at {
            // The other direction, if this list turns the other way.
            d.ui.scroll_by(0.0, -by);
            d.settle();
        }
    }
    panic!("“{label}” cannot be scrolled to");
}
