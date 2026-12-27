//! An exported project talks to a web service on this computer.

#[path = "common/build.rs"]
mod build;
mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

use build::{drive, exported, Folder};
use common::{node, on};
use studio_model::templates::blank;
use studio_model::{
    Action, DataSource, Field, Header, HeaderValue, Method, Operation, Purpose, QueryItem,
    RestSource, SourceKind, Step, Value, Variable, VariableKind,
};

/// Keeps people in memory and writes down what was asked.
fn serve(listener: TcpListener, log: Arc<Mutex<Vec<String>>>) {
    let mut people: Vec<(u32, String)> = vec![(1, "Ana".into()), (2, "Ben".into())];
    for stream in listener.incoming() {
        let _hung_up = answer(
            stream.expect("somebody connects"),
            &mut people,
            &mut log.lock().unwrap(),
        );
    }
}

fn answer(
    mut stream: TcpStream,
    people: &mut Vec<(u32, String)>,
    log: &mut Vec<String>,
) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut length = 0;
    let mut language = String::new();
    loop {
        let mut header = String::new();
        reader.read_line(&mut header)?;
        let header = header.trim().to_lowercase();
        if header.is_empty() {
            break;
        }
        if let Some(value) = header.strip_prefix("content-length:") {
            length = value.trim().parse().unwrap_or(0);
        }
        if let Some(value) = header.strip_prefix("accept-language:") {
            language = value.trim().into();
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    let body = String::from_utf8_lossy(&body).into_owned();
    let request = line.trim().trim_end_matches(" HTTP/1.1").to_string();
    log.push(format!("{request} {language} {body}").trim().to_string());

    let sent: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
    let name = sent["name"].as_str().unwrap_or_default().to_string();
    let (method, path) = request.split_once(' ').unwrap_or_default();
    let id = path
        .rsplit('/')
        .next()
        .and_then(|id| id.parse().ok())
        .unwrap_or(0);
    let (status, text) = match method {
        "GET" => {
            let rows: Vec<_> = people
                .iter()
                .map(|(id, name)| serde_json::json!({"id": id, "name": name}))
                .collect();
            ("200 OK", serde_json::json!({"data": {"people": rows}}))
        }
        "POST" if name.is_empty() => (
            "422 Unprocessable Content",
            serde_json::json!({"message": "A person needs a name."}),
        ),
        "POST" => {
            people.push((3, name.clone()));
            ("201 Created", serde_json::json!({"id": 3, "name": name}))
        }
        "PUT" => {
            people
                .iter_mut()
                .filter(|one| one.0 == id)
                .for_each(|one| one.1.clone_from(&name));
            ("200 OK", serde_json::json!({"id": id, "name": name}))
        }
        _ => {
            people.retain(|one| one.0 != id);
            ("200 OK", serde_json::Value::Null)
        }
    };
    let text = text.to_string();
    write!(
        stream,
        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\
         connection: close\r\n\r\n{text}",
        text.len()
    )
}

#[test]
#[ignore = "compiles silka and an application, which takes minutes; run it with -- --ignored"]
fn records_are_loaded_added_changed_and_deleted() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let log = Arc::new(Mutex::new(Vec::new()));
    let kept = log.clone();
    std::thread::spawn(move || serve(listener, kept));

    let input = |name: &str| Value::formula(format!("input.{name}"));
    let rest = RestSource {
        base_url: format!("http://127.0.0.1:{port}/v1"),
        headers: vec![Header::new("Accept-Language", HeaderValue::text("id"))],
        operations: vec![
            Operation {
                query: vec![
                    QueryItem::new("sort", "first name & more"),
                    QueryItem::new("city", "{city}"),
                ],
                ..Operation::new("list", Purpose::List, Method::Get, "/people")
            }
            .rows_at("data.people"),
            Operation::new("add", Purpose::Create, Method::Post, "/people")
                .body(Value::record([("name", input("name"))])),
            Operation::new("change", Purpose::Update, Method::Put, "/people/{input.id}")
                .body(Value::record([("name", input("name"))])),
            Operation::new(
                "remove",
                Purpose::Delete,
                Method::Delete,
                "/people/{input.id}",
            ),
        ],
        ..RestSource::default()
    };
    let mut project = blank("Service");
    let mut people = DataSource::new("people", SourceKind::Rest(rest));
    people.fields = vec![Field::new("name", "Name", VariableKind::Text)];
    project.sources.push(people);
    project
        .variables
        .push(Variable::new("city", VariableKind::Text));
    let source = || "people".to_string();
    let named = |name: &str| [("name".to_string(), Value::text(name))].into();
    let steps = [
        (
            "Add",
            Step::CreateRecord {
                source: source(),
                values: named("Chen & co"),
            },
        ),
        (
            "Wrong",
            Step::CreateRecord {
                source: source(),
                values: named(""),
            },
        ),
        (
            "Change",
            Step::UpdateRecord {
                source: source(),
                key: 2.0.into(),
                values: named("Benny"),
            },
        ),
        (
            "Remove",
            Step::DeleteRecord {
                source: source(),
                key: 1.0.into(),
            },
        ),
    ];
    let mut children: Vec<_> = steps
        .into_iter()
        .map(|(label, step)| {
            let button = node("button", &label.to_lowercase(), &[("label", label.into())]);
            on(button, "click", vec![Action::new(step)])
        })
        .collect();
    children.push(node("table", "all", &[("source", "people".into())]));
    project.pages[0].root.children = children;
    common::finish(&mut project);

    let folder = Folder::new("service");
    assert_eq!(exported(&project, &folder, "out").todos, []);
    drive(&folder.join("out"), include_str!("drive/service.rs"));
    let log = log.lock().unwrap();
    for wanted in [
        "GET /v1/people?sort=first%20name%20%26%20more id",
        "POST /v1/people id {\"name\":\"Chen & co\"}",
        "PUT /v1/people/2 id {\"name\":\"Benny\"}",
        "DELETE /v1/people/1 id",
        // The rows were loaded again, once, when the variable changed.
        "GET /v1/people?sort=first%20name%20%26%20more&city=Rome id",
    ] {
        assert!(
            log.iter().any(|line| line == wanted),
            "{wanted} is not in {log:#?}"
        );
    }
    assert!(
        !log.iter().any(|line| line.contains("city=Ro ")),
        "{log:#?}"
    );
}
