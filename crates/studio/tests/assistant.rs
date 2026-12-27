//! The assistant in the window: setting it up, asking, looking at a proposal
//! and keeping it or not. The service is a small server that answers what a
//! test told it to.

#[path = "common/mod.rs"]
mod common;
#[path = "../../assistant/tests/common/mod.rs"]
mod fake;

use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{Camera, Drive};
use fake::{Fake, Reply};
use serde_json::{json, Value as Json};
use silka_studio::assistant::{Chosen, Fate, FormulaWish, Tested, Who, Wish};
use silka_studio::formula_field::FormulaPlace;
use silka_studio::{BottomTab, Dialog};
use studio_model::{Edit, Project, Value};
use studio_runtime::SecretStore;

/// Keys for a test; the real keychain is the user's.
#[derive(Default)]
struct Pocket(Mutex<HashMap<String, String>>);

impl SecretStore for Pocket {
    fn read(&self, name: &str) -> Result<Option<String>, String> {
        Ok(self.0.lock().unwrap().get(name).cloned())
    }

    fn write(&self, name: &str, secret: &str) -> Result<(), String> {
        self.0.lock().unwrap().insert(name.into(), secret.into());
        Ok(())
    }

    fn forget(&self, name: &str) -> Result<(), String> {
        self.0.lock().unwrap().remove(name);
        Ok(())
    }
}

const KEY: &str = "key-of-the-test";

/// A window with `template` open and a service that was agreed to.
fn ready(template: &str, fake: &Fake) -> Drive {
    let mut drive = Drive::with(template);
    drive
        .studio
        .assistant
        .keep_keys_in(Arc::new(Pocket::default()));
    drive.studio.assistant.service.set(Chosen {
        address: fake.address.clone(),
        model: "small".into(),
        agreed: fake.address.clone(),
        ..Chosen::default()
    });
    drive.studio.open_assistant();
    drive.settle();
    drive
}

/// Frames until `done`, because an answer comes in several pieces.
fn until(drive: &mut Drive, what: &str, done: impl Fn(&Drive) -> bool) {
    let started = Instant::now();
    while !done(drive) {
        assert!(started.elapsed() < Duration::from_secs(20), "never: {what}");
        std::thread::sleep(Duration::from_millis(10));
        drive.settle();
    }
    drive.settle();
}

fn answered(drive: &mut Drive) {
    until(drive, "an answer", |drive| {
        drive.studio.assistant.working.peek_with(Option::is_none)
    });
}

fn ask(drive: &mut Drive, text: &str) {
    drive.studio.ask_assistant(Wish {
        text: text.into(),
        ..Wish::default()
    });
    drive.settle();
}

fn project(drive: &Drive) -> Project {
    drive.studio.peek(Project::clone).unwrap()
}

fn change(steps: Json) -> Reply {
    Reply::Calls(vec![(
        "change_app",
        json!({"language": "en", "steps": steps}),
    )])
}

fn title(name: &str, text: &str) -> Reply {
    change(json!([
        {"do": "add", "page": "home", "content": [{"is": "heading", "name": name, "text": text}]}
    ]))
}

fn suppliers() -> Reply {
    change(json!([
        {"do": "add_table", "name": "suppliers", "one": "supplier", "fields": [
            {"name": "name", "type": "text", "required": true},
            {"name": "city", "type": "text"},
            {"name": "status", "type": "choice", "choices": ["Active", "Paused"]}
        ], "examples": [
            {"name": "Green Farm", "city": "Bandung", "status": "Active"},
            {"name": "Harbor Fish", "city": "Semarang", "status": "Paused"},
            {"name": "Hill Coffee", "city": "Malang", "status": "Active"}
        ]},
        {"do": "add_page", "title": "Overview", "icon": "star", "start": true, "content": [
            {"is": "heading", "name": "title", "text": "Suppliers at a glance"},
            {"is": "grid", "name": "figures", "columns": 2, "children": [
                {"is": "stat", "name": "all", "label": "Suppliers", "value": "=suppliers.count"},
                {"is": "stat", "name": "active", "label": "Active", "value": "=FILTER_COUNT(suppliers.rows, item.status = \"Active\")"}
            ]},
            {"is": "link", "name": "site", "text": "Price list", "url": "http://prices.example.com"}
        ]},
        {"do": "records_page", "table": "suppliers", "title": "Suppliers", "icon": "menu", "filter_by": ["status"]}
    ]))
}

