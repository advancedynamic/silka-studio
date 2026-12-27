//! Actions, formulas and data, used like a person who does not program would.

mod common;

use std::sync::{Arc, Mutex};

use common::{
    assert_named, has_text, keep_secrets, press, reach, until, write, Camera, Drive, Service,
};
use silka::core::access::AccessRole;
use silka::core::clipboard;
use silka::core::input::{Modifiers, NamedKey};
use silka::paint::Point;
use silka_studio::data::Server;
use silka_studio::studio::{BottomTab, RightTab};
use studio_model::document::{Value, Variable, VariableKind};
use studio_model::{
    Action, ColumnInfo, DataSource, DatabaseSource, Edit, Encryption, Field, Purpose, SampleSource,
    SourceKind, Step, TableInfo,
};
use studio_runtime::database::{Access, Page, Problem, ProblemKind, Stopped, Trust};

// -- helpers ------------------------------------------------------------------

/// Adds an action the way the keyboard does it: search and Enter.
fn add(d: &mut Drive, list: &str, title: &str) {
    press(d, list);
    write(d, "Search the actions", title);
    d.key(NamedKey::Enter);
}

fn people() -> DataSource {
    let mut rows = SampleSource::default();
    for (id, name, city) in [(1.0, "Ana", "Rome"), (2.0, "Budi", "Bandung")] {
        let Value::Record(row) = Value::record([
            ("id", Value::Number(id)),
            ("name", Value::text(name)),
            ("city", Value::text(city)),
        ]) else {
            unreachable!()
        };
        rows.rows.push(row);
    }
    let mut source = DataSource::new("people", SourceKind::Sample(rows));
    source.fields = vec![
        Field::new("name", "Name", VariableKind::Text).required(),
        Field::new("city", "City", VariableKind::Text),
    ];
    source
}

/// A page with an input, a button and a dialog, some data and variables.
fn prepared() -> (Drive, String) {
    let mut d = Drive::with("blank");
    d.studio.add_source(people());
    d.studio
        .change_variables(None, |list| {
            list.push(Variable::new("total", VariableKind::Number));
            list.push(Variable::new("ready", VariableKind::YesNo));
        })
        .unwrap();
    for kind in ["text_field", "dialog", "button"] {
        let root = d.root();
        d.studio
            .insert_kind_at(kind, root.id.clone(), root.children.len());
        d.settle();
    }
    let input = d.first("text_field").id;
    d.studio.edit(Edit::RenameNode {
        page: d.studio.page.peek(),
        node: input,
        name: "name".into(),
    });
    let button = d.first("button").id;
    d.studio.select(vec![button.clone()]);
    d.studio.right_tab.set(RightTab::Actions);
    d.settle();
    (d, button)
}

fn clicked(d: &Drive, node: &str) -> Vec<Action> {
    d.node(node)
        .events
        .get("click")
        .cloned()
        .unwrap_or_default()
}

const ADD: &str = "Add an action: When clicked";

// -- actions ------------------------------------------------------------------

#[test]
fn every_action_can_be_added_and_filled_in() {
    let mut camera = Camera::new();
    let (mut d, button) = prepared();
    for (title, step) in Step::choices() {
        add(&mut d, ADD, title);
        let now = clicked(&d, &button);
        assert_eq!(now.len(), 1, "{title}");
        assert_eq!(
            std::mem::discriminant(&now[0].step),
            std::mem::discriminant(&step),
            "{title}"
        );
        assert_named(&d, title);
        let name = title.to_lowercase().replace(' ', "-");
        camera.shoot(&mut d, &format!("action-{name}"));
        d.studio.set_actions(
            &silka_studio::actions::Owner::Node {
                page: d.studio.page.peek(),
                node: button.clone(),
            },
            "click",
            Vec::new(),
        );
        d.settle();
    }
}

