//! Put into an exported project by the tests of the export.

use silka::testing::Simulator;
use steps::app;
use steps::kit::place::Place;
use steps::pages::Page;
use steps::state::App;

#[path = "help.rs"]
mod help;
use help::{picture, press};

fn after(window: &mut Simulator, app: App, buttons: &[&str]) -> String {
    app.vars.trace.set(String::new());
    for button in buttons {
        press(window, button);
    }
    app.vars.trace.get()
}

#[test]
fn every_button_does_what_it_says() {
    let place = Place::for_test("steps");
    let mut window = app::window(place).test(app::view).size(700.0, 900.0);
    window.settle();
    let app: App = window.ui().env().expect("the window provides it");
    let zero = "This divides by zero.";

    assert_eq!(after(&mut window, app, &["Order"]), "abc");
    assert_eq!(after(&mut window, app, &["Stops"]), "a");
    picture(&mut window, "steps");
    let caught = after(&mut window, app, &["Caught"]);
    assert!(
        caught.starts_with("a(") && caught.contains(zero.trim_end_matches('.')),
        "{caught}"
    );
    assert!(!caught.ends_with("!"), "{caught}");
    for (ready, branch, around) in [(true, "then!", "in"), (false, "else!", "out")] {
        app.vars.ready.set(ready);
        window.advance(5);
        assert_eq!(after(&mut window, app, &["Branch"]), branch);
        assert_eq!(
            after(&mut window, app, &["Around"]).trim_end_matches('!'),
            around
        );
    }
    assert_eq!(after(&mut window, app, &["Handler"]), "x");
    assert_eq!(after(&mut window, app, &["Ask", "Certainly"]), "yes!");
    assert_eq!(after(&mut window, app, &["Ask", "Never"]), "no!");
    let message = after(&mut window, app, &["Message"]);
    assert!(message.ends_with('.'), "{message}");
    assert!(window.has_label("Ready: No"), "{}", window.access_dump());

    // A page opens with the next frame, like in the Studio.
    assert_eq!(after(&mut window, app, &["Away"]), "wentopened ");
    assert_eq!(app.page.get(), Page::Second);
    press(&mut window, "Back");
    assert_ne!(app.page.get(), Page::Second);
}