/// Everything in the files of a folder, one after the other.
fn everything_in(folder: &Path) -> String {
    let mut text = String::new();
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            text.push_str(&everything_in(&path));
        } else {
            text.push_str(&String::from_utf8_lossy(&std::fs::read(path).unwrap()));
        }
    }
    text
}

#[test]
fn a_description_becomes_a_project() {
    let mut camera = Camera::new();
    let models = json!({"data": [{"id": "small"}, {"id": "large"}]});
    let fake = Fake::new(vec![
        Reply::Whole(models),
        Reply::Calls(vec![("ready", json!({"word": "yes"}))]),
        suppliers(),
        Reply::Text("Your supplier list is ready.".into()),
    ]);
    let mut drive = Drive::start();
    let pocket = Arc::new(Pocket::default());
    drive.studio.assistant.keep_keys_in(pocket.clone());
    camera.shoot(&mut drive, "assistant-start");

    drive.click("Suppliers");
    assert!(drive
        .studio
        .assistant
        .description
        .peek()
        .contains("suppliers"));
    drive.click("Create it");

    // Nothing is made and nothing is sent before a service was chosen.
    assert_eq!(drive.studio.dialog.peek(), Some(Dialog::Assistant));
    assert!(drive.studio.folder.peek().is_none());
    drive.fill("Address of the service", "http://prices.example.com/v1");
    drive.click("Test");
    let refused = drive.studio.assistant.setup.peek().tested;
    assert!(matches!(refused, Tested::Bad(why) if why.contains("https")));
    drive.fill("Address of the service", &fake.address);
    drive.fill("Key", KEY);
    drive.fill("Model", "small");
    camera.shoot(&mut drive, "assistant-setup");
    drive.click("Test");
    until(&mut drive, "the test", |drive| {
        drive.studio.assistant.setup.peek().tested != Tested::Busy
    });
    let setup = drive.studio.assistant.setup.peek();
    assert_eq!(setup.tested, Tested::Good("It works.".into()));
    assert_eq!(setup.models, ["large", "small"]);
    assert_eq!(fake.count(), 2);
    drive.click("Save");
    until(&mut drive, "the project", |drive| drive.studio.is_open());

    // The first question waits until the user saw what is sent.
    assert_eq!(fake.count(), 2);
    assert!(drive.ui.has_label("Before the first question"));
    camera.shoot(&mut drive, "assistant-consent");
    drive.click("Show everything");
    let shown = drive.ui.access_dump();
    assert!(shown.contains("REQUEST OF THE USER"), "{shown}");
    drive.click("Done");
    let before = project(&drive);
    drive.click("Send");
    answered(&mut drive);
    assert_eq!(fake.count(), 4);

    // It is on the page to look at, and not in the project.
    assert_eq!(project(&drive), before);
    assert!(!drive.studio.is_dirty());
    assert!(drive.ui.has_label("Suppliers at a glance"));
    let talk = drive.studio.assistant.talk.peek();
    let last = talk.last().unwrap();
    assert_eq!((last.who, last.fate), (Who::Assistant, Fate::Open));
    assert!(
        last.changes.iter().any(|one| one.contains("“Suppliers”")),
        "{:?}",
        last.changes
    );
    assert_eq!(last.outside.len(), 1, "a plain address is named by itself");
    assert!(drive.ui.has_label("Connects to the outside"));
    camera.shoot(&mut drive, "assistant-proposal");

    drive.click("Accept");
    let after = project(&drive);
    assert_eq!(after.sources.len(), 1);
    assert_eq!(
        drive.studio.undo_label().as_deref(),
        Some("Changes of the assistant")
    );
    assert!(drive.studio.assistant.shown.peek().is_none());
    camera.shoot(&mut drive, "assistant-accepted");
    drive.studio.undo();
    assert_eq!(project(&drive), before, "all of it is one step");
    drive.studio.redo();
    assert_eq!(project(&drive), after);

    // The key is in the keychain and nowhere else.
    assert_eq!(pocket.read(&fake.address).unwrap().as_deref(), Some(KEY));
    assert!(drive.studio.save());
    let files = everything_in(&drive.base);
    assert!(
        files.contains("Your supplier list is ready."),
        "the conversation is kept"
    );
    assert!(!files.contains(KEY));
    // And the conversation is not in the project, which others may get.
    let own = everything_in(&drive.folder().with_file_name("New application"));
    assert!(own.contains("suppliers") && !own.contains("is ready."));
}

