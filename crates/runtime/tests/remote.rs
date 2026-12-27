//! What the Studio and the player tell each other, changes while an
//! application runs, and other languages.

mod common;

use std::cell::RefCell;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::rc::Rc;

use common::{load, Window};
use studio_model::action::Step;
use studio_model::source::{DataSource, SampleSource, SourceKind};
use studio_model::{
    store, Language, Node, Page, Project, Record, Tone, Value, Variable, VariableKind,
};
use studio_runtime::watch::Happening;
use studio_runtime::{Services, Session};

fn node(kind: &str, id: &str, props: &[(&str, Value)]) -> Node {
    let mut node = Node::new(kind);
    (node.id, node.name) = (id.into(), id.into());
    for (key, value) in props {
        node.props.insert((*key).into(), value.clone());
    }
    node
}

fn shop() -> Project {
    let mut project = Project::new("Shop");
    let mut save = node("button", "save", &[("label", Value::text("Save"))]);
    save.events.insert(
        "click".into(),
        vec![
            Step::SetVariable {
                variable: "count".into(),
                value: Value::formula("count + 1"),
            }
            .into(),
            Step::ShowMessage {
                text: Value::text("Saved {FORMAT(1234.5, \"#,##0.00\")}"),
                tone: Tone::Success,
            }
            .into(),
        ],
    );
    let mut speak = node("button", "speak", &[("label", Value::text("Indonesian"))]);
    speak.events.insert(
        "click".into(),
        vec![Step::SetLanguage {
            language: Value::text("id"),
        }
        .into()],
    );
    project.pages[0].root.children = vec![
        node("text_field", "who", &[("label", Value::text("Name"))]),
        node(
            "radio",
            "state",
            &[
                ("label", Value::text("State")),
                (
                    "options",
                    Value::List(vec![Value::text("Paid"), Value::text("Open")]),
                ),
            ],
        ),
        node(
            "text",
            "seen",
            &[(
                "text",
                Value::text("Hello {who.value}, {count} {state.value} {language}"),
            )],
        ),
        save,
        speak,
    ];
    let mut count = Variable::new("count", VariableKind::Number);
    count.initial = Value::Number(0.0);
    project.variables.push(count);
    let mut row = Record::new();
    row.insert("name".into(), Value::text("Ana"));
    let mut people = DataSource::new(
        "people",
        SourceKind::Sample(SampleSource {
            rows: vec![row],
            ..SampleSource::default()
        }),
    );
    people.key_field = "name".into();
    project.sources.push(people);
    let mut indonesian = Language::new("id");
    for (from, to) in [
        ("Save", "Simpan"),
        ("Name", "Nama"),
        ("Paid", "Lunas"),
        (
            "Hello {who.value}, {count} {state.value} {language}",
            "Halo {who.value}, {count} {state.value} {language}",
        ),
        (
            "Saved {FORMAT(1234.5, \"#,##0.00\")}",
            "Tersimpan {FORMAT(1234.5, \"#,##0.00\")}",
        ),
    ] {
        indonesian.texts.insert(from.into(), to.into());
    }
    project.languages.others.push(indonesian);
    project
}

fn watched(project: Project) -> (Window, Rc<RefCell<Vec<Happening>>>) {
    let told: Rc<RefCell<Vec<Happening>>> = Rc::default();
    let own = told.clone();
    let services = Services {
        watch: Some(Rc::new(move |one| own.borrow_mut().push(one.clone()))),
        ..Services::in_memory()
    };
    (Window::with(project, services), told)
}

