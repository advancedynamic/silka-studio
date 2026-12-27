use std::collections::BTreeMap;

use super::*;
use crate::action::Tone;
use crate::database::{DatabaseEngine, DatabaseQuery};
use crate::document::{Formula, Record, Size, ThemeSettings, Variable, VariableKind};
use crate::formula::{resolve, resolve_template, Moment, Scope};
use crate::source::{Header, HeaderValue, QueryItem, RestSource};
use crate::templates;
use crate::testing::TempFolder;

/// The problems a change to the admin template causes, without the warning
/// about the example id.
fn after(change: impl FnOnce(&mut Project)) -> Vec<Problem> {
    let mut project = templates::admin("Admin");
    project.id = "com.acme.admin".into();
    assert_eq!(check(&project), []);
    change(&mut project);
    check(&project)
}

fn expect(
    severity: Severity,
    message: &str,
    spot: Spot,
    change: impl FnOnce(&mut Project),
) -> Problem {
    let problems = after(change);
    let found = problems
        .iter()
        .find(|p| p.message.contains(message))
        .unwrap_or_else(|| panic!("no problem says {message:?}: {problems:#?}"));
    assert_eq!(found.severity, severity, "{found:?}");
    assert_eq!(found.place.spot, spot, "{found:?}");
    assert!(found.fix.ends_with('.'));
    found.clone()
}

fn node<'a>(project: &'a mut Project, id: &str) -> &'a mut Node {
    project
        .pages
        .iter_mut()
        .find_map(|page| page.root.find_mut(id))
        .unwrap()
}

fn prop(key: &str) -> Spot {
    Spot::Prop(key.into())
}

#[test]
fn unknown_names_in_formulas() {
    use Severity::Error;
    let problem = expect(
        Error,
        "“custmers”. Did you mean “customers”?",
        prop("value"),
        |p| {
            node(p, "customers-customer_name")
                .props
                .insert("value".into(), Value::formula("custmers.selected.name"));
        },
    );
    assert_eq!(problem.place.page.as_deref(), Some("customers"));
    assert_eq!(
        problem.place.node.as_deref(),
        Some("customers-customer_name")
    );
    expect(Error, "has no field “nmae”", Spot::VisibleWhen, |p| {
        node(p, "customers-search").visible_when =
            Some(Formula::new("customers.selected.nmae = 1"));
    });
    expect(Error, "nothing called “item”", Spot::EnabledWhen, |p| {
        node(p, "customers-search").enabled_when = Some(Formula::new("item.name = 1"));
    });
    expect(Error, "nothing called “search”", prop("text"), |p| {
        node(p, "overview-title")
            .props
            .insert("text".into(), "{search.value}".into());
    });
    expect(Error, "missing at the end", prop("text"), |p| {
        node(p, "overview-title")
            .props
            .insert("text".into(), "{1 +}".into());
    });
    expect(Error, "single value", prop("text"), |p| {
        node(p, "overview-title")
            .props
            .insert("text".into(), "{customers.count.name}".into());
    });
    // Inside FILTER_COUNT the row has the fields of its own list.
    expect(Error, "has no field “total”", prop("value"), |p| {
        node(p, "overview-stat").props.insert(
            "value".into(),
            Value::formula("FILTER_COUNT(customers.rows, item.total > 1)"),
        );
    });
}

#[test]
fn a_field_of_a_web_service_may_exist_after_all() {
    expect(
        Severity::Warning,
        "has no field “nick”",
        prop("text"),
        |p| {
            node(p, "overview-title")
                .props
                .insert("text".into(), "{user.nick}".into());
        },
    );
}

#[test]
fn formulas_in_requests_and_start_values() {
    use Severity::Error;
    let rest = |p: &mut Project, change: fn(&mut RestSource)| {
        if let SourceKind::Rest(rest) = &mut p.sources[0].kind {
            change(rest);
        }
    };
    let spot = Spot::Source("account".into());
    expect(Error, "nothing called “ipnut”", spot, |p| {
        rest(p, |rest| {
            rest.operations[0].path = "/a/{ipnut.id}".into();
        });
    });
    expect(
        Error,
        "nothing called “customers”",
        Spot::Variable("a".into()),
        |p| {
            let mut variable = Variable::new("a", VariableKind::Number);
            variable.initial = Value::formula("customers.count");
            p.variables.push(variable);
        },
    );
}

