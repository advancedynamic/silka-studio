//! What the export writes, and what it leaves alone.

#[path = "common/build.rs"]
mod build;
mod common;

use std::path::PathBuf;

use build::{exported, files, options, Folder};
use studio_export::{export, ExportError, ExportOptions};
use studio_model::templates::{admin, blank, dashboard, form};
use studio_model::{
    DataSource, Method, Operation, Project, Purpose, QueryItem, RestSource, SourceKind, Value,
    Variable, VariableKind,
};

fn projects() -> Vec<Project> {
    vec![
        blank("Blank"),
        form("Form"),
        dashboard("Dashboard"),
        admin("Admin"),
        common::everything(),
    ]
}

#[test]
fn exporting_twice_gives_the_same_files() {
    for project in projects() {
        let folder = Folder::new("twice");
        let first = exported(&project, &folder, "one");
        exported(&project, &folder, "two");
        let one = files(&folder.join("one"));
        assert!(one == files(&folder.join("two")), "{}", project.name);
        assert!(one.contains_key("src/main.rs") && one.contains_key("README.md"));

        // Once more into the same folder: there is nothing to write.
        let again = exported(&project, &folder, "one");
        assert_eq!(again.written, Vec::<PathBuf>::new(), "{}", project.name);
        assert_eq!(again.unchanged.len() + 1, first.written.len());
        assert!(again.kept.is_empty() && again.obsolete.is_empty());
        assert!(one == files(&folder.join("one")), "{}", project.name);
    }
}

#[test]
fn the_functions_of_the_developer_survive() {
    let folder = Folder::new("custom");
    exported(&form("Form"), &folder, "out");
    let custom = folder.join("out/src/custom.rs");
    std::fs::write(&custom, "pub fn mine() {}\n").unwrap();
    let mut options = options();
    options.overwrite_changed = true;
    export(
        &form("Form"),
        &folder.join("project"),
        &folder.join("out"),
        &options,
    )
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(&custom).unwrap(),
        "pub fn mine() {}\n"
    );
}

#[test]
fn a_changed_file_is_kept_and_reported() {
    let folder = Folder::new("changed");
    exported(&form("Form"), &folder, "out");
    let page = folder.join("out/src/pages/feedback.rs");
    let made = std::fs::read_to_string(&page).unwrap();
    assert!(made.starts_with("// Made by Silka Studio."));
    let mine = format!("{made}\n// Mine.\n");
    std::fs::write(&page, &mine).unwrap();

    // Again and again, also when the project itself is another one.
    let mut project = form("Form");
    project.pages[1].name = "Replies".into();
    for project in [&form("Form"), &project, &project] {
        let report = exported(project, &folder, "out");
        assert_eq!(report.kept, [PathBuf::from("src/pages/feedback.rs")]);
        assert_eq!(std::fs::read_to_string(&page).unwrap(), mine);
    }
    let report = exported(&project, &folder, "out");
    assert_eq!(report.obsolete, [PathBuf::from("src/pages/answers.rs")]);
    assert!(folder.join("out/src/pages/answers.rs").exists());

    let all = ExportOptions {
        overwrite_changed: true,
        ..options()
    };
    let report = export(
        &form("Form"),
        &folder.join("project"),
        &folder.join("out"),
        &all,
    )
    .unwrap();
    assert!(report.kept.is_empty());
    assert_eq!(std::fs::read_to_string(&page).unwrap(), made);
}

#[test]
fn another_layout_is_not_a_change() {
    let folder = Folder::new("layout");
    exported(&blank("Blank"), &folder, "out");
    let file = folder.join("out/src/app.rs");
    let made = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, made.replace('\n', "\r\n").replace("    ", "\t")).unwrap();
    let report = exported(&blank("Blank"), &folder, "out");
    assert!(report.kept.is_empty());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), made);
}

#[test]
fn a_folder_with_other_files_is_refused() {
    let folder = Folder::new("refused");
    std::fs::create_dir_all(folder.join("out")).unwrap();
    std::fs::write(folder.join("out/notes.txt"), "mine").unwrap();
    let result = |out: &str| {
        export(
            &blank("Blank"),
            &folder.join("project"),
            &folder.join(out),
            &options(),
        )
    };
    assert!(matches!(result("out"), Err(ExportError::NotEmpty(_))));
    assert_eq!(files(&folder.join("out")).len(), 1);
    std::fs::create_dir_all(folder.join("project")).unwrap();
    assert!(matches!(result("project"), Err(ExportError::SameFolder(_))));
    assert!(matches!(
        result("project/app"),
        Err(ExportError::SameFolder(_))
    ));
    let mut broken = blank("Blank");
    broken.pages.clear();
    let result = export(
        &broken,
        &folder.join("project"),
        &folder.join("new"),
        &options(),
    );
    assert!(matches!(result, Err(ExportError::Invalid(_))));
    assert!(!folder.join("new").exists());
}

