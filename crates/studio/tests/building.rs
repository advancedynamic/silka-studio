//! Making an application: from a template to a changed page.

mod common;

use common::Drive;
use silka::core::input::{Modifiers, NamedKey};
use silka::paint::Point;
use silka_studio::{LeftTab, RightTab};
use studio_model::{Size, Value};

#[test]
fn a_new_project_is_made_from_a_template_on_the_start_screen() {
    let mut d = Drive::start();
    assert!(
        d.has_focus("start"),
        "the first template can be opened with Enter"
    );
    d.click("Form");
    assert!(d.has_focus("dialog"), "the name can be typed at once");
    d.cmd('a');
    d.type_text("Guest book");
    d.key(NamedKey::Enter);
    assert!(d.studio.is_open());
    assert_eq!(d.studio.peek(|p| p.name.clone()).unwrap(), "Guest book");
    assert!(d.base.join("projects/Guest book").is_dir());
    assert!(!d.studio.is_dirty());
}

#[test]
fn a_name_that_is_taken_is_said_in_the_dialog() {
    let mut d = Drive::start();
    let taken = d.base.join("projects/Form");
    std::fs::create_dir_all(&taken).unwrap();
    std::fs::write(taken.join("mine.txt"), "mine").unwrap();
    d.click("Form");
    d.fill("Project name", "Form");
    d.click("Create");
    assert!(!d.studio.is_open());
    assert!(d.ui.has_label("Create"), "the dialog stays open");
    assert_eq!(std::fs::read_dir(&taken).unwrap().count(), 1);
}

#[test]
fn a_component_is_dragged_from_the_palette_to_a_place_on_the_page() {
    let mut d = Drive::with("form");
    let first = d.root().children[0].id.clone();
    let from = d.ui.require_center("Heading");
    let above = d.on_canvas(&first);
    d.drag(from, Point::new(above.center().x, above.origin.y - 6.0));
    let kinds = d.kinds();
    assert_eq!(kinds[0], "heading", "{kinds:?}");
    let new = d.root().children[0].id.clone();
    assert_eq!(d.studio.selection.peek(), [new]);
    assert_eq!(d.studio.undo_label().as_deref(), Some("Add Heading"));
}

#[test]
fn a_component_is_added_with_the_keyboard_alone() {
    let mut d = Drive::with("blank");
    let find = silka_studio::commands::find("view.components").unwrap();
    assert!(find.menu_shortcut().is_some());
    d.studio.run("view.components");
    d.settle();
    assert!(d.has_focus("search"), "the search field has the focus");
    d.type_text("butt");
    d.key(NamedKey::ArrowDown);
    d.key(NamedKey::Enter);
    assert_eq!(d.kinds(), ["button"]);
}

#[test]
fn layers_select_one_several_and_by_arrow() {
    let mut d = Drive::with("form");
    d.studio.open_left(LeftTab::Layers);
    d.settle();
    let card = d.root().children[0].clone();
    let layers = d.tag("layers");
    // Row 0 is the page, row 1 the card, then what is in it.
    let row = |i: usize| {
        Point::new(
            layers.origin.x + 90.0,
            layers.origin.y + 24.0 * i as f32 + 12.0,
        )
    };
    let (a, b) = (&card.children[0].id, &card.children[1].id);
    d.click_at(row(2));
    assert_eq!(d.studio.selection.peek(), std::slice::from_ref(a));
    d.click_with(row(3), Modifiers::COMMAND);
    assert_eq!(d.studio.selection.peek(), [a.clone(), b.clone()]);
    d.click_at(row(2));
    d.key(NamedKey::ArrowDown);
    assert_eq!(d.studio.selection.peek(), std::slice::from_ref(b));
    d.key(NamedKey::Delete);
    assert!(d.root().find(b).is_none(), "Delete works in the layers");
}

#[test]
fn a_layer_is_dragged_below_another() {
    let mut d = Drive::with("form");
    d.studio.open_left(LeftTab::Layers);
    d.settle();
    let card = d.root().children[0].clone();
    let layers = d.tag("layers");
    let row = |i: usize| Point::new(layers.origin.x + 90.0, layers.origin.y + 24.0 * i as f32);
    // Row 0 is the page, row 1 the card, then what is in it.
    d.drag(Point::new(row(2).x, row(2).y + 12.0), row(4));
    let after = d.root().children[0].clone();
    assert_eq!(after.children[0].id, card.children[1].id);
    assert_eq!(after.children[1].id, card.children[0].id);
    d.cmd('z');
    assert_eq!(d.root().children[0], card);
}