#[test]
fn everything_that_happens_is_told_without_what_was_entered() {
    let (mut window, told) = watched(shop());
    window.enter("Name", "secret text").click("Save");
    let told = told.borrow();
    assert_eq!(told[0], Happening::Page { id: "home".into() });
    let lines: Vec<String> = told.iter().map(Happening::line).collect();
    let all = lines.join("\n");
    assert!(
        all.contains(r#""event":"action""#) && all.contains(r#""node":"save""#),
        "{all}"
    );
    assert!(all.contains("Saved 1,234.50"), "{all}");
    assert!(!all.contains("secret text"), "{all}");
}

#[test]
fn a_changed_project_keeps_what_people_did() {
    let mut window = Window::new(shop());
    window
        .enter("Name", "Budi")
        .click("Save")
        .expect("Hello Budi, 1");
    let session = window.ui.ui().env::<Session>().unwrap();

    let mut changed = shop();
    changed.pages[0].root.children[3]
        .props
        .insert("label".into(), Value::text("Keep"));
    changed.pages.push(Page::new("more", "More"));
    changed
        .variables
        .push(Variable::new("new_one", VariableKind::Text));
    session.set_project(load(changed.clone()));
    window.rest();
    window
        .expect("Hello Budi, 1")
        .expect("Keep")
        .expect_not("\"Save\"");
    assert_eq!(session.read_variable("new_one"), Some(Value::text("")));
    assert_eq!(session.rows("people").len(), 1);

    // Another start value, other rows, and the page somebody is on is gone.
    session.open_page("more").unwrap();
    window.rest();
    changed.pages.pop();
    changed.variables[0].initial = Value::Number(7.0);
    changed.variables.pop();
    let SourceKind::Sample(sample) = &mut changed.sources[0].kind else {
        unreachable!()
    };
    sample.rows.clear();
    session.set_project(load(changed.clone()));
    window.rest();
    window.expect("Hello Budi, 7");
    assert_eq!(session.current_page(), "home");
    assert!(session.rows("people").is_empty());
    assert_eq!(session.read_variable("new_one"), None);

    // Another component with the same id starts empty.
    changed.pages[0].root.children[0] = node("text_area", "who", &[("label", Value::text("Name"))]);
    session.set_project(load(changed));
    window.rest();
    window.expect("Hello , 7");
}

#[test]
fn an_application_speaks_another_language() {
    let (mut window, told) = watched(shop());
    window
        .enter("Name", "Budi")
        .click("Paid")
        .expect("Hello Budi, 0 Paid en");
    window.click("Indonesian");
    window
        .expect("Halo Budi, 0 Paid id")
        .expect("Lunas")
        .expect("Nama")
        .expect_not("“Paid”");
    window.click("Simpan");
    let all: Vec<String> = told.borrow().iter().map(Happening::line).collect();
    assert!(all.join("\n").contains("Tersimpan 1.234,50"), "{all:?}");
}

#[test]
fn the_language_of_the_computer_comes_first_and_a_choice_is_kept() {
    let folder = common_folder("language");
    let services = || Services {
        language: "id-ID".into(),
        data: Some(folder.clone()),
        ..Services::in_memory()
    };
    Window::with(shop(), services()).expect("Halo ");

    let mut english = services();
    english.language = "en-US".into();
    let mut window = Window::with(shop(), english.clone());
    window.expect("Hello ");
    window.click("Indonesian").expect("Halo ");
    drop(window);
    Window::with(shop(), english).expect("Halo ");
    std::fs::remove_dir_all(&folder).unwrap();
}

/// A folder of this test only.
fn common_folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("silka-remote-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

#[test]
fn the_player_works_without_a_window() {
    let folder = common_folder("player");
    let project = folder.join("shop");
    store::save(&shop(), &project).unwrap();
    let mut player = Command::new(env!("CARGO_BIN_EXE_silka-player"))
        .arg(&project)
        .arg("--headless")
        .env("LANG", "C")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = player.stdin.take().unwrap();
    let mut answers = BufReader::new(player.stdout.take().unwrap()).lines();
    let hello = answers.next().unwrap().unwrap();
    assert_eq!(
        hello,
        r#"silka-run {"event":"hello","version":1,"reload":true}"#
    );
    // The answer to a command, past everything the application did meanwhile.
    let mut tell = |line: &str| {
        writeln!(input, "{line}").unwrap();
        loop {
            let answer = answers.next().unwrap().unwrap();
            let last = ["done", "failed", "look"]
                .iter()
                .any(|event| answer.contains(&format!(r#"{{"event":"{event}""#)));
            if last {
                return answer;
            }
        }
    };
    for line in [
        r#"{"do": "fill", "label": "Name", "text": "Budi"}"#,
        r#"{"do": "click", "label": "Save"}"#,
        r#"{"do": "wait", "text": "Hello Budi, 1", "seconds": 5}"#,
    ] {
        assert!(tell(line).contains("done"), "{line}");
    }
    let mut changed = shop();
    changed.pages[0].root.children[3]
        .props
        .insert("label".into(), Value::text("Keep"));
    store::save(&changed, &project).unwrap();
    for line in [r#"{"do": "reload"}"#, r#"{"do": "click", "label": "Keep"}"#] {
        assert!(tell(line).contains("done"), "{line}");
    }
    assert!(tell(r#"{"do": "look"}"#).contains("Hello Budi, 2"));
    let failed = tell(r#"{"do": "click", "label": "Not there"}"#);
    assert!(
        failed.contains("There is no “Not there” on the screen."),
        "{failed}"
    );
    drop(input);
    assert!(!player.wait().unwrap().success(), "a command failed");
    std::fs::remove_dir_all(&folder).unwrap();
}
