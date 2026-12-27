//! What an application does: every action, inputs and formulas, lists, files,
//! and what is kept for the next time.

mod common;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use common::server::{Answer, Server};
use common::Window;
use serde_json::json;
use silka::core::input::NamedKey;
use studio_model::source::{RestSource, SampleSource, TableSource};
use studio_model::{
    Action, DataSource, Field, FileFormat, Formula, Method, Node, Operation, Page, Project,
    Purpose, SourceKind, Step, Tone, Value, Variable, VariableKind,
};
use studio_runtime::{Answered, FileDialogs, OpenAsk, SaveAsk, Services};

fn node<const N: usize>(kind: &str, name: &str, props: [(&str, Value); N]) -> Node {
    let mut node = Node::new(kind);
    node.id = name.into();
    node.name = name.into();
    for (key, value) in props {
        node.props.insert(key.into(), value);
    }
    node
}

fn text(name: &str, content: &str) -> Node {
    node("text", name, [("text", content.into())])
}

fn button(label: &str, actions: Vec<Action>) -> Node {
    let name = label.to_lowercase().replace(' ', "_");
    let mut node = node("button", &name, [("label", label.into())]);
    node.events.insert("click".into(), actions);
    node
}

fn field(name: &str, label: &str) -> Node {
    node("text_field", name, [("label", label.into())])
}

fn message(content: &str) -> Action {
    Step::ShowMessage {
        text: content.into(),
        tone: Tone::Info,
    }
    .into()
}

fn set(variable: &str, value: Value) -> Action {
    Step::SetVariable {
        variable: variable.into(),
        value,
    }
    .into()
}

fn project(children: Vec<Node>) -> Project {
    let mut project = Project::new("Test");
    let mut page = Page::new("home", "Home");
    page.root.children = children;
    project.pages = vec![page];
    project.start_page = "home".into();
    project
}

fn person(name: &str, age: f64) -> Value {
    Value::record([("name", Value::text(name)), ("age", Value::Number(age))])
}

fn people() -> DataSource {
    let mut rows = Vec::new();
    for (index, (name, age)) in [("Ana", 31.0), ("Ben", 25.0), ("Chen", 47.0)]
        .into_iter()
        .enumerate()
    {
        let mut row = person(name, age).as_record().unwrap().clone();
        row.insert("id".into(), (index as f64 + 1.0).into());
        rows.push(row);
    }
    let mut source = DataSource::new(
        "people",
        SourceKind::Sample(SampleSource {
            rows,
            ..Default::default()
        }),
    );
    source.key_field = "id".into();
    source
}

#[test]
fn formulas_follow_what_is_entered() {
    let mut hidden = text("late", "Many letters");
    hidden.visible_when = Some(Formula::new("LEN(name.value) > 3"));
    let mut greet = button("Greet", vec![message("Hi {name.value}")]);
    greet.enabled_when = Some(Formula::new("NOT(EMPTY(name.value))"));
    let mut amount = node("number_field", "amount", [("label", "Amount".into())]);
    amount.props.insert("max".into(), 10.0.into());
    let mut saved = field("saved", "Saved");
    saved.props.insert("save_to".into(), "note".into());
    let mut project = project(vec![
        field("name", "Name"),
        text("hello", "Hello {UPPER(name.value)}!"),
        hidden,
        greet,
        amount,
        text("double", "Double: {amount.value * 2}"),
        node("checkbox", "agree", [("label", "I agree".into())]),
        node("switch", "loud", [("label", "Loud".into())]),
        text("both", "{agree.value} {loud.value}"),
        saved,
        text("note_text", "Note: {note}"),
    ]);
    project.variables = vec![Variable::new("note", VariableKind::Text)];
    let mut window = Window::new(project);
    window.expect("Hello !").expect_not("Many letters");
    window.click("Greet").expect_not("Hi ");
    window.enter("Name", "Dewi");
    window.expect("Hello DEWI!").expect("Many letters");
    window.click("Greet").expect("Hi Dewi");
    window.enter("Amount", "4").expect("Double: 8");
    window.click("I agree").click("Loud").expect("Yes Yes");
    window.enter("Saved", "milk").expect("Note: milk");
    window.enter("Name", "Al").expect_not("Many letters");
}

