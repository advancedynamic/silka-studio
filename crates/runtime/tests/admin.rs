//! The Admin template against a web service, from signing in to a service that
//! does not answer.

mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::server::{Answer, Request, Server};
use common::{template, Window};
use serde_json::json;
use studio_model::source::{Header, HeaderValue, QueryItem, RestSource};
use studio_model::{
    DataSource, Method, Operation, Pagination, Project, Purpose, SourceKind, Value,
};
use studio_runtime::{Limits, Services};

const PASSWORD: &str = "correct horse";
const TOKEN: &str = "tok-4711";

fn sign_in(request: &Request, roles: &[&str]) -> Answer {
    if request.json()["password"] != PASSWORD {
        // Services like to repeat what they got.
        return Answer::json(401, json!({ "error": request.body }));
    }
    Answer::json(
        200,
        json!({
            "token": TOKEN,
            "user": { "name": "Ana", "email": "ana@example.com" },
            "roles": roles,
        }),
    )
}

/// The template, with its service at this address.
fn admin(url: &str) -> Project {
    let mut project = template("admin");
    for source in &mut project.sources {
        if let SourceKind::Rest(rest) = &mut source.kind {
            rest.base_url = url.into();
        }
    }
    let sign_in = project.sign_in.as_mut().unwrap();
    sign_in.user_path = "user".into();
    sign_in.roles_path = "roles".into();
    project
}

fn enter_and_go(window: &mut Window, password: &str) {
    window
        .enter("Email", "ana@example.com")
        .enter("Password", password)
        .click("Sign in");
}

fn signed_in(project: Project, services: Services) -> Window {
    let mut window = Window::with(project, services);
    enter_and_go(&mut window, PASSWORD);
    window
}

#[test]
fn signing_in_and_working_with_the_customers() {
    let server = Server::new(|request| sign_in(request, &["admin"]));
    let mut window = Window::new(admin(&server.url));
    window.expect("Welcome back").expect_not("Revenue");

    // Nothing is sent before the form is complete.
    window.click("Sign in").expect("Fill this in.");
    assert!(server.seen().is_empty());

    enter_and_go(&mut window, "wrong secret");
    window
        .expect("Signing in did not work")
        .expect("Welcome back")
        .expect_not("wrong secret");

    enter_and_go(&mut window, PASSWORD);
    window
        .expect("Hello Ana")
        .expect("$1,954.75")
        .expect("Lars Berg");
    let asked = server.asked("POST", "/sign-in");
    assert_eq!(asked.len(), 2);
    assert_eq!(
        asked[1].json(),
        json!({ "email": "ana@example.com", "password": PASSWORD })
    );

    // Create.
    window.click("Customers").expect("No customers found");
    for (name, email) in [("Dewi", "dewi@example.com"), ("Omar", "omar@example.com")] {
        window.click("New customer");
        window.click("Save").expect("Fill this in.");
        window.enter("Name", name).enter("Email", email);
        window
            .click("Save")
            .expect(&format!("{name} was saved."))
            .expect(email)
            .expect_not("Cancel");
    }
    window.picture("admin-two-customers");

    // Search.
    window
        .enter("Search", "omar")
        .expect_not("dewi@example.com");
    window.enter("Search", "").expect("dewi@example.com");

    // Edit.
    window.click("dewi@example.com").click("Edit");
    window.expect("Edit customer");
    window.picture("admin-edit-customer");
    window.enter("Phone", "555 0199").click("Save");
    window.expect("555 0199").expect("omar@example.com");

    // Delete, after a question.
    window.click("Delete").expect("Delete Dewi?");
    window.picture("admin-delete-question");
    window.click("Keep").expect("dewi@example.com");
    window.click("Delete");
    window.click_last("Delete").expect_not("dewi@example.com");
    window
        .expect("The customer was deleted.")
        .expect("omar@example.com");

    window.click("Overview");
    window.click("Account").expect("Ana").expect("admin");
    window.click("Sign out").expect("Welcome back");
}

#[test]
fn a_role_hides_a_page_and_a_button() {
    let server = Server::new(|request| sign_in(request, &["viewer"]));
    let mut window = signed_in(admin(&server.url), Services::in_memory());
    window.expect("Overview").expect_not("Team");
    window
        .click("Customers")
        .expect("Edit")
        .expect_not("Delete");
}