#[test]
fn a_proposal_can_be_changed_and_thrown_away() {
    let fake = Fake::new(vec![
        title("help", "Help"),
        Reply::Text("There is a title now.".into()),
        change(
            json!([{"do": "change", "page": "home", "name": "help", "set": {"text": "Support"}}]),
        ),
        Reply::Text("It says Support now.".into()),
    ]);
    let mut drive = ready("blank", &fake);
    let before = project(&drive);
    let at = drive.control("Ask the assistant");
    drive.click_at(at);
    drive.type_text("Add a help title");
    drive.press(silka::core::input::Modifiers::COMMAND, 'a');
    drive.click("Send");
    answered(&mut drive);
    assert!(drive.ui.has_label("Help"));
    // The page as it is, for comparing.
    drive.click("As it is now");
    assert!(!drive.ui.has_label("Help"));
    drive.click("Proposal");

    ask(&mut drive, "Call it Support");
    answered(&mut drive);
    assert!(drive.ui.has_label("Support") && !drive.ui.has_label("Help"));
    let sent = fake.requests()[2].body["messages"][1]["content"].to_string();
    assert!(sent.contains("already has your last proposal"), "{sent}");
    assert!(sent.contains("Add a help title"), "what was said before");
    let fates: Vec<Fate> = drive
        .studio
        .assistant
        .talk
        .peek_with(|talk| talk.iter().map(|said| said.fate).collect());
    assert_eq!(
        fates,
        [Fate::Nothing, Fate::Replaced, Fate::Nothing, Fate::Open]
    );

    drive.click("Discard");
    assert_eq!(project(&drive), before);
    assert!(!drive.studio.is_dirty() && drive.studio.undo_label().is_none());
    assert!(!drive.ui.has_label("Support"));
}

#[test]
fn a_project_that_changed_meanwhile_is_looked_at_again() {
    let fake = Fake::new(vec![
        title("help", "Help"),
        Reply::Text("Done.".into()),
        title("again", "Again"),
        Reply::Text("Done.".into()),
    ]);
    let mut drive = ready("blank", &fake);
    ask(&mut drive, "Add a help title");
    answered(&mut drive);
    drive.studio.insert_kind("text");
    drive.settle();
    drive.click("Accept");
    let kinds = drive.kinds();
    assert!(
        kinds.contains(&"text".into()) && kinds.contains(&"heading".into()),
        "{kinds:?}"
    );

    // When the page is gone there is nothing to put it on.
    ask(&mut drive, "Again");
    answered(&mut drive);
    let page = drive.studio.page.peek();
    drive.studio.add_page();
    drive.studio.edit(Edit::RemovePage { page });
    let now = project(&drive);
    assert!(drive.studio.assistant.shown.peek().is_some());
    drive.studio.accept();
    drive.settle();
    assert_eq!(project(&drive), now);
    assert!(drive.studio.assistant.shown.peek().is_some());
}