#[test]
fn typing_builds_only_what_shows_it() {
    let mut children: Vec<Node> = (0..40)
        .map(|index| text(&format!("text_{index}"), "Nothing new"))
        .collect();
    children.insert(0, field("name", "Name"));
    children.insert(1, text("echo", "You wrote {name.value}"));
    let mut window = Window::new(project(children));
    window.click("Name");
    window.ui.type_text("a");
    let built: usize = (0..5).map(|_| window.ui.frame().rebuilt).sum();
    window.expect("You wrote a");
    assert!(built > 0 && built <= 6, "{built} components were built");
}

#[test]
fn messages_conditions_questions_and_errors() {
    let question = Step::Confirm {
        title: "Really?".into(),
        text: "Think about it.".into(),
        confirm_label: "Yes".into(),
        cancel_label: "No".into(),
        danger: false,
        then: vec![set("answer", "agreed".into())],
        otherwise: vec![set("answer", "refused".into())],
    };
    let condition = Step::If {
        when: Formula::new("count > 1"),
        then: vec![message("More than one")],
        otherwise: vec![message("Not yet")],
    };
    let broken = Action::new(Step::DeleteRecord {
        source: "people".into(),
        key: 99.0.into(),
    });
    let mut project = project(vec![
        text("state", "Answer: {answer}, count: {count}"),
        button("Ask", vec![question.into(), message("After the question")]),
        button(
            "Add",
            vec![set("count", Value::formula("count + 1")), condition.into()],
        ),
        button("Break", vec![broken.clone(), message("Never shown")]),
        button(
            "Rescue",
            vec![
                broken.or_else(vec![message("Rescued: {result}")]),
                message("Never shown"),
            ],
        ),
    ]);
    project.sources = vec![people()];
    project.variables = vec![
        Variable::new("answer", VariableKind::Text),
        Variable::new("count", VariableKind::Number),
    ];
    let mut window = Window::new(project);
    window.click("Ask").expect("Think about it.");
    window.expect_not("After the question");
    window.click("Yes").expect("Answer: agreed");
    window
        .expect("After the question")
        .expect_not("Think about");
    window.click("Ask").click("No").expect("Answer: refused");
    // The Escape key is a no, too.
    window.click("Ask").click("Yes").expect("Answer: agreed");
    window.click("Ask");
    window.ui.key(NamedKey::Escape);
    window.rest().expect("Answer: refused");
    window.click("Add").expect("Not yet").expect("count: 1");
    window
        .click("Add")
        .expect("More than one")
        .expect("count: 2");
    window.click("Break").expect("does not exist any more");
    window.click("Rescue").expect("Rescued: ");
    window.expect_not("Never shown");
}

#[test]
fn a_dialog_switches_off_the_page_behind_it() {
    let mut dialog = node("dialog", "box", [("title", "Your name".into())]);
    dialog.children = vec![field("inner", "Inner"), button("Done", Vec::new())];
    dialog.events.insert("open".into(), vec![message("Opened")]);
    dialog
        .events
        .insert("close".into(), vec![message("Closed")]);
    let done = dialog.children[1].events.get_mut("click").unwrap();
    done.push(Step::CloseDialog { dialog: None }.into());
    let open = Step::OpenDialog {
        dialog: "box".into(),
    };
    let project = project(vec![
        field("outer", "Outer"),
        button("Open", vec![open.into()]),
        dialog,
    ]);
    let mut window = Window::new(project);
    window.click("Open").expect("Inner").expect("Opened");
    // However often Tab is pressed, it stays in the dialog.
    for _ in 0..6 {
        window.ui.tab();
        window.ui.advance(5);
        let tree = window.ui.access_tree();
        let focus = tree.get(tree.focus()).unwrap();
        assert_ne!(focus.node.label.as_deref(), Some("Outer"));
        assert_ne!(focus.node.label.as_deref(), Some("Open"));
    }
    window.enter("Inner", "x");
    window.click("Done").expect("Closed").expect_not("Inner");
    window.click("Open").expect("Inner");
    window.ui.key(NamedKey::Escape);
    window.rest().expect_not("Inner");
}