#[test]
fn missing_and_unreachable_pages() {
    let go = |page: &str| vec![Step::GoToPage { page: page.into() }.into()];
    let click = || Spot::Event("click".into());
    expect(
        Severity::Error,
        "“nowhere” does not exist",
        click(),
        |p| {
            node(p, "customers-edit_button")
                .events
                .insert("click".into(), go("nowhere"));
        },
    );
    expect(
        Severity::Warning,
        "Nobody can get to “Team”",
        Spot::Whole,
        |p| p.page_mut("team").unwrap().in_menu = false,
    );
    // An action that goes there is enough, also deep inside other actions.
    let problems = after(|p| {
        p.page_mut("team").unwrap().in_menu = false;
        node(p, "customers-edit_button").events.insert(
            "click".into(),
            vec![Step::If {
                when: Formula::new("yes"),
                then: vec![],
                otherwise: go("team"),
            }
            .into()],
        );
    });
    assert_eq!(problems, []);
}

#[test]
fn labels_names_and_colors() {
    use Severity::{Error, Warning};
    expect(Warning, "“search” has no label", prop("label"), |p| {
        node(p, "customers-search").props.remove("label");
    });
    expect(
        Error,
        "“search” is used more than once",
        Spot::Whole,
        |p| {
            node(p, "customers-title").name = "search".into();
        },
    );
    expect(
        Error,
        "“orders” is used more than once",
        Spot::Whole,
        |p| {
            node(p, "customers-title").name = "orders".into();
        },
    );
    expect(
        Error,
        "“orders” is used more than once",
        Spot::Source("orders".into()),
        |p| {
            p.variables
                .push(Variable::new("orders", VariableKind::Text));
        },
    );
    expect(Error, "cannot be used as a name", Spot::Whole, |p| {
        node(p, "customers-title").name = "My Title".into();
    });
    expect(
        Warning,
        "Two pages are called “Team”",
        Spot::Whole,
        |p| {
            p.page_mut("customers").unwrap().name = "team ".into();
        },
    );
    expect(Warning, "hard to read in light mode", prop("color"), |p| {
        node(p, "customers-title")
            .props
            .insert("color".into(), "#eeeeee".into());
    });
    expect(Warning, "hard to read in dark mode", prop("color"), |p| {
        p.theme.appearance = Appearance::Dark;
        node(p, "customers-header").layout.background = Some("#ffffff".into());
    });
    expect(Warning, "accent color is hard to see", Spot::Whole, |p| {
        p.theme = ThemeSettings {
            accent: Some("#ffee00".into()),
            ..ThemeSettings::default()
        };
    });
}

#[test]
fn addresses_and_secrets() {
    use Severity::{Error, Warning};
    let spot = || Spot::Source("account".into());
    let rest = |change: fn(&mut RestSource)| {
        move |p: &mut Project| {
            if let SourceKind::Rest(rest) = &mut p.sources[0].kind {
                change(rest);
            }
        }
    };
    let plain = |rest: &mut RestSource| rest.base_url = "http://example.com".into();
    expect(
        Warning,
        "uses an address without encryption",
        spot(),
        rest(plain),
    );
    expect(
        Error,
        "Passwords would be sent without encryption",
        Spot::SignIn,
        rest(plain),
    );
    assert_eq!(
        after(rest(|rest| rest.base_url = "http://localhost:3000".into())),
        []
    );
    expect(
        Error,
        "is not a web address",
        spot(),
        rest(|rest| rest.base_url = "example".into()),
    );
    expect(
        Error,
        "holds a secret",
        spot(),
        rest(|rest| {
            rest.headers
                .push(Header::new("X-Api-Key", HeaderValue::Text("abc123".into())));
        }),
    );
    expect(
        Error,
        "holds a secret",
        spot(),
        rest(|rest| {
            rest.operations[0]
                .query
                .push(QueryItem::new("api_key", "abc123"));
        }),
    );
    let remember = |p: &mut Project| {
        let mut variable = Variable::new("typed", VariableKind::Text);
        variable.remember = true;
        p.variables.push(variable);
        node(p, "sign-in-password")
            .props
            .insert("save_to".into(), "typed".into());
    };
    expect(Error, "would be kept", prop("save_to"), remember);
    expect(Error, "has a password", prop("value"), |p| {
        node(p, "sign-in-password")
            .props
            .insert("value".into(), "hunter2".into());
    });
    expect(
        Error,
        "is a secret",
        Spot::Variable("api_key".into()),
        |p| {
            let mut variable = Variable::new("api_key", VariableKind::Text);
            variable.initial = "abc123".into();
            p.variables.push(variable);
        },
    );
    expect(Error, "have a formula", Spot::Source("team".into()), |p| {
        let row = Record::from([("name".to_string(), Value::formula("1+1"))]);
        p.sources[3].sample_rows.push(row);
    });
    expect(
        Error,
        "does not start with one /",
        spot(),
        rest(|rest| rest.operations[0].path = "//evil.com/x".into()),
    );
}

