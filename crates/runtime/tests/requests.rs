//! What applications ask of web services in real life: keys in the address,
//! forms with files, signing in through the browser, and lists that follow
//! what somebody chooses.

mod common;

use std::cell::RefCell;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::server::{Answer, Server};
use common::{template, Window};
use serde_json::json;
use sha2::{Digest, Sha256};
use studio_model::source::RestSource;
use studio_model::{
    Action, BodyKind, DataSource, Method, Node, OAuth, Operation, Pagination, Project, Purpose,
    QueryItem, SignIn, SourceKind, Step, Tone, Value, Variable, VariableKind,
};
use studio_runtime::{Answered, FileDialogs, Limits, MemorySecrets, OpenAsk, SaveAsk, Services};

fn node<const N: usize>(kind: &str, name: &str, props: [(&str, Value); N]) -> Node {
    let mut node = Node::new(kind);
    node.id = name.into();
    node.name = name.into();
    node.props
        .extend(props.map(|(key, value)| (key.to_string(), value)));
    node
}

fn text(name: &str, content: &str) -> Node {
    node("text", name, [("text", content.into())])
}

fn button(label: &str, steps: Vec<Step>) -> Node {
    let mut node = node("button", "", [("label", label.into())]);
    node.id = format!("button {label}");
    let actions = steps.into_iter().map(Action::new).collect();
    node.events.insert("click".into(), actions);
    node
}

fn message(content: &str) -> Step {
    Step::ShowMessage {
        text: content.into(),
        tone: Tone::Info,
    }
}

fn project(url: &str, operations: Vec<Operation>, children: Vec<Node>) -> Project {
    let mut project = template("blank");
    project.sources = vec![DataSource::new(
        "things",
        SourceKind::Rest(RestSource {
            base_url: url.into(),
            operations,
            ..RestSource::default()
        }),
    )];
    let start = project.start_page.clone();
    project.page_mut(&start).unwrap().root.children = children;
    project
}

fn list() -> Operation {
    Operation::new("List", Purpose::List, Method::Get, "/things")
}

#[test]
fn a_key_in_the_address_is_never_shown_and_never_leaves_its_service() {
    let other = Server::new(|_| Answer::json(500, json!({})));
    let to = other.url.clone();
    let server = Server::new(move |request| {
        // Repeats the whole address, as some services do.
        let query = request.path.split_once('?').map_or("", |parts| parts.1);
        Answer::redirect(302, format!("{to}/moved?{query}"))
    });
    let mut operation = list();
    operation.query = vec![
        QueryItem::new("page", 2),
        QueryItem::secret("api_key", "map key"),
    ];
    let project = project(
        &server.url,
        vec![operation],
        vec![text("names", "{things.count} {things.error}")],
    );
    let mut window = Window::new(project);
    window.expect("map key");
    window.enter("map key", "s3 cret&").click("Continue");
    window.expect("has a problem of its own");
    let dump = window.ui.access_dump();
    assert!(!dump.contains("s3"), "{dump}");
    let asked = server.asked("GET", "/things");
    assert_eq!(asked[0].path, "/things?page=2&api_key=s3%20cret%26");
    assert_eq!(other.seen()[0].path, "/moved?page=2");
}

#[test]
fn a_list_follows_what_its_request_uses() {
    let server = Server::new(|request| {
        let city = request.path.rsplit('=').next().unwrap().to_string();
        // The first answer is the slowest one.
        let after = if city == "Bonn" { 400 } else { 5 };
        let name = format!("From {city}");
        Answer::json(200, json!([{ "id": 1, "name": name }])).after(Duration::from_millis(after))
    });
    let mut operation = list();
    operation.query = vec![QueryItem::new("city", Value::formula("town"))];
    let set = |town: &str| Step::SetVariable {
        variable: "town".into(),
        value: town.into(),
    };
    let mut project = project(
        &server.url,
        vec![operation],
        vec![
            text("names", "{FIRST(things.rows).name}"),
            button("Bonn", vec![set("Bonn")]),
            button("Many", vec![set("A"), set("B"), set("Oslo")]),
            button("Same", vec![set("Oslo")]),
        ],
    );
    let mut town = Variable::new("town", VariableKind::Text);
    town.initial = "Rome".into();
    project.variables = vec![town];
    let mut window = Window::new(project);
    window.expect("From Rome");
    window.ui.click_label("Bonn");
    window.ui.advance(3);
    while server.asked("GET", "/things?city=Bonn").is_empty() {
        window.ui.advance(1);
        std::thread::sleep(Duration::from_millis(5));
    }
    // Oslo is there long before the answer for Bonn.
    window.click("Many").expect("From Oslo");
    std::thread::sleep(Duration::from_millis(450));
    window.rest().expect("From Oslo");
    window.click("Same");
    let asked: Vec<String> = server.seen().into_iter().map(|one| one.path).collect();
    assert_eq!(
        asked,
        [
            "/things?city=Rome",
            "/things?city=Bonn",
            "/things?city=Oslo"
        ]
    );
}

