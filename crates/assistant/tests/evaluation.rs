//! How well a real model does. Not part of the usual tests: it needs a
//! service, costs time, and may give another answer every time.
//!
//! ```bash
//! STUDIO_ASSISTANT_ADDRESS=.. STUDIO_ASSISTANT_MODEL=.. STUDIO_ASSISTANT_KEY=.. \
//!     cargo test -p studio-assistant --test evaluation -- --ignored --nocapture
//! ```
//!
//! `STUDIO_ASSISTANT_ONLY=invoices,stock` runs some of the requests, and
//! `STUDIO_ASSISTANT_RESULTS=<folder>` keeps every project and conversation.
//! `STUDIO_ASSISTANT_PAUSE=<seconds>` waits between two requests.
//! A result counts when the checker finds no error and the project has what
//! was asked for; that is looked up in the project, not in the answer.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::time::Instant;

use studio_assistant::chat::{
    Cancel, ChatAnswer, ChatEvent, ChatRequest, Service, ServiceError, ServiceErrorKind,
};
use studio_assistant::http::{HttpService, Key};
use studio_assistant::{propose, Ask, AssistError, PROMPT_VERSION};
use studio_model::{
    check, component, templates, DataSource, Node, Project, Severity, SourceKind, Step, Value,
};

/// Never more than this in one run, whatever the model does.
const REQUESTS: usize = 80;

struct Task {
    key: &'static str,
    start: fn() -> Project,
    page: Option<&'static str>,
    request: &'static str,
    /// What is missing, in a few words.
    missing: fn(&Project) -> Vec<&'static str>,
}

/// Counts and keeps what is said.
struct Recorder {
    service: HttpService,
    count: Cell<usize>,
    last: RefCell<String>,
}

impl Service for Recorder {
    fn chat(
        &self,
        request: &ChatRequest,
        on: &mut dyn FnMut(ChatEvent),
    ) -> Result<ChatAnswer, ServiceError> {
        self.count.set(self.count.get() + 1);
        let answer = self.service.chat(request, on)?;
        let mut last = self.last.borrow_mut();
        if let Some(studio_assistant::chat::Message::Tool { text, .. }) = request.messages.last() {
            last.push_str(&format!("--- studio ---\n{text}\n"));
        } else if let Some(studio_assistant::chat::Message::User(text)) = request.messages.last() {
            last.push_str(&format!("--- user ---\n{text}\n"));
        }
        last.push_str(&format!("--- model ---\n{}\n", answer.text));
        for call in &answer.calls {
            last.push_str(&format!("{}: {}\n", call.name, call.arguments));
        }
        Ok(answer)
    }
}

fn nodes(project: &Project) -> Vec<&Node> {
    let mut found = Vec::new();
    for page in &project.pages {
        page.root.walk(&mut |node| found.push(node));
    }
    found
}

fn text(project: &Project) -> String {
    serde_json::to_string(project).unwrap()
}

fn has_kind(project: &Project, kind: &str) -> bool {
    nodes(project).iter().any(|node| node.kind == kind)
}

fn inputs(project: &Project) -> usize {
    let is_input = |node: &&&Node| component(&node.kind).is_some_and(|spec| spec.is_input());
    nodes(project).iter().filter(is_input).count()
}

/// A table that has a field for each of these; every item gives words that
/// mean the same.
fn source<'a>(project: &'a Project, fields: &[&[&str]]) -> Option<&'a DataSource> {
    project.sources.iter().find(|source| {
        fields.iter().all(|words| {
            source.fields.iter().any(|field| {
                let name = format!("{} {}", field.name, field.title.to_lowercase());
                words.iter().any(|word| name.contains(word))
            })
        })
    })
}

fn steps(project: &Project, wanted: fn(&Step) -> bool) -> bool {
    nodes(project).iter().any(|node| {
        node.events.values().flatten().any(|action| {
            let mut found = false;
            action.walk(&mut |action| found |= wanted(&action.step));
            found
        })
    })
}

fn creates(project: &Project) -> bool {
    steps(project, |step| matches!(step, Step::CreateRecord { .. }))
}

fn updates(project: &Project) -> bool {
    steps(project, |step| matches!(step, Step::UpdateRecord { .. }))
}

fn shows(project: &Project, source: Option<&DataSource>) -> bool {
    let Some(source) = source else { return false };
    nodes(project).iter().any(|node| {
        matches!(node.kind.as_str(), "table" | "list")
            && node.prop("source") == Value::text(source.name.clone())
    })
}