#[test]
fn a_text_is_typed_and_undone_in_one_step() {
    let mut d = Drive::with("blank");
    d.studio.insert_kind("button");
    d.settle();
    let id = d.first("button").id;
    d.fill("Text", "Send now");
    assert_eq!(d.node(&id).prop("label"), Value::text("Send now"));
    d.studio.undo();
    d.settle();
    assert_ne!(d.node(&id).prop("label"), Value::text("Send now"));
    assert!(d.root().find(&id).is_some(), "only the typing is undone");
    d.studio.redo();
    d.settle();
    assert_eq!(d.node(&id).prop("label"), Value::text("Send now"));
}

#[test]
fn a_number_out_of_range_is_explained_and_not_kept() {
    let mut d = Drive::with("blank");
    d.studio.insert_kind("button");
    d.studio.right_tab.set(RightTab::Layout);
    d.settle();
    let id = d.first("button").id;
    d.fill("Widest", "240");
    assert_eq!(d.node(&id).layout.max_width, Some(240.0));
    d.fill("Widest", "24x");
    assert!(d.ui.access_dump().contains("Type a number"));
    assert_ne!(d.node(&id).layout.max_width, None);
    d.fill("Widest", "300");
    assert!(!d.ui.access_dump().contains("Type a number"));
    d.key(NamedKey::ArrowUp);
    assert_eq!(d.node(&id).layout.max_width, Some(310.0));
}

#[test]
fn a_change_goes_to_all_selected_components_in_one_step() {
    let mut d = Drive::with("blank");
    d.studio.insert_kind("button");
    d.studio.insert_kind("button");
    d.settle();
    let ids: Vec<_> = d.root().children.iter().map(|n| n.id.clone()).collect();
    assert_eq!(ids.len(), 2);
    d.studio.select(ids.clone());
    d.studio.right_tab.set(RightTab::Layout);
    d.settle();
    let fill = d.ui.require_center("Fill");
    d.click_at(fill);
    for id in &ids {
        assert_eq!(d.node(id).layout.width, Size::Fill);
    }
    d.studio.right_tab.set(RightTab::Properties);
    d.settle();
    d.fill("Text", "Both");
    for id in &ids {
        assert_eq!(d.node(id).prop("label"), Value::text("Both"));
    }
    d.studio.undo();
    for id in &ids {
        assert_ne!(d.node(id).prop("label"), Value::text("Both"));
    }
}

#[test]
fn a_property_goes_back_to_its_default_and_can_be_a_formula() {
    let mut d = Drive::with("blank");
    d.studio.insert_kind("text_field");
    d.settle();
    let id = d.first("text_field").id;
    let field = d.control("Required");
    d.click_at(field);
    assert_eq!(d.node(&id).prop("required"), Value::Bool(true));
    d.click("Options for Required");
    d.click("Work it out with a formula");
    assert!(matches!(d.node(&id).prop("required"), Value::Formula(f) if f.source() == "true"));
    d.click("Options for Required");
    d.click("Back to the default");
    assert_eq!(d.node(&id).prop("required"), Value::Bool(false));
}

#[test]
fn every_component_shows_its_properties_and_layout() {
    let mut d = Drive::with("blank");
    for spec in studio_model::catalog::catalog() {
        if spec.hidden || spec.parents.is_some() {
            continue;
        }
        d.studio.insert_kind(spec.kind);
        d.settle();
        let own = d.first(spec.kind);
        d.studio.select(vec![own.id.clone()]);
        for tab in [RightTab::Properties, RightTab::Layout] {
            d.studio.right_tab.set(tab);
            d.settle();
        }
        d.studio.right_tab.set(RightTab::Properties);
        d.settle();
        let dump = d.ui.access_dump();
        for prop in spec.props {
            assert!(
                dump.contains(&format!("Options for {}", prop.title)),
                "{} has no field for {}",
                spec.kind,
                prop.title
            );
        }
        d.studio.delete("Delete");
        d.settle();
    }
}

#[test]
fn components_are_copied_to_another_page() {
    let mut d = Drive::with("blank");
    d.studio.insert_kind("card");
    d.studio.insert_kind("button");
    d.settle();
    d.studio.focus_on("canvas");
    d.settle();
    let home = d.studio.page.peek();
    let first = d.root().children[0].clone();
    d.studio.select(vec![first.id.clone()]);
    d.cmd('c');
    d.studio.add_page();
    d.settle();
    assert_ne!(d.studio.page.peek(), home);
    d.studio.renaming.set(None);
    d.studio.focus_on("canvas");
    d.settle();
    d.cmd('v');
    let copy = d.root().children[0].clone();
    assert_eq!(copy.kind, first.kind);
    assert_ne!(copy.id, first.id, "a copy has an id of its own");
    d.studio.open_page(&home);
    d.settle();
    assert_eq!(d.root().children[0], first, "the original stays");
}

