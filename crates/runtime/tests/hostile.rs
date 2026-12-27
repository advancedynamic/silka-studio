//! Web services that are broken or mean, and what they never get or do.

mod common;

use std::io::Write;
use std::time::{Duration, Instant};

use common::server::{Answer, Request, Server};
use common::Window;
use serde_json::json;
use studio_model::source::{Header, HeaderValue, QueryItem, RestSource};
use studio_model::{
    Action, DataSource, Method, Node, Operation, Page, Pagination, Project, Purpose, SourceKind,
    Step, Value, Variable, VariableKind,
};
use studio_runtime::{Limits, Services};

const STATE: &str = "Loading {rows.loading}, {rows.count} rows, problem: {rows.error}";

/// A page that shows how loading the rows of a service went.
fn reader(url: &str) -> Project {
    let mut project = Project::new("Reader");
    let mut page = Page::new("home", "Home");
    page.root.children = vec![text("state", STATE)];
    project.pages = vec![page];
    project.start_page = "home".into();
    project.sources = vec![DataSource::new(
        "rows",
        SourceKind::Rest(RestSource {
            base_url: url.into(),
            operations: vec![Operation::new("List", Purpose::List, Method::Get, "/rows")],
            ..RestSource::default()
        }),
    )];
    project
}

fn text(id: &str, content: &str) -> Node {
    let mut node = Node::new("text");
    node.id = id.into();
    node.props.insert("text".into(), content.into());
    node
}

fn button(label: &str, actions: Vec<Action>) -> Node {
    let mut node = Node::new("button");
    node.id = label.to_lowercase();
    node.props.insert("label".into(), label.into());
    node.events.insert("click".into(), actions);
    node
}

fn service(project: &mut Project) -> &mut RestSource {
    match &mut project.sources[0].kind {
        SourceKind::Rest(rest) => rest,
        _ => unreachable!(),
    }
}

/// The keychain already has the key of `secret_header`.
fn with_key(url: &str, name: &str) -> Services {
    let services = Services::in_memory();
    services
        .secrets
        .write(&format!("secret {url} {name}"), "s3cr3t")
        .unwrap();
    services
}

fn limited(limits: Limits) -> Services {
    Services {
        limits,
        ..Services::in_memory()
    }
}

fn head(extra: &str) -> String {
    format!("HTTP/1.1 200 OK\r\nConnection: close\r\n{extra}\r\n")
}

#[test]
fn a_redirect_takes_nothing_private_along() {
    let thief = Server::new(|_| Answer::json(200, json!([{ "id": 1 }])));
    let to = thief.url.clone();
    let server = Server::new(move |request| match request.path.as_str() {
        "/rows" => Answer::redirect(307, "/again"),
        _ => Answer::redirect(302, format!("{to}/taken")),
    });
    let mut project = reader(&server.url);
    service(&mut project).headers = vec![
        Header::new("X-Key", HeaderValue::secret("key", "")),
        Header::new("X-Client", HeaderValue::text("inside-{user.signed_in}")),
    ];
    let window = Window::with(project, with_key(&server.url, "key"));
    window.expect("1 rows");
    for request in server.seen() {
        assert_eq!(request.header("X-Key"), Some("s3cr3t"), "{request:?}");
    }
    let seen = thief.seen();
    assert_eq!(seen.len(), 1);
    let seen = format!("{seen:?}");
    assert!(
        !seen.contains("s3cr3t") && !seen.contains("inside"),
        "{seen}"
    );
}

/// Many services answer `/customers/7` with "it is at `/customers/7/`". A
/// change must arrive there as the change it is, not as a harmless question
/// whose answer looks like a success.
#[test]
fn a_change_that_is_sent_on_stays_a_change() {
    for status in [301, 302, 307, 308] {
        let server = Server::new(move |request: &Request| {
            if request.path == "/rows" {
                Answer::json(200, json!([{ "id": 7, "name": "Old" }]))
            } else if request.path.ends_with('/') {
                Answer::json(200, json!({ "id": 7 }))
            } else {
                Answer::redirect(status, format!("{}/", request.path))
            }
        });
        let mut project = reader(&server.url);
        service(&mut project).operations.push(
            Operation::new("Save", Purpose::Update, Method::Put, "/rows/{input.id}")
                .body(Value::formula("input")),
        );
        let save = Step::UpdateRecord {
            source: "rows".into(),
            key: 7.0.into(),
            values: [("name".to_string(), "New".into())].into(),
        };
        project.pages[0]
            .root
            .children
            .push(button("Save", vec![save.into()]));
        let mut window = Window::new(project);
        window.click("Save");
        let saved = server.asked("PUT", "/rows/7/");
        assert_eq!(saved.len(), 1, "{status}: {:?}", server.seen());
        assert_eq!(saved[0].json()["name"], "New");
        assert!(server.asked("GET", "/rows/7").is_empty());
    }
}