#[test]
fn pages_and_going_back() {
    let go = |page: &str| -> Action { Step::GoToPage { page: page.into() }.into() };
    let mut project = project(vec![
        text("one", "First page"),
        button("Next", vec![go("second")]),
        button("Lost", vec![go("nowhere")]),
    ]);
    let mut second = Page::new("second", "Second");
    second.root.children = vec![
        text("two", "Second page, opened {opened} times"),
        button("Return", vec![Step::GoBack.into()]),
    ];
    second.on_open = vec![set("opened", Value::formula("opened + 1"))];
    project.pages.push(second);
    // A page that sends people on for ever must not hang the window.
    let mut circle = Page::new("circle", "Circle");
    circle.on_open = vec![go("circle_2")];
    let mut other = Page::new("circle_2", "Circle 2");
    other.on_open = vec![go("circle")];
    project.pages.push(circle);
    project.pages.push(other);
    project.variables = vec![Variable::new("opened", VariableKind::Number)];
    let mut window = Window::new(project);
    window.click("Next").expect("opened 1 times");
    window.click("Return").expect("First page");
    window.click("Next").expect("opened 2 times");
    window.click("Return").click("Lost");
    window.expect("First page");
    window.click("Circle");
    window.click("Home").expect("First page");
}

#[test]
fn records_of_a_sample_source() {
    let selected = || Value::formula("people.selected.id");
    let fields = |age: &str| -> BTreeMap<String, Value> {
        [
            ("name".to_string(), Value::formula("name.value")),
            ("age".to_string(), Value::formula(age)),
        ]
        .into()
    };
    let mut project = project(vec![
        text("sum", "{people.count} people, {SUM(people.rows.age)} years"),
        text("chosen", "Chosen: {people.selected.name}"),
        field("name", "Name"),
        button(
            "Create",
            vec![
                Step::CreateRecord {
                    source: "people".into(),
                    values: fields("50"),
                }
                .into(),
                message("Got number {result.id}"),
            ],
        ),
        button(
            "Change",
            vec![Step::UpdateRecord {
                source: "people".into(),
                key: selected(),
                values: fields("people.selected.age + 1"),
            }
            .into()],
        ),
        button(
            "Remove",
            vec![Step::DeleteRecord {
                source: "people".into(),
                key: selected(),
            }
            .into()],
        ),
        button(
            "Pick the first",
            vec![Step::SelectRecord {
                source: "people".into(),
                record: Value::formula("FIRST(people.rows)"),
            }
            .into()],
        ),
        button(
            "Refresh",
            vec![Step::Refresh {
                source: "people".into(),
            }
            .into()],
        ),
        node(
            "table",
            "grid",
            [
                ("source", "people".into()),
                ("sort_by", "age".into()),
                ("descending", true.into()),
                ("filter", Value::formula("item.age > 20")),
            ],
        ),
        text("shown", "Rows in the table: {grid.count}"),
    ]);
    project.sources = vec![people()];
    let mut window = Window::new(project);
    window
        .expect("3 people, 103 years")
        .expect("Rows in the table: 3");
    window.enter("Name", "Dewi").click("Create");
    window.expect("Got number 4").expect("4 people, 153 years");
    window.click("Chen").expect("Chosen: Chen");
    window.enter("Name", "Wei").click("Change");
    window.expect("154 years").expect("Chosen: Wei");
    window.click("Remove").expect("3 people, 106 years");
    window.expect("Chosen: ").expect_not("Chosen: Wei");
    window.click("Pick the first").expect("Chosen: Ana");
    window.click("Refresh").expect("3 people");
}