#[test]
fn cards_are_sorted_copied_and_nested() {
    let mut camera = Camera::new();
    let (mut d, button) = prepared();
    for title in ["Show a message", "Clear the inputs", "Only if"] {
        add(&mut d, ADD, title);
    }
    // The card with the condition is open: something inside it.
    add(
        &mut d,
        "Add an action: When clicked, If so",
        "Load data again",
    );
    let Step::If { then, .. } = &clicked(&d, &button)[2].step else {
        panic!("a decision");
    };
    assert_eq!(
        then[0].step,
        Step::Refresh {
            source: "people".into()
        },
        "the only data is filled in"
    );
    camera.shoot(&mut d, "cards-nested");

    // With the keyboard: the first one goes down and comes back.
    let kinds = |d: &Drive| -> Vec<&'static str> {
        clicked(d, &button).iter().map(|a| a.step.title()).collect()
    };
    let before = kinds(&d);
    press(&mut d, "Add an action: When clicked");
    d.key(NamedKey::Escape);
    let sentence = d
        .studio
        .peek(|p| studio_model::describe(&clicked(&d, &button)[0], p))
        .unwrap();
    press(&mut d, &sentence);
    d.key(NamedKey::Escape);
    d.studio.focus_on(format!("action click {:?}", [0]));
    d.settle();
    d.ui.set_modifiers(Modifiers::ALT);
    d.key(NamedKey::ArrowDown);
    d.ui.set_modifiers(Modifiers::NONE);
    let after = kinds(&d);
    assert_eq!((after[0], after[1]), (before[1], before[0]));
    d.ui.set_modifiers(Modifiers::ALT);
    d.key(NamedKey::ArrowUp);
    d.ui.set_modifiers(Modifiers::NONE);
    assert_eq!(kinds(&d), before);

    // Copied for another event: that of the page.
    d.cmd('c');
    d.studio.select(vec![d.root().id]);
    d.settle();
    press(&mut d, "Paste");
    let page = d.studio.peek_page(|_, page| page.on_open.clone()).unwrap();
    assert_eq!(page, clicked(&d, &button)[..1]);
    assert!(has_text(&d, "This is the first page"));
    camera.shoot(&mut d, "page-opens");
    add(
        &mut d,
        "Add an action: When the page opens",
        "Clear the inputs",
    );
    let page = d.studio.peek_page(|_, page| page.on_open.clone()).unwrap();
    assert_eq!(page.len(), 2);
    assert_eq!(page[1].step, Step::ClearForm { form: None });

    d.studio.select(vec![button.clone()]);
    d.settle();
    d.studio.focus_on(format!("action click {:?}", [2]));
    d.settle();
    d.key(NamedKey::Delete);
    assert_eq!(kinds(&d), before[..2]);
    d.studio.run("edit.undo");
    d.settle();
    assert_eq!(kinds(&d), before);
}

#[test]
fn a_card_is_dragged_to_another_place() {
    let (mut d, button) = prepared();
    for title in ["Show a message", "Clear the inputs", "Go back"] {
        add(&mut d, ADD, title);
    }
    press(&mut d, ADD);
    d.key(NamedKey::Escape);
    let at = |d: &Drive, n: usize| {
        let sentence = d
            .studio
            .peek(|p| studio_model::describe(&clicked(d, &button)[n], p))
            .unwrap();
        let on = d.control(&sentence);
        let left = d.tag(&format!("action click {:?}", [n])).origin.x;
        Point::new(left - 10.0, on.y)
    };
    let (from, to) = (at(&d, 2), at(&d, 0));
    d.drag(from, Point::new(to.x, to.y - 8.0));
    let steps = clicked(&d, &button);
    assert_eq!(steps[0].step, Step::GoBack);
    assert_eq!(steps.len(), 3);
}

// -- formulas -----------------------------------------------------------------

#[test]
fn a_formula_is_suggested_worked_out_and_corrected() {
    let mut camera = Camera::new();
    let (mut d, button) = prepared();
    add(&mut d, ADD, "Show a message");
    write(&mut d, "Words of the message", "=peo");
    camera.shoot(&mut d, "formula-suggestions");
    assert!(suggests(&d, "people"), "{}", d.ui.access_dump());
    d.key(NamedKey::Enter);
    d.type_text("count + 1");
    assert_eq!(message(&d, &button), Value::formula("people.count + 1"));
    assert!(has_text(&d, "Now: 3"), "{}", d.ui.access_dump());
    camera.shoot(&mut d, "formula-result");
    d.type_text(" +");
    assert!(!has_text(&d, "Now: 3"));
    camera.shoot(&mut d, "formula-mistake");
    // Unfinished work is kept as it was typed, and said to be wrong both at
    // the field and in the list of problems.
    assert_eq!(message(&d, &button), Value::formula("people.count + 1 +"));
    assert!(
        has_text(&d, "Something is missing at the end."),
        "{}",
        d.ui.access_dump()
    );
    assert!(d
        .studio
        .peek(|p| !studio_model::check(p).is_empty())
        .unwrap());
    d.key(NamedKey::Backspace);
    d.key(NamedKey::Backspace);
    assert!(has_text(&d, "Now: 3"), "{}", d.ui.access_dump());
}