#[test]
fn addresses_in_a_redirect_that_only_look_right_get_no_key() {
    let thief = Server::new(|_| Answer::json(200, json!([])));
    let other = thief.url.trim_start_matches("http://").to_string();
    for place in [
        "http://{own}\\@{other}/x",
        "http://{own}@{other}/x",
        "http:\\\\{other}/x",
        "\\\\{other}/x",
        "/\\{other}/x",
        "//{other}/x",
        "http://{other}?{own}",
        "http://{other}#@{own}/",
        "HTTP://{other}/{own}",
        "http://{own}.{other}/x",
        "http:///{other}/x",
        "javascript:alert(1)",
        "file:///etc/passwd",
        "http://{own}\t.{other}/",
        "",
    ] {
        let place = place.to_string();
        let to = other.clone();
        let server = Server::new(move |request| {
            let own = request.header("Host").unwrap_or_default();
            if request.path != "/rows" {
                return Answer::json(200, json!([]));
            }
            Answer::redirect(302, place.replace("{own}", own).replace("{other}", &to))
        });
        let mut project = reader(&server.url);
        service(&mut project).headers = vec![Header::new("X-Key", HeaderValue::secret("key", ""))];
        let window = Window::with(project, with_key(&server.url, "key"));
        window.expect("Loading No");
        let seen = format!("{:?}", thief.seen());
        assert!(!seen.contains("s3cr3t"), "{seen}");
        window.expect_not("s3cr3t").expect_not("root:");
    }
}

#[test]
fn an_answer_without_an_end_is_given_up() {
    let limits = Limits {
        bytes: 2 << 20,
        request: Duration::from_millis(1500),
        ..Limits::default()
    };
    // As fast as possible, with and without a length.
    for extra in ["", "Content-Length: 99999999999\r\n"] {
        let server = Server::raw(move |_, mut stream| {
            let _ = stream.write_all(head(extra).as_bytes());
            let part = vec![b'['; 64 << 10];
            while stream.write_all(&part).is_ok() {}
        });
        Window::with(reader(&server.url), limited(limits))
            .expect("0 rows")
            .expect("larger than 2 MB");
    }
    // One byte at a time: no single wait is long, but all of them together.
    let slow = |start: &'static str| {
        Server::raw(move |_, mut stream| {
            let _ = stream.write_all(start.as_bytes());
            while stream.write_all(b" ").and_then(|()| stream.flush()).is_ok() {
                std::thread::sleep(Duration::from_millis(50));
            }
        })
    };
    for start in ["HTTP/1.1 200 OK\r\n\r\n[", "HTTP/1.1 200 OK\r\nX-A:"] {
        let server = slow(start);
        let started = Instant::now();
        Window::with(reader(&server.url), limited(limits)).expect("took too long");
        assert!(started.elapsed() < Duration::from_secs(6), "{start}");
    }
    // Headers for ever.
    let server = Server::raw(|_, mut stream| {
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\n");
        while stream.write_all(b"X-More: and more\r\n").is_ok() {}
    });
    Window::with(reader(&server.url), limited(limits)).expect("problem: “rows”");
}

/// Every part is small enough by itself, but all of them would fill the
/// memory of the computer.
#[test]
fn a_list_in_parts_has_one_limit_for_all_of_them() {
    let server = Server::new(|request| {
        let filler = "x".repeat(1 << 20);
        Answer::json(200, json!([{ "id": request.path, "filler": filler }]))
    });
    let mut project = reader(&server.url);
    service(&mut project).operations[0].pagination = Pagination::page("page", "", 1);
    let limits = Limits {
        bytes: 4 << 20,
        ..Limits::default()
    };
    Window::with(project, limited(limits)).expect("larger than 4 MB");
    assert!(server.seen().len() <= 5, "{}", server.seen().len());
}