#[test]
fn it_can_be_stopped_and_closed_at_any_moment() {
    let fake = Fake::new(vec![Reply::Slow]);
    let mut drive = ready("blank", &fake);
    ask(&mut drive, "Write a novel");
    until(&mut drive, "some words", |drive| {
        drive
            .studio
            .assistant
            .working
            .peek()
            .is_some_and(|w| !w.text.is_empty())
    });
    Camera::new().shoot(&mut drive, "assistant-working");
    drive.click("Stop");
    assert!(drive.studio.assistant.working.peek().is_none());
    assert_eq!(
        drive.studio.assistant.talk.peek().last().unwrap().text,
        "Stopped."
    );
    drive.wait();

    // The answer for a project that was closed never reaches the next one.
    ask(&mut drive, "Write a novel");
    drive
        .studio
        .create(
            "form",
            "Other",
            &drive.base.join("projects").display().to_string(),
        )
        .unwrap();
    drive.settle();
    drive.wait();
    assert!(drive.studio.assistant.talk.peek().is_empty());
    assert!(drive.studio.assistant.working.peek().is_none());

    // The first project still has its conversation, until it is deleted.
    let first = drive.folder();
    drive.studio.open(&first);
    drive.settle();
    let talk = drive.studio.assistant.talk.peek();
    assert_eq!(talk.len(), 3, "{talk:?}");
    drive.click("Settings of the assistant");
    drive.choose("Delete this conversation");
    assert!(!everything_in(&drive.base).contains("Write a novel"));
}

#[test]
fn what_goes_wrong_says_what_to_do() {
    let mut camera = Camera::new();
    let fake = Fake::new(vec![
        Reply::Status(401, String::new()),
        Reply::Text("All good?".into()),
    ]);
    let mut drive = ready("form", &fake);
    ask(&mut drive, "Explain this page");
    answered(&mut drive);
    let last = drive.studio.assistant.talk.peek().last().cloned().unwrap();
    assert_eq!(last.who, Who::Trouble);
    assert!(last.text.contains("key"), "{}", last.text);
    camera.shoot(&mut drive, "assistant-trouble");
    drive.click("Try again");
    answered(&mut drive);
    assert_eq!(fake.count(), 2);
    drive.studio.set_up_assistant();
    drive.settle();
    assert_eq!(drive.studio.dialog.peek(), Some(Dialog::Assistant));
    drive.click("Cancel");
    assert_eq!(drive.studio.assistant.service.peek().address, fake.address);
}

#[test]
fn questions_have_answers_to_choose_from() {
    let fake = Fake::new(vec![
        Reply::Calls(vec![(
            "ask_user",
            json!({"question": "Which page?", "choices": ["The first", "A new one"]}),
        )]),
        title("help", "Help"),
        Reply::Text("Done.".into()),
    ]);
    let mut drive = ready("blank", &fake);
    ask(&mut drive, "Add a title");
    answered(&mut drive);
    assert!(drive.studio.assistant.shown.peek().is_none());
    drive.click("A new one");
    answered(&mut drive);
    let sent = fake.requests()[1].body["messages"][1]["content"].to_string();
    assert!(sent.contains("Which page?") && sent.contains("A new one"));
    assert!(drive.studio.assistant.shown.peek().is_some());
}

#[test]
fn problems_are_explained_and_fixed() {
    let mut camera = Camera::new();
    let fake = Fake::new(vec![
        Reply::Text("The text asks for something that is not there.".into()),
        change(
            json!([{"do": "change", "page": "home", "name": "greeting", "set": {"text": "Hello"}}]),
        ),
        Reply::Text("The text is right again.".into()),
    ]);
    let mut drive = ready("blank", &fake);
    let mut node = studio_model::component("text").unwrap().sample();
    node.name = "greeting".into();
    node.props
        .insert("text".into(), Value::formula("persn.name"));
    let page = drive.studio.page.peek();
    let parent = drive.root().id;
    drive.studio.edit(Edit::InsertNode {
        page,
        parent,
        index: 0,
        node,
    });
    drive.studio.open_bottom(BottomTab::Problems);
    drive.wait();
    assert_eq!(drive.studio.found.peek().len(), 1);
    let before = project(&drive);

    drive.click("Explain…");
    answered(&mut drive);
    assert!(drive.studio.assistant.shown.peek().is_none(), "only words");
    assert_eq!(
        fake.requests()[0].body["tools"].as_array().unwrap().len(),
        1
    );
    camera.shoot(&mut drive, "assistant-explain");

    drive.click("Fix it");
    answered(&mut drive);
    assert_eq!(project(&drive), before);
    let request = fake.requests()[1].body["messages"][1]["content"].to_string();
    assert!(request.contains("Fix this problem"), "{request}");
    drive.click("Accept");
    drive.wait();
    assert!(drive.studio.found.peek().is_empty());
}

