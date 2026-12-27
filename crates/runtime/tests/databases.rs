//! The database module against real servers. Each test starts a server of its
//! own in Docker and removes it at the end. Run one after another:
//!
//! ```bash
//! cargo test -p studio-runtime --test databases -- --ignored --test-threads=1
//! ```

mod common;

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use common::Window;
use studio_model::{
    templates, Action, DataSource, DatabaseQuery, DatabaseSource, Encryption, Node, Project,
    SourceKind, Step, Value, Variable, VariableKind,
};
use studio_runtime::database::{
    Access, Ask, Compare, Condition, Database, DatabaseEngine, Limits, Page, Problem, ProblemKind,
    Table, Trust,
};
use studio_runtime::{player_view, player_with, LoadedProject, Services};

const PASSWORD: &str = "Str0ng!pass\"word";

fn go() -> bool {
    false
}

/// A server in Docker, gone when this is dropped, also after a failure.
struct Server {
    name: String,
    engine: DatabaseEngine,
    port: u16,
    folder: PathBuf,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = Command::new("docker")
            .args(["rm", "-f", "-v", &self.name])
            .output();
        for file in [
            "ca.pem",
            "ca.key",
            "ca.srl",
            "server.pem",
            "server.key",
            "server.csr",
            "names",
            "mssql.conf",
        ] {
            let _ = std::fs::remove_file(self.folder.join(file));
        }
        let _ = std::fs::remove_dir(&self.folder);
    }
}