/// The customers from the service instead of a local table.
fn with_service(mut project: Project, url: &str) -> Project {
    let mut operations = vec![
        Operation::new("List", Purpose::List, Method::Get, "/customers"),
        Operation::new("Add", Purpose::Create, Method::Post, "/customers"),
        Operation::new(
            "Change",
            Purpose::Update,
            Method::Put,
            "/customers/{input.id}",
        ),
        Operation::new(
            "Remove",
            Purpose::Delete,
            Method::Delete,
            "/customers/{input.id}",
        ),
    ];
    for operation in &mut operations[1..3] {
        operation.body = Value::formula("input");
    }
    let source = project
        .sources
        .iter_mut()
        .find(|source| source.name == "customers")
        .unwrap();
    source.kind = SourceKind::Rest(RestSource {
        base_url: url.into(),
        headers: Vec::new(),
        operations,
        extra: Default::default(),
    });
    project
}

/// A service with customers that wants the token.
fn customers(expired: Arc<AtomicBool>) -> Server {
    let rows = Mutex::new(vec![
        json!({"id": 7, "name": "Dewi", "email": "dewi@example.com", "status": "Active"}),
    ]);
    Server::new(move |request| {
        if request.path == "/sign-in" {
            expired.store(false, Ordering::SeqCst);
            return sign_in(request, &["admin"]);
        }
        let token = format!("Bearer {TOKEN}");
        if expired.load(Ordering::SeqCst) || request.header("Authorization") != Some(&token) {
            return Answer::json(401, json!({}));
        }
        let mut rows = rows.lock().unwrap();
        let id = request.path.rsplit('/').next().unwrap().to_string();
        let mut sent = request.json();
        match request.method.as_str() {
            "GET" => Answer::json(200, json!(*rows)),
            "POST" => {
                sent["id"] = json!(8);
                rows.push(sent.clone());
                Answer::json(201, sent)
            }
            "PUT" => {
                sent["id"] = json!(7);
                let row = rows
                    .iter_mut()
                    .find(|row| row["id"].as_u64() == id.parse().ok());
                *row.unwrap() = sent.clone();
                Answer::json(200, sent)
            }
            _ => {
                rows.retain(|row| row["id"].as_u64() != id.parse().ok());
                Answer::json(204, json!(null))
            }
        }
    })
}

#[test]
fn customers_of_a_service_and_an_expired_sign_in() {
    let expired = Arc::new(AtomicBool::new(false));
    let server = customers(expired.clone());
    let project = with_service(admin(&server.url), &server.url);
    let mut window = signed_in(project, Services::in_memory());
    window.click("Customers").expect("dewi@example.com");

    window.click("New customer");
    window
        .enter("Name", "Omar")
        .enter("Email", "omar@example.com");
    window.click("Save").expect("omar@example.com");
    window.click("dewi@example.com").click("Edit");
    window.enter("Phone", "555 0199").click("Save");
    window.expect("555 0199");
    window.click("Delete");
    window.click_last("Delete").expect_not("dewi@example.com");
    assert_eq!(server.asked("PUT", "/customers/7").len(), 1);
    assert_eq!(server.asked("DELETE", "/customers/7").len(), 1);

    // The service does not know the token any more.
    expired.store(true, Ordering::SeqCst);
    window.click("omar@example.com").click("Edit").click("Save");
    window
        .expect("Your sign-in has expired")
        .expect("Welcome back")
        .expect_not("omar@example.com")
        .expect_not(TOKEN);
    enter_and_go(&mut window, PASSWORD);
    window.click("Customers").expect("omar@example.com");
}

#[test]
fn a_service_with_a_problem_and_a_slow_one() {
    let broken = Arc::new(AtomicBool::new(true));
    let state = broken.clone();
    let server = Server::new(move |request| {
        if request.path == "/sign-in" {
            return sign_in(request, &[]);
        }
        if state.load(Ordering::SeqCst) {
            return Answer::json(500, json!({ "error": "stack trace of the service" }));
        }
        Answer::json(200, json!([{"id": 1, "name": "Dewi"}]))
    });
    let project = with_service(admin(&server.url), &server.url);
    let mut window = signed_in(project, Services::in_memory());
    window
        .click("Customers")
        .expect("has a problem of its own")
        .expect_not("stack trace");
    window.picture("admin-problem");
    broken.store(false, Ordering::SeqCst);
    window.click("Try again").expect("Dewi");

    let slow = Server::new(|request| {
        let answer = sign_in(request, &[]);
        if request.path == "/sign-in" {
            answer
        } else {
            Answer::json(200, json!([])).after(Duration::from_secs(3))
        }
    });
    let services = Services {
        limits: Limits {
            request: Duration::from_millis(300),
            ..Limits::default()
        },
        ..Services::in_memory()
    };
    let project = with_service(admin(&slow.url), &slow.url);
    let mut window = signed_in(project, services);
    window.click("Customers").expect("took too long to answer");
}

