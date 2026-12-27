//! Put into the exported Form template by the tests of the export.

use my_form::app;
use my_form::kit::place::Place;
use my_form::pages::Page;
use my_form::state::App;
use silka::core::access::AccessRole;

#[path = "help.rs"]
mod help;
use help::{click, fill, picture, press, wait};

#[test]
fn an_answer_is_checked_saved_and_kept() {
    let place = Place::for_test("answers");
    let mut window = app::window(place.clone())
        .test(app::view)
        .size(1000.0, 900.0);
    window.settle();
    let app: App = window.ui().env().expect("the window provides it");
    let inputs = app.pages.feedback;
    picture(&mut window, "form");

    press(&mut window, "Send");
    assert_eq!(inputs.name.error().as_deref(), Some("Fill this in."));
    assert_eq!(inputs.email.error().as_deref(), Some("Fill this in."));
    fill(&mut window, "Email", "ana");
    fill(&mut window, "Name", "Ana");
    press(&mut window, "Send");
    assert_eq!(inputs.name.error(), None);
    assert_eq!(
        inputs.email.error().as_deref(),
        Some("Enter an email address.")
    );
    wait(&mut window);
    assert_eq!(app.data.answers.count(), 0);

    fill(&mut window, "Email", "@example.com");
    click(&mut window, AccessRole::RadioButton, "Very good");
    click(
        &mut window,
        AccessRole::CheckBox,
        "You may contact me about this",
    );
    press(&mut window, "Send");
    wait(&mut window);
    // The form is empty again, with the choices it starts with.
    assert_eq!(inputs.name.value(), "");
    assert_eq!(inputs.rating.value_or(|| "Good".into()), "Good");
    assert!(!inputs.contact.value());

    app.go(Page::Answers);
    wait(&mut window);
    let rows = app.data.answers.rows();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].name, "Ana");
    assert_eq!(rows[0].email, "ana@example.com");
    assert_eq!(rows[0].rating, "Very good");
    drop(rows);
    picture(&mut window, "answers");

    // Another window finds the answer in the database.
    let mut window = app::window(place).test(app::view);
    window.settle();
    let app: App = window.ui().env().expect("the window provides it");
    app.go(Page::Answers);
    wait(&mut window);
    assert_eq!(app.data.answers.count(), 1);
}