fn run(program: &str, args: &[&str]) -> String {
    let output = Command::new(program).args(args).output().expect(program);
    assert!(
        output.status.success(),
        "{program} {args:?}: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

impl Server {
    fn start(engine: DatabaseEngine, image: &str, name: &str) -> Self {
        let name = format!("silka-studio-test-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(&name);
        std::fs::create_dir_all(&folder).unwrap();
        let mut server = Self {
            name: name.clone(),
            engine,
            port: 0,
            folder,
        };
        server.certificates();
        let port = format!("127.0.0.1::{}", engine.usual_port());
        let password = |name: &str| format!("{name}={PASSWORD}");
        let own =
            "cp /certs/server.* /tmp/ && chmod 600 /tmp/server.key && chown $USER_ID /tmp/server.*";
        let (memory, env, command): (_, Vec<String>, String) = match engine {
            DatabaseEngine::Postgres => (
                "1g",
                vec![
                    password("POSTGRES_PASSWORD"),
                    "POSTGRES_DB=shop".into(),
                    "USER_ID=postgres".into(),
                ],
                format!(
                    "{own} && printf 'echo \"%s\" >> $PGDATA/postgresql.conf\\n' \"ssl = on\" \
                     \"ssl_cert_file = '/tmp/server.pem'\" \"ssl_key_file = '/tmp/server.key'\" \
                     > /docker-entrypoint-initdb.d/ssl.sh && exec docker-entrypoint.sh postgres"
                ),
            ),
            DatabaseEngine::MySql => (
                "1g",
                vec![
                    password("MYSQL_ROOT_PASSWORD"),
                    password("MARIADB_ROOT_PASSWORD"),
                    "MYSQL_DATABASE=shop".into(),
                    "USER_ID=mysql".into(),
                ],
                format!(
                    "{own} && exec docker-entrypoint.sh mysqld \
                     --ssl-cert=/tmp/server.pem --ssl-key=/tmp/server.key --ssl-ca=/certs/ca.pem"
                ),
            ),
            DatabaseEngine::SqlServer => (
                "2500m",
                vec![
                    "ACCEPT_EULA=Y".into(),
                    password("MSSQL_SA_PASSWORD"),
                    "USER_ID=mssql".into(),
                ],
                format!(
                    "{own} && mkdir -p /var/opt/mssql && cp /certs/mssql.conf /var/opt/mssql/ \
                     && chown -R mssql /var/opt/mssql && exec setpriv --reuid=10001 --regid=0 \
                     --clear-groups /opt/mssql/bin/sqlservr"
                ),
            ),
        };
        std::fs::write(
            server.folder.join("mssql.conf"),
            "[network]\ntlscert = /tmp/server.pem\ntlskey = /tmp/server.key\ntlsprotocols = 1.2\n",
        )
        .unwrap();
        let mut args = vec![
            "create", "--name", &name, "--memory", memory, "-p", &port, "--user", "0", "--pull",
            "never",
        ];
        if engine == DatabaseEngine::SqlServer {
            args.extend(["--platform", "linux/amd64"]);
        }
        for env in &env {
            args.extend(["-e", env]);
        }
        args.extend(["--entrypoint", "sh", image, "-c", &command]);
        run("docker", &args);
        run(
            "docker",
            &[
                "cp",
                server.folder.to_str().unwrap(),
                &format!("{name}:/certs"),
            ],
        );
        run("docker", &["start", &name]);
        let port = run("docker", &["port", &name, &engine.usual_port().to_string()]);
        server.port = port
            .lines()
            .next()
            .unwrap()
            .rsplit(':')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        server.wait();
        server
    }

    fn certificates(&self) {
        let file = |name: &str| self.folder.join(name).to_str().unwrap().to_string();
        let new_key = |args: &[&str]| {
            run(
                "openssl",
                &[&["req", "-newkey", "rsa:2048", "-nodes"], args].concat(),
            );
        };
        new_key(&[
            "-x509",
            "-days",
            "2",
            "-subj",
            "/CN=Test authority",
            "-keyout",
            &file("ca.key"),
            "-out",
            &file("ca.pem"),
        ]);
        new_key(&[
            "-subj",
            "/CN=localhost",
            "-keyout",
            &file("server.key"),
            "-out",
            &file("server.csr"),
        ]);
        std::fs::write(
            file("names"),
            "subjectAltName=DNS:localhost\nextendedKeyUsage=serverAuth\n",
        )
        .unwrap();
        run(
            "openssl",
            &[
                "x509",
                "-req",
                "-days",
                "2",
                "-in",
                &file("server.csr"),
                "-CA",
                &file("ca.pem"),
                "-CAkey",
                &file("ca.key"),
                "-CAcreateserial",
                "-extfile",
                &file("names"),
                "-out",
                &file("server.pem"),
            ],
        );
    }

    fn wait(&self) {
        let start = Instant::now();
        // The images restart once after they made the first database.
        let mut good = 0;
        while good < 3 {
            let access = Access {
                database: if self.engine == DatabaseEngine::SqlServer {
                    ""
                } else {
                    "shop"
                }
                .into(),
                ..self.access()
            };
            match Database::new(access, Limits::default()).test(&go) {
                Ok(_) => good += 1,
                Err(problem) => {
                    good = 0;
                    if start.elapsed() > Duration::from_secs(120) {
                        let log = Command::new("docker")
                            .args(["logs", "--tail", "40", &self.name])
                            .output();
                        panic!("the server does not start: {problem:?}\n{log:?}");
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    }

    fn access(&self) -> Access {
        Access {
            engine: self.engine,
            host: "localhost".into(),
            port: self.port,
            database: "shop".into(),
            user: match self.engine {
                DatabaseEngine::Postgres => "postgres",
                DatabaseEngine::MySql => "root",
                DatabaseEngine::SqlServer => "sa",
            }
            .into(),
            password: PASSWORD.into(),
            trust: Trust::Certificate(std::fs::read(self.folder.join("ca.pem")).unwrap()),
        }
    }

    fn database(&self) -> Database {
        Database::new(self.access(), Limits::default())
    }

    fn sql(&self, sql: &str) {
        change(&self.database(), sql);
    }

    fn table(&self, name: &str, key: &str) -> Table {
        Table {
            schema: String::new(),
            name: name.into(),
            key: key.into(),
        }
    }
}

fn change(database: &Database, sql: &str) -> Page {
    database
        .query(sql, &[], true, &go)
        .unwrap_or_else(|problem| panic!("{sql}: {problem:?}"))
}

fn record(json: serde_json::Value) -> Value {
    Value::from_json(json)
}

fn field(value: &Value, name: &str) -> Value {
    value.field(name).cloned().unwrap_or(Value::Empty)
}

fn kind<T: std::fmt::Debug>(result: Result<T, Problem>) -> ProblemKind {
    let problem = result.expect_err("this must not work");
    assert!(
        !format!("{problem:?}").contains(PASSWORD),
        "the password is in {problem:?}"
    );
    problem.kind
}

/// Signing in, and what is said when it does not work.
fn connections(server: &Server) {
    let ask = |access: Access| {
        Database::new(
            access,
            Limits {
                connect: Duration::from_secs(5),
                ..Limits::default()
            },
        )
        .test(&go)
    };
    let good = server.access();
    println!("{}", ask(good.clone()).unwrap());
    let with = |change: &dyn Fn(&mut Access)| {
        let mut access = good.clone();
        change(&mut access);
        ask(access)
    };
    assert_eq!(
        kind(with(&|a| a.password = "wrong".into())),
        ProblemKind::WrongPassword
    );
    assert_eq!(
        kind(with(&|a| a.user = "nobody".into())),
        ProblemKind::WrongPassword
    );
    assert_eq!(
        kind(with(&|a| a.database = "nothing".into())),
        ProblemKind::UnknownDatabase
    );
    assert_eq!(
        kind(with(&|a| a.trust = Trust::System)),
        ProblemKind::NotTrusted
    );
    assert_eq!(
        kind(with(&|a| a.host = "no-such-host.invalid".into())),
        ProblemKind::UnknownServer
    );
    let problem = with(&|a| a.host = "127.0.0.1".into()).unwrap_err();
    assert_eq!(problem.kind, ProblemKind::NotTrusted);
    assert!(problem.message.contains("another name"), "{problem:?}");
    let free = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    assert_eq!(kind(with(&|a| a.port = free)), ProblemKind::NotReachable);
    // Something that takes the connection and never answers.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = silent.local_addr().unwrap().port();
    let start = Instant::now();
    let result = with(&|a| a.port = port);
    assert_eq!(kind(result), ProblemKind::NotReachable);
    assert!(start.elapsed() < Duration::from_secs(15));
    // Unprotected only to this computer, and never to the internet.
    with(&|a| a.trust = Trust::Unprotected).unwrap();
    let open = with(&|a| {
        a.trust = Trust::Unprotected;
        a.host = "192.0.2.1".into();
    });
    assert_eq!(kind(open), ProblemKind::Settings);

    let databases = server.database().databases(&go).unwrap();
    assert!(databases.contains(&"shop".to_string()), "{databases:?}");
    assert!(!databases
        .iter()
        .any(|name| ["master", "mysql", "template1"].contains(&name.as_str())));
    // The list of databases has to work before one is chosen.
    let mut access = good.clone();
    access.database.clear();
    assert!(Database::new(access, Limits::default())
        .databases(&go)
        .unwrap()
        .contains(&"shop".into()));
}

/// Adding, changing and deleting with values that are hard to carry.
fn changes(server: &Server, table: &Table) {
    let database = server.database();
    for name in [
        "Zoë 日本語 🦀",
        "'; DROP TABLE customers; --",
        "a \\' \" ` ] % _ :name $1 ? @P1",
        "",
        "two\nlines\tand a tab",
    ] {
        let new = database
            .create(table, &record(serde_json::json!({"name": name})), &go)
            .unwrap();
        assert_eq!(field(&new, "name"), Value::from(name));
        let key = field(&new, &table.key);
        assert!(matches!(key, Value::Number(_)), "{new:?}");
        let changed = database
            .update(
                table,
                &key,
                &record(serde_json::json!({"id": key.to_json(), "name": "new", "city": name})),
                &go,
            )
            .unwrap();
        assert_eq!(field(&changed, "city"), Value::from(name));
        // The same again changes nothing, and is still no error.
        database
            .update(
                table,
                &key,
                &record(serde_json::json!({"name": "new"})),
                &go,
            )
            .unwrap();
        database.delete(table, &key, &go).unwrap();
        let gone = database.delete(table, &key, &go).unwrap_err();
        assert!(gone.message.contains("no longer"), "{gone:?}");
        assert!(database
            .update(table, &key, &record(serde_json::json!({"name": "x"})), &go)
            .is_err());
    }
    let missing = database.create(table, &record(serde_json::json!({"city": "Bonn"})), &go);
    let missing = missing.unwrap_err();
    assert_eq!(missing.kind, ProblemKind::Missing);
    assert!(missing.message.contains("“name”"), "{missing:?}");
    let unknown = database.create(
        table,
        &record(serde_json::json!({"name": "a", "nmae": 1})),
        &go,
    );
    assert!(unknown.unwrap_err().message.contains("“nmae”"));
    // A key that is not a number must not be read as one.
    let result = database.delete(table, &"1 OR 1=1".into(), &go);
    assert_eq!(kind(result), ProblemKind::BadValue);
    assert_eq!(
        kind(database.delete(table, &Value::Empty, &go)),
        ProblemKind::BadValue
    );
    // Two records with one key: nothing is changed at all.
    for _ in 0..2 {
        database
            .create(table, &record(serde_json::json!({"name": "twin"})), &go)
            .unwrap();
    }
    let wrong_key = Table {
        key: "name".into(),
        ..table.clone()
    };
    let result = database.update(
        &wrong_key,
        &"twin".into(),
        &record(serde_json::json!({"city": "X"})),
        &go,
    );
    assert_eq!(kind(result), ProblemKind::Settings);
    assert_eq!(
        kind(database.delete(&wrong_key, &"twin".into(), &go)),
        ProblemKind::Settings
    );
    let twins = database
        .query(
            "SELECT city FROM customers WHERE name = :n",
            &[("n".into(), "twin".into())],
            false,
            &go,
        )
        .unwrap();
    assert_eq!(twins.rows.len(), 2);
    assert!(twins.rows.iter().all(|row| field(row, "city").is_empty()));
    change(&database, "DELETE FROM customers");
}

/// 100,000 rows page by page.
fn many(server: &Server) {
    let database = server.database();
    let table = server.table("many", "id");
    let ask = |ask: Ask| {
        database
            .rows(&table, &ask, &go)
            .unwrap()
            .expect("the server can do this")
    };
    let base = Ask {
        limit: 100,
        count: true,
        ..Ask::default()
    };
    let start = Instant::now();
    let first = ask(base.clone());
    assert_eq!(
        (first.rows.len(), first.total, first.more),
        (100, Some(100_000), true)
    );
    println!("first page: {:?}", start.elapsed());
    let last = ask(Ask {
        offset: 99_950,
        ..base.clone()
    });
    assert_eq!(
        (last.rows.len(), last.total, last.more),
        (50, Some(100_000), false)
    );
    // Without a gap, and nothing twice, although most have the same city.
    let mut seen = std::collections::BTreeSet::new();
    let sorted = Ask {
        sort: Some(("city".into(), true)),
        limit: 1000,
        count: false,
        ..base.clone()
    };
    for offset in (0..5000).step_by(1000) {
        for row in ask(Ask {
            offset,
            ..sorted.clone()
        })
        .rows
        {
            assert!(seen.insert(field(&row, "id").to_text()));
        }
    }
    let is = |name: &str, compare, value: Value| Condition::Is {
        field: name.into(),
        compare,
        value,
    };
    let count = |condition: Condition| {
        ask(Ask {
            condition: Some(condition),
            limit: 10,
            ..base.clone()
        })
        .total
        .unwrap()
    };
    // Every tenth has no amount, which counts as 0 in an order.
    assert_eq!(
        count(is("amount", Compare::Greater, 90_000.0.into())),
        9_000
    );
    assert_eq!(count(is("amount", Compare::Less, 1.0.into())), 10_000);
    assert_eq!(count(is("amount", Compare::Equal, Value::Empty)), 10_000);
    assert_eq!(
        count(Condition::Not(Box::new(is(
            "amount",
            Compare::Greater,
            0.0.into()
        )))),
        10_000
    );
    assert_eq!(count(is("city", Compare::Equal, "BONN".into())), 50_000);
    assert_eq!(count(is("city", Compare::Equal, "bönn".into())), 0);
    assert_eq!(
        count(Condition::Contains {
            field: "city".into(),
            text: "ONN".into()
        }),
        50_000
    );
    assert_eq!(
        count(Condition::Any(vec![
            is("id", Compare::Equal, 7.0.into()),
            Condition::All(vec![
                is("id", Compare::GreaterOrEqual, 99_999.5.into()),
                Condition::Always(true)
            ]),
        ])),
        2
    );
    let start = Instant::now();
    let found = ask(Ask {
        search: "PERSON 12345".into(),
        ..base.clone()
    });
    println!("search: {:?}", start.elapsed());
    assert_eq!(found.total, Some(1));
    // The signs that mean something in LIKE are ordinary letters.
    assert_eq!(
        ask(Ask {
            search: "%".into(),
            ..base.clone()
        })
        .total,
        Some(0)
    );
    assert_eq!(
        ask(Ask {
            search: "_".into(),
            ..base.clone()
        })
        .total,
        Some(0)
    );
    // Empty ones stay at the end either way.
    for descending in [false, true] {
        let page = ask(Ask {
            sort: Some(("amount".into(), descending)),
            offset: 89_999,
            limit: 2,
            ..base.clone()
        });
        assert!(!field(&page.rows[0], "amount").is_empty());
        assert!(field(&page.rows[1], "amount").is_empty());
    }
    let unknown = database.rows(
        &table,
        &Ask {
            sort: Some(("x".into(), false)),
            ..base.clone()
        },
        &go,
    );
    assert_eq!(unknown, Ok(None));

    // A query ends at the limit and says so, and the next one works.
    let small = Database::new(
        server.access(),
        Limits {
            rows: 1000,
            ..Limits::default()
        },
    );
    for _ in 0..2 {
        let page = small.query("SELECT * FROM many", &[], false, &go).unwrap();
        assert_eq!((page.rows.len(), page.cut), (1000, true));
    }
    let start = Instant::now();
    let all = database
        .query("SELECT * FROM many WHERE id <= 50000", &[], false, &go)
        .unwrap();
    println!("50,000 rows: {:?}", start.elapsed());
    assert_eq!((all.rows.len(), all.cut), (50_000, false));
}

fn queries(server: &Server, slow: &str) {
    let database = server.database();
    change(&database, "INSERT INTO customers (name) VALUES ('Ana')");
    let ask = |sql: &str, values: &[(&str, Value)]| {
        let values: Vec<_> = values
            .iter()
            .map(|(name, value)| (name.to_string(), value.clone()))
            .collect();
        database.query(sql, &values, false, &go)
    };
    let page = ask(
        "SELECT name, ':a' AS colon FROM customers WHERE name = :a OR name = :a OR name = :b ;",
        &[
            ("a", "Ana".into()),
            ("b", "'; DROP TABLE customers; --".into()),
        ],
    )
    .unwrap();
    assert_eq!(
        page.rows,
        [record(serde_json::json!({"name": "Ana", "colon": ":a"}))]
    );
    assert_eq!(page.changed, 0);
    let same = ask("SELECT 1 AS a, 2 AS a", &[]).unwrap();
    assert_eq!(same.rows, [record(serde_json::json!({"a": 1, "a 2": 2}))]);
    assert!(ask("SELECT :x AS a", &[])
        .unwrap_err()
        .message
        .contains(":x"));
    assert_eq!(kind(ask("SELECT 1; SELECT 2", &[])), ProblemKind::BadQuery);
    assert_eq!(kind(ask("SELEC 1", &[])), ProblemKind::BadQuery);
    assert_eq!(
        kind(ask("SELECT * FROM not_there", &[])),
        ProblemKind::NotThere
    );
    assert_eq!(
        kind(ask("DELETE FROM customers", &[])),
        ProblemKind::ReadOnly
    );
    let page = database
        .query(
            "UPDATE customers SET city = :c",
            &[("c".into(), "Köln".into())],
            true,
            &go,
        )
        .unwrap();
    assert_eq!(page.changed, 1);
    let city = ask("SELECT city FROM customers", &[]).unwrap();
    assert_eq!(field(&city.rows[0], "city"), Value::from("Köln"));

    // Stopping, by the person and by the clock.
    let stop = AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(500));
            stop.store(true, Ordering::Relaxed);
        });
        let start = Instant::now();
        let result = database.query(slow, &[], false, &|| stop.load(Ordering::Relaxed));
        assert_eq!(kind(result), ProblemKind::Stopped);
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "{:?}",
            start.elapsed()
        );
    });
    let quick = Limits {
        request: Duration::from_secs(2),
        ..Limits::default()
    };
    let quick = Database::new(server.access(), quick);
    let start = Instant::now();
    assert_eq!(
        kind(quick.query(slow, &[], false, &go)),
        ProblemKind::TooSlow
    );
    assert!(
        start.elapsed() < Duration::from_secs(4),
        "{:?}",
        start.elapsed()
    );
    assert!(quick.test(&go).is_ok());
    change(&database, "DELETE FROM customers");
}

/// Eight at once on three connections, then all of them cut off.
fn reconnects(server: &Server, count: &str, cut: impl Fn()) {
    let database = server.database();
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                for _ in 0..5 {
                    database
                        .query("SELECT COUNT(*) AS n FROM customers", &[], false, &go)
                        .unwrap();
                }
            });
        }
    });
    // The other parts of the test may have some that are still closing.
    std::thread::sleep(Duration::from_secs(1));
    let open = database.query(count, &[], false, &go).unwrap();
    let Value::Number(open) = field(&open.rows[0], "n") else {
        panic!("{open:?}")
    };
    println!("{open} connections");
    assert!((1.0..=12.0).contains(&open));
    cut();
    database.query("SELECT 1 AS a", &[], false, &go).unwrap();
    cut();
    let table = server.table("customers", "id");
    let new = database
        .create(&table, &record(serde_json::json!({"name": "after"})), &go)
        .unwrap();
    database.delete(&table, &field(&new, "id"), &go).unwrap();
}

