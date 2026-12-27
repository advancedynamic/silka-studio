//! Someone who never made an application makes a form from nothing, with only
//! what is on the screen. With `STUDIO_PICTURES=<folder>` every step is drawn.

mod common;

use common::{Camera, Drive};
use silka::core::input::NamedKey;
use silka::paint::Point;
use silka_studio::{BottomTab, RightTab};
use studio_model::{Step, Value};

#[test]
fn a_form_is_made_from_nothing() {
    let mut see = Camera::new();
    let mut d = Drive::start();
    see.shoot(&mut d, "j01-start");
    d.click("Blank");
    see.shoot(&mut d, "j02-name");
    d.cmd('a');
    d.type_text("Sign up");
    d.key(NamedKey::Enter);
    d.wait();
    assert!(d.ui.has_label("Page, empty"));
    assert!(
        d.studio.found.peek().is_empty(),
        "a new project has nothing to complain about: {:?}",
        d.studio.found.peek()
    );
    let desk = d.tag("desk");
    let paper = d.on_canvas(&d.root().id);
    assert!(
        paper.min_x() >= desk.min_x() && paper.max_x() <= desk.max_x(),
        "the whole page is in sight: {paper:?} in {desk:?}"
    );
    see.shoot(&mut d, "j03-empty-page");

    // A card dragged from the components, half way and let go.
    let from = d.ui.require_center("Card");
    let to = Point::new(paper.center().x, paper.origin.y + 120.0);
    d.ui.move_to(from);
    d.ui.press();
    for i in 1..=8 {
        let part = i as f32 / 8.0;
        d.ui.move_to(Point::new(
            from.x + (to.x - from.x) * part,
            from.y + (to.y - from.y) * part,
        ));
    }
    d.settle();
    see.shoot(&mut d, "j04-dragging");
    d.ui.release();
    d.settle();
    assert_eq!(d.kinds(), ["card"]);
    assert!(!d.ui.has_label("Page, empty"));
    see.shoot(&mut d, "j05-card");
    let card = d.first("card").id;
    let before = d.node(&card).children.len();

    // The plus that appears under the pointer adds to what is selected.
    let at = d.control("Text field");
    d.hover(at);
    see.shoot(&mut d, "j06-plus");
    d.click("Add Text field");
    let field = d.first("text_field").id;
    d.fill("Label", "Email");
    assert_eq!(d.node(&field).prop("label"), Value::text("Email"));

    // A double click adds too, beside the field that is selected now.
    let at = d.control("Text field");
    d.double_click(at);
    let last = d.studio.selection.peek()[0].clone();
    assert_ne!(last, field);
    d.fill("Label", "Name");

    let search = d.control("Search components");
    d.click_at(search);
    d.type_text("butt");
    see.shoot(&mut d, "j07-search");
    d.key(NamedKey::Enter);
    let button = d.first("button").id;
    d.fill("Text", "Send");
    assert_eq!(d.node(&card).children.len(), before + 3);
    see.shoot(&mut d, "j08-button");

    // What the button does.
    d.click("Actions");
    see.shoot(&mut d, "j09-actions");
    for title in ["Check the inputs", "Show a message"] {
        // The button moves down when an action is added.
        let at = d.control("Add an action: When clicked");
        d.click_at(at);
        if title == "Show a message" {
            see.shoot(&mut d, "j10-menu");
        }
        d.choose(title);
    }
    see.shoot(&mut d, "j11-sentences");
    let steps = d.node(&button).events["click"].clone();
    assert!(matches!(steps[0].step, Step::ValidateForm { .. }));
    assert!(matches!(steps[1].step, Step::ShowMessage { .. }));

    // Somewhere to keep the answers.
    d.studio.run("view.data");
    d.settle();
    assert_eq!(d.studio.bottom_tab.peek(), BottomTab::Data);
    see.shoot(&mut d, "j12-data");
    let at = d.control("Add data");
    d.click_at(at);
    d.choose("Table on the computer of the user");
    assert_eq!(d.studio.peek(|p| p.sources.len()), Some(1));
    see.shoot(&mut d, "j13-table");

    d.studio.run("file.save");
    d.settle();
    let saved = studio_model::load(&d.base.join("projects/Sign up")).unwrap();
    assert_eq!(saved.pages[0].root, d.root());

    d.studio.right_tab.set(RightTab::Properties);
    d.studio.run("run.build");
    d.settle();
    see.shoot(&mut d, "j14-build");
}