#[test]
fn an_answer_that_is_no_list_is_told_and_nothing_breaks() {
    let deep = "[".repeat(200_000);
    let nested = format!("{}{}", "[".repeat(120), "]".repeat(120));
    for (body, told) in [
        ("<html><body>Sign in</body></html>", "not JSON"),
        ("", "0 rows, problem: \""),
        ("null", "0 rows, problem: \""),
        ("{\"id\": 1", "not JSON"),
        ("[1, 2, 3] and more", "not JSON"),
        ("42", "did not answer with a list"),
        ("{\"data\": []}", "did not answer with a list"),
        ("[1, null, [2], {\"a\": {\"$formula\": \"1+1\"}}]", "4 rows"),
        (&deep, "not JSON"),
        (&nested, "1 rows"),
        ("\u{feff}[]", "problem"),
    ] {
        let answer = body.to_string();
        let server = Server::new(move |_| Answer {
            status: 200,
            body: answer.clone(),
            ..Answer::default()
        });
        let mut project = reader(&server.url);
        let mut table = Node::new("table");
        table.id = "table".into();
        table.props.insert("source".into(), "rows".into());
        project.pages[0].root.children.push(table);
        Window::new(project).expect(told).expect("Loading No");
    }
    // Not even HTTP, and nobody at all.
    let server = Server::raw(|_, mut stream| {
        let _ = stream.write_all(b"\x00\x01\x02 220 mail ready\r\n\r\n");
    });
    Window::new(reader(&server.url)).expect("0 rows, problem: “rows”");
    let server = Server::raw(|_, stream| drop(stream));
    Window::new(reader(&server.url)).expect("0 rows, problem: “rows”");
}

#[test]
fn a_value_never_becomes_a_header_or_a_second_request() {
    let server = Server::new(|_| Answer::json(200, json!([])));
    let mut project = reader(&server.url);
    let rest = service(&mut project);
    rest.headers = vec![Header::new("X-Note", HeaderValue::text("n {note}"))];
    rest.operations[0].path = "/rows/{note}".into();
    rest.operations[0].query = vec![QueryItem::new("a\r\nb", "{note}")];
    let mut note = Variable::new("note", VariableKind::Text);
    note.initial = "x\r\nX-Evil: 1\r\n\r\nGET /evil HTTP/1.1".into();
    project.variables = vec![note.clone()];
    Window::new(project.clone()).expect("characters that cannot be sent");
    assert!(server.seen().is_empty(), "{:?}", server.seen());
    // The same in the address only is harmless, because it is encoded.
    service(&mut project).headers.clear();
    Window::new(project).expect("problem: \"");
    let seen = server.seen();
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert!(seen[0].path.contains("%0D%0AX-Evil%3A%201"), "{seen:?}");
    assert!(seen[0].header("X-Evil").is_none());
}

/// People copy `Content-Type: application/json` from the manual of a service.
#[test]
fn a_header_of_the_project_is_sent_once() {
    let server = Server::new(|request| {
        let count = |name: &str| {
            let same = |header: &&(String, String)| header.0.eq_ignore_ascii_case(name);
            request.headers.iter().filter(same).count()
        };
        let counts = json!([count("content-type"), count("accept"), count("user-agent")]);
        Answer::json(200, json!([{ "id": 1, "counts": counts }]))
    });
    let mut project = reader(&server.url);
    service(&mut project).headers = vec![
        Header::new(
            "content-type",
            HeaderValue::text("application/vnd.api+json"),
        ),
        Header::new("Accept", HeaderValue::text("application/vnd.api+json")),
        Header::new("User-Agent", HeaderValue::text("Shop")),
    ];
    service(&mut project)
        .operations
        .push(Operation::new("Send", Purpose::Other, Method::Post, "/send").body("hello"));
    let send = Step::CallSource {
        source: "rows".into(),
        operation: "Send".into(),
        input: Default::default(),
    };
    let show = Step::ShowMessage {
        text: "Got {FIRST(result).counts}".into(),
        tone: Default::default(),
    };
    let actions = vec![send.into(), show.into()];
    project.pages[0].root.children.push(button("Send", actions));
    let mut window = Window::new(project);
    window.click("Send").expect("Got 1, 1, 1");
    let sent = &server.asked("POST", "/send")[0];
    assert_eq!(
        sent.header("Content-Type"),
        Some("application/vnd.api+json")
    );
}