/// What comes back is what went in, for every type a table usually has.
fn types(server: &Server, columns: &[(&str, serde_json::Value, serde_json::Value)]) {
    let database = server.database();
    let table = server.table("types", "id");
    let mut new = serde_json::Map::new();
    for (name, value, _) in columns {
        new.insert(name.to_string(), value.clone());
    }
    let row = database
        .create(&table, &record(new.clone().into()), &go)
        .unwrap_or_else(|p| panic!("{p:?}"));
    for (name, _, wanted) in columns {
        assert_eq!(field(&row, name), record(wanted.clone()), "{name}");
    }
    // Writing back everything as it was read must not change anything.
    let key = field(&row, "id");
    let again = database
        .update(&table, &key, &row, &go)
        .unwrap_or_else(|p| panic!("{p:?}"));
    assert_eq!(again, row);
    let page = database
        .rows(
            &table,
            &Ask {
                limit: 10,
                ..Ask::default()
            },
            &go,
        )
        .unwrap()
        .unwrap();
    assert_eq!(page.rows, std::slice::from_ref(&row));
    // A question gives the same values, for all types it can show.
    let names: Vec<_> = columns
        .iter()
        .map(|(name, ..)| *name)
        .filter(|name| !name.starts_with("odd"))
        .collect();
    let page = database
        .query(
            &format!("SELECT {} FROM types", names.join(", ")),
            &[],
            false,
            &go,
        )
        .unwrap();
    for name in names {
        assert_eq!(
            field(&page.rows[0], name),
            field(&row, name),
            "{name} in a query"
        );
    }
    let nothing = database
        .create(&table, &Value::Record(Default::default()), &go)
        .unwrap();
    for (name, ..) in columns {
        assert_eq!(field(&nothing, name), Value::Empty, "{name}");
    }
    // Day, time and number out of what people type.
    for (name, bad) in [
        ("decimal_", "12,5"),
        ("date_", "tomorrow"),
        ("bytes", "abc"),
    ] {
        let mut one = serde_json::Map::new();
        one.insert(name.into(), bad.into());
        let result = database.update(&table, &key, &record(one.into()), &go);
        assert_eq!(kind(result), ProblemKind::BadValue, "{name}");
    }
    let big = Value::from(format!("0x{}", "ab".repeat(5000)));
    let mut one = std::collections::BTreeMap::new();
    one.insert("bytes".to_string(), big);
    let row = database
        .update(&table, &key, &Value::Record(one.into_iter().collect()), &go)
        .unwrap();
    assert_eq!(field(&row, "bytes"), Value::from("(5 KB of data)"));
    database.update(&table, &key, &row, &go).unwrap();
    let length = match server.engine {
        DatabaseEngine::SqlServer => {
            "SELECT DATALENGTH(bytes) AS n FROM types WHERE bytes IS NOT NULL"
        }
        _ => "SELECT length(bytes) AS n FROM types WHERE bytes IS NOT NULL",
    };
    let page = database.query(length, &[], false, &go).unwrap();
    assert_eq!(
        field(&page.rows[0], "n"),
        Value::from(5000.0),
        "the data is still there"
    );
}

