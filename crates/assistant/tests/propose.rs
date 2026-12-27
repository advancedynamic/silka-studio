//! From a request to a proposal, with a service that says what it was told.

mod common;

use common::{Fake, Reply};
use serde_json::json;
use studio_assistant::chat::Cancel;
use studio_assistant::http::{HttpService, Key};
use studio_assistant::{propose, Ask, AssistError, Proposal, Step};
use studio_model::{check, templates, Editor, Node, Project, Severity, SourceKind, Value};

const SUPPLIERS: &str = r#"{"language": "en", "steps": [
{"do": "records_page", "table": "suppliers", "title": "Suppliers", "icon": "user", "filter_by": ["status"]},
{"do": "add_table", "name": "suppliers", "one": "supplier", "fields": [
  {"name": "name", "type": "text", "required": true},
  {"name": "email", "type": "email"},
  {"name": "Credit limit", "type": "money"},
  {"name": "status", "type": "choice", "choices": ["Active", "Paused"], "required": true}],
  "examples": [{"name": "Acme", "email": "a@example.com", "Credit limit": "1,200.50", "status": "Active"}]},
{"do": "add_page", "title": "New supplier", "content": [
  {"is": "form", "source": "suppliers", "title": "New supplier", "go_to": "Suppliers"}]}]}"#;

fn run(fake: &Fake, project: &Project, ask: &Ask) -> Result<(Proposal, Vec<Step>), AssistError> {
    let service = HttpService::new(&fake.address, "small", Key::new("the-key")).unwrap();
    let mut steps = Vec::new();
    let proposal = propose(&service, project, ask, &Cancel::new(), &mut |step| {
        steps.push(step)
    })?;
    Ok((proposal, steps))
}

fn wish(text: &str) -> Ask {
    Ask {
        request: text.into(),
        ..Ask::default()
    }
}

fn find<'a>(project: &'a Project, name: &str) -> &'a Node {
    let mut found = None;
    for page in &project.pages {
        page.root.walk(&mut |node| {
            if node.name == name {
                found = Some(node);
            }
        });
    }
    found.unwrap_or_else(|| panic!("{name}"))
}