#[test]
fn actions_that_cannot_work() {
    use Severity::Error;
    let with = |step: Step| {
        move |p: &mut Project| {
            node(p, "customers-edit_button")
                .events
                .insert("click".into(), vec![step.into()]);
        }
    };
    let on = || Spot::Event("click".into());
    let case = |message: &str, step: Step| {
        expect(Error, message, on(), with(step));
    };
    let source = |name: &str| Step::Refresh {
        source: name.into(),
    };
    case("does not exist", source("nothing"));
    case("has no operation for loading the list", source("account"));
    case(
        "not on this page",
        Step::OpenDialog {
            dialog: "overview-title".into(),
        },
    );
    case(
        "is not a dialog",
        Step::OpenDialog {
            dialog: "customers-title".into(),
        },
    );
    case(
        "no variable called",
        Step::SetVariable {
            variable: "x".into(),
            value: 1.into(),
        },
    );
    case(
        "has no field “nick”",
        Step::UpdateRecord {
            source: "customers".into(),
            key: 1.into(),
            values: BTreeMap::from([("nick".into(), 1.into())]),
        },
    );
    case(
        "needs the field “email”",
        Step::CreateRecord {
            source: "customers".into(),
            values: BTreeMap::from([("name".into(), "a".into())]),
        },
    );
    case(
        "does not say which record",
        Step::DeleteRecord {
            source: "customers".into(),
            key: Value::Empty,
        },
    );
    case(
        "is not an address",
        Step::OpenLink {
            url: "javascript:alert(1)".into(),
        },
    );
    case(
        "nothing called “nme”",
        Step::ShowMessage {
            text: "{nme}".into(),
            tone: Tone::Info,
        },
    );
    // What the menu of actions starts with is not finished, and is reported
    // rather than accepted.
    for (title, step) in Step::choices() {
        let problems = after(with(step));
        let ready = [
            "Go back",
            "Show a message",
            "Ask for confirmation",
            "Close the dialog",
            "Check the inputs",
            "Clear the inputs",
            "Save a file",
            "Sign in",
            "Sign out",
        ];
        assert_eq!(
            problems.is_empty(),
            ready.contains(&title),
            "{title}: {problems:#?}"
        );
    }
}

#[test]
fn signing_in() {
    use Severity::Error;
    expect(Error, "nobody can sign in", Spot::Whole, |p| {
        p.sign_in = None;
    });
    expect(Error, "needs signing in itself", Spot::Whole, |p| {
        p.page_mut("sign-in").unwrap().needs_sign_in = true;
    });
    expect(Error, "operation for signing in", Spot::SignIn, |p| {
        p.sign_in.as_mut().unwrap().operation = "x".into();
    });
    expect(Error, "needs a web service", Spot::SignIn, |p| {
        p.sign_in.as_mut().unwrap().source = "customers".into();
    });
}