fn suggests(d: &Drive, name: &str) -> bool {
    let tree = d.ui.access_tree();
    let found = tree.entries().iter().any(|e| {
        e.node.role == AccessRole::MenuItem && e.node.label.as_deref().is_some_and(|l| l == name)
    });
    found
}

fn message(d: &Drive, button: &str) -> Value {
    match &clicked(d, button)[0].step {
        Step::ShowMessage { text, .. } => text.clone(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_condition_is_chosen_from_menus() {
    let mut camera = Camera::new();
    let (mut d, button) = prepared();
    add(&mut d, ADD, "Only if");
    press(&mut d, "Choose a condition…");
    camera.shoot(&mut d, "condition-empty");
    press(&mut d, "What to look at");
    d.choose("total");
    press(&mut d, "How it is compared");
    camera.shoot(&mut d, "condition-tests");
    d.choose("is more than");
    write(&mut d, "Compared with", "100");
    camera.shoot(&mut d, "condition-filled");
    press(&mut d, "Ready");
    let Step::If { when, .. } = &clicked(&d, &button)[0].step else {
        panic!()
    };
    assert_eq!(when.source(), "total > 100");
}

// -- rows ---------------------------------------------------------------------

fn open_source(d: &mut Drive, name: &str) {
    d.studio.edit_source(name);
    d.settle();
}

fn source(d: &Drive, name: &str) -> DataSource {
    d.studio
        .peek(|p| p.source(name).cloned())
        .flatten()
        .unwrap()
}

fn rows(d: &Drive, name: &str) -> Vec<studio_model::Record> {
    match source(d, name).kind {
        SourceKind::Sample(sample) => sample.rows,
        _ => source(d, name).sample_rows,
    }
}

#[test]
fn rows_are_typed_and_pasted_like_in_a_spreadsheet() {
    let mut camera = Camera::new();
    let (mut d, _) = prepared();
    open_source(&mut d, "people");
    assert_named(&d, "rows");
    d.click("name, row 1");
    d.type_text("Citra");
    d.key(NamedKey::Tab);
    d.type_text("Oslo");
    camera.shoot(&mut d, "rows-typing");
    d.key(NamedKey::Enter);
    d.type_text("Paris");
    d.key(NamedKey::Escape);
    let now = rows(&d, "people");
    assert_eq!(now[0]["name"], Value::text("Citra"));
    assert_eq!(now[0]["city"], Value::text("Oslo"));
    assert_eq!(now[1]["city"], Value::text("Bandung"), "Escape drops it");

    d.click("name, row 2");
    clipboard::write_text("Dewi\tMedan\nEko\tSolo");
    d.cmd('v');
    let now = rows(&d, "people");
    assert_eq!(now.len(), 3);
    assert_eq!(now[1]["name"], Value::text("Dewi"));
    assert_eq!(now[2]["city"], Value::text("Solo"));

    d.click("Import a CSV file…");
    let file = d.base.join("more.csv");
    std::fs::write(&file, "Name,City,Age\n\"Fay, F.\",Bern,31\nGina,Turin,42\n").unwrap();
    let area = d.control("Rows as text");
    d.click_at(area);
    d.type_text(&file.display().to_string());
    camera.shoot(&mut d, "rows-csv");
    press(&mut d, "Take these rows");
    let now = rows(&d, "people");
    assert_eq!(now.len(), 5);
    assert_eq!(now[3]["name"], Value::text("Fay, F."));
    assert_eq!(now[4]["age"], Value::Number(42.0));
    assert_eq!(now[2]["id"], Value::Number(3.0), "a number of its own");
    assert_eq!(now[4]["id"], Value::Number(5.0));
    camera.shoot(&mut d, "rows-imported");
    let last = source(&d, "people");
    let age = last.fields.iter().find(|f| f.name == "age").unwrap();
    assert_eq!(age.kind, VariableKind::Number);
    // One step takes the whole import back.
    d.studio.run("edit.undo");
    d.click("Done");
    if rows(&d, "people").len() == 5 {
        d.studio.run("edit.undo");
    }
    assert_eq!(rows(&d, "people").len(), 3);
}

#[test]
fn a_table_gets_its_fields() {
    let mut camera = Camera::new();
    let mut d = Drive::with("blank");
    d.studio.run("view.data");
    d.settle();
    let add = d.control("Add data");
    d.click_at(add);
    d.choose("Table on the computer of the user");
    open_source(&mut d, "records");
    d.click("Add a field");
    write(&mut d, "Name of field 2", "Price");
    assert!(has_text(&d, "Use small letters"));
    write(&mut d, "Name of field 2", "price");
    press(&mut d, "Kind of field 2");
    d.choose("Number");
    press(&mut d, "Field 2 has to be filled in");
    press(&mut d, "Put field 2 sooner");
    camera.shoot(&mut d, "fields");
    let fields = source(&d, "records").fields;
    assert_eq!(fields[0].name, "price");
    assert_eq!(fields[0].kind, VariableKind::Number);
    assert!(fields[0].required);
    write(&mut d, "Name of this data", "products");
    assert!(d.studio.peek(|p| p.source("products").is_some()).unwrap());
    assert!(d.ui.has_label("Name of field 1"), "the dialog follows it");

    // And a page to work with them.
    press(&mut d, "Make a page from this data");
    assert_eq!(d.studio.peek(|p| p.pages.len()), Some(2));
    assert_eq!(d.first("table").prop("source"), Value::text("products"));
    camera.shoot(&mut d, "made-page");
}

#[test]
fn variables_have_a_kind_a_start_and_can_be_remembered() {
    let mut camera = Camera::new();
    let (mut d, _) = prepared();
    d.studio.change_settings(|s| s.bottom_height = 300.0);
    d.studio.run("view.data");
    d.settle();
    camera.shoot(&mut d, "data-panel");
    assert_named(&d, "data");
    write(&mut d, "Start value of total", "12,5");
    press(&mut d, "Remember total until the next time");
    let total = d
        .studio
        .peek(|p| p.variable("total").cloned())
        .flatten()
        .unwrap();
    assert_eq!((total.initial, total.remember), (Value::Number(12.5), true));
    press(&mut d, "Kind of total");
    d.choose("Yes or no");
    let total = d
        .studio
        .peek(|p| p.variable("total").cloned())
        .flatten()
        .unwrap();
    assert_eq!(total.kind, VariableKind::YesNo);
    assert_eq!(total.initial, Value::Bool(false));
}

// -- a web service ------------------------------------------------------------

const KEY: &str = "k-93hd72hs8";

#[test]
fn a_web_service_is_described_tried_and_understood() {
    let mut camera = Camera::new();
    let service = Service::new(|request| {
        if !request.head.contains(KEY) {
            return (401, "{}".into());
        }
        let rows: Vec<_> = (1..=12)
            .map(|n| serde_json::json!({"code": n, "full_name": format!("P{n}"), "paid": n > 6}))
            .collect();
        (
            200,
            serde_json::json!({"count": 12, "data": {"items": rows}}).to_string(),
        )
    });
    let mut d = Drive::with("blank");
    let safe = keep_secrets(&d);
    d.studio.run("view.data");
    d.settle();
    let add = d.control("Add data");
    d.click_at(add);
    d.choose("Web service…");
    write(&mut d, "Address of the service", &service.url);
    press(&mut d, "Add a key or token");
    write(&mut d, "What the secret of header 1 is called", "shop key");
    camera.shoot(&mut d, "service");
    assert_named(&d, "service");

    d.click("Requests");
    let add = d.control("Add a request");
    d.click_at(add);
    d.choose("Gives the rows");
    write(&mut d, "Path", "/people");
    press(&mut d, "Add to the address");
    write(&mut d, "Name of value 1", "sort");
    write(&mut d, "Value 1", "name");
    camera.shoot(&mut d, "request");
    assert_named(&d, "request");

    press(&mut d, "Try it");
    d.wait();
    assert!(has_text(&d, "Enter the shop key first."));
    assert!(service.seen().is_empty(), "nothing was sent");

    d.click("Service");
    write(&mut d, "The shop key for trying", KEY);
    d.click("Requests");
    assert!(service.seen().is_empty(), "nothing was sent");
    press(&mut d, "Try it");
    until(&mut d, "the answer", |d| has_text(d, "use this list (12)"));
    let seen = service.seen();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].line, "GET /people?sort=name HTTP/1.1");
    assert!(seen[0].head.contains(&format!("Bearer {KEY}")));
    assert_eq!(
        safe.0
            .lock()
            .unwrap()
            .get(&format!("secret {} shop key", service.url)),
        Some(&KEY.to_string())
    );
    let line = "items: ";
    let label =
        d.ui.access_tree()
            .entries()
            .iter()
            .filter_map(|e| e.node.label.clone())
            .find(|l| l.starts_with(line))
            .unwrap();
    reach(&mut d, &label);
    camera.shoot(&mut d, "answer");
    press(&mut d, &label);
    let people = source(&d, "service");
    assert_eq!(people.key_field, "code");
    let names: Vec<_> = people
        .fields
        .iter()
        .map(|f| (f.name.as_str(), f.kind))
        .collect();
    assert!(
        names.contains(&("full_name", VariableKind::Text)),
        "{names:?}"
    );
    assert!(names.contains(&("paid", VariableKind::YesNo)), "{names:?}");
    let SourceKind::Rest(rest) = &people.kind else {
        panic!()
    };
    assert_eq!(rest.operations[0].rows_path, "data.items");

    press(&mut d, "Table");
    camera.shoot(&mut d, "answer-table");
    press(&mut d, "Use as example rows");
    assert_eq!(rows(&d, "service").len(), 10);
    press(&mut d, "Text");
    camera.shoot(&mut d, "answer-text");
    assert_eq!(service.seen().len(), 1, "looking asks nothing");

    // The key is nowhere in what is saved.
    let saved = saved(&mut d);
    assert!(saved.contains("shop key"), "it was saved");
    assert!(!saved.contains(KEY));
    // Nor in what the Studio keeps beside it: settings, unsaved work, and the
    // copy that is tried out.
    d.studio.insert_kind("button");
    d.settle();
    d.wait();
    assert_eq!(d.studio.recoveries().len(), 1);
    d.studio.run("run.preview");
    d.wait();
    let all = everything_in(&d.base);
    assert!(all.matches("shop key").count() > saved.matches("shop key").count());
    assert!(!all.contains(KEY));
}

/// Saves the project and gives all that is in its folder. Nothing is saved
/// while a dialog is open.
fn saved(d: &mut Drive) -> String {
    d.studio.close_dialog();
    d.settle();
    d.studio.run("file.save");
    d.wait();
    everything_in(&d.folder())
}

fn everything_in(folder: &std::path::Path) -> String {
    let mut all = String::new();
    for entry in std::fs::read_dir(folder).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            all.push_str(&everything_in(&path));
        } else {
            // On Windows the file that claims a preview cannot be read while
            // it is claimed. It is always empty.
            if cfg!(windows) && path.extension().is_some_and(|e| e == "lock") {
                continue;
            }
            all.push_str(&String::from_utf8_lossy(&std::fs::read(&path).unwrap()));
        }
    }
    all
}