#[test]
fn a_form_is_checked_and_emptied() {
    let mut form = node("card", "form", []);
    let mut name = field("name", "Name");
    name.props.insert("required".into(), true.into());
    let mut code = field("code", "Code");
    code.props
        .insert("valid_when".into(), Value::formula("LEN(code.value) = 4"));
    code.props
        .insert("invalid_message".into(), "Four letters, please.".into());
    let mail = node(
        "text_field",
        "mail",
        [("label", "Mail".into()), ("mode", "email".into())],
    );
    let amount = node(
        "number_field",
        "amount",
        [
            ("label", "Amount".into()),
            ("max", 10.0.into()),
            ("value", Value::Empty),
        ],
    );
    form.children = vec![name, code, mail, amount];
    let only = |form: &str| Some(form.to_string());
    let project = project(vec![
        form,
        button(
            "Send",
            vec![
                Step::ValidateForm { form: only("form") }.into(),
                message("Sent"),
            ],
        ),
        button("Empty", vec![Step::ClearForm { form: only("form") }.into()]),
    ]);
    let mut window = Window::new(project);
    window
        .click("Send")
        .expect("Fill this in.")
        .expect_not("Sent");
    window
        .enter("Name", "Dewi")
        .enter("Code", "abc")
        .click("Send");
    window.expect("Four letters, please.").expect_not("Sent");
    window
        .enter("Code", "abcd")
        .enter("Mail", "nobody")
        .click("Send");
    window.expect("Enter an email address.");
    window.enter("Mail", "a@example.com").enter("Amount", "12");
    window.click("Send").expect("Enter 10 or less.");
    window.enter("Amount", "7").click("Send").expect("Sent");
    window
        .click("Empty")
        .expect_not("a@example.com")
        .expect_not("abcd");
}

#[test]
fn choosing_from_popups() {
    let options = || Value::List(vec!["Red".into(), "Green".into(), "Blue".into()]);
    let mut menu = node(
        "menu_button",
        "more",
        [("label", "More".into()), ("items", options())],
    );
    menu.events
        .insert("select".into(), vec![message("Menu: {more.value}")]);
    let mut select = node(
        "select",
        "color",
        [("label", "Color".into()), ("options", options())],
    );
    select
        .events
        .insert("change".into(), vec![message("Changed to {color.value}")]);
    let project = project(vec![
        select,
        node(
            "combo_box",
            "city",
            [
                ("label", "City".into()),
                (
                    "options",
                    Value::List(vec!["Bandung".into(), "Berlin".into()]),
                ),
            ],
        ),
        node(
            "date_picker",
            "day",
            [("label", "Day".into()), ("value", "2024-02-10".into())],
        ),
        menu,
        node(
            "radio",
            "size",
            [
                ("label", "Size".into()),
                ("options", Value::List(vec!["Small".into(), "Large".into()])),
            ],
        ),
        text(
            "all",
            "[{color.value}|{city.value}|{day.value}|{size.value}]",
        ),
    ]);
    let mut window = Window::new(project);
    window.click("Color");
    window.picture("popup-select");
    window
        .click_last("Green")
        .expect("[Green|")
        .expect("Changed to Green");
    window.click("More").click_last("Blue").expect("Menu: Blue");
    window.click("City");
    window.ui.type_text("ber");
    window.rest();
    window.picture("popup-combo");
    window.click_last("Berlin").expect("|Berlin|");
    window.enter("City", "Atlantis").expect("[Green||");
    window.click("Day");
    window.picture("popup-date");
    window
        .click_last("February 14, 2024")
        .expect("|2024-02-14|");
    window.click("Large").expect("|Large]");
}

#[test]
fn a_list_repeats_its_components_for_every_row() {
    let mut list = node("list", "cards", [("source", "people".into())]);
    list.children = vec![
        text("who", "{item.name} is {item.age}"),
        field("remark", "Remark"),
        button("Greet", vec![message("Hello {item.name}: {remark.value}")]),
    ];
    list.events
        .insert("select".into(), vec![message("Selected {item.name}")]);
    let mut project = project(vec![list, text("chosen", "Chosen: {people.selected.name}")]);
    project.sources = vec![people()];
    let mut window = Window::new(project);
    window.expect("Ana is 31").expect("Ben is 25");
    window.click("Ben is 25");
    window.expect("Chosen: Ben").expect("Selected Ben");
    // Every row has inputs of its own.
    window.enter("Remark", "third").click_last("Greet");
    window.expect("Hello Chen: third").expect_not("Hello Ben");
}

