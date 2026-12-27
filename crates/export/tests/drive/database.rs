//! Put into an exported project by the tests of the export.

use orders::app;
use orders::kit::formula::Value;
use orders::kit::place::Place;
use orders::state::App;

#[path = "help.rs"]
mod help;
use help::{fill, press, wait};

#[test]
fn the_database_is_read_and_changed() {
    let place = Place {
        live: true,
        ..Place::for_test("orders")
    };
    let mut window = app::window(place).test(app::view).size(1000.0, 800.0);
    let app: App = window.ui().env().expect("the window provides it");
    // The real application asks for it. A test must not touch the keychain.
    let title = "the database shop on 127.0.0.1";
    app.secrets.know("shop password", title, "secret");
    let wait_long = |window: &mut silka::testing::Simulator| (0..5).for_each(|_| wait(window));
    wait_long(&mut window);
    let names = || -> Vec<String> {
        let rows = app.data.orders.rows();
        rows.iter().map(|row| row.title.clone()).collect()
    };
    assert_eq!(app.data.orders.error(), "");
    assert_eq!(names(), ["Rice", "O'Neil; DROP TABLE orders"]);

    press(&mut window, "New order");
    fill(&mut window, "Title", "Tea \"1\"");
    fill(&mut window, "Total", "2.5");
    press(&mut window, "Save");
    wait_long(&mut window);
    assert_eq!(names().len(), 3, "{}", window.access_dump());
    let last = app.data.orders.rows()[2].clone();
    assert_eq!(last.title, "Tea \"1\"");
    assert_eq!(last.total, Value::from(2.5));
    // Too long for a number in a computer, and still the right row.
    assert_eq!(last.id.to_string(), "9007199254740995");

    app.ui.run(async move {
        let raise = Value::record().with("by", 1.0);
        let changed = orders::data::orders::raise(app, raise).await?;
        assert_eq!(changed, Value::from(3.0));
        app.data
            .orders
            .update(app, &last.id, Value::record().with("title", "Tea"))
            .await?;
        let found =
            orders::data::orders::by_title(app, Value::record().with("title", "Tea")).await?;
        assert_eq!(found.at_path("0.total"), Some(&Value::from(3.5)));
        app.data.orders.delete(app, &last.id).await
    });
    wait_long(&mut window);
    assert_eq!(names(), ["Rice", "O'Neil; DROP TABLE orders"]);
}