#[test]
fn a_record_is_sent_without_saying_so() {
    let server = Server::new(|_| Answer::json(200, json!([])));
    let operations = vec![
        list(),
        Operation::new("Add", Purpose::Create, Method::Post, "/things"),
        Operation::new(
            "Change",
            Purpose::Update,
            Method::Patch,
            "/things/{input.id}",
        ),
        Operation::new(
            "Remove",
            Purpose::Delete,
            Method::Delete,
            "/things/{input.id}",
        ),
    ];
    let values = || [("name".to_string(), Value::text("Ana"))].into();
    let source = || "things".to_string();
    let project = project(
        &server.url,
        operations,
        vec![button(
            "Go",
            vec![
                Step::CreateRecord {
                    source: source(),
                    values: values(),
                },
                Step::UpdateRecord {
                    source: source(),
                    key: 7.into(),
                    values: values(),
                },
                Step::DeleteRecord {
                    source: source(),
                    key: 7.into(),
                },
                message("Done"),
            ],
        )],
    );
    Window::new(project).click("Go").expect("Done");
    assert_eq!(
        server.asked("POST", "/things")[0].json(),
        json!({ "name": "Ana" })
    );
    assert_eq!(
        server.asked("PATCH", "/things/7")[0].json(),
        json!({ "id": 7, "name": "Ana" })
    );
    assert_eq!(server.asked("DELETE", "/things/7")[0].body, "");
}

/// A dialog in which somebody chooses this file.
struct Chosen(PathBuf);

impl FileDialogs for Chosen {
    fn open(&self, _: OpenAsk, answered: Answered) {
        answered(self.0.clone());
    }

    fn save(&self, _: SaveAsk, _: Answered) {}
}

#[test]
fn forms_and_files() {
    let server = Server::new(|_| Answer::json(200, json!({ "ok": true })));
    let mut form = Operation::new("Form", Purpose::Other, Method::Post, "/form");
    form.body = Value::record([
        ("name", Value::formula("input.name")),
        ("tags", Value::List(vec!["a".into(), "b".into()])),
        ("yes", true.into()),
        ("nothing", Value::Empty),
    ]);
    form.body_kind = BodyKind::Form;
    let mut upload = Operation::new("Upload", Purpose::Other, Method::Post, "/upload");
    upload.body = Value::record([
        ("title", Value::text("My file")),
        ("file", Value::formula("input.path")),
    ]);
    upload.body_kind = BodyKind::Multipart;
    upload.files = vec!["file".into()];
    let call = |operation: &str, name: &str, value: Value| Step::CallSource {
        source: "things".into(),
        operation: operation.into(),
        input: [(name.to_string(), value)].into(),
    };
    let file = std::env::temp_dir().join(format!("studio-upload-{}.csv", std::process::id()));
    std::fs::write(&file, "a;b\nü;1\n").unwrap();
    let project = project(
        &server.url,
        vec![form, upload],
        vec![
            node(
                "file_picker",
                "chosen",
                [
                    ("label", "File".into()),
                    ("button_label", "Choose a file".into()),
                ],
            ),
            button(
                "Send",
                vec![call("Form", "name", "Ana & Ben=ü".into()), message("Sent")],
            ),
            button(
                "Upload",
                vec![
                    call("Upload", "path", Value::formula("chosen.value")),
                    message("Uploaded"),
                ],
            ),
            button("Steal", vec![call("Upload", "path", "/etc/hosts".into())]),
        ],
    );
    let services = Services {
        files: Some(Rc::new(Chosen(file.clone()))),
        ..Services::in_memory()
    };
    let mut window = Window::with(project, services);
    window.click("Send").expect("Sent");
    let sent = &server.asked("POST", "/form")[0];
    assert_eq!(
        sent.header("Content-Type"),
        Some("application/x-www-form-urlencoded")
    );
    assert_eq!(
        sent.body,
        "name=Ana%20%26%20Ben%3D%C3%BC&tags=a&tags=b&yes=true"
    );

    // Only what a person chose is read from the disk.
    window
        .click("Steal")
        .expect("Only a file that you chose can be sent");
    assert!(server.asked("POST", "/upload").is_empty());
    window
        .click("Choose a file")
        .click("Upload")
        .expect("Uploaded");
    std::fs::remove_file(&file).unwrap();
    let sent = &server.asked("POST", "/upload")[0];
    let kind = sent.header("Content-Type").unwrap();
    let mark = kind.strip_prefix("multipart/form-data; boundary=").unwrap();
    let parts: Vec<&str> = sent.body.split(&format!("--{mark}")).collect();
    assert_eq!(parts.len(), 4, "{}", sent.body);
    assert!(parts[1].contains("name=\"file\"; filename=\"studio-upload-"));
    assert!(parts[1].ends_with("Content-Type: text/csv\r\n\r\na;b\nü;1\n\r\n"));
    assert_eq!(
        parts[2],
        "\r\nContent-Disposition: form-data; name=\"title\"\r\n\r\nMy file\r\n"
    );
}