#[test]
fn components_and_data() {
    use Severity::{Error, Warning};
    expect(Error, "does not know the component", Spot::Whole, |p| {
        node(p, "customers-title").kind = "hologram".into();
    });
    expect(Error, "no data source called", prop("source"), |p| {
        node(p, "customers-customer_table")
            .props
            .insert("source".into(), "clients".into());
    });
    expect(Error, "has no field “nick”", prop("columns"), |p| {
        node(p, "customers-customer_table").props.insert(
            "columns".into(),
            Column::list_to(&[Column::new("nick", "Nick")]),
        );
    });
    expect(Error, "does not fit", prop("variant"), |p| {
        node(p, "customers-edit_button")
            .props
            .insert("variant".into(), "purple".into());
    });
    expect(Error, "not a color", Spot::Layout, |p| {
        node(p, "customers-header").layout.background = Some("shiny".into());
    });
    let spot = || Spot::Source("customers".into());
    expect(Error, "cannot be the name of a table", spot(), |p| {
        if let SourceKind::Table(table) = &mut p.sources[1].kind {
            table.table = "a; DROP TABLE b".into();
        }
    });
    expect(Error, "has the field “id” twice", spot(), |p| {
        p.sources[1].fields[0].name = "id".into();
    });
    expect(Warning, "has no data", prop("source"), |p| {
        node(p, "customers-customer_table").props.remove("source");
    });
    expect(
        Error,
        "start value of “a”",
        Spot::Variable("a".into()),
        |p| {
            let mut variable = Variable::new("a", VariableKind::Date);
            variable.initial = "tomorrow".into();
            p.variables.push(variable);
        },
    );
}

#[test]
fn settings_of_the_application() {
    for (id, good) in [
        ("com.acme.shop", true),
        ("com.acme-inc.shop2", true),
        ("shop", false),
        ("com..shop", false),
        ("com.1shop", false),
        ("com.acme/shop", false),
        ("com.acme.shop-", false),
    ] {
        assert_eq!(is_app_id(id), good, "{id}");
    }
    for (version, good) in [
        ("1.0.0", true),
        ("10.20.300", true),
        ("1.0", false),
        ("1.0.0.0", false),
        ("1.0.x", false),
        ("01.0.0", false),
        ("1.0.70000", false),
        ("1..0", false),
        ("+1.0.0", false),
    ] {
        assert_eq!(is_version(version), good, "{version}");
    }
    let problems = after(|p| {
        p.version = "one".into();
        p.id = "x".into();
        p.icon = Some("../icon.png".into());
        p.name = " ".into();
        p.window.min_width = 9000.0;
    });
    assert_eq!(problems.len(), 5, "{problems:#?}");
    assert_eq!(problems[4].severity, Severity::Warning, "errors come first");
}

#[test]
fn pictures_must_be_in_the_folder() {
    let folder = TempFolder::new("pictures");
    let mut project = templates::blank("Blank");
    project.id = "com.acme.blank".into();
    project.icon = Some("assets/icon.png".into());
    let mut image = catalog::component("image").unwrap().sample();
    image.id = "image".into();
    image.layout.width = Size::Fill;
    image.props.insert("image".into(), "assets/cat.png".into());
    project.pages[0].root.children.push(image);
    assert_eq!(check(&project), []);
    let problems = check_folder(&project, folder.path());
    assert_eq!(problems.len(), 2, "{problems:#?}");
    assert!(problems[1].message.contains("assets/cat.png"));
    std::fs::create_dir_all(folder.path().join("assets")).unwrap();
    for name in ["icon", "cat"] {
        std::fs::write(folder.path().join(format!("assets/{name}.png")), "x").unwrap();
    }
    assert_eq!(check_folder(&project, folder.path()), []);
}

/// The state the canvas shows: example rows, first row selected.
struct Design<'a> {
    project: &'a Project,
    page: &'a Page,
}