#[test]
fn a_table_with_parts_and_a_click_on_a_title() {
    let mut project = project(vec![node(
        "table",
        "grid",
        [("source", "people".into()), ("page_size", 2.0.into())],
    )]);
    project.sources = vec![people()];
    let mut window = Window::new(project);
    window.expect("Ana").expect("Ben").expect_not("Chen");
    window
        .click("Age")
        .expect("Ben")
        .expect("Ana")
        .expect_not("Chen");
    window.click("Age").expect("Chen").expect_not("Ben");
}

#[test]
fn links_open_only_what_is_safe() {
    let opened: Rc<RefCell<Vec<String>>> = Rc::default();
    let log = opened.clone();
    let services = Services {
        open_link: Rc::new(move |url| {
            log.borrow_mut().push(url.to_string());
            Ok(())
        }),
        ..Services::in_memory()
    };
    let link = |url: &str| -> Action { Step::OpenLink { url: url.into() }.into() };
    let project = project(vec![
        button("Web", vec![link("https://example.com/a?b=c")]),
        button("Mail", vec![link("mailto:ana@example.com")]),
        button("File", vec![link("file:///etc/passwd")]),
        button("Script", vec![link("javascript:alert(1)")]),
        node(
            "link",
            "more",
            [
                ("text", "Read more".into()),
                ("url", "http://example.com".into()),
            ],
        ),
    ]);
    let mut window = Window::with(project, services);
    for label in ["Web", "Mail", "File", "Script", "Read more"] {
        window.click(label);
    }
    assert_eq!(
        *opened.borrow(),
        [
            "https://example.com/a?b=c",
            "mailto:ana@example.com",
            "http://example.com"
        ]
    );
}

/// File dialogs that answer at once.
struct Chosen {
    folder: PathBuf,
    asked: RefCell<Vec<String>>,
}

impl FileDialogs for Chosen {
    fn open(&self, ask: OpenAsk, answered: Answered) {
        self.asked
            .borrow_mut()
            .push(format!("open {:?}", ask.extensions));
        answered(self.folder.join("in.png"));
    }

    fn save(&self, ask: SaveAsk, answered: Answered) {
        self.asked
            .borrow_mut()
            .push(format!("save {}", ask.file_name));
        answered(self.folder.join("out"));
    }
}

/// A folder of its own for one test, removed at the end.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        let name = format!("studio-runtime-{}-{count}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&folder).unwrap();
        Self(folder)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn files_are_chosen_and_saved() {
    let folder = Folder::new();
    let files = Rc::new(Chosen {
        folder: folder.0.clone(),
        asked: RefCell::default(),
    });
    let services = Services {
        files: Some(files.clone()),
        ..Services::in_memory()
    };
    let save = |content: Value, format| -> Action {
        Step::SaveFile {
            name: "../../People {people.count}".into(),
            content,
            format,
        }
        .into()
    };
    let mut project = project(vec![
        node(
            "file_picker",
            "file",
            [
                ("label", "Picture".into()),
                ("button_label", "Choose a file".into()),
                ("extensions", Value::List(vec!["png".into()])),
            ],
        ),
        text("name", "File: {file.file_name}"),
        button(
            "Export",
            vec![
                save(Value::formula("people.rows"), FileFormat::Csv),
                message("Exported"),
            ],
        ),
    ]);
    project.sources = vec![people()];
    let mut window = Window::with(project, services);
    window.click("Choose a file").expect("File: in.png");
    window.click("Export").expect("Exported");
    let asked = files.asked.borrow();
    assert_eq!(asked[0], "open [\"png\"]");
    // A name is a name and never a way to another folder.
    assert!(
        asked[1].contains("People 3") && !asked[1].contains('/'),
        "{asked:?}"
    );
    let written = std::fs::read_to_string(folder.0.join("out")).unwrap();
    assert!(
        written.contains("Chen") && written.contains("47"),
        "{written}"
    );
}