fn without_a_key(server: &Server) {
    let database = server.database();
    let table = server.table("log", "");
    let columns = database.columns("", "log", &go).unwrap();
    assert!(columns.iter().all(|column| !column.is_key));
    for text in ["one", "two", "two"] {
        let row = database
            .create(&table, &record(serde_json::json!({"line": text})), &go)
            .unwrap();
        assert_eq!(field(&row, "line"), Value::from(text));
    }
    let page = database
        .rows(
            &table,
            &Ask {
                limit: 2,
                count: true,
                ..Ask::default()
            },
            &go,
        )
        .unwrap()
        .unwrap();
    assert_eq!((page.rows.len(), page.total), (2, Some(3)));
    let refused = database.delete(&table, &"one".into(), &go).unwrap_err();
    assert!(
        refused.message.contains("only be read and added"),
        "{refused:?}"
    );
}

/// Names that look like SQL.
fn odd_names(server: &Server, schema: &str, name: &str, column: &str) {
    let database = server.database();
    let table = Table {
        schema: schema.into(),
        name: name.into(),
        key: "id".into(),
    };
    assert!(database
        .tables(schema, &go)
        .unwrap()
        .iter()
        .any(|table| table.name == name));
    let mut fields = std::collections::BTreeMap::new();
    fields.insert(column.to_string(), Value::from("ok"));
    let new = database
        .create(&table, &Value::Record(fields.into_iter().collect()), &go)
        .unwrap();
    assert_eq!(field(&new, column), Value::from("ok"));
    let ask = Ask {
        search: "OK".into(),
        sort: Some((column.into(), true)),
        condition: Some(Condition::Is {
            field: column.into(),
            compare: Compare::Equal,
            value: "ok".into(),
        }),
        limit: 5,
        ..Ask::default()
    };
    assert_eq!(
        database.rows(&table, &ask, &go).unwrap().unwrap().rows,
        std::slice::from_ref(&new)
    );
    database.delete(&table, &field(&new, "id"), &go).unwrap();
}

