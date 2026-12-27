//! Put into an exported project by the tests of the export.

use service::app;
use service::kit::place::Place;
use service::state::App;

#[path = "help.rs"]
mod help;
use help::{press, wait};

#[test]
fn the_web_service_is_asked() {
    // This one may ask, because the service is on this computer.
    let place = Place {
        live: true,
        ..Place::for_test("service")
    };
    let mut window = app::window(place).test(app::view).size(900.0, 900.0);
    window.settle();
    wait(&mut window);
    let app: App = window.ui().env().expect("the window provides it");
    let names = || -> Vec<String> {
        let rows = app.data.people.rows();
        rows.iter().map(|row| row.name.clone()).collect()
    };
    assert_eq!(names(), ["Ana", "Ben"]);
    assert!(window.has_label("Ana"), "{}", window.access_dump());

    for (button, after) in [
        ("Add", vec!["Ana", "Ben", "Chen & co"]),
        ("Change", vec!["Ana", "Benny", "Chen & co"]),
        ("Remove", vec!["Benny", "Chen & co"]),
        ("Wrong", vec!["Benny", "Chen & co"]),
    ] {
        press(&mut window, button);
        wait(&mut window);
        assert_eq!(names(), after, "{button}");
    }
    // It says what to do; what the service writes can repeat what was sent.
    let shown = window.access_dump();
    assert!(shown.contains("Check what you entered (422)"), "{shown}");

    for city in ["Ro", "Rome"] {
        app.vars.city.set(city.into());
        window.advance(3);
    }
    for _ in 0..3 {
        wait(&mut window);
    }
    assert!(!app.data.people.loading());

    // Work that breaks is told, and nothing waits for it.
    app.ui
        .run(async move { app.ui.background::<()>(|| panic!("on purpose")).await });
    wait(&mut window);
    let shown = window.access_dump();
    assert!(
        shown.contains("Something went wrong. Try again."),
        "{shown}"
    );
}
