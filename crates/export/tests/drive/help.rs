//! Shared by the files next to it, which are put into exported projects.
#![allow(dead_code)]

use std::time::Duration;

use silka::core::access::AccessRole;
use silka::testing::{Headless, Simulator};
use silka::widgets::{active_fonts, active_images};

/// Lets answers from another thread arrive.
pub fn wait(window: &mut Simulator) {
    for _ in 0..40 {
        std::thread::sleep(Duration::from_millis(5));
        window.advance(3);
    }
}

/// Saves how the window looks in the folder `SHOW_PICTURES`, to be looked at.
pub fn picture(window: &mut Simulator, name: &str) {
    let Some(folder) = std::env::var_os("SHOW_PICTURES") else {
        return;
    };
    let Some(mut gpu) = Headless::try_new() else {
        return;
    };
    active_fonts().set_scale_factor(2.0);
    active_images().set_scale_factor(2.0);
    window.advance(1);
    let ui = window.ui();
    let image = active_fonts().with(|fonts| {
        active_images().with(|images| {
            gpu.capture_with_sources(ui.scene(), window.viewport(), 2.0, fonts, images)
        })
    });
    let file = std::path::PathBuf::from(folder).join(format!("{name}.png"));
    std::fs::write(file, silka::testing::png::encode(&image)).expect("the picture is written");
}

/// Clicks the last one with this role and name, which is the one in front.
pub fn click(window: &mut Simulator, role: AccessRole, label: &str) {
    let tree = window.access_tree();
    let mut all = tree.entries().iter().rev();
    let found =
        all.find(|entry| entry.node.role == role && entry.node.label.as_deref() == Some(label));
    let Some(found) = found else {
        panic!("no {role:?} is called {label:?}\n{}", tree.dump());
    };
    let (at, size) = (found.bounds.origin, found.bounds.size);
    window.click(silka::paint::Point::new(
        at.x + size.width / 2.0,
        at.y + size.height / 2.0,
    ));
    // What opens or closes takes a moment, and is in front until then.
    window.advance(120);
}

pub fn press(window: &mut Simulator, label: &str) {
    click(window, AccessRole::Button, label);
}

pub fn fill(window: &mut Simulator, label: &str, text: &str) {
    click(window, AccessRole::TextInput, label);
    window.type_text(text);
    window.advance(20);
}