fn structure(server: &Server) {
    let database = server.database();
    let tables = database.tables("", &go).unwrap();
    let names: Vec<_> = tables
        .iter()
        .map(|table| (table.name.as_str(), table.is_view))
        .collect();
    assert!(
        names.contains(&("customers", false)) && names.contains(&("names", true)),
        "{names:?}"
    );
    let columns = database.columns("", "customers", &go).unwrap();
    let id = columns.iter().find(|column| column.name == "id").unwrap();
    assert!(id.is_key && id.automatic && !id.required, "{id:?}");
    let name = columns.iter().find(|column| column.name == "name").unwrap();
    assert!(name.required && !name.is_key && !name.automatic, "{name:?}");
    let orders = database.columns("", "orders", &go).unwrap();
    let link = orders
        .iter()
        .find_map(|column| column.refers_to.clone())
        .expect("a link");
    assert_eq!(
        (link.table.as_str(), link.column.as_str()),
        ("customers", "id")
    );
    assert_eq!(
        kind(database.columns("", "nothing", &go)),
        ProblemKind::NotThere
    );

    // An order without its customer, and a customer an order still needs.
    let orders = server.table("orders", "id");
    let bad = database.create(
        &orders,
        &record(serde_json::json!({"customer_id": 999_999})),
        &go,
    );
    assert_eq!(kind(bad), ProblemKind::Linked);
    let customers = server.table("customers", "id");
    let ana = database
        .create(&customers, &record(serde_json::json!({"name": "Ana"})), &go)
        .unwrap();
    let order = database
        .create(
            &orders,
            &record(serde_json::json!({"customer_id": field(&ana, "id").to_json()})),
            &go,
        )
        .unwrap();
    assert_eq!(
        kind(database.delete(&customers, &field(&ana, "id"), &go)),
        ProblemKind::Linked
    );
    database.delete(&orders, &field(&order, "id"), &go).unwrap();
    database
        .delete(&customers, &field(&ana, "id"), &go)
        .unwrap();
}

/// A user who may only read.
fn few_rights(server: &Server) {
    let access = Access {
        user: "reader".into(),
        ..server.access()
    };
    let database = Database::new(access, Limits::default());
    let table = server.table("customers", "id");
    assert!(database
        .rows(
            &table,
            &Ask {
                limit: 1,
                ..Ask::default()
            },
            &go
        )
        .unwrap()
        .is_some());
    let result = database.create(&table, &record(serde_json::json!({"name": "a"})), &go);
    assert_eq!(kind(result), ProblemKind::NotAllowed);
}

fn json(text: &str) -> serde_json::Value {
    serde_json::from_str(text).unwrap()
}