#[test]
fn a_formula_is_written_for_a_field() {
    let mut camera = Camera::new();
    let give = |formula: &str| {
        let arguments = json!({"formula": formula, "explanation": "How many answers there are."});
        Reply::Calls(vec![("give_formula", arguments)])
    };
    let fake = Fake::new(vec![give("COUNT(replies)"), give("COUNT(answers)")]);
    let mut drive = ready("form", &fake);
    let taken: Rc<std::cell::RefCell<String>> = Rc::default();
    let own = taken.clone();
    drive.studio.ask_formula(FormulaWish {
        place: FormulaPlace {
            page: Some(drive.studio.page.peek()),
            ..FormulaPlace::default()
        },
        current: String::new(),
        yes_or_no: false,
        apply: Rc::new(move |formula| {
            *own.borrow_mut() = formula.to_string();
            Ok(())
        }),
    });
    drive.settle();
    assert!(drive.ui_typing(), "the keyboard is in the field");
    drive.type_text("How many answers");
    drive.click("Write it");
    until(&mut drive, "the formula", |drive| {
        drive.ui.has_label("Use this formula")
    });
    assert_eq!(fake.count(), 2, "the wrong name went back");
    camera.shoot(&mut drive, "assistant-formula");
    drive.click("Use this formula");
    assert_eq!(*taken.borrow(), "COUNT(answers.rows)");
    assert_eq!(drive.studio.dialog.peek(), None);
}

#[test]
fn the_selected_component_is_what_it_is_about() {
    let fake = Fake::new(vec![Reply::Text("It sends the form.".into())]);
    let mut drive = ready("form", &fake);
    let button = drive.first("button");
    drive.studio.select(vec![button.id.clone()]);
    drive.settle();
    let about = format!("About {}", silka_studio::studio::node_title(&button));
    let told =
        |fake: &Fake, at: usize| fake.requests()[at].body["messages"][1]["content"].to_string();
    ask(&mut drive, "What is this?");
    answered(&mut drive);
    assert!(told(&fake, 0).contains("selected"), "{}", told(&fake, 0));
    let count = fake.count();
    let at = drive.control(&about);
    drive.click_at(at);
    ask(&mut drive, "What is this?");
    answered(&mut drive);
    assert!(!told(&fake, count).contains("selected\\\""));
}

#[test]
fn an_address_is_still_named_after_a_further_change() {
    let fake = Fake::new(vec![
        change(json!([{"do": "add", "page": "home", "content": [
            {"is": "heading", "name": "title", "text": "Prices"},
            {"is": "link", "name": "site", "text": "Price list", "url": "http://prices.example.com"}
        ]}])),
        Reply::Text("There is a link.".into()),
        change(
            json!([{"do": "change", "page": "home", "name": "title", "set": {"text": "All prices"}}]),
        ),
        Reply::Text("The title is longer.".into()),
    ]);
    let mut drive = ready("blank", &fake);
    let before = project(&drive);
    ask(&mut drive, "Link to the price list");
    answered(&mut drive);
    ask(&mut drive, "Call it All prices");
    answered(&mut drive);
    let last = drive.studio.assistant.talk.peek().last().cloned().unwrap();
    assert_eq!(last.fate, Fate::Open);
    assert!(last.outside[0].contains("prices.example.com"), "{last:?}");
    // The page was there already; what is new is what is on it.
    assert!(
        last.changes
            .iter()
            .any(|one| one.contains("Fills the empty page")),
        "{last:?}"
    );
    drive.click("Accept");
    assert_eq!(drive.kinds(), ["heading", "link"]);
    drive.studio.undo();
    assert_eq!(project(&drive), before);
    assert!(drive.studio.undo_label().is_none(), "one step");
}
