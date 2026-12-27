//! Put into the exported Dashboard template by the tests of the export.

use my_dashboard::app;
use my_dashboard::kit::place::Place;
use my_dashboard::state::App;
use silka::core::access::AccessRole;
use silka::testing::Simulator;

#[path = "help.rs"]
mod help;
use help::{click, picture, wait};

fn open(place: &Place) -> (Simulator, App) {
    let mut window = app::window(place.clone())
        .test(app::view)
        .size(1100.0, 1100.0);
    window.settle();
    wait(&mut window);
    let app: App = window.ui().env().expect("the window provides it");
    (window, app)
}

#[test]
fn choosing_a_region_filters_the_orders() {
    let place = Place::for_test("region");
    let (mut window, app) = open(&place);
    picture(&mut window, "dashboard");
    assert!(window.has_label("Lars Berg") && window.has_label("Chen Wei"));

    // The filter opens, and an option in it is pressed.
    click(&mut window, AccessRole::Button, "Region");
    picture(&mut window, "dashboard-list");
    click(&mut window, AccessRole::MenuItem, "Europe");
    assert_eq!(app.vars.region.get(), "Europe");
    assert!(window.has_label("Lars Berg"));
    assert!(!window.has_label("Chen Wei"));
    picture(&mut window, "dashboard-europe");

    // The variable is remembered on this computer.
    wait(&mut window);
    drop(window);
    let (_window, app) = open(&place);
    assert_eq!(app.vars.region.get(), "Europe");
}