/// What is worked out and stored by actions.
fn stored_formulas(project: &Project) -> String {
    nodes(project)
        .iter()
        .map(|node| serde_json::to_string(&node.events).unwrap())
        .collect()
}

/// Whether the rows a table shows follow what is chosen: with a choice only
/// the rows that have it, and all of them before anything is chosen.
fn follows(project: &Project, node: &Node, field: &str, one: &str, other: &str) -> bool {
    struct Chosen<'a>(&'a Project, Option<&'a str>);
    impl studio_model::Scope for Chosen<'_> {
        fn get(&self, name: &str) -> Option<Value> {
            let node = nodes(self.0).into_iter().find(|node| node.name == name)?;
            let value = match (self.1, node.kind.as_str()) {
                (Some(text), "select" | "radio" | "combo_box") => text.into(),
                _ => match node.prop("value") {
                    Value::Formula(_) => Value::Empty,
                    value => value,
                },
            };
            Some(Value::record([("value", value)]))
        }
    }
    let Some(when) = node.prop("filter").as_formula().cloned() else {
        return false;
    };
    let shows = |chosen: Option<&str>, row: &str| {
        let item = Value::record([(field, row)]);
        studio_model::parse(when.source()).is_ok_and(|expr| {
            studio_model::formula::eval_with_item(&expr, &item, &Chosen(project, chosen))
                .is_ok_and(|value| value == Value::Bool(true))
        })
    };
    shows(Some(one), one) && !shows(Some(one), other) && shows(None, one) && shows(None, other)
}