#[test]
fn no_secret_is_written() {
    let mut project = common::everything();
    let secret = "ghp_0123456789abcdefghij";
    let mut key = Variable::new("api_key", VariableKind::Text);
    key.initial = "do-not-export-me".into();
    project.variables.push(key);
    let mut key = Variable::new("access_token", VariableKind::Text);
    key.initial = Value::formula("\"do-not-export-me\"");
    project.variables.push(key);
    let mut key = Variable::new("greeting", VariableKind::Text);
    key.initial = Value::formula(format!("\"{secret}\" & \"!\""));
    project.variables.push(key);
    let mut settings = Variable::new("settings", VariableKind::Record);
    settings.initial = Value::record([("password", "do-not-export-me")]);
    project.variables.push(settings);

    let sample = studio_model::SampleSource {
        rows: vec![
            [
                ("id".into(), 1.0.into()),
                ("password".into(), "do-not-export-me".into()),
            ]
            .into(),
            [("id".into(), 2.0.into()), ("note".into(), secret.into())].into(),
        ],
        ..Default::default()
    };
    project.sources.push(DataSource::new(
        "rows_with_secrets",
        SourceKind::Sample(sample),
    ));
    let mut calls = RestSource {
        base_url: "https://api.example.com/?api_key=do-not-export-me".into(),
        ..RestSource::default()
    };
    let mut call = Operation::new(
        "list",
        Purpose::List,
        Method::Get,
        "/a?token=do-not-export-me",
    );
    call.query
        .push(QueryItem::new("api_key", "do-not-export-me"));
    call.query.push(QueryItem::new("q", secret));
    calls.operations.push(call);
    let body = Value::record([
        ("password", Value::text("do-not-export-me")),
        ("nested", Value::record([("text", Value::text(secret))])),
        ("later", Value::formula(format!("\"{secret}\""))),
    ]);
    calls
        .operations
        .push(Operation::new("send", Purpose::Create, Method::Post, "/a").body(body));
    project.sources.push(DataSource::new(
        "calls_with_secrets",
        SourceKind::Rest(calls),
    ));
    let mut password = common::node("text_field", "hidden", &[("mode", "password".into())]);
    password
        .props
        .insert("value".into(), "do-not-export-me".into());
    let shown = common::node(
        "text",
        "shown",
        &[("text", format!("Use {secret} here").into())],
    );
    let mut inside = common::node("button", "sends", &[("label", "Send".into())]);
    let formula = Value::formula(format!("\"{secret}\" & title"));
    let input = [
        ("password".to_string(), Value::text("do-not-export-me")),
        ("rest".into(), formula),
    ];
    let step = studio_model::Step::SignIn {
        input: input.into(),
        stay: Value::Empty,
    };
    inside
        .events
        .insert("click".into(), vec![studio_model::Action::new(step)]);
    project.pages[0]
        .root
        .children
        .extend([password, shown, inside]);
    for (at, node) in project.pages[0]
        .root
        .children
        .iter_mut()
        .rev()
        .take(3)
        .enumerate()
    {
        node.id = format!("own-{at}");
    }

    let folder = Folder::new("secrets");
    let report = exported(&project, &folder, "out");
    let mut leaks = Vec::new();
    for (path, content) in files(&folder.join("out")) {
        for line in String::from_utf8_lossy(&content).lines() {
            if line.contains("do-not-export-me") || line.contains(secret) {
                leaks.push(format!("{path}: {line}"));
            }
        }
    }
    assert!(leaks.is_empty(), "{leaks:#?}");
    for place in ["hidden", "shown", "sends", "api_key", "X-Secret-Token"] {
        let told = report
            .todos
            .iter()
            .any(|todo| todo.place.contains(place) || todo.message.contains(place));
        assert!(
            told,
            "nobody says that {place} is empty: {:#?}",
            report.todos
        );
    }
}

#[test]
fn what_is_left_to_do_is_short() {
    let folder = Folder::new("todos");
    for project in &projects()[..4] {
        assert_eq!(
            exported(project, &folder, &project.name).todos,
            [],
            "{}",
            project.name
        );
    }
    let report = exported(&common::everything(), &folder, "everything");
    let mut kinds: Vec<&str> = report
        .todos
        .iter()
        .map(|todo| todo.message.as_str())
        .collect();
    kinds.sort_unstable();
    kinds.dedup();
    let code: Vec<String> = files(&folder.join("everything"))
        .into_iter()
        .filter(|(path, _)| path.ends_with(".rs"))
        .map(|(_, content)| String::from_utf8_lossy(&content).into_owned())
        .collect();
    // A new component or property that the export does not know shows up here.
    let known = [
        "The header “X-Secret-Token” holds a secret. The exported application asks for it instead.",
        "The picture “assets/logo.png” is missing.",
        "“Direction” is a formula. The export uses “horizontal”.",
        "“Direction” is a formula. The export uses “vertical”.",
        "“Kind” is a formula. The export uses “text”.",
    ];
    assert_eq!(kinds, known);
    assert!(code.iter().any(|code| code.contains("// TODO: ")));
    assert!(!code
        .iter()
        .any(|code| code.contains("todo!(") || code.contains("unimplemented!(")));
}

/// Names of every script and with every sign become names Rust accepts.
#[test]
fn difficult_names_become_rust() {
    let project = common::difficult_names();
    let folder = Folder::new("names");
    exported(&project, &folder, "out");
    let pages = files(&folder.join("out"));
    let pages = pages
        .keys()
        .filter(|path| path.starts_with("src/pages/"))
        .count();
    assert_eq!(pages, 1 + project.pages.len());
    for (path, content) in files(&folder.join("out")) {
        if path.ends_with(".rs") {
            let text = String::from_utf8(content).unwrap();
            assert!(syn::parse_file(&text).is_ok(), "{path}\n{text}");
        }
    }
}