fn fine(project: &Project) {
    let problems = check(project);
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn a_description_becomes_an_application() {
    let steps = serde_json::from_str(SUPPLIERS).unwrap();
    let fake = Fake::new(vec![
        Reply::Calls(vec![("change_app", steps)]),
        Reply::Text("Your supplier list is ready.".into()),
    ]);
    let before = templates::blank("Shop");
    let (proposal, steps) = run(&fake, &before, &wish("A supplier list")).unwrap();
    assert_eq!(proposal.summary, "Your supplier list is ready.");
    assert_eq!(fake.count(), 2);
    assert_eq!(proposal.usage.sent, 20);
    let project = &proposal.project;
    fine(project);
    // The empty page of a new project is gone, and the start is right.
    let ids: Vec<&str> = project.pages.iter().map(|page| page.id.as_str()).collect();
    assert_eq!(ids, ["suppliers", "new-supplier"]);
    assert_eq!(project.start_page, "suppliers");
    let source = project.source("suppliers").unwrap();
    assert!(matches!(source.kind, SourceKind::Table(_)));
    assert_eq!(source.sample_rows[0]["credit_limit"], Value::Number(1200.5));
    // The records page knows the choices, and can be filtered by them.
    let input = find(project, "status_input");
    assert_eq!(input.kind, "select");
    assert_eq!(input.prop("options").as_list().unwrap().len(), 2);
    assert_eq!(
        find(project, "status_filter")
            .prop("options")
            .as_list()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        find(project, "new_button").prop("label"),
        "New supplier".into()
    );
    assert_eq!(
        proposal.changes,
        [
            "Starts with the page “Suppliers”",
            "New table “Suppliers” with Name, Email, Credit limit and Status",
            "New page “Suppliers” with dialog and table",
            "New page “New supplier”",
            "Removes the empty page “Home”"
        ]
    );
    assert!(proposal.outside.is_empty() && proposal.problems.is_empty());
    assert!(steps.contains(&Step::Thinking));
    assert!(steps.contains(&Step::Writing(Some("Suppliers".into()))));
    assert!(steps.contains(&Step::Done("Added the page “New supplier”".into())));
    // Accepting it is one step that can be undone.
    let mut editor = Editor::new(before.clone());
    editor
        .apply_all("Assistant", proposal.edits.clone())
        .unwrap();
    assert_eq!(editor.project(), project);
    assert!(editor.undo());
    assert_eq!(*editor.project(), before);
    assert!(!editor.can_undo());
}

#[test]
fn what_is_wrong_goes_back_until_it_is_right() {
    let fake = Fake::new(vec![
        Reply::Calls(vec![(
            "change_app",
            json!({"steps": [
                {"do": "add_table", "name": "orders", "fields": [{"name": "total", "type": "money"}]},
                {"do": "add_page", "title": "Orders", "content": [
                    {"is": "stat", "name": "sum", "label": "Sum", "value": "=SUM(orders, \"totl\")"},
                    {"is": "sparkle", "name": "x"},
                    {"is": "button", "name": "go", "label": "Go", "on_click": {"do": "go_to_page", "page": "Nowhere"}}
                ]}
            ]}),
        )]),
        Reply::Calls(vec![(
            "change_app",
            json!({"steps": [
                {"do": "change", "page": "Orders", "name": "sum", "set": {"value": "=SUM(orders, \"total\")", "format": "money"}},
                {"do": "change", "page": "Orders", "name": "go", "set": {"on_click": [{"do": "go_to_page", "page": "Orders"}]}}
            ]}),
        )]),
        Reply::Text("Done.".into()),
    ]);
    let (proposal, _) = run(&fake, &templates::blank("Shop"), &wish("Orders")).unwrap();
    let told = fake.told(1);
    for part in [
        "“orders” has no field “totl”. It has: id, total.",
        "there is no component “sparkle”",
        "there is no page “Nowhere”. Pages: home, orders.",
        "Send only what is missing",
    ] {
        assert!(told.contains(part), "{part}\n{told}");
    }
    fine(&proposal.project);
    let sum = find(&proposal.project, "sum");
    assert_eq!(
        sum.prop("value"),
        Value::formula("SUM(orders.rows, \"total\")")
    );
    assert_eq!(sum.prop("format"), "currency".into());
}

#[test]
fn what_was_forgotten_is_asked_for_once() {
    let page = json!({"steps": [{"do": "add_page", "title": "Tools", "content": [
        {"is": "button", "name": "go", "label": "Go"},
        {"is": "card", "name": "box", "children": [
            {"is": "dialog", "name": "more", "title": "More", "children": ["Hello"]}
        ]}
    ]}]});
    let fake = Fake::new(vec![
        Reply::Calls(vec![("change_app", page)]),
        Reply::Text("Done.".into()),
        Reply::Text("It is meant to be so.".into()),
    ]);
    let (proposal, _) = run(&fake, &templates::blank("Shop"), &wish("Tools")).unwrap();
    assert!(fake.told(1).contains("the button `go` has no on_click"));
    assert!(fake.told(2).contains("nothing opens the dialog `more`"));
    assert_eq!(proposal.summary, "It is meant to be so.");
    // A dialog can only be directly in a page, wherever it was put.
    let page = proposal.project.page("tools").unwrap();
    assert_eq!(page.root.children.last().unwrap().kind, "dialog");
}

#[test]
fn broken_and_unusual_answers_are_understood() {
    let steps = "{\"steps\": [{\"do\": \"add_page\", \"title\": \"One\", \"content\": [{\"is\": \"text\", \"text\": \"a\"},]},]";
    for (reply, wanted) in [
        (Reply::Raw("change_app", steps.into()), 1),
        (Reply::Text(format!("I will do this:\n```json\n{steps}}}\n```")), 1),
        // The name of a step instead of the tool.
        (
            Reply::Calls(vec![("add_page", json!({"title": "One", "content": ["a"]}))]),
            1,
        ),
        // The steps as a text with JSON in it.
        (
            Reply::Calls(vec![("change_app", json!({"steps": "[{\"do\": \"add_page\", \"title\": \"One\", \"content\": [\"a\"]}]"}))]),
            1,
        ),
        // Without streaming, and the arguments as JSON.
        (
            Reply::Whole(json!({"choices": [{"message": {"content": null, "tool_calls": [{
                "id": "x", "function": {"name": "change_app", "arguments": {"steps": [
                    {"do": "add_page", "title": "One", "content": ["a"]}
                ]}}
            }]}}]})),
            1,
        ),
        // Cut in the middle: what was finished counts.
        (
            Reply::Cut("{\"steps\": [{\"do\": \"add_page\", \"title\": \"One\", \"content\": [\"a\"]}, {\"do\": \"add_page\", \"title\": \"Tw".into()),
            1,
        ),
    ] {
        let fake = Fake::new(vec![reply, Reply::Text("Done.".into())]);
        let (proposal, _) = run(&fake, &templates::blank("Shop"), &wish("One")).unwrap();
        let names: Vec<&str> = proposal.project.pages.iter().map(|page| page.name.as_str()).collect();
        assert_eq!(names, ["One"]);
        assert_eq!(proposal.project.pages.len(), wanted);
    }
}

#[test]
fn a_model_that_only_talks_is_asked_once_more() {
    let fake = Fake::new(vec![Reply::Text("I would add a page.".into())]);
    let (proposal, _) = run(&fake, &templates::blank("Shop"), &wish("A page")).unwrap();
    assert_eq!(fake.count(), 2);
    assert!(fake.told(1).contains("Nothing was changed yet"));
    assert!(proposal.edits.is_empty());
    assert_eq!(proposal.summary, "I would add a page.");
}

#[test]
fn a_model_that_never_gets_it_right_is_stopped() {
    let nonsense = json!({"steps": [{"do": "add", "to": "nothing", "content": ["a"]}]});
    let fake = Fake::new(vec![Reply::Calls(vec![("change_app", nonsense)])]);
    let error = run(&fake, &templates::blank("Shop"), &wish("x")).unwrap_err();
    assert!(matches!(error, AssistError::NotDone(_)), "{error}");
    assert_eq!(fake.count(), 12);
}

#[test]
fn a_question_comes_back_with_its_choices() {
    let fake = Fake::new(vec![Reply::Calls(vec![(
        "ask_user",
        json!({"question": "Which page?", "choices": ["One", "Two"]}),
    )])]);
    let (proposal, _) = run(&fake, &templates::blank("Shop"), &wish("Change it")).unwrap();
    assert_eq!(proposal.question.as_deref(), Some("Which page?"));
    assert_eq!(proposal.choices, ["One", "Two"]);
}

#[test]
fn an_open_proposal_can_be_changed_further() {
    let steps = serde_json::from_str(SUPPLIERS).unwrap();
    let fake = Fake::new(vec![
        Reply::Calls(vec![("change_app", steps)]),
        Reply::Text("Ready.".into()),
        Reply::Calls(vec![(
            "change_app",
            json!({"steps": [
                {"do": "change_table", "name": "suppliers", "add_fields": [{"name": "phone", "type": "phone"}]},
                {"do": "remove_page", "page": "New supplier"}
            ]}),
        )]),
        Reply::Text("Added the phone number.".into()),
    ]);
    let before = templates::blank("Shop");
    let (first, _) = run(&fake, &before, &wish("A supplier list")).unwrap();
    let more = Ask {
        draft: first.edits.clone(),
        history: vec![studio_assistant::Turn {
            request: "A supplier list".into(),
            answer: first.summary.clone(),
        }],
        ..wish("Add a phone number")
    };
    let (second, _) = run(&fake, &before, &more).unwrap();
    fine(&second.project);
    // The new field is in the table, in the form, and is stored.
    let table = find(&second.project, "suppliers_table").prop("columns");
    assert!(table
        .as_list()
        .unwrap()
        .iter()
        .any(|column| column.field("field") == Some(&"phone".into())));
    let input = find(&second.project, "phone_input");
    assert_eq!(input.prop("mode"), "phone".into());
    assert_eq!(
        input.prop("value"),
        Value::formula("suppliers.selected.phone")
    );
    let save = serde_json::to_string(find(&second.project, "save_button")).unwrap();
    assert_eq!(save.matches("phone_input.value").count(), 2, "{save}");
    let mut editor = Editor::new(before);
    editor.apply_all("Assistant", second.edits).unwrap();
    assert_eq!(*editor.project(), second.project);
}

#[test]
fn worked_out_fields_are_shown_and_stored() {
    let fake = Fake::new(vec![
        Reply::Calls(vec![(
            "change_app",
            json!({"language": "id", "steps": [
                {"do": "add_table", "name": "customers", "one": "pelanggan", "fields": [{"name": "name", "title": "Nama", "type": "text", "required": true}]},
                {"do": "add_table", "name": "invoices", "one": "faktur", "fields": [
                    {"name": "customer", "title": "Pelanggan", "type": "choice", "choices_from": "customers.name", "required": true},
                    {"name": "quantity", "title": "Jumlah", "type": "number"},
                    {"name": "price", "title": "Harga", "type": "money"},
                    {"name": "total", "type": "money", "formula": "quantity * price"}],
                 "examples": [{"customer": "Budi", "quantity": 2, "price": 500}]},
                {"do": "records_page", "table": "customers", "title": "Pelanggan"},
                {"do": "records_page", "table": "invoices", "title": "Faktur"},
                {"do": "app", "currency": "Rp"}
            ]}),
        )]),
        Reply::Text("Selesai.".into()),
    ]);
    let (proposal, _) = run(&fake, &templates::blank("Toko"), &wish("Aplikasi faktur")).unwrap();
    let project = &proposal.project;
    fine(project);
    assert_eq!(
        project.source("invoices").unwrap().sample_rows[0]["total"],
        Value::Number(1000.0)
    );
    let customer = find(project, "customer_input");
    assert_eq!(customer.kind, "combo_box");
    assert_eq!(
        customer.prop("options"),
        Value::formula("customers.rows.name")
    );
    let total = find(project, "total_text").prop("text");
    assert_eq!(
        total,
        "Total: {FORMAT(quantity_input.value * price_input.value, \"currency\")}".into()
    );
    let page = serde_json::to_string(project.page("invoices").or(project.page("faktur")).unwrap())
        .unwrap();
    for text in [
        "Tambah faktur",
        "Ubah faktur",
        "Simpan",
        "Batal",
        "Cari faktur",
        "Data faktur telah disimpan.",
    ] {
        assert!(page.contains(text), "{text}\n{page}");
    }
    for text in [
        "Save\"",
        "Cancel\"",
        "Edit",
        "New ",
        "Search",
        "Delete",
        "cannot be",
    ] {
        assert!(!page.contains(text), "{text}\n{page}");
    }
    let stored = r#""total":{"$formula":"quantity_input.value * price_input.value"}"#;
    assert_eq!(page.matches(stored).count(), 2, "{page}");
}

#[test]
fn every_template_survives_being_told_and_changed() {
    for template in templates::TEMPLATES {
        let before = template.project("Shop");
        let page = before.pages[0].id.clone();
        let fake = Fake::new(vec![
            Reply::Calls(vec![
                ("look", json!({"page": page})),
                (
                    "change_app",
                    json!({"steps": [{"do": "add", "page": page, "content": [{"is": "text", "name": "extra_text", "text": "Hello"}]}]}),
                ),
            ]),
            Reply::Text("Done.".into()),
        ]);
        let (proposal, _) = run(&fake, &before, &wish("Say hello")).unwrap();
        assert!(!check(&proposal.project)
            .iter()
            .any(|one| one.severity == Severity::Error));
        assert_eq!(proposal.touched.len(), 1, "{}", template.key);
        assert_eq!(proposal.touched[0].1, format!("{page}-extra_text"));
    }
}

#[test]
fn figures_that_would_be_wrong_later_are_refused() {
    let tasks = json!({"do": "add_table", "name": "tasks", "fields": [
        {"name": "title", "type": "text"},
        {"name": "due", "type": "date"},
        {"name": "done", "type": "yes_no"},
        {"name": "is_late", "type": "number", "formula": "IF(due < TODAY(), 1, 0)"},
        {"name": "open", "type": "number", "formula": "IF(done = \"No\", 1, 0)"}
    ]});
    let sales = json!({"do": "add_table", "name": "sales", "saved": false, "fields": [
        {"name": "month", "type": "text"}, {"name": "amount", "type": "money"}
    ], "examples": [
        {"month": "May", "amount": 3}, {"month": "May", "amount": 4}, {"month": "June", "amount": 5}
    ]});
    let page = json!({"do": "add_page", "title": "Sales", "content": [
        {"is": "stat", "name": "best", "label": "Best month", "value": "=MAX(sales.rows, \"month\")"},
        {"is": "bar_chart", "name": "months", "source": "sales", "category": "month", "series": ["amount"]}
    ]});
    let right = json!({"do": "add", "page": "Sales", "content": [
        {"is": "stat", "name": "best", "label": "Most", "value": "=MAX(sales.rows, \"amount\")"}
    ]});
    let fake = Fake::new(vec![
        Reply::Calls(vec![("change_app", json!({"steps": [tasks, sales, page]}))]),
        Reply::Calls(vec![("change_app", json!({"steps": [right]}))]),
        Reply::Text("Done.".into()),
    ]);
    let service = HttpService::new(&fake.address, "small", Key::new("")).unwrap();
    let ask = Ask {
        request: "x".into(),
        ..Ask::default()
    };
    let project = templates::blank("Shop");
    let proposal = propose(&service, &project, &ask, &Cancel::new(), &mut |_| {}).unwrap();
    let told = fake.told(1);
    for words in [
        "cannot depend on the day",
        "“month” is a text, so MAX says nothing useful",
    ] {
        assert!(told.contains(words), "{words}\n{told}");
    }
    // Two rows for May would be two bars for May.
    assert!(fake.told(2).contains("adds nothing up"), "{}", fake.told(2));
    let whole = serde_json::to_string(&proposal.project).unwrap();
    assert!(!whole.contains("TODAY()"));
}

#[test]
fn a_page_of_records_is_filtered_by_yes_or_no_and_by_another_table() {
    let steps = json!({"language": "en", "steps": [
        {"do": "add_table", "name": "projects", "fields": [{"name": "name", "type": "text"}],
         "examples": [{"name": "Garden"}]},
        {"do": "add_table", "name": "tasks", "fields": [
            {"name": "title", "type": "text"},
            {"name": "project", "type": "text", "choices_from": "projects.name"},
            {"name": "done", "type": "yes_no"}
        ], "examples": [{"title": "Dig", "project": "Garden", "done": false}]},
        {"do": "records_page", "table": "tasks", "title": "Tasks", "filter_by": ["project", "done"]}
    ]});
    let fake = Fake::new(vec![
        Reply::Calls(vec![("change_app", steps)]),
        Reply::Text("Done.".into()),
    ]);
    let service = HttpService::new(&fake.address, "small", Key::new("")).unwrap();
    let ask = Ask {
        request: "x".into(),
        ..Ask::default()
    };
    let project = templates::blank("Shop");
    let proposal = propose(&service, &project, &ask, &Cancel::new(), &mut |_| {}).unwrap();
    assert!(proposal.problems.is_empty(), "{:?}", proposal.problems);
    let whole = serde_json::to_string(&proposal.project).unwrap();
    for part in [
        "OR(EMPTY(project_filter.value), item.project = project_filter.value)",
        "item.done = (done_filter.value = ",
    ] {
        assert!(whole.contains(part), "{part}\n{whole}");
    }
}