#[test]
#[ignore = "starts a server in Docker"]
fn postgres() {
    let server = Server::start(DatabaseEngine::Postgres, "postgres:18-alpine", "postgres");
    connections(&server);
    for sql in [
        "CREATE TABLE customers (id serial PRIMARY KEY, name varchar(200) NOT NULL, city text)",
        "CREATE TABLE orders (id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY, \
         customer_id int REFERENCES customers (id), total numeric(12,2))",
        "CREATE VIEW names AS SELECT name FROM customers",
        "CREATE TABLE log (line text)",
        "CREATE SCHEMA \"o'dd \"\"s\"",
        "CREATE TABLE \"o'dd \"\"s\".\"a\"\"b; DROP TABLE x --\" (id serial PRIMARY KEY, \"select '\"\"$1\" text)",
        "CREATE TABLE many (id int PRIMARY KEY, name text NOT NULL, city text, amount numeric(12,2))",
        "INSERT INTO many SELECT n, 'Person ' || n || '.', CASE WHEN n % 2 = 0 THEN 'Bonn' ELSE 'Köln' END, \
         CASE WHEN n % 10 <> 0 THEN n END FROM generate_series(1, 100000) n",
        "CREATE TYPE mood AS ENUM ('good', 'bad')",
        "CREATE DOMAIN short AS varchar(5)",
        "CREATE TABLE types (id int GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY, small smallint, big bigint, \
         decimal_ numeric(30,10), free numeric, float_ float4, double_ float8, yes boolean, char_ char(5), \
         date_ date, time_ time, stamp timestamp, instant timestamptz, json_ json, jsonb_ jsonb, uuid_ uuid, \
         bytes bytea, texts text[], numbers int[], mood_ mood, short_ short, \
         odd_range int4range, odd_ip inet, odd_span interval, odd_money money)",
        &format!("CREATE ROLE reader LOGIN PASSWORD '{}'", PASSWORD.replace('\'', "''")),
        "GRANT SELECT ON customers TO reader",
        "CREATE FUNCTION sneaky() RETURNS int LANGUAGE sql AS $$ INSERT INTO log VALUES ('x') RETURNING 1 $$",
    ] {
        server.sql(sql);
    }
    structure(&server);
    changes(&server, &server.table("customers", "id"));
    types(
        &server,
        &[
            ("small", json("-5"), json("-5")),
            (
                "big",
                json("\"9007199254740993\""),
                json("\"9007199254740993\""),
            ),
            (
                "decimal_",
                json("\"12345678901234567890.0123456789\""),
                json("\"12345678901234567890.0123456789\""),
            ),
            ("free", json("19.90"), json("19.9")),
            ("float_", json("0.1"), json("0.1")),
            (
                "double_",
                json("0.30000000000000004"),
                json("0.30000000000000004"),
            ),
            ("yes", json("true"), json("true")),
            ("char_", json("\"ab\""), json("\"ab   \"")),
            ("date_", json("\"2026-02-28\""), json("\"2026-02-28\"")),
            ("time_", json("\"08:30\""), json("\"08:30:00\"")),
            (
                "stamp",
                json("\"2026-02-28 08:30\""),
                json("\"2026-02-28T08:30:00\""),
            ),
            (
                "instant",
                json("\"2026-07-01T08:30:00.25\""),
                json("\"2026-07-01T08:30:00.25\""),
            ),
            (
                "json_",
                json(r#"{"a": [1, null]}"#),
                json(r#"{"a": [1, null]}"#),
            ),
            ("jsonb_", json(r#"[{"b": "ü"}]"#), json(r#"[{"b": "ü"}]"#)),
            (
                "uuid_",
                json("\"A0EEBC99-9C0B-4EF8-BB6D-6BB9BD380A11\""),
                json("\"a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11\""),
            ),
            ("bytes", json("\"0x00ff27\""), json("\"0x00ff27\"")),
            (
                "texts",
                json(r#"["a,b", "c\"d", null]"#),
                json(r#"["a,b", "c\"d", null]"#),
            ),
            ("numbers", json("[1, 2]"), json("[1, 2]")),
            ("mood_", json("\"bad\""), json("\"bad\"")),
            ("short_", json("\"abc\""), json("\"abc\"")),
            ("odd_range", json("\"[1,5)\""), json("\"[1,5)\"")),
            ("odd_ip", json("\"10.0.0.0/8\""), json("\"10.0.0.0/8\"")),
            (
                "odd_span",
                json("\"1 day 02:00:00\""),
                json("\"1 day 02:00:00\""),
            ),
            ("odd_money", json("\"$1,234.50\""), json("\"$1,234.50\"")),
        ],
    );
    let result = server
        .database()
        .query("SELECT odd_range FROM types", &[], false, &go);
    assert!(result.unwrap_err().message.contains("odd_range::text"));
    without_a_key(&server);
    odd_names(&server, "o'dd \"s", "a\"b; DROP TABLE x --", "select '\"$1");
    many(&server);
    queries(&server, "SELECT pg_sleep(20)");
    // Hidden in a function, and still refused by the server.
    let sneaky = server.database().query("SELECT sneaky()", &[], false, &go);
    assert_eq!(kind(sneaky), ProblemKind::ReadOnly);
    few_rights(&server);
    let cut = || {
        run("docker", &["exec", &server.name, "psql", "-U", "postgres", "-c",
            "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE application_name = 'silka'"]);
    };
    reconnects(
        &server,
        "SELECT COUNT(*) AS n FROM pg_stat_activity WHERE application_name = 'silka'",
        cut,
    );
    in_an_application(&server);
    a_page_for_a_table(&server);
    // A server without encryption, asked for with it.
    run(
        "docker",
        &[
            "exec",
            &server.name,
            "psql",
            "-U",
            "postgres",
            "-c",
            "ALTER SYSTEM SET ssl = off",
        ],
    );
    run(
        "docker",
        &[
            "exec",
            &server.name,
            "psql",
            "-U",
            "postgres",
            "-c",
            "SELECT pg_reload_conf()",
        ],
    );
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(kind(server.database().test(&go)), ProblemKind::NoEncryption);
}

fn mysql_family(image: &str, name: &str, is_mariadb: bool) {
    let server = Server::start(DatabaseEngine::MySql, image, name);
    connections(&server);
    let uuid = if is_mariadb {
        "char(36)"
    } else {
        "char(36) CHARACTER SET ascii"
    };
    let password = PASSWORD.replace('\'', "''");
    // MariaDB calls JSON a text when only a question is asked.
    let json_name = if is_mariadb { "odd_json" } else { "json_" };
    for sql in [
        "CREATE TABLE customers (id int AUTO_INCREMENT PRIMARY KEY, name varchar(200) NOT NULL, city varchar(100)) \
         CHARACTER SET utf8mb4",
        "CREATE TABLE orders (id bigint AUTO_INCREMENT PRIMARY KEY, customer_id int, total decimal(12,2), \
         FOREIGN KEY (customer_id) REFERENCES customers (id))",
        "CREATE VIEW names AS SELECT name FROM customers",
        "CREATE TABLE log (line text)",
        "CREATE TABLE `a``b; DROP TABLE x --` (id int AUTO_INCREMENT PRIMARY KEY, `select '\"?` varchar(50))",
        "CREATE TABLE digits (n int)",
        "INSERT INTO digits VALUES (0),(1),(2),(3),(4),(5),(6),(7),(8),(9)",
        "CREATE TABLE many (id int PRIMARY KEY, name varchar(50) NOT NULL, city varchar(50), amount decimal(12,2)) \
         CHARACTER SET utf8mb4",
        "INSERT INTO many SELECT n, CONCAT('Person ', n, '.'), IF(n % 2 = 0, 'Bonn', 'Köln'), \
         IF(n % 10 <> 0, n, NULL) FROM (SELECT 1 + a.n + 10*b.n + 100*c.n + 1000*d.n + 10000*e.n AS n \
         FROM digits a, digits b, digits c, digits d, digits e) x",
        &format!(
            "CREATE TABLE types (id int AUTO_INCREMENT PRIMARY KEY, small smallint, big bigint, unsigned_ bigint unsigned, \
             decimal_ decimal(30,10), float_ float, double_ double, yes tinyint(1), bit_ bit(1), bits bit(8), char_ char(5), \
             date_ date, time_ time, stamp datetime(6), instant timestamp NULL, {json_name} json, uuid_ {uuid}, \
             bytes blob, fixed binary(3), mood_ enum('good','bad'), set_ set('a','b'), year_ year)"
        ),
        &format!("CREATE USER reader@'%' IDENTIFIED BY '{password}'"),
        "GRANT SELECT ON shop.customers TO reader@'%'",
    ] {
        server.sql(sql);
    }
    structure(&server);
    changes(&server, &server.table("customers", "id"));
    types(
        &server,
        &[
            ("small", json("-5"), json("-5")),
            (
                "big",
                json("\"9007199254740993\""),
                json("\"9007199254740993\""),
            ),
            (
                "unsigned_",
                json("\"18446744073709551615\""),
                json("\"18446744073709551615\""),
            ),
            (
                "decimal_",
                json("\"12345678901234567890.0123456789\""),
                json("\"12345678901234567890.0123456789\""),
            ),
            ("float_", json("0.1"), json("0.1")),
            (
                "double_",
                json("0.30000000000000004"),
                json("0.30000000000000004"),
            ),
            ("yes", json("true"), json("true")),
            ("bit_", json("true"), json("true")),
            ("bits", json("200"), json("200")),
            ("char_", json("\"ab\""), json("\"ab\"")),
            ("date_", json("\"2026-02-28\""), json("\"2026-02-28\"")),
            ("time_", json("\"08:30\""), json("\"08:30:00\"")),
            (
                "stamp",
                json("\"2026-02-28T08:30:00.25\""),
                json("\"2026-02-28T08:30:00.25\""),
            ),
            (
                "instant",
                json("\"2026-07-01 08:30\""),
                json("\"2026-07-01T08:30:00\""),
            ),
            (
                json_name,
                json(r#"{"a": [1, null]}"#),
                json(r#"{"a": [1, null]}"#),
            ),
            (
                "uuid_",
                json("\"a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11\""),
                json("\"a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11\""),
            ),
            ("bytes", json("\"0x00ff27\""), json("\"0x00ff27\"")),
            ("fixed", json("\"0x010203\""), json("\"0x010203\"")),
            ("mood_", json("\"bad\""), json("\"bad\"")),
            ("set_", json("\"a,b\""), json("\"a,b\"")),
            ("year_", json("2026"), json("2026")),
        ],
    );
    without_a_key(&server);
    odd_names(&server, "", "a`b; DROP TABLE x --", "select '\"?");
    many(&server);
    queries(&server, "SELECT SLEEP(20)");
    few_rights(&server);
    let program = if is_mariadb { "mariadb" } else { "mysql" };
    let password = format!("-p{PASSWORD}");
    let cut = || {
        let ids = run(
            "docker",
            &[
                "exec",
                &server.name,
                program,
                "-uroot",
                &password,
                "-N",
                "-e",
                "SELECT id FROM information_schema.processlist WHERE db = 'shop'",
            ],
        );
        for id in ids.lines() {
            run(
                "docker",
                &[
                    "exec",
                    &server.name,
                    program,
                    "-uroot",
                    &password,
                    "-e",
                    &format!("KILL {id}"),
                ],
            );
        }
    };
    reconnects(
        &server,
        "SELECT COUNT(*) AS n FROM information_schema.processlist WHERE db = 'shop'",
        cut,
    );
}

#[test]
#[ignore = "starts a server in Docker"]
fn mysql() {
    mysql_family("mysql:8.4", "mysql", false);
}

#[test]
#[ignore = "starts a server in Docker"]
fn mariadb() {
    mysql_family("mariadb:10.6", "mariadb", true);
}

#[test]
#[ignore = "starts a server in Docker"]
fn sql_server() {
    let server = Server::start(
        DatabaseEngine::SqlServer,
        "mcr.microsoft.com/mssql/server:2025-latest",
        "sqlserver",
    );
    run(
        "docker",
        &[
            "exec",
            &server.name,
            "/opt/mssql-tools18/bin/sqlcmd",
            "-C",
            "-U",
            "sa",
            "-P",
            PASSWORD,
            "-Q",
            "CREATE DATABASE shop",
        ],
    );
    connections(&server);
    let password = PASSWORD.replace('\'', "''");
    for sql in [
        "CREATE TABLE customers (id int IDENTITY PRIMARY KEY, name nvarchar(200) NOT NULL, city nvarchar(100))",
        "CREATE TABLE orders (id bigint IDENTITY PRIMARY KEY, customer_id int REFERENCES customers (id), total decimal(12,2))",
        "CREATE VIEW names AS SELECT name FROM customers",
        "CREATE TABLE log (line nvarchar(max))",
        "CREATE SCHEMA [o'dd ]]s]",
        "CREATE TABLE [o'dd ]]s].[a]]b; DROP TABLE x --] (id int IDENTITY PRIMARY KEY, [select '\"@P1] nvarchar(50))",
        "CREATE TABLE many (id int PRIMARY KEY, name nvarchar(50) NOT NULL, city nvarchar(50), amount decimal(12,2))",
        "INSERT INTO many SELECT n, CONCAT(N'Person ', n, '.'), CASE WHEN n % 2 = 0 THEN N'Bonn' ELSE N'Köln' END, \
         CASE WHEN n % 10 <> 0 THEN n END FROM (SELECT TOP 100000 ROW_NUMBER() OVER (ORDER BY (SELECT NULL)) AS n \
         FROM sys.all_columns a CROSS JOIN sys.all_columns b) x",
        "CREATE TABLE types (id int IDENTITY PRIMARY KEY, tiny tinyint, small smallint, big bigint, \
         decimal_ decimal(30,10), money_ money, float_ real, double_ float, yes bit, char_ nchar(5), old text, \
         date_ date, time_ time, stamp datetime2, old_stamp datetime, instant datetimeoffset, uuid_ uniqueidentifier, \
         bytes varbinary(max), fixed binary(3), xml_ xml, odd_place hierarchyid, version_ rowversion)",
        &format!("CREATE LOGIN reader WITH PASSWORD = '{password}'"),
        "CREATE USER reader FOR LOGIN reader",
        "GRANT SELECT ON customers TO reader",
        "CREATE TABLE audit (line nvarchar(100))",
        "CREATE TRIGGER watched ON customers AFTER INSERT, UPDATE AS \
         INSERT INTO audit SELECT name FROM inserted UNION ALL SELECT name FROM inserted",
    ] {
        // These have to be alone, and the module asks for a number behind them.
        let alone = ["CREATE VIEW", "CREATE SCHEMA", "CREATE TRIGGER"];
        if alone.iter().any(|start| sql.starts_with(start)) {
            server.sql(&format!("EXEC(N'{}')", sql.replace('\'', "''")));
            continue;
        }
        server.sql(sql);
    }
    structure(&server);
    changes(&server, &server.table("customers", "id"));
    // The version is different after every change, so it stays out of this.
    server.sql("ALTER TABLE types DROP COLUMN version_");
    types(
        &server,
        &[
            ("tiny", json("200"), json("200")),
            ("small", json("-5"), json("-5")),
            (
                "big",
                json("\"9007199254740993\""),
                json("\"9007199254740993\""),
            ),
            (
                "decimal_",
                json("\"12345678901234567890.0123456789\""),
                json("\"12345678901234567890.0123456789\""),
            ),
            ("money_", json("19.99"), json("19.99")),
            ("float_", json("0.1"), json("0.1")),
            (
                "double_",
                json("0.30000000000000004"),
                json("0.30000000000000004"),
            ),
            ("yes", json("true"), json("true")),
            ("char_", json("\"äb\""), json("\"äb   \"")),
            ("old", json("\"old\""), json("\"old\"")),
            ("date_", json("\"2026-02-28\""), json("\"2026-02-28\"")),
            ("time_", json("\"08:30\""), json("\"08:30:00\"")),
            (
                "stamp",
                json("\"2026-02-28T08:30:00.25\""),
                json("\"2026-02-28T08:30:00.25\""),
            ),
            (
                "old_stamp",
                json("\"2026-02-28 08:30\""),
                json("\"2026-02-28T08:30:00\""),
            ),
            (
                "instant",
                json("\"2026-07-01T08:30:00\""),
                json("\"2026-07-01T08:30:00\""),
            ),
            (
                "uuid_",
                json("\"A0EEBC99-9C0B-4EF8-BB6D-6BB9BD380A11\""),
                json("\"a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11\""),
            ),
            ("bytes", json("\"0x00ff27\""), json("\"0x00ff27\"")),
            ("fixed", json("\"0x010203\""), json("\"0x010203\"")),
            ("xml_", json("\"<a>1</a>\""), json("\"<a>1</a>\"")),
            ("odd_place", json("\"/1/2/\""), json("\"/1/2/\"")),
        ],
    );
    without_a_key(&server);
    odd_names(&server, "o'dd ]s", "a]b; DROP TABLE x --", "select '\"@P1");
    many(&server);
    queries(&server, "SELECT COUNT_BIG(*) AS n FROM many a CROSS JOIN many b CROSS JOIN many c WHERE a.name <> b.city + c.name");
    few_rights(&server);
    let cut = || {
        run("docker", &["exec", &server.name, "/opt/mssql-tools18/bin/sqlcmd", "-C", "-U", "sa", "-P", PASSWORD, "-Q",
            "DECLARE @s nvarchar(max) = N''; SELECT @s += CONCAT('KILL ', session_id, ';') FROM sys.dm_exec_sessions \
             WHERE program_name = 'silka'; EXEC(@s)"]);
    };
    reconnects(
        &server,
        "SELECT COUNT(*) AS n FROM sys.dm_exec_sessions WHERE program_name = 'silka'",
        cut,
    );
}

fn node<const N: usize>(kind: &str, name: &str, props: [(&str, Value); N]) -> Node {
    let mut node = Node::new(kind);
    node.id = if name.is_empty() { kind } else { name }.into();
    node.name = name.into();
    node.props
        .extend(props.map(|(key, value)| (key.to_string(), value)));
    node
}

fn button(label: &str, step: Step) -> Node {
    let mut node = node("button", "", [("label", label.into())]);
    node.id = label.to_lowercase();
    node.events.insert("click".into(), vec![Action::new(step)]);
    node
}

/// A table of 100,000 people with a search, a query with a parameter, and
/// buttons that change records.
fn people(server: &Server) -> Project {
    let mut project = templates::template("blank").unwrap().project("People");
    let mut base = DatabaseSource::new(server.engine, "localhost", "shop", "postgres");
    base.port = Some(server.port);
    base.password = "shop password".into();
    base.encryption = Encryption::ServerCertificate("assets/ca.pem".into());
    base.table = "many".into();
    base.queries = vec![
        DatabaseQuery::new("Raise", "UPDATE many SET amount = amount + :by")
            .parameter("by", Value::formula("input.by"))
            .changes_data(),
    ];
    let mut question = base.clone();
    question.table.clear();
    question.queries = vec![DatabaseQuery::new(
        "By city",
        "SELECT city, COUNT(*) AS number FROM many WHERE city = :city GROUP BY city",
    )
    .parameter("city", Value::formula("town"))];
    let mut source = DataSource::new("people", SourceKind::Database(base));
    source.key_field = "id".into();
    project.sources = vec![
        source,
        DataSource::new("cities", SourceKind::Database(question)),
    ];
    let mut town = Variable::new("town", VariableKind::Text);
    town.initial = "Bonn".into();
    project.variables = vec![town];

    let mut grid = node(
        "table",
        "grid",
        [
            ("source", "people".into()),
            ("search", Value::formula("find.value")),
            ("filter", Value::formula("item.id > 2")),
            ("page_size", 20.into()),
        ],
    );
    grid.layout.height = studio_model::Size::Fixed(300.0);
    project.pages[0].root.children = vec![
        node("text_field", "find", [("label", "Find".into())]),
        node("text", "", [("text", "Found {grid.count}".into())]),
        node(
            "text",
            "towns",
            [(
                "text",
                "In {FIRST(cities.rows).city}: {FIRST(cities.rows).number}".into(),
            )],
        ),
        grid,
        button(
            "Cologne",
            Step::SetVariable {
                variable: "town".into(),
                value: "Köln".into(),
            },
        ),
        button(
            "Add",
            Step::CreateRecord {
                source: "people".into(),
                values: [
                    ("id".to_string(), Value::from(200_000)),
                    ("name".to_string(), "Zoë O'Hara".into()),
                    ("city".to_string(), "Köln".into()),
                ]
                .into(),
            },
        ),
        button(
            "Remove",
            Step::DeleteRecord {
                source: "people".into(),
                key: Value::formula("people.selected.id"),
            },
        ),
        button(
            "Raise",
            Step::CallSource {
                source: "people".into(),
                operation: "Raise".into(),
                input: [("by".to_string(), Value::from(0.25))].into(),
            },
        ),
    ];
    project
}

/// A page that was made from nothing but the table in the database.
fn a_page_for_a_table(server: &Server) {
    server.sql(
        "CREATE TABLE products (id serial PRIMARY KEY, title text NOT NULL, price numeric(12,2), \
         sold boolean, since date, changed timestamp DEFAULT now(), code text UNIQUE)",
    );
    let database = server.database();
    let tables = database.tables("", &go).unwrap();
    let table = tables
        .iter()
        .find(|table| table.name == "products")
        .unwrap();
    let columns = database.columns(&table.schema, &table.name, &go).unwrap();
    let mut project = templates::template("blank").unwrap().project("Shop");
    let Some(SourceKind::Database(base)) = people(server).sources.pop().map(|one| one.kind) else {
        panic!("no database");
    };
    let base = DatabaseSource {
        queries: Vec::new(),
        ..base
    };
    let source = studio_model::import::from_table(&base, table, &columns);
    project.sources = vec![source];
    let edits = studio_model::pages::page_for(&project, "products").unwrap();
    let mut editor = studio_model::Editor::new(project);
    editor.apply_all("Add a page", edits).unwrap();
    let mut project = editor.project().clone();
    project.start_page = "products".into();
    let assets = server.folder.join("assets");
    std::fs::create_dir_all(&assets).unwrap();
    std::fs::copy(server.folder.join("ca.pem"), assets.join("ca.pem")).unwrap();
    let loaded = LoadedProject {
        project,
        folder: server.folder.clone(),
    };
    let ui = player_with(loaded, Services::in_memory()).test(player_view);
    let mut window = Window {
        ui: ui.size(common::WIDTH, common::HEIGHT),
    };
    window.rest();
    window
        .enter("shop password", PASSWORD)
        .click("Continue")
        .expect("No products found");
    window.click("New product").enter("Title", "Tea “1”");
    window.enter("Price", "19.9");
    window.picture("generated-dialog");
    window.click("Save").expect("The product was saved.");
    window.expect("Tea “1”").expect("19.9");
    window
        .click("New product")
        .enter("Title", "Rice")
        .click("Save");
    window.click("Tea “1”").click("Edit").enter("Price", "7.25");
    window.click("Save").expect("7.25").expect("Rice");
    window.picture("generated-page");
    // An empty code is no code: two of them are allowed.
    let codes = "SELECT COUNT(*) AS n FROM products WHERE code IS NULL AND sold = false";
    let page = database.query(codes, &[], false, &go).unwrap();
    assert_eq!(field(&page.rows[0], "n"), 2.into());
    window.enter("Search", "ric").expect_not("7.25");
    window.click("Rice").click("Delete").expect("Delete Rice?");
    window.click_last("Delete").expect("No products found");
    std::fs::remove_file(assets.join("ca.pem")).unwrap();
    std::fs::remove_dir(&assets).unwrap();
}

/// The application of a project whose data is in a database.
fn in_an_application(server: &Server) {
    let assets = server.folder.join("assets");
    std::fs::create_dir_all(&assets).unwrap();
    std::fs::copy(server.folder.join("ca.pem"), assets.join("ca.pem")).unwrap();
    let project = LoadedProject {
        project: people(server),
        folder: server.folder.clone(),
    };
    let ui = player_with(project, Services::in_memory()).test(player_view);
    let mut window = Window {
        ui: ui.size(common::WIDTH, common::HEIGHT),
    };
    window.rest();
    window.expect("Before you start").expect("shop password");
    window
        .enter("shop password", "wrong")
        .click("Continue")
        .expect("does not accept this user and password")
        .expect("Before you start");
    window
        .enter("shop password", PASSWORD)
        .click("Continue")
        .expect("Found 99998")
        .expect("In Bonn: 50000")
        .expect("Person 3.")
        .expect_not("Person 2.")
        .expect_not("Person 23.");
    window.picture("database");
    window
        .click("2")
        .expect("Person 23.")
        .expect_not("Person 3.");
    window.enter("Find", "person 9999").expect("Person 9999.");
    window.expect("Found 11");
    window.enter("Find", "Zoë o'h").expect("Found 0");
    window.click("Add").expect("Found 1").expect("Zoë O'Hara");
    window.click("Cologne").expect("In Köln: 50001");
    window.click("Zoë O'Hara").click("Remove").expect("Found 0");
    window.expect("In Köln: 50000");
    window
        .click("Remove")
        .expect("Choose a row of “people” first");
    window
        .enter("Find", "Person 3.")
        .expect("Found 1")
        .expect("3");
    window.click("Raise").expect("3.25");
    // Sorted by the server: the highest number is far behind the first page.
    window.enter("Find", "").click("Id").click("Id");
    window.expect("Person 100000.");
    std::fs::remove_file(assets.join("ca.pem")).unwrap();
    std::fs::remove_dir(&assets).unwrap();
}