impl Scope for Design<'_> {
    fn get(&self, name: &str) -> Option<Value> {
        let project = self.project;
        if let Some(variable) = project.variable(name) {
            return Some(variable.initial.clone());
        }
        if let Some(source) = project.source(name) {
            let rows: Vec<Value> = source
                .design_rows()
                .iter()
                .cloned()
                .map(Value::Record)
                .collect();
            return Some(Value::record([
                ("selected", rows.first().cloned().unwrap_or_default()),
                ("count", Value::Number(rows.len() as f64)),
                ("rows", Value::List(rows)),
                ("loading", false.into()),
                ("error", Value::Empty),
            ]));
        }
        match name {
            "user" => Some(Value::record([
                ("name", Value::text("Ana")),
                ("roles", Value::from(vec!["admin"])),
            ])),
            "result" => Some("Something went wrong".into()),
            "input" => Some(Value::record([("email", "a@b.c")])),
            _ => {
                let mut found = None;
                self.page.root.walk(&mut |node| {
                    if node.name == name {
                        found = Some(node);
                    }
                });
                let node = found?;
                let key = catalog::component(&node.kind)?.value_prop?;
                let value = resolve(&node.prop(key), self).ok()?;
                Some(Value::record([(key, value)]))
            }
        }
    }
    fn now(&self) -> Moment {
        Moment {
            year: 2026,
            month: 6,
            day: 1,
            hour: 12,
            minute: 0,
            second: 0,
        }
    }
}

#[test]
fn every_formula_of_the_templates_works_with_the_example_data() {
    let mut count = 0;
    for template in templates::TEMPLATES {
        let project = template.project("Test");
        for page in &project.pages {
            let scope = Design {
                project: &project,
                page,
            };
            walk::page_texts(&mut page.clone(), &mut |place, text| {
                let (value, texts) = match text {
                    TextRef::Formula(source) => (Value::formula(&*source), false),
                    TextRef::Template(source) => (Value::text(&*source), true),
                };
                let result = if place.per_row {
                    let Value::Formula(formula) = &value else {
                        return;
                    };
                    let row = project.source("orders").unwrap().design_rows()[0].clone();
                    let expr = formula::parse(&formula.0).unwrap();
                    formula::eval_with_item(&expr, &Value::Record(row), &scope)
                } else if texts {
                    resolve_template(&value, &scope)
                } else {
                    resolve(&value, &scope)
                };
                let result =
                    result.unwrap_or_else(|error| panic!("{}: {value:?}: {error}", template.key));
                assert!(!matches!(result, Value::Formula(_)));
                count += 1;
            });
        }
    }
    assert!(count > 100, "only {count} were tried");
}

#[test]
fn key_figures_of_the_templates_are_right() {
    let project = templates::admin("Test");
    let page = project.page("overview").unwrap();
    let scope = Design {
        project: &project,
        page,
    };
    let mut shown = Vec::new();
    page.root.walk(&mut |node| {
        if node.kind == "stat" {
            shown.push(resolve(&node.prop("value"), &scope).unwrap().to_text());
        }
    });
    assert_eq!(shown, ["3", "2", "5", "1954.75"]);
}

/// Adds the data of a shop, after a change.
fn with_shop(
    change: impl FnOnce(&mut DataSource, &mut DatabaseSource),
) -> impl FnOnce(&mut Project) {
    move |project| {
        let mut base = DatabaseSource {
            table: "orders".into(),
            password: "shop password".into(),
            read_only: true,
            ..DatabaseSource::new(DatabaseEngine::Postgres, "db.example.com", "shop", "ana")
        };
        let mut source = DataSource::new("shop", SourceKind::Sample(Default::default()));
        source.fields = vec![crate::source::Field::new(
            "total",
            "Total",
            VariableKind::Number,
        )];
        change(&mut source, &mut base);
        source.kind = SourceKind::Database(base);
        project.sources.push(source);
    }
}

