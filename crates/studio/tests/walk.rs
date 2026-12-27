//! Whole applications made by somebody who opens the Studio for the first time,
//! with real servers, up to the finished programs. They need Docker and the
//! players in `runtimes`, so they are run by hand, one at a time:
//!
//! ```bash
//! SILKA_STUDIO_RUNTIMES=$PWD/runtimes cargo test -p silka-studio --test walk -- --ignored --test-threads=1 a_shop a_guest
//! ```
//!
//! `an_application_described_in_words` asks a real service and has to be told
//! which one.

// The finished programs are started with tools of macOS and Linux.
#![cfg(unix)]

mod common;
#[path = "../../assistant/tests/common/mod.rs"]
mod fake;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{
    assert_named, built_player, has_text, keep_secrets, press, reach, until, write, Camera, Drive,
    Player, Safe, Service,
};
use fake::{Fake, Reply};
use silka::core::input::NamedKey;
use silka::paint::Point;
use silka_studio::assistant::{Fate, Tested};
use silka_studio::build_dialog::{Part, Stage};
use studio_model::{Series, Severity, Value};
use studio_package::Target;
use studio_runtime::SecretStore;

const PASSWORD: &str = "Str0ng-pass-41";

const TABLES: &str = "
CREATE TABLE customers (id serial PRIMARY KEY, name text NOT NULL, email text, city text);
CREATE TABLE products (id serial PRIMARY KEY, name text NOT NULL, price numeric(10,2) NOT NULL,
  stock integer NOT NULL DEFAULT 0, for_sale boolean NOT NULL DEFAULT true);
CREATE TABLE orders (id serial PRIMARY KEY, customer_id integer REFERENCES customers(id),
  total numeric(10,2) NOT NULL, state text NOT NULL, ordered_on date NOT NULL);
INSERT INTO customers (name, email, city) VALUES
  ('Rina Hartono', 'rina@example.com', 'Bandung'), ('Tom Baker', 'tom@example.com', 'Leeds'),
  ('Mei Lin', 'mei@example.com', 'Penang');
INSERT INTO products (name, price, stock) VALUES ('Coffee beans', 12.50, 40), ('Tea pot', 28, 7),
  ('Mug', 6.25, 120);
INSERT INTO orders (customer_id, total, state, ordered_on) VALUES
  (1, 37.50, 'Paid', '2026-11-03'), (2, 28.00, 'Open', '2026-12-05'),
  (3, 18.75, 'Paid', '2026-12-19'), (1, 62.50, 'Sent', '2026-12-20');
";

/// PostgreSQL in Docker, gone when this is dropped, also after a failure.
struct Postgres {
    name: String,
    port: String,
}

fn docker(arguments: &[&str]) -> Result<String, String> {
    let output = Command::new("docker").args(arguments).output().unwrap();
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_string();
    if output.status.success() {
        Ok(text(&output.stdout))
    } else {
        Err(text(&output.stderr))
    }
}

