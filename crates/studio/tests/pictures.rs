//! Pictures of the window, to look at.
//!
//! They are only made with `STUDIO_PICTURES=<folder>`, because nothing here
//! can decide whether a picture looks good.

mod common;

use common::{fresh, Camera, Drive};

#[test]
fn pictures() {
    let mut camera = Camera::new();
    if !camera.is_on() {
        return;
    }
    for (w, h) in [(1440.0, 900.0), (1100.0, 700.0), (900.0, 560.0)] {
        let base = fresh();
        let mut app = silka_studio::app(common::places(&base));
        if w > 1400.0 {
            // As on a Mac, where the buttons of the window are in the toolbar.
            app = app.provide(|_| silka::platform::WindowButtonsInset(84.0));
        }
        let mut d = Drive::start_with(app, base, w, h);
        camera.shoot(&mut d, "start-empty");
        let place = d.base.join("projects").display().to_string();
        for (t, n) in [
            ("form", "Customer form"),
            ("dashboard", "Sales"),
            ("admin", "Orders"),
        ] {
            d.studio.create(t, n, &place).unwrap();
        }
        let button = d.first_anywhere();
        d.studio.select(vec![button]);
        d.settle();
        camera.shoot(&mut d, "main");
        d.studio.open_left(silka_studio::LeftTab::Layers);
        d.studio.right_tab.set(silka_studio::RightTab::Layout);
        d.studio.change_settings(|s| s.bottom = true);
        d.settle();
        camera.shoot(&mut d, "layers");
        // A menu, a field with a mistake, and the pages.
        d.studio.open_left(silka_studio::LeftTab::Pages);
        d.studio.right_tab.set(silka_studio::RightTab::Properties);
        d.studio.insert_kind("button");
        d.settle();
        let id = d.studio.selection.peek()[0].clone();
        d.studio
            .set_prop(
                "label",
                Some(studio_model::Value::from_typed("Send {name")),
                false,
            )
            .unwrap();
        d.settle();
        let at = d.on_canvas(&id).center();
        d.right_click(at);
        camera.shoot(&mut d, "menu");
        d.key(silka::core::input::NamedKey::Escape);
        d.studio.run("view.commands");
        d.settle();
        camera.shoot(&mut d, "commands");
        d.key(silka::core::input::NamedKey::Escape);
        d.studio.run("file.settings");
        d.settle();
        camera.shoot(&mut d, "settings");
        d.key(silka::core::input::NamedKey::Escape);
        d.studio.save();
        d.studio.run("file.close");
        d.settle();
        camera.shoot(&mut d, "start");
        d.studio.ask_new("form");
        d.settle();
        camera.shoot(&mut d, "new");
    }
}

impl Drive {
    fn first_anywhere(&self) -> String {
        let root = self.root();
        let mut found = root.id.clone();
        root.walk(&mut |n| {
            if n.kind == "button" || n.kind == "table" {
                found.clone_from(&n.id);
            }
        });
        found
    }
}