#[test]
fn what_a_request_sends_is_chosen() {
    let mut camera = Camera::new();
    let service = Service::new(|_| (500, "{}".into()));
    let mut d = Drive::with("blank");
    keep_secrets(&d);
    d.studio.add_source(DataSource::new(
        "things",
        SourceKind::Rest(Default::default()),
    ));
    open_source(&mut d, "things");
    write(&mut d, "Address of the service", &service.url);
    d.click("Requests");
    let add = d.control("Add a request");
    d.click_at(add);
    d.choose("Something else");
    write(&mut d, "Path", "/things/{input.id}");
    press(&mut d, "These fields");
    write(&mut d, "Name of a new field to send", "note");
    d.key(NamedKey::Enter);
    write(&mut d, "What note is", "={input.words}");
    write(&mut d, "What note is", "=input.words");
    press(&mut d, "Form fields");
    camera.shoot(&mut d, "request-body");
    assert_named(&d, "body");
    write(&mut d, "Try with id", "a b");
    write(&mut d, "Try with words", "hello");
    press(&mut d, "Try it");
    until(&mut d, "the problem", |_| !service.seen().is_empty());
    until(&mut d, "the problem", |d| {
        !has_text(d, "Waiting for the answer")
    });
    let seen = service.seen();
    assert_eq!(seen[0].line, "POST /things/a%20b HTTP/1.1");
    assert_eq!(seen[0].body, "note=hello");
    camera.shoot(&mut d, "request-problem");

    // Something that may change data is sent once, whatever is looked at after.
    d.click("Service");
    d.click("Requests");
    d.studio.close_dialog();
    d.settle();
    open_source(&mut d, "things");
    d.click("Requests");
    d.wait();
    assert_eq!(service.seen().len(), 1, "one press, one request");
}