impl Postgres {
    fn start() -> Self {
        let name = format!("silka-studio-test-walk-{}", std::process::id());
        let password = format!("POSTGRES_PASSWORD={PASSWORD}");
        // The same port inside, where the application for Linux runs later.
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = free.local_addr().unwrap().port().to_string();
        drop(free);
        docker(&[
            "run",
            "-d",
            "--name",
            &name,
            "--memory",
            "1g",
            "-p",
            &format!("127.0.0.1:{port}:{port}"),
            "-e",
            &password,
            "-e",
            "POSTGRES_DB=shop",
            "postgres:16",
            "-c",
            &format!("port={port}"),
        ])
        .unwrap();
        let server = Self { name, port };
        // It starts twice; the second time it also listens to others.
        for _ in 0..120 {
            if server.ask("SELECT 1").is_ok() {
                server.ask(TABLES).unwrap();
                return server;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        panic!("PostgreSQL does not start");
    }

    fn ask(&self, sql: &str) -> Result<String, String> {
        docker(&[
            "exec",
            &self.name,
            "psql",
            "-h",
            "127.0.0.1",
            "-p",
            &self.port,
            "-U",
            "postgres",
            "-d",
            "shop",
            "-v",
            "ON_ERROR_STOP=1",
            "-qAt",
            "-c",
            sql,
        ])
    }
}

impl Drop for Postgres {
    fn drop(&mut self) {
        let _ = docker(&["rm", "-f", "-v", &self.name]);
    }
}

/// The office of the shop, which knows who works there.
fn office() -> Service {
    Service::new(|request| {
        let ok = request.line.starts_with("POST /login")
            && request.body.contains("ana")
            && request.body.contains("s3cret-pass");
        if ok {
            let body = serde_json::json!({
                "token": "t-8841",
                "user": {"name": "Ana", "email": "ana@example.com", "roles": ["owner"]}
            });
            (200, body.to_string())
        } else {
            (401, r#"{"message": "Wrong name or password"}"#.into())
        }
    })
}

#[test]
#[ignore = "starts PostgreSQL in Docker"]
fn a_shop_with_a_database() {
    let mut see = Camera::new();
    let shop = Postgres::start();
    let office = office();
    let mut d = Drive::start();
    keep_secrets(&d);

    // A new project.
    see.shoot(&mut d, "w01-start");
    d.click("Blank");
    d.cmd('a');
    d.type_text("Corner shop");
    d.key(NamedKey::Enter);
    d.wait();

    // The database.
    d.studio.run("data.database");
    d.settle();
    see.shoot(&mut d, "w02-database");
    write(&mut d, "Server", "127.0.0.1");
    write(&mut d, "Port", &shop.port);
    write(&mut d, "User of the database", "postgres");
    see.shoot(&mut d, "w03-filled");
    let password = label_with(&d, "for trying");
    write(&mut d, &password, PASSWORD);
    press(&mut d, "Test connection");
    until(&mut d, "an answer", |d| !has_text(d, "Connecting"));
    see.shoot(&mut d, "w04-tested");
    press(&mut d, "Off");
    press(&mut d, "Show the databases");
    until(&mut d, "the databases", |d| {
        d.ui.has_label("Databases of the server")
    });
    press(&mut d, "Databases of the server");
    d.choose("shop");
    press(&mut d, "Test connection");
    until(&mut d, "it works", |d| has_text(d, "It works"));
    see.shoot(&mut d, "w05-works");
    press(&mut d, "Choose a table");
    press(&mut d, "Show the tables");
    until(&mut d, "the tables", |d| {
        d.ui.has_label("Table public.customers")
    });
    press(&mut d, "Table public.customers");
    until(&mut d, "its rows", |d| has_text(d, "Bandung"));
    see.shoot(&mut d, "w06-table");
    assert_named(&d, "tables");
    press(&mut d, "Use this table");
    see.shoot(&mut d, "w07-used");
    assert!(d.studio.peek(|p| p.source("customers").is_some()).unwrap());
    for table in ["orders", "products"] {
        d.click("Tables");
        press(&mut d, &format!("Table public.{table}"));
        until(&mut d, "its rows", |d| d.ui.has_label("First rows"));
        press(&mut d, "Add it as more data");
    }
    see.shoot(&mut d, "w08-three-tables");
    press(&mut d, "Done");
    see.shoot(&mut d, "w09-data");
    for table in ["customers", "orders", "products"] {
        d.studio.edit_source(table);
        d.settle();
        press(&mut d, "Make a page from this data");
        d.wait();
        see.shoot(&mut d, &format!("w10-page-{table}"));
    }

    // Signing in, with the command somebody of the office gave.
    d.studio.run("data.import");
    d.settle();
    let at = d.control("Description, command or answer");
    d.click_at(at);
    silka::core::clipboard::write_text(&format!(
        "curl -X POST {}/login -H 'Content-Type: application/json' -d \
         '{{\"email\":\"a@example.com\",\"password\":\"example\"}}'",
        office.url
    ));
    d.cmd('v');
    see.shoot(&mut d, "w11-office");
    press(&mut d, "Add to the data");
    press(&mut d, "Done");
    d.studio.run("data.sign_in");
    d.settle();
    press(&mut d, "People sign in");
    press(&mut d, "Make the pages");
    d.wait();
    see.shoot(&mut d, "w12-signing-in");
    write(&mut d, "Try with email", "ana@example.com");
    write(&mut d, "Try with password", "s3cret-pass");
    press(&mut d, "Try it");
    until(&mut d, "the answer", |d| has_text(d, "t-8841"));
    see.shoot(&mut d, "w13-answer");
    assert!(has_text(&d, "chosen"), "the parts are found by themselves");
    see.shoot(&mut d, "w14-parts");
    press(&mut d, "Done");
    for page in ["Sign in", "Home"] {
        let id = d
            .studio
            .peek(|p| {
                p.pages
                    .iter()
                    .find(|one| one.name == page)
                    .unwrap()
                    .id
                    .clone()
            })
            .unwrap();
        d.studio.open_page(&id);
        d.settle();
        see.shoot(&mut d, &format!("w15-{page}"));
    }

    // An overview on the first page.
    let paper = d.on_canvas(&d.root().id);
    let top = Point::new(paper.center().x, paper.min_y() + 60.0);
    let from = d.ui.require_center("Heading");
    d.drag(from, top);
    let title = d.first("heading").id;
    d.double_click(d.on_canvas(&title).center());
    d.cmd('a');
    d.type_text("Overview of the shop");
    d.key(NamedKey::Enter);
    see.shoot(&mut d, "w16-heading");
    let last = |d: &Drive, kind: &str| {
        let mut found = Vec::new();
        d.root().walk(&mut |n| {
            if n.kind == kind {
                found.push(n.id.clone());
            }
        });
        found.pop().unwrap()
    };
    // Three figures next to each other in a grid, and a chart below.
    let below = |d: &Drive, id: &String| {
        let at = d.on_canvas(id);
        Point::new(at.center().x, at.max_y() + 6.0)
    };
    let to = below(&d, &title);
    let from = d.ui.require_center("Grid");
    d.drag(from, to);
    see.shoot(&mut d, "w17-grid");
    let grid = last(&d, "grid");
    // The grid comes with four figures as an example.
    let figures: Vec<_> = d
        .node(&grid)
        .children
        .iter()
        .map(|n| n.id.clone())
        .collect();
    for (figure, what) in [
        (0, "Number of orders"),
        (1, "Total of all orders"),
        (2, "Number of customers"),
        (3, "Number of products"),
    ] {
        d.click_at(d.on_canvas(&figures[figure]).center());
        let at = d.control("Names for Value");
        d.click_at(at);
        if figure == 0 {
            see.shoot(&mut d, "w18-names");
        }
        press(&mut d, what);
    }
    d.fill("Label", "Products");
    let to = below(&d, &grid);
    reach(&mut d, "Bar chart");
    let from = d.control("Bar chart");
    d.drag(from, to);
    d.fill("Title", "Orders");
    press(&mut d, "Data");
    see.shoot(&mut d, "w19-chart-data");
    d.choose("orders");
    see.shoot(&mut d, "w20-chart-orders");
    let chart = d.first("bar_chart");
    assert_eq!(chart.prop("category"), Value::text("state"));
    assert_eq!(Series::list_from(&chart.prop("series"))[0].field, "total");

    // The look of the whole application.
    d.studio.run("file.settings");
    d.settle();
    see.shoot(&mut d, "w21-settings");
    press(&mut d, "Accent color");
    d.choose("Green");
    see.shoot(&mut d, "w22-accent");
    d.studio.close_dialog();
    d.settle();

    // Keep it, as a file and as a version.
    d.cmd('s');
    d.settle();
    d.studio.run("view.history");
    d.settle();
    until(&mut d, "the versions", |d| {
        d.ui.has_label("What did you change?")
    });
    d.fill("What did you change?", "The first version of the shop");
    see.shoot(&mut d, "w23-history");
    press(&mut d, "Save a version");
    until(&mut d, "the version", |d| {
        d.ui.has_label("The first version of the shop")
    });
    see.shoot(&mut d, "w24-version");

    // What people see when they use it.
    let mut player = Player::start(
        Command::new(built_player())
            .arg(d.studio.folder.peek().unwrap())
            .arg("--headless"),
    );
    use_the_shop(&mut player, &shop, "p");
    drop(player);

    // The finished application, for all systems at once.
    let files = build_for_all(&mut d, &mut see, "w");

    // The one for this computer, when it is a Mac.
    if let Some(app) = file_of(&files, Target::current(), "app") {
        let mut player = mac_player(app);
        use_the_shop(&mut player, &shop, "m");
    }

    // The one for Linux, installed next to the database: the same addresses.
    let linux = if cfg!(target_arch = "aarch64") {
        Target::LinuxArm64
    } else {
        Target::LinuxX64
    };
    let package = file_of(&files, Some(linux), "deb").unwrap();
    let inside = format!("{}:/tmp/shop.deb", shop.name);
    docker(&["cp", package.to_str().unwrap(), &inside]).unwrap();
    let install = "apt-get update -qq && \
        apt-get install -y -qq --no-install-recommends /tmp/shop.deb >/dev/null";
    docker(&["exec", &shop.name, "sh", "-ec", install]).unwrap();
    let port = office.url.rsplit(':').next().unwrap();
    docker(&["exec", "-d", &shop.name, "perl", "-e", RELAY, port]).unwrap();
    let id = d.studio.peek(|p| p.id.clone()).unwrap();
    let mut player =
        Player::start(Command::new("docker").args(["exec", "-i", &shop.name, &id, "--headless"]));
    use_the_shop(&mut player, &shop, "");
}

type Files = Vec<(Target, PathBuf)>;

/// Every kind of file for all six systems, through the dialog.
fn build_for_all(d: &mut Drive, see: &mut Camera, shots: &str) -> Files {
    d.studio.run("run.build");
    let out = d.base.join("out");
    let mut form = d.studio.build.form.peek().unwrap();
    for target in Target::ALL {
        form.set_target(target, true);
        for output in target.outputs() {
            form.set_output(target, *output, true);
        }
    }
    form.place.clone_from(&out);
    d.studio.build.form.set(Some(form));
    d.settle();
    see.shoot(d, &format!("{shots}25-build"));
    let at = d.control("Build");
    d.click_at(at);
    until_for(d, 600, "the applications", |d| {
        !matches!(d.studio.build.stage.peek(), Stage::Building(_))
    });
    see.shoot(d, &format!("{shots}26-built"));
    let parts = match d.studio.build.stage.peek() {
        Stage::Done(parts) => parts,
        other => panic!("nothing was built: {other:?}"),
    };
    let mut files = Vec::new();
    for (target, part) in &parts {
        let Part::Ready(built) = part else {
            panic!("{target:?}: {part:?}");
        };
        assert_eq!(built.files.len(), target.outputs().len());
        files.extend(built.files.iter().map(|file| (*target, file.clone())));
    }
    d.studio.close_dialog();
    d.settle();
    files
}

fn file_of(files: &Files, target: Option<Target>, ending: &str) -> Option<PathBuf> {
    let is = |(own, file): &&(Target, PathBuf)| {
        Some(*own) == target && file.extension().is_some_and(|end| end == ending)
    };
    files.iter().find(is).map(|(_, file)| file.clone())
}

/// The program in a Mac application, without a window.
fn mac_player(app: PathBuf) -> Player {
    let programs = app.join("Contents/MacOS");
    let program = std::fs::read_dir(programs).unwrap().next().unwrap();
    Player::start(Command::new(program.unwrap().path()).arg("--headless"))
}

/// Brings what is sent to a port in the container to the same one of the
/// computer, where the office is.
const RELAY: &str = r#"
use IO::Socket::INET;
my $port = shift;
my $own = IO::Socket::INET->new(LocalAddr => "127.0.0.1", LocalPort => $port,
    Listen => 9, ReuseAddr => 1) or die;
while (my $here = $own->accept) {
    next if fork;
    my $there = IO::Socket::INET->new(PeerAddr => "host.docker.internal", PeerPort => $port) or exit;
    my ($from, $to) = fork ? ($there, $here) : ($here, $there);
    while (sysread($from, my $bytes, 65536)) { syswrite($to, $bytes) }
    shutdown($to, 1);
    exit;
}
"#;

/// A day in the shop. Pictures begin with `shots`; without it there are none,
/// for a computer that cannot make them.
fn use_the_shop(player: &mut Player, shop: &Postgres, shots: &str) {
    let shoot = |player: &mut Player, name: &str| {
        if !shots.is_empty() {
            player.picture(&format!("{shots}{name}"));
        }
    };
    shoot(player, "01-start");
    player.fill("database password", PASSWORD);
    player.click("Continue");
    player.wait("Sign in to continue.");
    shoot(player, "02-sign-in");
    player.fill("Email", "ana@example.com");
    player.fill("Password", "s3cret-pass");
    player.click("Sign in");
    player.wait("Overview of the shop");
    player.wait("146.75");
    shoot(player, "03-overview");
    player.click("Customers");
    player.wait("Rina Hartono");
    shoot(player, "04-customers");
    player.click("New customer");
    player.wait("New customer");
    shoot(player, "05-new");
    player.fill("Name", "Sari Dewi");
    player.fill("City", "Medan");
    player.click("Save");
    player.wait("The customer was saved.");
    player.wait("Sari Dewi");
    let kept = || shop.ask("SELECT name, email, city FROM customers WHERE id > 3");
    assert_eq!(kept().unwrap(), "Sari Dewi||Medan", "it is in the database");
    player.click("Sari Dewi");
    player.click("Edit");
    player.wait("Edit customer");
    player.fill("Email", "sari@example.com");
    player.click("Save");
    player.wait("sari@example.com");
    player.click("Delete");
    player.wait("Delete Sari Dewi?");
    shoot(player, "06-delete");
    player.click("Delete");
    player.wait("The customer was deleted.");
    assert_eq!(kept().unwrap(), "");
    player.click("Account");
    player.wait("Hello Ana");
    player.click("Sign out");
    player.wait("Sign in to continue.");
    player.fill("Email", "ana@example.com");
    player.fill("Password", "guess");
    player.click("Sign in");
    player.wait("Signing in did not work");
    shoot(player, "07-wrong");
}

const KEY: &str = "k-55120";

/// A service that keeps bookings, and only for those who have the key.
fn bookings() -> Service {
    let first = [
        serde_json::json!({"id": 1, "guest": "Rina Hartono", "nights": 2, "arrives": "2026-12-30", "paid": true}),
        serde_json::json!({"id": 2, "guest": "Tom Baker", "nights": 5, "arrives": "2027-01-04", "paid": false}),
    ];
    let rows = Mutex::new(Vec::from(first));
    Service::new(move |request| {
        if !request
            .head
            .to_lowercase()
            .contains(&format!("x-api-key: {KEY}"))
        {
            return (401, r#"{"message": "The key is wrong"}"#.into());
        }
        if request.line.starts_with("POST /v1/login") {
            let ok = request.body.contains("ana@example.com") && request.body.contains("s3cret");
            let answer = serde_json::json!({"data": {
                "access_token": "t-3301",
                "user": {"name": "Ana", "email": "ana@example.com", "roles": ["desk"]}
            }});
            return match ok {
                true => (200, answer.to_string()),
                false => (401, "{}".into()),
            };
        }
        let known = request.head.contains("Bearer t-3301");
        if !known && !request.line.starts_with("GET") {
            return (401, r#"{"message": "Sign in first"}"#.into());
        }
        let mut rows = rows.lock().unwrap();
        let mut words = request.line.split_whitespace();
        let (method, path) = (words.next().unwrap(), words.next().unwrap());
        let id = path.rsplit('/').next().unwrap().parse::<i64>().ok();
        let at = id.and_then(|id| rows.iter().position(|row| row["id"] == id));
        let sent = || serde_json::from_str::<serde_json::Value>(&request.body).unwrap();
        match (method, at) {
            ("GET", None) if path.starts_with("/v1/bookings") => {
                (200, serde_json::json!({"data": *rows}).to_string())
            }
            ("POST", None) => {
                let mut row = sent();
                let id = rows.iter().filter_map(|row| row["id"].as_i64()).max();
                row["id"] = (id.unwrap_or(0) + 1).into();
                rows.push(row.clone());
                (201, row.to_string())
            }
            ("PUT", Some(at)) => {
                for (name, value) in sent().as_object().unwrap() {
                    rows[at][name] = value.clone();
                }
                (200, rows[at].to_string())
            }
            ("DELETE", Some(at)) => {
                rows.remove(at);
                (204, String::new())
            }
            _ => (404, "{}".into()),
        }
    })
}

fn description(address: &str) -> String {
    let booking = serde_json::json!({"$ref": "#/components/schemas/Booking"});
    let id = serde_json::json!([
        {"name": "id", "in": "path", "required": true, "schema": {"type": "integer"}}
    ]);
    let body = serde_json::json!({"content": {"application/json": {"schema": booking.clone()}}});
    let list = serde_json::json!({
        "type": "object",
        "properties": {"data": {"type": "array", "items": booking}}
    });
    let done = serde_json::json!({"200": {"description": "Done"}});
    let all = serde_json::json!({
        "openapi": "3.0.3",
        "info": {"title": "Guest house", "version": "1.0"},
        "servers": [{"url": format!("{address}/v1")}],
        "security": [{"key": []}],
        "paths": {
            "/login": {"post": {
                "summary": "Sign in",
                "requestBody": {"content": {"application/json": {"schema": {
                    "type": "object", "required": ["email", "password"],
                    "properties": {
                        "email": {"type": "string", "format": "email"},
                        "password": {"type": "string", "format": "password"}
                    }
                }}}},
                "responses": {"200": {"description": "Signed in", "content": {"application/json": {
                    "schema": {"type": "object", "properties": {"data": {
                        "type": "object",
                        "properties": {
                            "access_token": {"type": "string"},
                            "user": {"type": "object", "properties": {
                                "name": {"type": "string"},
                                "email": {"type": "string"},
                                "roles": {"type": "array", "items": {"type": "string"}}
                            }}
                        }
                    }}}
                }}}}
            }},
            "/bookings": {
                "get": {"summary": "All bookings", "responses": {"200": {
                    "description": "The bookings",
                    "content": {"application/json": {"schema": list}}
                }}},
                "post": {"summary": "Add a booking", "requestBody": body, "responses": done}
            },
            "/bookings/{id}": {
                "put": {"summary": "Change a booking", "parameters": id,
                    "requestBody": body, "responses": done},
                "delete": {"summary": "Cancel a booking", "parameters": id, "responses": done}
            }
        },
        "components": {
            "securitySchemes": {"key": {"type": "apiKey", "in": "header", "name": "X-Api-Key"}},
            "schemas": {"Booking": {
                "type": "object", "required": ["guest", "nights"],
                "properties": {
                    "id": {"type": "integer", "readOnly": true},
                    "guest": {"type": "string"},
                    "nights": {"type": "integer"},
                    "arrives": {"type": "string", "format": "date"},
                    "paid": {"type": "boolean"}
                }
            }}
        }
    });
    all.to_string()
}

#[test]
#[ignore = "a whole walk, with the real player"]
fn a_guest_house_with_a_web_service() {
    let mut see = Camera::new();
    let service = bookings();
    let mut d = Drive::start();
    keep_secrets(&d);
    d.click("Blank");
    d.cmd('a');
    d.type_text("Guest house");
    d.key(NamedKey::Enter);
    d.wait();

    let file = d.base.join("guest-house.json");
    std::fs::write(&file, description(&service.url)).unwrap();
    d.studio.run("data.import");
    d.settle();
    let at = d.control("Description, command or answer");
    d.click_at(at);
    d.type_text(&file.display().to_string());
    see.shoot(&mut d, "r01-description");
    press(&mut d, "Add to the data");
    see.shoot(&mut d, "r02-added");
    let key = "The api key for trying";
    write(&mut d, key, KEY);
    d.click("Requests");
    see.shoot(&mut d, "r03-requests");
    press(&mut d, "Try it");
    until(&mut d, "the answer", |d| has_text(d, "Rina Hartono"));
    see.shoot(&mut d, "r04-answer");
    press(&mut d, "Make a page from this data");
    d.wait();
    see.shoot(&mut d, "r05-page");

    // Signing in with the same service.
    d.studio.run("data.sign_in");
    d.settle();
    press(&mut d, "People sign in");
    press(&mut d, "Make the pages");
    d.wait();
    write(&mut d, "Try with email", "ana@example.com");
    write(&mut d, "Try with password", "s3cret-pass");
    press(&mut d, "Try it");
    until(&mut d, "the answer", |d| has_text(d, "t-3301"));
    see.shoot(&mut d, "r06-sign-in");
    press(&mut d, "Use these parts");
    press(&mut d, "Done");
    let sign_in = d.studio.peek(|p| p.sign_in.clone()).flatten().unwrap();
    assert_eq!(sign_in.token_path, "data.access_token");
    assert_eq!(sign_in.user_path, "data.user");

    // A dashboard on the first page.
    let home = d.studio.peek(|p| p.start_page.clone()).unwrap();
    d.studio.open_page(&home);
    d.settle();
    let paper = d.on_canvas(&d.root().id);
    let from = d.ui.require_center("Grid");
    d.drag(from, Point::new(paper.center().x, paper.min_y() + 60.0));
    let grid = d.first("grid");
    let figures = [
        ("Number of bookings", "All"),
        ("Nights of all bookings", "Nights"),
    ];
    for (figure, (what, label)) in figures.into_iter().enumerate() {
        d.click_at(d.on_canvas(&grid.children[figure].id).center());
        let at = d.control("Names for Value");
        d.click_at(at);
        press(&mut d, what);
        d.fill("Label", label);
    }
    assert_eq!(d.node(&grid.children[1].id).prop("format"), Value::text(""));
    // The two that are left of the example are not needed.
    for figure in [3, 2] {
        d.click_at(d.on_canvas(&grid.children[figure].id).center());
        d.key(NamedKey::Delete);
    }
    assert_eq!(d.node(&grid.id).children.len(), 2);
    see.shoot(&mut d, "r07-dashboard");
    d.cmd('s');
    d.settle();
    assert!(d.studio.found.peek().is_empty());
    d.studio.run("view.history");
    d.settle();
    until(&mut d, "the versions", |d| {
        d.ui.has_label("What did you change?")
    });
    d.fill("What did you change?", "Bookings and signing in");
    press(&mut d, "Save a version");
    until(&mut d, "the version", |d| {
        d.ui.has_label("Bookings and signing in")
    });

    let mut player = Player::start(
        Command::new(built_player())
            .arg(d.studio.folder.peek().unwrap())
            .arg("--headless"),
    );
    use_the_house(&mut player, "q");
    drop(player);
    let sent = service.seen();
    let put = sent.iter().find(|r| r.line.starts_with("PUT")).unwrap();
    assert!(put.line.starts_with("PUT /v1/bookings/3"), "{}", put.line);
    assert!(put.body.contains("\"nights\":4"), "{}", put.body);
    assert!(sent
        .iter()
        .any(|r| r.line.starts_with("DELETE /v1/bookings/3")));

    let files = build_for_all(&mut d, &mut see, "r");
    if let Some(app) = file_of(&files, Target::current(), "app") {
        use_the_house(&mut mac_player(app), "n");
    }
}

fn use_the_house(player: &mut Player, shots: &str) {
    player.picture(&format!("{shots}01-start"));
    player.fill("api key", KEY);
    player.click("Continue");
    player.wait("Sign in to continue.");
    player.fill("Email", "ana@example.com");
    player.fill("Password", "s3cret-pass");
    player.click("Sign in");
    player.wait("Nights");
    player.picture(&format!("{shots}02-dashboard"));
    player.click("Bookings");
    player.wait("Rina Hartono");
    player.click("New booking");
    player.wait("New booking");
    player.fill("Guest", "Sari Dewi");
    player.fill("Nights", "3");
    player.click("Save");
    player.wait("Sari Dewi");
    player.click("Sari Dewi");
    player.click("Edit");
    player.wait("Edit booking");
    player.fill("Nights", "4");
    player.picture(&format!("{shots}03-edit"));
    player.click("Save");
    player.wait("The booking was saved.");
    player.click("Delete");
    player.wait("Delete");
    player.click("Delete");
    player.wait("The booking was deleted.");
}

/// With a real service, given by the same variables as the evaluation of the
/// assistant: STUDIO_ASSISTANT_ADDRESS, _MODEL and _KEY. One test of the
/// service and one proposal, which takes several requests.
#[test]
#[ignore = "asks a real service"]
fn an_application_described_in_words() {
    let given = |name: &str| std::env::var(format!("STUDIO_ASSISTANT_{name}")).unwrap();
    describe_a_shop(&given("ADDRESS"), &given("MODEL"), &given("KEY"));
}

/// The same way with a service that says what it was told to, so that the way
/// itself is looked at every time.
#[test]
fn an_application_described_to_a_stand_in() {
    let calls = |name, arguments| Reply::Calls(vec![(name, arguments)]);
    let repairs = serde_json::json!({"language": "en", "steps": [
        {"do": "add_table", "name": "repairs", "one": "repair", "fields": [
            {"name": "customer", "type": "text", "required": true},
            {"name": "bicycle", "type": "text"},
            {"name": "status", "type": "choice", "choices": ["Open", "Ready"]}
        ], "examples": [
            {"customer": "Ann", "bicycle": "Red city bike", "status": "Open"},
            {"customer": "Budi", "bicycle": "Racer", "status": "Ready"}
        ]},
        {"do": "records_page", "table": "repairs", "title": "Repairs", "icon": "menu",
            "filter_by": ["status"]}
    ]});
    let fake = Fake::new(vec![
        Reply::Whole(serde_json::json!({"data": [{"id": "small"}]})),
        calls("ready", serde_json::json!({"word": "yes"})),
        calls("change_app", repairs),
        Reply::Text("Your repairs have a page now.".into()),
    ]);
    describe_a_shop(&fake.address, "small", "key-of-the-test");
    assert_eq!(fake.count(), 4);
}

fn describe_a_shop(address: &str, model: &str, key: &str) {
    // The panel says which service it is, and a picture may be passed on.
    let may_show = address.starts_with("http://127.0.0.1");
    let mut see = Camera::new();
    let mut d = Drive::start();
    d.studio
        .assistant
        .keep_keys_in(Arc::new(Safe::default()) as Arc<dyn SecretStore + Send + Sync>);
    d.fill(
        "Describe your application",
        "A small repair shop for bicycles. Keep the repairs with the name of the customer, the \
         bicycle, what has to be done, the price, the day it has to be ready and a status. Show \
         how many are open and what they are worth, and let me add, change and delete repairs.",
    );
    see.shoot(&mut d, "a01-described");
    d.click("Create it");
    // No picture here: the address, the model and the key are on the screen.
    d.fill("Address of the service", address);
    d.fill("Key", key);
    d.fill("Model", model);
    d.click("Test");
    until_for(&mut d, 120, "the test", |d| {
        d.studio.assistant.setup.peek().tested != Tested::Busy
    });
    let tested = d.studio.assistant.setup.peek().tested;
    assert!(matches!(tested, Tested::Good(_)), "{tested:?}");
    d.click("Save");
    until(&mut d, "the project", |d| d.studio.is_open());
    d.click("Send");
    until_for(&mut d, 900, "the proposal", |d| {
        d.studio.assistant.working.peek_with(Option::is_none)
    });
    if may_show {
        see.shoot(&mut d, "a02-proposal");
    }
    let talk = d.studio.assistant.talk.peek();
    let last = talk.last().unwrap();
    assert_eq!(last.fate, Fate::Open, "{}", last.text);
    assert!(!last.changes.is_empty());
    d.click("Accept");
    if may_show {
        see.shoot(&mut d, "a03-accepted");
    }
    let errors: Vec<_> = d
        .studio
        .found
        .peek()
        .iter()
        .filter(|problem| problem.severity == Severity::Error)
        .map(|problem| problem.message.clone())
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
    d.cmd('s');
    d.settle();
    assert!(
        !everything_in(&d.base).contains(key),
        "the key is in no file"
    );

    let mut player = Player::start(
        Command::new(built_player())
            .arg(d.studio.folder.peek().unwrap())
            .arg("--headless"),
    );
    player.picture("a04-running");
    player.wait("Repairs");
}

fn everything_in(folder: &Path) -> String {
    let mut text = String::new();
    for entry in std::fs::read_dir(folder).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            text.push_str(&everything_in(&path));
        } else {
            text.push_str(&String::from_utf8_lossy(&std::fs::read(path).unwrap()));
        }
    }
    text
}

fn until_for(d: &mut Drive, seconds: u64, what: &str, done: impl Fn(&Drive) -> bool) {
    let started = std::time::Instant::now();
    while !done(d) {
        assert!(started.elapsed().as_secs() < seconds, "never: {what}");
        std::thread::sleep(Duration::from_millis(50));
        d.settle();
    }
    d.settle();
}

/// The names of everything on the screen, to see what a person sees.
fn names(d: &Drive) -> String {
    let tree = d.ui.access_tree();
    let mut all: Vec<String> = tree
        .entries()
        .iter()
        .filter_map(|e| Some(format!("{:?} {}", e.node.role, e.node.label.clone()?)))
        .collect();
    all.dedup();
    all.join("\n")
}

fn label_with(d: &Drive, words: &str) -> String {
    let tree = d.ui.access_tree();
    let found = tree
        .entries()
        .iter()
        .filter_map(|e| e.node.label.clone())
        .find(|label| label.contains(words));
    found.unwrap_or_else(|| panic!("nothing with “{words}”:\n{}", names(d)))
}
