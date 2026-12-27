//! What the tests share: a window without a screen, and pictures of it.

#![allow(dead_code)]

pub mod server;

use std::path::PathBuf;

use silka::core::access::AccessRole;
use silka::core::input::{KeyCode, Modifiers, NamedKey};
use silka::paint::Point;
use silka::testing::{Headless, Simulator};
use silka::widgets::{active_fonts, active_images};
use studio_model::{templates, Project};
use studio_runtime::{player_view, player_with, LoadedProject, Services};

pub const WIDTH: f32 = 1100.0;
pub const HEIGHT: f32 = 720.0;

/// A project of the templates, as if it had been opened from a folder.
pub fn template(key: &str) -> Project {
    templates::template(key).unwrap().project("Example")
}

pub fn load(project: Project) -> LoadedProject {
    LoadedProject {
        project,
        folder: PathBuf::new(),
    }
}

pub fn simulator(project: Project, services: Services) -> Simulator {
    let ui = player_with(load(project), services).test(player_view);
    ui.size(WIDTH, HEIGHT)
}

/// The application of a project, without a screen, a keychain or files.
pub struct Window {
    pub ui: Simulator,
}

impl Window {
    pub fn new(project: Project) -> Self {
        Self::with(project, Services::in_memory())
    }

    pub fn with(project: Project, services: Services) -> Self {
        Self::sized(project, services, WIDTH, HEIGHT)
    }

    pub fn sized(project: Project, services: Services, width: f32, height: f32) -> Self {
        let mut window = Self {
            ui: simulator(project, services).size(width, height),
        };
        window.rest();
        window
    }

    /// Until the services answered and nothing moves.
    pub fn rest(&mut self) -> &mut Self {
        for _ in 0..20 {
            self.ui.advance(3);
            self.ui.ui().tasks().wait_for_idle();
            self.ui.advance(3);
        }
        self.ui.advance(60);
        self
    }

    pub fn click(&mut self, label: &str) -> &mut Self {
        if !self.ui.has_label(label) {
            panic!("no “{label}” in\n{}", self.ui.access_dump());
        }
        self.ui.click_label(label);
        self.rest()
    }

    /// The last one with this name: a button of a question above the page.
    pub fn click_last(&mut self, label: &str) -> &mut Self {
        self.click_where(label, |_| true)
    }

    fn click_where(&mut self, label: &str, fits: impl Fn(AccessRole) -> bool) -> &mut Self {
        let tree = self.ui.access_tree();
        let found = tree
            .entries()
            .iter()
            .rev()
            .find(|entry| entry.node.label.as_deref() == Some(label) && fits(entry.node.role));
        let Some(found) = found else {
            panic!("no “{label}” in\n{}", self.ui.access_dump());
        };
        // Near the start: a number field has its buttons at the end.
        let (area, middle) = (found.bounds, found.bounds.center());
        let x = middle.x.min(area.origin.x + 16.0);
        self.ui.click(Point::new(x, middle.y));
        self.rest()
    }

    /// Replaces what is in a field.
    pub fn enter(&mut self, label: &str, text: &str) -> &mut Self {
        self.click_where(label, |role| role == AccessRole::TextInput);
        self.ui.hold_all();
        self.ui.key(NamedKey::Backspace);
        self.ui.type_text(text);
        self.rest()
    }

    pub fn shows(&self, text: &str) -> bool {
        self.ui.access_dump().contains(text)
    }

    pub fn expect(&self, text: &str) -> &Self {
        assert!(
            self.shows(text),
            "“{text}” is not in\n{}",
            self.ui.access_dump()
        );
        self
    }

    pub fn expect_not(&self, text: &str) -> &Self {
        assert!(
            !self.shows(text),
            "“{text}” is in\n{}",
            self.ui.access_dump()
        );
        self
    }

    /// Writes a picture to the folder in `STUDIO_PICTURES`, when there is one.
    pub fn picture(&mut self, name: &str) {
        picture(&mut self.ui, name);
    }
}

trait SelectAll {
    fn hold_all(&mut self);
}

impl SelectAll for Simulator {
    fn hold_all(&mut self) {
        let command = if cfg!(target_os = "macos") {
            Modifiers::META
        } else {
            Modifiers::CONTROL
        };
        self.set_modifiers(command);
        self.key_code(KeyCode::Character('a'));
        self.set_modifiers(Modifiers::NONE);
    }
}

pub fn picture(ui: &mut Simulator, name: &str) {
    let Some(folder) = std::env::var_os("STUDIO_PICTURES") else {
        return;
    };
    let mut gpu = Headless::try_new().expect("a graphics card");
    active_fonts().set_scale_factor(2.0);
    active_images().set_scale_factor(2.0);
    ui.advance(1);
    let size = ui.viewport();
    let shot = active_fonts().with(|fonts| {
        active_images()
            .with(|images| gpu.capture_with_sources(ui.scene(), size, 2.0, fonts, images))
    });
    let path = PathBuf::from(folder).join(format!("{name}.png"));
    std::fs::write(path, silka::testing::png::encode(&shot)).unwrap();
}