#[test]
fn shortcuts_work_on_the_canvas_and_not_while_typing() {
    let mut d = Drive::with("blank");
    d.studio.insert_kind("button");
    d.studio.focus_on("canvas");
    d.settle();
    d.cmd('d');
    assert_eq!(d.kinds(), ["button", "button"]);
    d.cmd('z');
    assert_eq!(d.kinds(), ["button"]);
    d.press(Modifiers::COMMAND | Modifiers::SHIFT, 'z');
    assert_eq!(d.kinds(), ["button", "button"]);
    let last = d.root().children[1].id.clone();
    d.studio.select(vec![last]);
    d.settle();
    d.fill("Text", "abc");
    d.key(NamedKey::Backspace);
    assert_eq!(d.kinds().len(), 2, "Backspace belongs to the field");
    let last = d.studio.selection.peek()[0].clone();
    assert_eq!(d.node(&last).prop("label"), Value::text("ab"));
    d.studio.focus_on("canvas");
    d.settle();
    d.key(NamedKey::Backspace);
    assert_eq!(d.kinds().len(), 1, "on the canvas it deletes");
}

#[test]
fn the_command_palette_opens_and_runs_a_command() {
    let mut d = Drive::with("blank");
    d.studio.insert_kind("button");
    d.settle();
    d.press(Modifiers::COMMAND | Modifiers::SHIFT, 'p');
    assert!(d.studio.palette.is_open());
    d.type_text("duplicate");
    d.key(NamedKey::Enter);
    assert!(!d.studio.palette.is_open());
    assert_eq!(d.kinds().len(), 2);
}

#[test]
fn a_component_is_wrapped_and_unwrapped_from_the_context_menu() {
    let mut d = Drive::with("blank");
    d.studio.insert_kind("button");
    d.settle();
    let id = d.first("button").id;
    d.studio.select(Vec::new());
    let at = d.on_canvas(&id).center();
    d.right_click(at);
    assert_eq!(
        d.studio.selection.peek(),
        std::slice::from_ref(&id),
        "the menu is about what was clicked"
    );
    let wrap = silka_studio::commands::find("arrange.row").unwrap().title;
    d.click(wrap);
    assert_eq!(d.kinds(), ["row"]);
    assert_eq!(d.root().children[0].children[0].id, id);
    d.studio.unwrap();
    assert_eq!(d.kinds(), ["button"]);
}

#[test]
fn a_page_is_added_renamed_and_deleted() {
    let mut d = Drive::with("blank");
    d.studio.open_left(LeftTab::Pages);
    d.settle();
    d.click("New page");
    assert!(d.has_focus("rename"), "a new page wants a name");
    d.cmd('a');
    d.type_text("Reports");
    d.key(NamedKey::Enter);
    let names = d
        .studio
        .peek(|p| p.pages.iter().map(|p| p.name.clone()).collect::<Vec<_>>());
    assert_eq!(names.unwrap()[1], "Reports");
    let page = d.studio.page.peek();
    d.studio.make_start_page(&page);
    assert_eq!(d.studio.peek(|p| p.start_page.clone()).unwrap(), page);
    d.studio.ask_delete_page(&page);
    d.settle();
    if d.ui.has_label("Cancel") {
        d.click("Delete");
    }
    assert_eq!(d.studio.peek(|p| p.pages.len()), Some(1));
}

#[test]
fn a_page_in_use_is_only_deleted_after_a_warning() {
    let mut d = Drive::with("admin");
    let used = "team".to_string();
    d.studio.insert_kind("button");
    d.settle();
    let button = d.studio.selection.peek()[0].clone();
    let done = d.studio.edit(studio_model::Edit::SetEvent {
        page: d.studio.page.peek(),
        node: button,
        event: "click".into(),
        actions: vec![studio_model::Action::new(studio_model::Step::GoToPage {
            page: used.clone(),
        })],
    });
    assert!(done.is_some(), "{:?}", d.studio.toasts.items());
    let before = d.studio.peek(|p| p.pages.len()).unwrap();
    d.studio.ask_delete_page(&used);
    d.settle();
    assert!(d.studio.dialog.peek().is_some());
    d.click("Cancel");
    assert_eq!(d.studio.peek(|p| p.pages.len()), Some(before));
    d.studio.ask_delete_page(&used);
    d.settle();
    d.click("Delete");
    assert_eq!(d.studio.peek(|p| p.pages.len()), Some(before - 1));
}

#[test]
fn a_click_on_a_problem_goes_to_its_place() {
    let mut d = Drive::with("blank");
    d.studio.insert_kind("button");
    d.settle();
    let id = d.first("button").id;
    d.studio
        .set_prop(
            "label",
            Some(Value::Formula(studio_model::Formula("missing_name".into()))),
            false,
        )
        .unwrap();
    d.studio.select(Vec::new());
    d.studio.run("view.problems");
    d.settle();
    let found = d.studio.problems();
    let problem = found
        .iter()
        .find(|p| p.place.node.as_ref() == Some(&id))
        .expect("the unknown name is found");
    let message = problem.message.clone();
    d.click(&message);
    assert_eq!(d.studio.selection.peek(), [id]);
}