#[test]
fn a_list_that_was_cut_says_so() {
    let server = Server::new(|_| {
        let rows: Vec<_> = (1..=30).map(|id| json!({ "id": id })).collect();
        Answer::json(200, json!(rows))
    });
    let mut table = node("table", "grid", [("source", "things".into())]);
    table.layout.height = studio_model::Size::Fixed(200.0);
    let gone = node("table", "gone", [("source", "sold".into())]);
    let mut every = list();
    every.pagination = Pagination::None;
    let project = project(&server.url, vec![every], vec![table, gone]);
    let services = |rows| Services {
        limits: Limits {
            rows,
            ..Limits::default()
        },
        ..Services::in_memory()
    };
    Window::with(project.clone(), services(20))
        .expect("Only the first 20 rows are used here.")
        .expect("There is no data source “sold” any more");
    Window::with(project, services(30)).expect_not("Only the first");
}

// -- signing in through the browser -------------------------------------------

fn field(text: &str, name: &str) -> Option<String> {
    let query = text.rsplit('?').next()?;
    let found = query
        .split('&')
        .find_map(|pair| pair.strip_prefix(&format!("{name}=")));
    found.map(|value| {
        value
            .replace("%3A", ":")
            .replace("%2F", "/")
            .replace("%20", " ")
    })
}

/// Opens an address like a browser and gives the page.
fn visit(url: &str) -> String {
    let rest = url.strip_prefix("http://").unwrap();
    let (host, path) = rest.split_once('/').unwrap();
    let mut stream = TcpStream::connect(host).unwrap();
    write!(stream, "GET /{path} HTTP/1.1\r\nHost: {host}\r\n\r\n").unwrap();
    let mut page = String::new();
    stream.read_to_string(&mut page).unwrap();
    page
}

fn base64_url(bytes: &[u8]) -> String {
    const LETTERS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let bits: String = bytes.iter().map(|byte| format!("{byte:08b}")).collect();
    let bits: Vec<char> = bits.chars().collect();
    bits.chunks(6)
        .map(|six| {
            let text: String = six.iter().collect();
            let number = usize::from_str_radix(&format!("{text:0<6}"), 2).unwrap();
            LETTERS[number] as char
        })
        .collect()
}

/// A service with a page for signing in. Its tokens end after no time, so each
/// one has to be renewed, and an old renewal works only once.
struct Login {
    server: Server,
    challenge: Arc<Mutex<String>>,
}

impl Login {
    fn new() -> Self {
        let challenge: Arc<Mutex<String>> = Arc::default();
        let wanted = challenge.clone();
        let number = Mutex::new(0);
        let server = Server::new(move |request| {
            let mut number = number.lock().unwrap();
            let form = format!("?{}", request.body);
            let new = |number: &mut i32| {
                *number += 1;
                Answer::json(
                    200,
                    json!({
                        "access_token": format!("access-{number}"),
                        "refresh_token": format!("renew-{number}"),
                        "expires_in": 0,
                    }),
                )
            };
            let now = format!("Bearer access-{number}");
            let known = request.header("Authorization") == Some(now.as_str());
            match (request.path.as_str(), field(&form, "grant_type").as_deref()) {
                ("/token", Some("authorization_code")) => {
                    let proof = field(&form, "code_verifier").unwrap();
                    let proof = base64_url(&Sha256::digest(proof.as_bytes()));
                    if proof != *wanted.lock().unwrap()
                        || field(&form, "code").as_deref() != Some("the code")
                    {
                        return Answer::json(400, json!({ "error": form }));
                    }
                    new(&mut number)
                }
                ("/token", _) => {
                    let old = format!("renew-{number}");
                    if field(&form, "refresh_token") != Some(old) {
                        return Answer::json(400, json!({ "error": "invalid_grant" }));
                    }
                    new(&mut number)
                }
                ("/me", _) if known => Answer::json(200, json!({ "name": "Ana", "roles": ["x"] })),
                ("/things", _) if known => Answer::json(200, json!([{ "id": 1, "name": "Tea" }])),
                _ => Answer::json(401, json!({})),
            }
        });
        Self { server, challenge }
    }