#[test]
fn tables_and_variables_are_there_the_next_time() {
    let folder = Folder::new();
    let services = |data: &Path| Services {
        data: Some(data.to_path_buf()),
        ..Services::in_memory()
    };
    let mut notes = DataSource::new(
        "notes",
        SourceKind::Table(TableSource {
            table: "notes".into(),
            ..Default::default()
        }),
    );
    notes.fields = vec![Field::new("name", "Name", VariableKind::Text)];
    let mut remembered = Variable::new("last", VariableKind::Text);
    remembered.remember = true;
    let mut make = project(vec![
        field("name", "Name"),
        button(
            "Keep",
            vec![
                Step::CreateRecord {
                    source: "notes".into(),
                    values: [("name".to_string(), Value::formula("name.value"))].into(),
                }
                .into(),
                set("last", Value::formula("name.value")),
                set("gone", Value::formula("name.value")),
            ],
        ),
        text("state", "{notes.count} notes, last {last}, gone {gone}."),
        node("table", "grid", [("source", "notes".into())]),
    ]);
    make.sources = vec![notes];
    make.variables = vec![remembered, Variable::new("gone", VariableKind::Text)];

    let quote = "O'Brien\"; DROP TABLE notes; --";
    let mut window = Window::with(make.clone(), services(&folder.0));
    window.enter("Name", quote).click("Keep");
    window.expect("1 notes");
    drop(window);

    // The next version of the application has one more field.
    let source = &mut make.sources[0];
    source
        .fields
        .push(Field::new("age", "Age", VariableKind::Number));
    let window = Window::with(make, services(&folder.0));
    window.expect("1 notes, last O'Brien");
    window.expect("gone .").expect("Age");
    // The text of the window is written with escaped quotes.
    window.expect(&quote.replace('"', "\\\""));
}

#[test]
fn a_newer_request_replaces_an_older_one() {
    let count = Arc::new(AtomicUsize::new(0));
    let server = Server::new(move |_| {
        let number = count.fetch_add(1, Ordering::SeqCst);
        let answer = Answer::json(
            200,
            json!([{ "id": 1, "name": format!("Answer {number}") }]),
        );
        // The first one is the slowest.
        answer.after(Duration::from_millis(if number == 0 { 700 } else { 10 }))
    });
    let mut project = project(vec![
        text("names", "Now: {FIRST(slow.rows).name}"),
        button(
            "Again",
            vec![Step::Refresh {
                source: "slow".into(),
            }
            .into()],
        ),
    ]);
    project.sources = vec![DataSource::new(
        "slow",
        SourceKind::Rest(RestSource {
            base_url: server.url.clone(),
            headers: Vec::new(),
            operations: vec![Operation::new("List", Purpose::List, Method::Get, "/")],
            extra: Default::default(),
        }),
    )];
    let mut window = Window {
        ui: common::simulator(project, Services::in_memory()),
    };
    window.ui.advance(3);
    // Wait until the first request is at the service.
    while server.seen().is_empty() {
        std::thread::sleep(Duration::from_millis(5));
    }
    window.ui.click_label("Again");
    window.rest();
    std::thread::sleep(Duration::from_millis(800));
    window.rest().expect("Now: Answer 1").expect_not("Answer 0");
}

#[test]
fn an_operation_is_called_with_its_input() {
    let server = Server::new(|request| {
        Answer::json(
            200,
            json!({ "total": request.json()["a"], "path": request.path }),
        )
    });
    let mut add = Operation::new("Add", Purpose::Other, Method::Post, "/add/{input.a}");
    add.body = Value::record([("a", Value::formula("input.a"))]);
    let call = Action {
        step: Step::CallSource {
            source: "sums".into(),
            operation: "Add".into(),
            input: [("a".to_string(), Value::formula("amount.value"))].into(),
        },
        ..Action::new(Step::GoBack)
    };
    let mut project = project(vec![
        node("number_field", "amount", [("label", "Amount".into())]),
        button(
            "Call",
            vec![call, message("Answer {result.total} from {result.path}")],
        ),
    ]);
    project.sources = vec![DataSource::new(
        "sums",
        SourceKind::Rest(RestSource {
            base_url: server.url.clone(),
            headers: Vec::new(),
            operations: vec![add],
            extra: Default::default(),
        }),
    )];
    let mut window = Window::new(project);
    window.enter("Amount", "5").click("Call");
    window.expect("Answer 5 from /add/5");
}