#[test]
fn the_token_stays_with_its_service() {
    let other = Server::new(|_| Answer::json(200, json!([{"id": 1, "name": "Elsewhere"}])));
    let to = other.url.clone();
    let server = Server::new(move |request| {
        if request.path == "/sign-in" {
            return sign_in(request, &["admin"]);
        }
        Answer::redirect(302, format!("{to}/moved"))
    });
    let project = with_service(admin(&server.url), &server.url);
    let mut window = signed_in(project, Services::in_memory());
    window.click("Customers").expect("Elsewhere");
    // The service itself got it, the other one did not.
    let own = server.asked("GET", "/customers");
    let token = format!("Bearer {TOKEN}");
    assert_eq!(own[0].header("Authorization"), Some(token.as_str()));
    let seen = other.seen();
    assert!(!seen.is_empty());
    assert!(!format!("{seen:?}").contains(TOKEN), "{seen:?}");
    // Changes are not passed on to somebody else at all.
    window.click("Elsewhere").click("Delete");
    window
        .click_last("Delete")
        .expect("sent the request on to another service");
    assert!(other.asked("DELETE", "/").is_empty());

    // A second source at another address does not get it either.
    let mut project = with_service(admin(&server.url), &other.url);
    project.start_page = "customers".into();
    let mut window = signed_in(project, Services::in_memory());
    window.click("Customers").expect("Elsewhere");
    assert!(!format!("{:?}", other.seen()).contains(TOKEN));
}

#[test]
fn a_key_is_asked_for_kept_and_sent_only_to_its_service() {
    let server = Server::new(|request| {
        if request.header("X-Key") == Some("k-123") {
            Answer::json(200, json!({ "data": [{"id": 1, "city": "Bandung"}] }))
        } else {
            Answer::json(403, json!({}))
        }
    });
    let mut list = Operation::new("List", Purpose::List, Method::Get, "/cities");
    list.rows_path = "data".into();
    let mut project = template("dashboard");
    let mut source = DataSource::new(
        "cities",
        SourceKind::Rest(RestSource {
            base_url: server.url.clone(),
            headers: vec![Header::new("X-Key", HeaderValue::secret("map key", ""))],
            operations: vec![list],
            extra: Default::default(),
        }),
    );
    source.key_field = "id".into();
    project.sources.push(source);
    let page = project.start_page.clone();
    let root = &mut project.page_mut(&page).unwrap().root;
    let mut text = studio_model::Node::new("text");
    text.id = "city".into();
    text.props
        .insert("text".into(), Value::formula("FIRST(cities.rows).city"));
    root.children = vec![text];

    let secrets = std::rc::Rc::new(studio_runtime::MemorySecrets::default());
    let services = Services {
        secrets: secrets.clone(),
        ..Services::in_memory()
    };
    let mut window = Window::with(project.clone(), services.clone());
    window.expect("Before you start").expect("map key");
    assert!(server.seen().is_empty());
    window.enter("map key", "k-123").expect_not("k-123");
    window.picture("missing-key");
    window.click("Continue").expect("Bandung");
    // The next time it is there already.
    Window::with(project, services)
        .expect("Bandung")
        .expect_not("Before you start");
    assert_eq!(secrets.names().len(), 1);
}

#[test]
fn a_long_list_comes_in_parts() {
    let server = Server::new(|request| {
        let query = request.path.split_once('?').map_or("", |parts| parts.1);
        let number = |name: &str| -> usize {
            let value = query
                .split('&')
                .find_map(|part| part.strip_prefix(&format!("{name}=")));
            value.and_then(|value| value.parse().ok()).unwrap_or(0)
        };
        let from = number("offset");
        let rows: Vec<_> = (from..(from + number("limit")).min(25))
            .map(|id| json!({ "id": id, "name": format!("Customer {id}") }))
            .collect();
        Answer::json(200, json!(rows))
    });
    let mut project = with_service(admin(&server.url), &server.url);
    project.sign_in = None;
    for page in &mut project.pages {
        page.needs_sign_in = false;
    }
    let source = project
        .sources
        .iter_mut()
        .find(|source| source.name == "customers")
        .unwrap();
    if let SourceKind::Rest(rest) = &mut source.kind {
        rest.operations[0].pagination = Pagination::Offset {
            offset_param: "offset".into(),
            limit_param: "limit".into(),
            limit: 10,
            extra: Default::default(),
        };
        rest.operations[0]
            .query
            .push(QueryItem::new("kind", "a b&c"));
    }
    let mut window = Window::new(project);
    window.expect("Customers: 25");
    let asked = server.asked("GET", "/customers");
    assert_eq!(asked.len(), 3);
    assert!(
        asked[0].path.contains("kind=a%20b%26c"),
        "{}",
        asked[0].path
    );
    window.click("Customers").expect("Customer 3");
}
