//! Put into the exported Admin template by the tests of the export.

use my_admin::kit::place::Place;
use my_admin::pages::Page;
use my_admin::state::App;
use my_admin::{app, custom};
use silka::testing::Simulator;

#[path = "help.rs"]
mod help;
use help::{fill, picture, press, wait};

fn open(name: &str, page: Page) -> (Simulator, App) {
    let place = Place::for_test(name);
    let mut window = app::window(place).test(app::view).size(1100.0, 760.0);
    window.settle();
    let app: App = window.ui().env().expect("the window provides it");
    app.page.set(page);
    page.opened(app);
    wait(&mut window);
    (window, app)
}

#[test]
fn a_closed_page_asks_to_sign_in_first() {
    let place = Place::for_test("closed");
    let mut window = app::window(place).test(app::view).size(1100.0, 760.0);
    window.settle();
    let app: App = window.ui().env().expect("the window provides it");
    assert_eq!(app.page.peek(), Page::SignIn);
    picture(&mut window, "sign-in");
    assert!(!app.has_in_menu(Page::Customers));
    app.go(Page::Team);
    window.settle();
    assert_eq!(app.page.peek(), Page::SignIn);

    // An address that is none is refused before anything is sent.
    fill(&mut window, "Email", "nobody");
    press(&mut window, "Sign in");
    assert_eq!(
        app.pages.sign_in.email.error().as_deref(),
        Some("Enter an email address.")
    );
    assert_eq!(
        app.pages.sign_in.password.error().as_deref(),
        Some("Fill this in.")
    );
    picture(&mut window, "sign-in-refused");
}

#[test]
fn customers_are_added_changed_and_searched() {
    let (mut window, app) = open("customers", Page::Customers);
    custom::window_opened(app);
    assert_eq!(app.data.customers.count(), 0);
    press(&mut window, "New customer");
    assert!(app.pages.customers.customer_dialog.value());
    picture(&mut window, "dialog");

    press(&mut window, "Save");
    assert!(app.pages.customers.customer_name.error().is_some());
    assert_eq!(app.data.customers.count(), 0);

    fill(&mut window, "Name", "Ana Putri");
    fill(&mut window, "Email", "ana@example.com");
    press(&mut window, "Save");
    wait(&mut window);
    assert_eq!(app.data.customers.count(), 1);
    assert!(!app.pages.customers.customer_dialog.value());
    let row = app.data.customers.rows()[0].clone();
    assert_eq!(
        (row.name.as_str(), row.status.as_str()),
        ("Ana Putri", "Active")
    );
    picture(&mut window, "customers");

    window.click_label("Ana Putri");
    window.settle();
    assert_eq!(app.data.customers.selected().name, "Ana Putri");
    press(&mut window, "Edit");
    fill(&mut window, "Phone", "123");
    press(&mut window, "Save");
    wait(&mut window);
    assert_eq!(app.data.customers.rows()[0].phone, "123");

    app.pages.customers.search.set("nobody".into());
    window.settle();
    assert!(!window.has_label("Ana Putri"));
    assert!(window.has_label("No customers found"));
}

#[test]
fn the_other_pages_show_their_data() {
    let (mut window, app) = open("overview", Page::Overview);
    assert!(app.data.orders.count() > 0);
    picture(&mut window, "overview");
    let (mut window, _) = open("team", Page::Team);
    picture(&mut window, "team");
    let (mut window, app) = open("account", Page::Account);
    picture(&mut window, "account");
    assert!(!app.session.signed_in());
}