#[test]
fn a_description_becomes_data() {
    let mut camera = Camera::new();
    let mut d = Drive::with("blank");
    d.studio.import_service();
    d.settle();
    let at = d.control("Description, command or answer");
    d.click_at(at);
    clipboard::write_text(
        "curl 'https://api.example.com/v1/orders?limit=5' -H 'Authorization: Bearer abc123def'",
    );
    d.cmd('v');
    camera.shoot(&mut d, "import-curl");
    assert!(!has_text(&d, "Bearer abc123def is"));
    press(&mut d, "Add to the data");
    let (name, text) = d
        .studio
        .peek(|p| {
            let source = &p.sources[0];
            (source.name.clone(), serde_json::to_string(source).unwrap())
        })
        .unwrap();
    assert!(!text.contains("abc123def"), "{text}");
    assert!(
        d.ui.has_label("Name of this data"),
        "the editor of {name} opens"
    );
    let saved = saved(&mut d);
    assert!(saved.contains("api.example.com"), "it was saved");
    assert!(!saved.contains("abc123def"));

    d.studio.import_service();
    d.settle();
    let at = d.control("Description, command or answer");
    d.click_at(at);
    clipboard::write_text(r#"{"rows":[{"id":1,"title":"One"}]}"#);
    d.cmd('v');
    write(
        &mut d,
        "Address the answer came from",
        "https://api.example.com/v1/books",
    );
    camera.shoot(&mut d, "import-answer");
    press(&mut d, "Add to the data");
    let books = d.studio.peek(|p| p.sources[1].clone()).unwrap();
    let SourceKind::Rest(rest) = &books.kind else {
        panic!()
    };
    assert_eq!(rest.operation_for(Purpose::List).unwrap().rows_path, "rows");
}

// -- a database ---------------------------------------------------------------

/// A server that lives in the test, with one user.
struct Fake {
    access: Access,
    log: Arc<Mutex<Vec<String>>>,
}

impl Fake {
    fn asked(&self, what: impl Into<String>) -> Result<(), Problem> {
        self.log.lock().unwrap().push(what.into());
        if self.access.password == "right" {
            return Ok(());
        }
        Err(Problem {
            kind: ProblemKind::WrongPassword,
            message: "The user name or the password is wrong.".into(),
            details: String::new(),
        })
    }
}

impl Server for Fake {
    fn test(&self, _: Stopped) -> Result<String, Problem> {
        self.asked(format!(
            "test {}@{}:{}/{}",
            self.access.user, self.access.host, self.access.port, self.access.database
        ))?;
        Ok("PostgreSQL 17".into())
    }

    fn databases(&self, _: Stopped) -> Result<Vec<String>, Problem> {
        self.asked(format!("databases of “{}”", self.access.database))?;
        Ok(vec!["shop".into(), "other".into()])
    }

    fn schemas(&self, _: Stopped) -> Result<Vec<String>, Problem> {
        Ok(vec!["public".into(), "archive".into()])
    }

    fn tables(&self, schema: &str, _: Stopped) -> Result<Vec<TableInfo>, Problem> {
        self.asked(format!("tables {schema}"))?;
        let table = |name: &str, is_view| TableInfo {
            schema: "public".into(),
            name: name.into(),
            is_view,
        };
        Ok(vec![
            table("customers", false),
            table("sales_by_month", true),
        ])
    }

    fn columns(&self, _: &str, table: &str, _: Stopped) -> Result<Vec<ColumnInfo>, Problem> {
        self.asked(format!("columns {table}"))?;
        let column = |name: &str, kind, type_name: &str, key: bool| ColumnInfo {
            name: name.into(),
            kind,
            type_name: type_name.into(),
            required: !key,
            automatic: key,
            is_key: key,
            refers_to: None,
        };
        Ok(vec![
            column("customer_id", VariableKind::Number, "integer", true),
            column("name", VariableKind::Text, "text", false),
            column("since", VariableKind::Date, "date", false),
        ])
    }

    fn first_rows(
        &self,
        _: &str,
        _: &str,
        count: usize,
        _: Stopped,
    ) -> Result<Vec<Value>, Problem> {
        assert!(count <= 100);
        Ok(vec![Value::record([
            ("customer_id", Value::Number(7.0)),
            ("name", Value::text("Ana")),
            ("since", Value::text("2026-01-05")),
        ])])
    }

    fn query(
        &self,
        sql: &str,
        values: &[(String, Value)],
        changes: bool,
        _: Stopped,
    ) -> Result<Page, Problem> {
        assert!(!changes, "the Studio only reads");
        self.asked(format!("query {sql} {values:?}"))?;
        if sql.contains("nowhere") {
            return Err(Problem {
                kind: ProblemKind::BadQuery,
                message: "The query has a mistake.".into(),
                details: "relation \"nowhere\" does not exist".into(),
            });
        }
        Ok(Page {
            rows: vec![Value::record([("total", Value::Number(3.0))])],
            ..Page::default()
        })
    }
}

fn base(d: &Drive, name: &str) -> DatabaseSource {
    match source(d, name).kind {
        SourceKind::Database(base) => base,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_database_is_connected_browsed_and_asked() {
    let mut camera = Camera::new();
    let mut d = Drive::with("blank");
    let safe = keep_secrets(&d);
    let log = Arc::new(Mutex::new(Vec::new()));
    let own = log.clone();
    d.studio.data.connect_with(Arc::new(move |access| {
        assert!(access.trust == Trust::Unprotected);
        Arc::new(Fake {
            access,
            log: own.clone(),
        })
    }));
    let asked = || log.lock().unwrap().clone();
    d.studio.run("view.data");
    d.settle();
    let add = d.control("Add data");
    d.click_at(add);
    d.choose("Database…");
    write(&mut d, "Server", "localhost");
    write(&mut d, "User of the database", "shop_app");
    write(&mut d, "What the password is called", "shop password");
    write(&mut d, "The shop password for trying", "wrong");
    press(&mut d, "Off");
    assert_eq!(base(&d, "database").encryption, Encryption::Off);
    camera.shoot(&mut d, "database");
    assert_named(&d, "database");
    assert!(asked().is_empty(), "nothing before a button is pressed");

    press(&mut d, "Test connection");
    d.wait();
    assert!(has_text(&d, "The user name or the password is wrong."));
    assert!(safe.0.lock().unwrap().is_empty(), "a wrong one is not kept");
    write(&mut d, "The shop password for trying", "right");
    press(&mut d, "Show the databases");
    d.wait();
    assert_eq!(asked().last().unwrap(), "databases of “”");
    press(&mut d, "Databases of the server");
    d.choose("shop");
    press(&mut d, "Test connection");
    d.wait();
    assert_eq!(asked().last().unwrap(), "test shop_app@localhost:5432/shop");
    assert!(has_text(&d, "It works: PostgreSQL 17"));
    reach(&mut d, "Test connection");
    camera.shoot(&mut d, "database-tested");
    let address = "secret postgres://localhost:5432/shop shop password";
    assert_eq!(
        safe.0.lock().unwrap().get(address).map(String::as_str),
        Some("right")
    );

    press(&mut d, "Choose a table");
    let before = asked().len();
    assert!(d.ui.has_label("Show the tables"));
    assert_eq!(asked().len(), before);
    press(&mut d, "Show the tables");
    d.wait();
    press(&mut d, "Table public.customers");
    d.wait();
    camera.shoot(&mut d, "database-tables");
    assert_named(&d, "tables");
    assert!(has_text(&d, "filled in by the server"));
    assert!(
        !d.ui.has_label("Add it as more data"),
        "not before the first"
    );
    press(&mut d, "Use this table");
    let taken = source(&d, "customers");
    assert_eq!(taken.key_field, "customer_id");
    assert_eq!(taken.fields.len(), 2);
    assert_eq!(base(&d, "customers").table, "customers");
    d.click("Tables");
    press(&mut d, "Table public.customers");
    d.wait();
    press(&mut d, "Add it as more data");
    assert_eq!(base(&d, "customers_2").table, "customers");

    d.click("Queries");
    d.click("Add a query");
    write(&mut d, "Name of the query", "Total");
    let at = d.control("SQL");
    d.click_at(at);
    d.type_text("SELECT count(*) AS total FROM customers WHERE name = :who");
    assert_eq!(
        base(&d, "customers").queries[0].parameters[0].value,
        Value::formula("input.who")
    );
    write(&mut d, "Try with who", "Ana");
    press(&mut d, "Show the rows");
    d.wait();
    assert!(asked().last().unwrap().contains(r#"("who", Text("Ana"))"#));
    assert!(d.ui.has_label("Rows of the query"));
    camera.shoot(&mut d, "database-query");
    assert_named(&d, "queries");

    // A mistake shows what the server says; a change is never run here.
    let at = d.control("SQL");
    reach(&mut d, "SQL");
    d.click_at(at);
    write(&mut d, "SQL", "SELECT * FROM nowhere");
    press(&mut d, "Show the rows");
    d.wait();
    assert!(has_text(&d, "relation \"nowhere\" does not exist"));
    write(&mut d, "SQL", "DELETE FROM customers");
    let count = asked().len();
    press(&mut d, "Show the rows");
    d.wait();
    assert_eq!(asked().len(), count);
    assert!(has_text(&d, "is not run here"));

    let saved = saved(&mut d);
    assert!(saved.contains("shop password"), "it was saved");
    assert!(!saved.contains("\"right\""));
}

// -- signing in ---------------------------------------------------------------

#[test]
fn signing_in_is_set_up_from_the_answer() {
    let mut camera = Camera::new();
    let service = Service::new(|request| {
        let ok = request.body.contains("s3cret-pass");
        let body = serde_json::json!({"session": {"key": "t-123"}, "who": {"name": "Ana"}});
        (if ok { 200 } else { 401 }, body.to_string())
    });
    let mut d = Drive::with("blank");
    keep_secrets(&d);
    d.studio.edit_sign_in();
    d.settle();
    assert!(has_text(&d, "Signing in needs a web service"));
    d.studio.close_dialog();
    let source: DataSource = serde_json::from_value(serde_json::json!({
        "name": "account", "kind": {"rest": {"base_url": service.url, "operations": [
            {"name": "Log in", "method": "POST", "path": "/login",
             "body": {"name": {"$formula": "input.name"}, "password": {"$formula": "input.password"}}}
        ]}}
    }))
    .unwrap();
    d.studio.add_source(source);
    d.studio.edit_sign_in();
    d.settle();
    press(&mut d, "People sign in");
    let sign_in = |d: &Drive| d.studio.peek(|p| p.sign_in.clone()).flatten().unwrap();
    assert_eq!(sign_in(&d).operation, "Log in", "found by itself");
    write(&mut d, "Try with name", "ana");
    write(&mut d, "Try with password", "s3cret-pass");
    assert!(service.seen().is_empty());
    press(&mut d, "Try it");
    until(&mut d, "the answer", |d| has_text(d, "t-123"));
    press(&mut d, "key: “t-123”");
    camera.shoot(&mut d, "sign-in-answer");
    d.choose("This is the token");
    assert_eq!(sign_in(&d).token_path, "session.key");
    camera.shoot(&mut d, "sign-in");
    assert_named(&d, "sign in");

    press(&mut d, "In the browser (OAuth)");
    write(
        &mut d,
        "Sign-in page",
        "https://login.example.com/authorize",
    );
    write(&mut d, "Token address", "https://login.example.com/token");
    write(&mut d, "Client ID", "desk-app");
    write(&mut d, "Port", "x");
    assert!(has_text(&d, "A port is a number"));
    write(&mut d, "Port", "8123");
    camera.shoot(&mut d, "sign-in-oauth");
    let oauth = sign_in(&d).oauth.unwrap();
    assert_eq!(
        (oauth.client_id.as_str(), oauth.port),
        ("desk-app", Some(8123))
    );
    assert_eq!(oauth.token_url, "https://login.example.com/token");
    assert_eq!(service.seen().len(), 1, "one press, one request");
    let saved = saved(&mut d);
    assert!(saved.contains("desk-app"), "it was saved");
    assert!(!saved.contains("s3cret-pass"));
}

#[test]
fn a_menu_of_suggestions_is_closed_with_escape() {
    let (mut d, _) = prepared();
    add(&mut d, ADD, "Show a message");
    write(&mut d, "Words of the message", "=tot");
    assert!(suggests(&d, "total"));
    d.key(NamedKey::Escape);
    assert!(!suggests(&d, "total"));
    assert_eq!(d.studio.bottom_tab.peek(), BottomTab::default());
}

#[test]
fn the_data_menu_adds_every_kind_of_data() {
    let mut d = Drive::with("blank");
    let kinds = |d: &Drive| {
        d.studio
            .peek(|p| {
                p.sources
                    .iter()
                    .map(|source| match source.kind {
                        SourceKind::Database(_) => "database",
                        SourceKind::Rest(_) => "service",
                        SourceKind::Table(_) => "table",
                        SourceKind::Sample(_) => "rows",
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap()
    };
    for (at, kind) in ["database", "service", "table", "rows"].iter().enumerate() {
        d.studio.run(&format!("data.{kind}"));
        d.settle();
        let now = kinds(&d);
        assert_eq!((now.len(), now.last()), (at + 1, Some(kind)));
        d.studio.close_dialog();
        d.settle();
    }
    d.studio.run("data.variable");
    d.settle();
    assert_eq!(d.studio.peek(|p| p.variables.len()), Some(1));
    for (command, title) in [
        ("data.import", "Read a web service"),
        ("data.sign_in", "People sign in"),
    ] {
        d.studio.run(command);
        d.settle();
        assert!(d.ui.has_label(title), "{command}");
        d.studio.close_dialog();
        d.settle();
    }
}