#[test]
fn databases() {
    use Severity::{Error, Warning};
    type Change = fn(&mut DataSource, &mut DatabaseSource);
    assert_eq!(after(with_shop(|_, _| {})), []);
    let shop = || Spot::Source("shop".into());
    let wrong: [(Severity, &str, Change); 14] = [
        (Error, "has no server", |_, base| base.host.clear()),
        (Error, "is not the name of a server", |_, base| {
            base.host = "https://db.example.com/x".into()
        }),
        (Error, "which database", |_, base| base.database.clear()),
        (Error, "has no user", |_, base| {
            base.user = DatabaseUser::Fixed(String::new())
        }),
        (Warning, "that “ana” may do", |_, base| {
            base.read_only = false
        }),
        (Error, "has no name", |_, base| base.password.clear()),
        (Error, "over the internet unprotected", |_, base| {
            base.encryption = Encryption::Off
        }),
        (Warning, "on the same network", |_, base| {
            base.host = "192.168.1.5".into();
            base.encryption = Encryption::Off;
        }),
        (Error, "The certificate of “shop”", |_, base| {
            base.encryption = Encryption::ServerCertificate("../ca.pem".into())
        }),
        (Warning, "no table and no query", |_, base| {
            base.table.clear()
        }),
        (Error, "uses “:total”, which has no value", |_, base| {
            base.queries = vec![DatabaseQuery::new(
                "big",
                "SELECT * FROM a WHERE t > :total",
            )]
        }),
        (Warning, "does not use “:total”", |_, base| {
            base.queries = vec![DatabaseQuery::new("all", "SELECT 1").parameter("total", 1.0)]
        }),
        (Error, "is marked as one that only reads", |_, base| {
            base.queries = vec![DatabaseQuery::new("wipe", "DELETE FROM a")]
        }),
        (Error, "only allows reading", |_, base| {
            base.queries = vec![DatabaseQuery::new("wipe", "DELETE FROM a").changes_data()]
        }),
    ];
    for (severity, message, change) in wrong {
        expect(severity, message, shop(), with_shop(change));
    }
    expect(Warning, "has no key", shop(), |project| {
        with_shop(|source, base| {
            source.key_field.clear();
            base.read_only = false;
        })(project)
    });
}

#[test]
fn what_a_web_service_is_sent() {
    use crate::source::{BodyKind, Method, Operation, Purpose};
    let send = |change: fn(&mut Operation)| {
        move |project: &mut Project| {
            let mut rest = RestSource {
                base_url: "https://api.example.com".into(),
                ..RestSource::default()
            };
            let mut add = Operation::new("add", Purpose::Create, Method::Post, "/people")
                .body_kind(BodyKind::Multipart);
            add.body = Value::record([("photo", Value::formula("input.photo"))]);
            add.files = vec!["photo".into()];
            change(&mut add);
            rest.operations.push(add);
            project
                .sources
                .push(DataSource::new("people", SourceKind::Rest(rest)));
        }
    };
    let spot = || Spot::Source("people".into());
    assert_eq!(after(send(|_| {})), []);
    assert_eq!(
        after(send(
            |add| add.query = vec![QueryItem::secret("key", "api key")]
        )),
        []
    );
    expect(
        Severity::Error,
        "The secret “key” in “add” has no name",
        spot(),
        send(|add| add.query = vec![QueryItem::secret("key", " ")]),
    );
    let not_sent = "The file “photo” of “add” is not sent";
    let (warning, json) = (Severity::Warning, BodyKind::Json);
    assert_eq!(json, BodyKind::default());
    expect(
        warning,
        not_sent,
        spot(),
        send(|add| add.body_kind = BodyKind::Json),
    );
    expect(
        warning,
        not_sent,
        spot(),
        send(|add| add.body = Value::record([("name", "Ana")])),
    );
}

#[test]
fn signing_in_with_the_browser() {
    use crate::source::OAuth;
    let with = |change: fn(&mut OAuth)| {
        move |project: &mut Project| {
            let mut oauth = OAuth::new(
                "https://a.example.com/in",
                "https://a.example.com/token",
                "app",
            );
            change(&mut oauth);
            let sign_in = project.sign_in.as_mut().unwrap();
            // The browser does it: no operation, and the answer is a standard one.
            sign_in.operation.clear();
            sign_in.token_path.clear();
            sign_in.oauth = Some(oauth);
        }
    };
    assert_eq!(after(with(|_| {})), []);
    for (message, change) in [
        (
            "The page for signing in is not",
            (|oauth| oauth.authorize_url = "http://a.example.com".into()) as fn(&mut OAuth),
        ),
        ("gives the token is not", |oauth| oauth.token_url.clear()),
        ("does not know this application", |oauth| {
            oauth.client_id.clear()
        }),
    ] {
        expect(Severity::Error, message, Spot::SignIn, with(change));
    }
}