#[test]
fn the_project_settings_change_the_project() {
    let mut d = Drive::with("blank");
    d.studio.run("file.settings");
    d.settle();
    d.fill("Application name", "Shop");
    assert_eq!(d.studio.peek(|p| p.name.clone()).unwrap(), "Shop");
    d.fill("Window width", "20");
    assert!(d.ui.access_dump().contains("From 100 to 10000."));
    d.click("Done");
    d.studio.undo();
    assert_ne!(d.studio.peek(|p| p.name.clone()).unwrap(), "Shop");
}

#[test]
fn the_sizes_and_the_look_are_remembered() {
    let mut d = Drive::with("blank");
    let width = d.studio.settings.peek().left_width;
    let splitter = d.ui.require_center("Width of the left side");
    d.drag(splitter, Point::new(splitter.x + 40.0, splitter.y));
    assert!((d.studio.settings.peek().left_width - width - 40.0).abs() < 1.5);
    d.studio.run("view.right");
    d.studio.run("view.look");
    d.settle();
    let base = d.base.clone();
    let saved = d.studio.settings.peek();
    drop(d);
    let again = Drive::start_in(base, 1200.0, 800.0);
    assert_eq!(again.studio.settings.peek(), saved);
    assert!(!saved.right);
}

#[test]
fn something_added_out_of_sight_is_scrolled_to() {
    let mut d = Drive::with("admin");
    d.studio.insert_kind("button");
    d.settle();
    let id = d.studio.selection.peek()[0].clone();
    let place = d.on_canvas(&id);
    assert!(
        place.origin.y > 40.0 && place.origin.y + place.size.height < 876.0,
        "{place:?}"
    );
}

#[test]
fn a_message_does_not_take_the_focus_out_of_a_dialog() {
    let mut d = Drive::with("blank");
    d.studio.insert_kind("button");
    d.settle();
    for (command, field) in [("file.settings", "Application name"), ("view.commands", "")] {
        d.studio.run(command);
        d.settle();
        let before = d.ui.ui().focused();
        assert!(before.is_some());
        d.studio
            .say(silka::widgets::ToastTone::Info, "Something happened");
        d.settle();
        assert_eq!(d.ui.ui().focused(), before, "{command} {field}");
        d.key(NamedKey::Backspace);
        assert_eq!(d.kinds(), ["button"], "{command}");
        d.key(NamedKey::Escape);
        assert!(d.studio.dialog.peek().is_none() && !d.studio.palette.is_open());
    }
}

#[test]
fn a_column_is_added_and_renamed() {
    let mut d = Drive::with("admin");
    let table = d.first("table").id;
    d.studio.select(vec![table.clone()]);
    d.settle();
    let columns =
        |d: &Drive| studio_model::catalog::Column::list_from(&d.node(&table).prop("columns"));
    let before = columns(&d).len();
    d.click("Add a column");
    assert_eq!(columns(&d).len(), before + 1);
    d.fill("Column title", "Extra");
    assert_eq!(columns(&d).last().unwrap().title, "Extra");
    d.click("Remove Extra");
    assert_eq!(columns(&d).len(), before);
}

#[test]
fn a_colour_and_an_icon_are_chosen_from_their_menus() {
    let mut d = Drive::with("blank");
    d.studio.insert_kind("button");
    d.settle();
    let id = d.first("button").id;
    let icon = d.control("Icon");
    d.click_at(icon);
    d.key(NamedKey::ArrowDown);
    d.key(NamedKey::ArrowDown);
    d.key(NamedKey::Enter);
    let chosen = d.node(&id).prop("icon").to_text();
    assert!(
        studio_model::style::ICONS.contains(&chosen.as_str()),
        "{chosen}"
    );
    d.studio.right_tab.set(RightTab::Layout);
    d.settle();
    let color = d.control("Background");
    d.click_at(color);
    d.click("Own color…");
    d.fill("Background code", "#12ab3");
    assert!(d.ui.access_dump().contains("Type six digits"));
    d.fill("Background code", "#12ab34");
    assert_eq!(d.node(&id).layout.background.as_deref(), Some("#12ab34"));
}

#[test]
fn a_layer_is_renamed_in_place() {
    let mut d = Drive::with("blank");
    d.studio.insert_kind("button");
    d.studio.open_left(LeftTab::Layers);
    d.settle();
    d.key(NamedKey::Function(2));
    assert!(d.has_focus("rename"));
    d.cmd('a');
    d.type_text("send_button");
    d.key(NamedKey::Enter);
    assert_eq!(d.first("button").name, "send_button");
}