    fn project(&self) -> Project {
        let mut project = project(
            &self.server.url,
            vec![
                list(),
                Operation::new("Me", Purpose::Other, Method::Get, "/me"),
            ],
            vec![
                text("names", "{user.name} sees {FIRST(things.rows).name}"),
                button("Leave", vec![Step::SignOut]),
                button(
                    "Again",
                    vec![Step::Refresh {
                        source: "things".into(),
                    }],
                ),
            ],
        );
        let start = project.start_page.clone();
        project.page_mut(&start).unwrap().needs_sign_in = true;
        let mut page = studio_model::Page::new("login", "Login");
        page.root.children = vec![button(
            "Sign in",
            vec![Step::SignIn {
                input: Default::default(),
                stay: true.into(),
            }],
        )];
        project.pages.push(page);
        let mut sign_in = SignIn::new("things", "Me", "login");
        sign_in.roles_path = "roles".into();
        sign_in.user_path = String::new();
        let mut oauth = OAuth::new(
            format!("{}/authorize", self.server.url),
            format!("{}/token", self.server.url),
            "app 1",
        );
        oauth.scopes = "things:read me".into();
        sign_in.oauth = Some(oauth);
        project.sign_in = Some(sign_in);
        project
    }
}

#[test]
fn signing_in_through_the_browser() {
    let login = Login::new();
    let mut project = login.project();
    project.sign_in.as_mut().unwrap().user_path = "name".into();
    let pages: Arc<Mutex<Vec<String>>> = Arc::default();
    let (seen, challenge) = (pages.clone(), login.challenge.clone());
    let secrets = Rc::new(MemorySecrets::default());
    let services = Services {
        secrets: secrets.clone(),
        open_link: Rc::new(move |url| {
            assert_eq!(field(url, "code_challenge_method").as_deref(), Some("S256"));
            assert_eq!(field(url, "client_id").as_deref(), Some("app 1"));
            assert_eq!(field(url, "scope").as_deref(), Some("things:read me"));
            *challenge.lock().unwrap() = field(url, "code_challenge").unwrap();
            let back = field(url, "redirect_uri").unwrap();
            assert!(back.starts_with("http://127.0.0.1:"));
            let state = field(url, "state").unwrap();
            let seen = seen.clone();
            std::thread::spawn(move || {
                // Somebody else on this computer does not know the state.
                let wrong = visit(&format!("{back}?code=stolen&state=x"));
                let right = visit(&format!("{back}?code=the%20code&state={state}"));
                seen.lock().unwrap().extend([wrong, right]);
            });
            Ok(())
        }),
        ..Services::in_memory()
    };
    let mut window = Window::with(project.clone(), services.clone());
    window.click("Sign in").expect("Ana sees Tea");
    window.expect_not("Sign in in your browser");
    let pages = pages.lock().unwrap();
    assert!(pages[0].starts_with("HTTP/1.1 404"));
    assert!(pages[1].contains("You are signed in"));
    // Every request needed a new token, and the last one is the one that is kept.
    window.click("Again").expect("Ana sees Tea");
    let mut later = Window::with(project, services);
    later.expect("Ana sees Tea");
    later.click("Leave").expect("Sign in").expect_not("Tea");
    assert!(secrets.names().is_empty());
}

#[test]
fn a_sign_in_in_the_browser_can_be_given_up() {
    let login = Login::new();
    let opened = Rc::new(RefCell::new(0));
    let count = opened.clone();
    let services = Services {
        open_link: Rc::new(move |_| {
            *count.borrow_mut() += 1;
            Ok(())
        }),
        ..Services::in_memory()
    };
    let mut window = Window::with(login.project(), services);
    // Nobody waits here for the browser: it does not come back.
    let press = |window: &mut Window, label: &str| {
        window.ui.click_label(label);
        window.ui.advance(60);
    };
    press(&mut window, "Sign in");
    window.expect("Sign in in your browser");
    press(&mut window, "Open the page again");
    window.expect("Sign in in your browser");
    assert_eq!(*opened.borrow(), 2);
    press(&mut window, "Cancel");
    window.rest().expect_not("Sign in in your browser");
    // The button works again.
    press(&mut window, "Sign in");
    window.expect("Sign in in your browser");
    press(&mut window, "Cancel");
    window.rest();
}