fn unless(found: bool, what: &'static str) -> Option<&'static str> {
    (!found).then_some(what)
}

fn broken() -> Project {
    let mut project = templates::form("Feedback");
    let page = project.page_mut("answers").unwrap();
    let mut stat = component("stat").unwrap().sample();
    stat.id = "answers-count".into();
    stat.name = "how_many".into();
    stat.props.insert("label".into(), "Answers".into());
    stat.props
        .insert("value".into(), Value::formula("COUNT(answer.rows)"));
    page.root.children.insert(1, stat);
    project
}

fn tasks() -> Vec<Task> {
    vec![
        Task {
            key: "suppliers",
            start: || templates::blank("Suppliers"),
            page: Some("home"),
            request: "I want to keep a list of our suppliers with name, contact person, email, \
                      phone and status (active or paused). I need a form to add and change them.",
            missing: |project| {
                let table = source(
                    project,
                    &[&["name"], &["contact"], &["email"], &["phone"], &["status"]],
                );
                [
                    unless(table.is_some(), "a table with the five fields"),
                    unless(shows(project, table), "a list"),
                    unless(creates(project) && updates(project), "adding and changing"),
                    unless(
                        nodes(project)
                            .iter()
                            .any(|node| matches!(node.kind.as_str(), "select" | "radio")),
                        "a choice for the status",
                    ),
                ]
                .into_iter()
                .flatten()
                .collect()
            },
        },
        Task {
            key: "guests",
            start: || templates::blank("Buku tamu"),
            page: Some("home"),
            request:
                "Buatkan aplikasi buku tamu untuk kantor. Catat nama, instansi, keperluan dan \
                      tanggal kunjungan. Harus ada formulir untuk mengisi dan daftar tamu.",
            missing: |project| {
                let table = source(
                    project,
                    &[&["nama"], &["instansi"], &["keperluan"], &["tanggal"]],
                );
                let text = text(project);
                [
                    unless(table.is_some(), "a table with the four fields"),
                    unless(shows(project, table), "a list"),
                    unless(creates(project) && inputs(project) >= 4, "a form"),
                    unless(
                        text.contains("Simpan")
                            && !text.contains("\"Save\"")
                            && !text.contains("This cannot"),
                        "Indonesian texts",
                    ),
                ]
                .into_iter()
                .flatten()
                .collect()
            },
        },
        Task {
            key: "feedback",
            start: || templates::blank("Course feedback"),
            page: Some("home"),
            request: "A page where people who took my course leave feedback: their name (may be \
                      empty), a rating from 1 to 5, what they liked and what could be better. \
                      Thank them afterwards and empty the form. I want to read the answers on a \
                      second page, with the average rating on top.",
            missing: |project| {
                let table = source(project, &[&["name"], &["rating"]]);
                [
                    unless(table.is_some(), "a table"),
                    unless(shows(project, table), "a list of the answers"),
                    unless(creates(project), "saving"),
                    unless(
                        steps(project, |step| matches!(step, Step::ShowMessage { .. })),
                        "thanks",
                    ),
                    unless(
                        steps(project, |step| matches!(step, Step::ClearForm { .. })),
                        "emptying the form",
                    ),
                    unless(text(project).contains("AVERAGE("), "the average"),
                    unless(project.pages.len() >= 2, "a second page"),
                ]
                .into_iter()
                .flatten()
                .collect()
            },
        },
        Task {
            key: "invoices",
            start: || templates::blank("Invoices"),
            page: Some("home"),
            request: "An application for my invoices. An invoice has a customer, a date, a \
                      description, a quantity, a unit price, a total and whether it is paid. \
                      Customers have a name, an address and an email. The total must be worked out \
                      by itself. On the first page show the sum of all invoices and the amount \
                      that is still unpaid.",
            missing: |project| {
                let invoices = source(
                    project,
                    &[&["customer"], &["quantity"], &["price"], &["total"]],
                );
                let customers = source(project, &[&["name"], &["address"], &["email"]]);
                let text = text(project);
                let product = nodes(project).iter().any(|node| {
                    let text = serde_json::to_string(&node.events).unwrap();
                    text.contains("total") && text.contains("quantity") && text.contains(" * ")
                });
                let sums = text.matches("SUM(").count();
                [
                    unless(invoices.is_some(), "a table for invoices"),
                    unless(customers.is_some(), "a table for customers"),
                    unless(
                        shows(project, invoices) && shows(project, customers),
                        "both lists",
                    ),
                    unless(product, "a total that works itself out"),
                    unless(sums >= 2, "both sums"),
                    unless(creates(project) && updates(project), "adding and changing"),
                ]
                .into_iter()
                .flatten()
                .collect()
            },
        },
        Task {
            key: "stock",
            start: || templates::blank("Stok barang"),
            page: Some("home"),
            request: "Aplikasi stok barang gudang. Setiap barang punya kode, nama, kategori, \
                      jumlah dan harga beli. Di halaman ringkasan tampilkan jumlah jenis barang, \
                      nilai seluruh stok, dan tabel barang yang hampir habis (jumlah di bawah 5).",
            missing: |project| {
                let table = source(
                    project,
                    &[
                        &["kode"],
                        &["nama"],
                        &["kategori"],
                        &["jumlah", "stok"],
                        &["harga"],
                    ],
                );
                let text = text(project);
                let low = nodes(project).iter().any(|node| {
                    matches!(node.kind.as_str(), "table" | "list")
                        && node.prop("filter").as_formula().is_some_and(|when| {
                            let when = when.source().replace(' ', "");
                            when.contains("<5") || when.contains("<=4")
                        })
                });
                [
                    unless(table.is_some(), "a table with the five fields"),
                    unless(creates(project) && updates(project), "adding and changing"),
                    unless(
                        text.contains(".count") || text.contains("COUNT("),
                        "the number of goods",
                    ),
                    unless(text.contains("SUM("), "the value of the stock"),
                    unless(low, "goods that run out"),
                ]
                .into_iter()
                .flatten()
                .collect()
            },
        },
        Task {
            key: "dashboard",
            start: || templates::blank("Sales"),
            page: Some("home"),
            request: "A dashboard with the sales of a small coffee company in 2025: total sales, \
                      average per month, the best month, a line chart per month and a bar chart \
                      per region (north, south, east, west). Invent the numbers.",
            missing: |project| {
                let rows = |source: &DataSource| match &source.kind {
                    SourceKind::Sample(sample) => sample.rows.len(),
                    _ => source.sample_rows.len(),
                };
                let numbers =
                    |least: usize| project.sources.iter().any(|source| rows(source) >= least);
                let text = text(project);
                [
                    unless(numbers(12), "twelve months"),
                    unless(has_kind(project, "line_chart"), "a line chart"),
                    unless(has_kind(project, "bar_chart"), "a bar chart"),
                    unless(text.contains("SUM("), "the total"),
                    unless(text.contains("AVERAGE("), "the average"),
                    unless(
                        nodes(project).iter().any(|node| {
                            // The month with the largest amount, not the last
                            // one in the alphabet.
                            matches!(node.kind.as_str(), "list" | "table")
                                && (node
                                    .prop("filter")
                                    .as_formula()
                                    .is_some_and(|when| when.source().contains("MAX("))
                                    || node.prop("descending").as_bool() == Some(true))
                        }),
                        "the best month",
                    ),
                    unless(
                        project
                            .sources
                            .iter()
                            .all(|source| matches!(source.kind, SourceKind::Sample(_))),
                        "figures that are there when the application runs",
                    ),
                ]
                .into_iter()
                .flatten()
                .collect()
            },
        },
        Task {
            key: "city",
            start: || templates::admin("Admin"),
            page: Some("customers"),
            request:
                "Also store the city of a customer and show it in the list. And I want to see \
                      only the customers with a status that I choose above the list.",
            missing: |project| {
                let old = templates::admin("Admin");
                let table = project.source("customers");
                let page = project
                    .page("customers")
                    .map(|page| serde_json::to_string(page).unwrap());
                let page = page.unwrap_or_default();
                let filtered = nodes(project).iter().any(|node| {
                    node.prop("source") == "customers".into()
                        && follows(project, node, "status", "Active", "Paused")
                });
                [
                    unless(
                        table.is_some_and(|table| {
                            table.fields.iter().any(|field| field.name == "city")
                        }),
                        "the field",
                    ),
                    unless(page.contains("\"field\":\"city\""), "the column"),
                    unless(
                        page.contains("city_input.value") || page.contains("city.value"),
                        "the input",
                    ),
                    unless(filtered, "the filter"),
                    unless(
                        project.pages.len() == old.pages.len(),
                        "the other pages as they were",
                    ),
                ]
                .into_iter()
                .flatten()
                .collect()
            },
        },
        Task {
            key: "phone",
            start: || templates::form("Umpan balik"),
            page: Some("home"),
            request: "Tambahkan isian nomor telepon di formulir setelah email, simpan juga, dan \
                      ubah tulisan tombol menjadi \"Kirim sekarang\".",
            missing: |project| {
                let form = nodes(project)
                    .into_iter()
                    .find(|node| node.name == "feedback_form");
                let kinds: Vec<String> = form
                    .into_iter()
                    .flat_map(|form| &form.children)
                    .map(|child| {
                        format!(
                            "{} {}",
                            child.name,
                            child.prop("label").to_text().to_lowercase()
                        )
                    })
                    .collect();
                let email = kinds.iter().position(|text| text.contains("email"));
                let phone = kinds
                    .iter()
                    .position(|text| text.contains("telepon") || text.contains("phone"));
                let stored = nodes(project).iter().any(|node| {
                    node.name == "send_button" && {
                        let text = serde_json::to_string(&node.events).unwrap();
                        text.contains("telepon") || text.contains("phone")
                    }
                });
                [
                    unless(
                        phone.is_some() && phone == email.map(|at| at + 1),
                        "the input after the email",
                    ),
                    unless(stored, "storing it"),
                    unless(
                        nodes(project)
                            .iter()
                            .any(|node| node.prop("label") == "Kirim sekarang".into()),
                        "the text of the button",
                    ),
                ]
                .into_iter()
                .flatten()
                .collect()
            },
        },
        Task {
            key: "fix",
            start: broken,
            page: Some("answers"),
            request: "Fix this problem on the page “Answers”, component “how_many”, value: There \
                      is nothing called “answer”. Correct the formula.",
            missing: |project| {
                let value = nodes(project)
                    .into_iter()
                    .find(|node| node.name == "how_many")
                    .map(|node| node.prop("value").to_typed());
                let right = value.is_some_and(|value| {
                    value.contains("answers.rows") || value.contains("answers.count")
                });
                let old = broken();
                [
                    unless(right, "the right formula"),
                    unless(
                        nodes(project).len() == nodes(&old).len(),
                        "everything else as it was",
                    ),
                ]
                .into_iter()
                .flatten()
                .collect()
            },
        },
        Task {
            key: "projects",
            start: || templates::blank("Projects"),
            page: Some("home"),
            request: "I manage projects with my team. A project has a name, a client and a \
                      deadline. A task belongs to a project and has a title, a person, a due date \
                      and whether it is done. I need pages to manage both, and a start page with \
                      the number of open tasks, the number of overdue tasks and a list of the \
                      overdue ones. When I choose a project I want to see only its tasks.",
            missing: |project| {
                let projects = source(project, &[&["name"], &["client"], &["deadline"]]);
                let tasks = source(
                    project,
                    &[&["project"], &["title"], &["due"], &["done", "status"]],
                );
                let text = text(project);
                // How many are open is a condition for every row; what depends
                // on the day must not be stored.
                let stored = stored_formulas(project);
                let filters: Vec<String> = nodes(project)
                    .iter()
                    .filter(|node| {
                        tasks.is_some_and(|tasks| node.prop("source") == tasks.name.clone().into())
                    })
                    .filter_map(|node| Some(node.prop("filter").as_formula()?.source().to_string()))
                    .collect();
                [
                    unless(projects.is_some(), "a table for projects"),
                    unless(tasks.is_some(), "a table for tasks"),
                    unless(creates(project) && updates(project), "adding and changing"),
                    unless(text.matches("FILTER_COUNT(").count() >= 2, "both numbers"),
                    unless(!stored.contains("TODAY()"), "overdue also tomorrow"),
                    unless(
                        filters.iter().any(|when| when.contains("TODAY()")),
                        "the overdue tasks",
                    ),
                    unless(
                        filters.iter().any(|when| {
                            when.contains("project")
                                && (when.contains(".value") || when.contains("selected"))
                        }),
                        "the tasks of one project",
                    ),
                ]
                .into_iter()
                .flatten()
                .collect()
            },
        },
    ]
}

#[test]
#[ignore = "asks a real service, see the top of the file"]
fn ten_requests() {
    let read = |name: &str| std::env::var(name).unwrap_or_default();
    let address = read("STUDIO_ASSISTANT_ADDRESS");
    assert!(
        !address.is_empty(),
        "set STUDIO_ASSISTANT_ADDRESS and STUDIO_ASSISTANT_MODEL"
    );
    let service = HttpService::new(
        &address,
        &read("STUDIO_ASSISTANT_MODEL"),
        Key::new(read("STUDIO_ASSISTANT_KEY")),
    )
    .unwrap();
    let service = Recorder {
        service,
        count: Cell::new(0),
        last: RefCell::default(),
    };
    let only = read("STUDIO_ASSISTANT_ONLY");
    let results = Some(read("STUDIO_ASSISTANT_RESULTS")).filter(|folder| !folder.is_empty());
    let mut good = 0;
    let mut all = 0;
    println!("prompt version {PROMPT_VERSION}");
    for task in tasks() {
        if !only.is_empty() && !only.split(',').any(|key| key == task.key) {
            continue;
        }
        if service.count.get() + 12 > REQUESTS {
            println!("{:10} not asked: too many requests already", task.key);
            continue;
        }
        if all > 0 {
            // Services that cost nothing do not like to be asked in a hurry.
            let pause = read("STUDIO_ASSISTANT_PAUSE").parse().unwrap_or(0);
            std::thread::sleep(std::time::Duration::from_secs(pause));
        }
        all += 1;
        let project = (task.start)();
        let ask = Ask {
            request: task.request.into(),
            page: task.page.map(String::from),
            ..Ask::default()
        };
        service.last.borrow_mut().clear();
        let started = Instant::now();
        let result = propose(&service, &project, &ask, &Cancel::new(), &mut |_| {});
        let time = started.elapsed().as_secs_f32();
        let line = match &result {
            Err(AssistError::Service(error)) if error.kind == ServiceErrorKind::Busy => {
                println!("{:10} {time:5.1} s  stopped here: {error}", task.key);
                break;
            }
            Err(error) => format!("no proposal: {error}"),
            Ok(proposal) if proposal.question.is_some() => {
                format!(
                    "asked: {}",
                    proposal.question.as_deref().unwrap_or_default()
                )
            }
            Ok(proposal) => {
                let errors: Vec<String> = check(&proposal.project)
                    .into_iter()
                    .filter(|problem| problem.severity == Severity::Error)
                    .map(|problem| problem.message)
                    .collect();
                let warnings = proposal.problems.len() - errors.len().min(proposal.problems.len());
                let missing = (task.missing)(&proposal.project);
                let right = errors.is_empty() && missing.is_empty();
                good += usize::from(right);
                format!(
                    "{} rounds {} sent {} received {} warnings {warnings}{}{} | {}",
                    if right { "good " } else { "WRONG" },
                    proposal.rounds,
                    proposal.usage.sent,
                    proposal.usage.received,
                    if errors.is_empty() {
                        String::new()
                    } else {
                        format!(" errors {errors:?}")
                    },
                    if missing.is_empty() {
                        String::new()
                    } else {
                        format!(" missing {missing:?}")
                    },
                    proposal.summary,
                )
            }
        };
        println!("{:10} {time:5.1} s  {line}", task.key);
        if let Some(folder) = &results {
            let folder = PathBuf::from(folder).join(task.key);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("talk.txt"), service.last.borrow().as_str()).unwrap();
            if let Ok(proposal) = &result {
                studio_model::save(&proposal.project, &folder.join("project")).unwrap();
                std::fs::write(folder.join("changes.txt"), proposal.changes.join("\n")).unwrap();
            }
        }
    }
    println!("{good} of {all} good, {} requests", service.count.get());
}
