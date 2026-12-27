//! A project with every component and every action, for the tests.
#![allow(dead_code)]

use std::collections::BTreeMap;

use studio_model::catalog::{catalog, Column, ColumnAlign, Editor, PropSpec, Series};
use studio_model::{
    Action, Align, BodyKind, DataSource, DatabaseEngine, DatabaseQuery, DatabaseSource,
    DatabaseUser, Edges, Encryption, Field, FileFormat, Formula, Header, HeaderValue, Justify,
    Layout, Method, Navigation, Node, Operation, Page, Pagination, Project, Purpose, QueryItem,
    Record, RestSource, SampleSource, SignIn, Size, SourceKind, Step, TableSource, Tone, Value,
    Variable, VariableKind,
};

pub fn formula(text: &str) -> Value {
    Value::formula(text)
}

fn record(pairs: &[(&str, Value)]) -> Record {
    let pairs = pairs.iter();
    pairs
        .map(|(key, value)| (key.to_string(), value.clone()))
        .collect()
}

/// A component with some props.
pub fn node(kind: &str, name: &str, props: &[(&str, Value)]) -> Node {
    let mut node = Node::new(kind);
    node.name = name.into();
    node.props = record(props);
    node
}

pub fn within(mut parent: Node, children: Vec<Node>) -> Node {
    parent.children = children;
    parent
}

pub fn on(mut node: Node, event: &str, steps: Vec<Action>) -> Node {
    node.events.insert(event.into(), steps);
    node
}

/// Gives everything without an id one, and makes the names of a page unique.
pub fn finish(project: &mut Project) {
    let mut count = 0;
    for page in &mut project.pages {
        let mut names: BTreeMap<String, usize> = BTreeMap::new();
        page.root.walk_mut(&mut |node| {
            count += 1;
            if node.id.is_empty() {
                node.id = format!("n{count}");
            }
            if node.name.is_empty() {
                node.name.clone_from(&node.kind);
            }
            let times = names.entry(node.name.to_lowercase()).or_default();
            *times += 1;
            if *times > 1 {
                node.name = format!("{}_{times}", node.name);
                names.insert(node.name.to_lowercase(), 1);
            }
        });
    }
}

fn variables() -> Vec<Variable> {
    let list = Value::List(vec!["One".into(), "Two".into(), "Three".into()]);
    let person = Value::record([("name", Value::text("Ana")), ("age", 41.0.into())]);
    let all: [(&str, VariableKind, Value, bool); 13] = [
        ("title", VariableKind::Text, "Hello".into(), false),
        ("amount", VariableKind::Number, 12.5.into(), false),
        ("ready", VariableKind::YesNo, true.into(), false),
        ("day", VariableKind::Date, "2026-03-01".into(), false),
        ("things", VariableKind::List, list, false),
        ("person", VariableKind::Record, person, false),
        // Names that are something else in Rust.
        ("type", VariableKind::Text, "red".into(), true),
        ("Color", VariableKind::Text, "#F80".into(), false),
        (
            "kept_amount",
            VariableKind::Number,
            formula("amount * 2"),
            true,
        ),
        ("kept_flag", VariableKind::YesNo, false.into(), true),
        ("kept_list", VariableKind::List, Value::Empty, true),
        ("kept_person", VariableKind::Record, Value::Empty, true),
        (
            "greeting",
            VariableKind::Text,
            formula("\"Hi \" & person.name & TODAY()"),
            false,
        ),
    ];
    let make = |(name, kind, initial, remember)| Variable {
        initial,
        remember,
        ..Variable::new(name, kind)
    };
    all.into_iter().map(make).collect()
}

fn sources() -> Vec<DataSource> {
    let field = |name: &str, kind| Field::new(name, "", kind);
    let mut customers = DataSource::new(
        "customers",
        SourceKind::Table(TableSource {
            table: "customers".into(),
            extra: Default::default(),
        }),
    );
    customers.fields = vec![
        field("name", VariableKind::Text).required(),
        field("type", VariableKind::Text),
        field("total", VariableKind::Number),
        field("active", VariableKind::YesNo),
        field("since", VariableKind::Date),
        field("tags", VariableKind::List),
        field("address", VariableKind::Record),
    ];
    let row = |id: f64, month: &str, sales: f64| {
        record(&[
            ("id", id.into()),
            ("month", month.into()),
            ("sales", sales.into()),
            ("Costs total", (sales / 2.0).into()),
            ("open", (id > 1.0).into()),
        ])
    };
    let months = DataSource::new(
        "Months",
        SourceKind::Sample(SampleSource {
            rows: vec![row(1.0, "January", 1200.0), row(2.0, "February", 900.5)],
            extra: Default::default(),
        }),
    );
    let input = |name: &str| formula(&format!("input.{name}"));
    let page = |pagination| Operation {
        pagination,
        ..Operation::new("more", Purpose::Other, Method::Get, "/items")
    };
    let rest = RestSource {
        base_url: "https://api.example.com/v1".into(),
        headers: vec![
            Header::new("Accept-Language", HeaderValue::text("en")),
            Header::new("X-Api-Key", HeaderValue::secret("api key", "Key ")),
            Header::new("X-Secret-Token", HeaderValue::text("do-not-export-me")),
        ],
        operations: vec![
            Operation {
                query: vec![
                    QueryItem::new("q", formula("input.search")),
                    QueryItem::new("sort", "name"),
                    QueryItem::new("title", formula("title")),
                    QueryItem::new("who", "{user.name} {person.name} {months.selected.month}"),
                    QueryItem::new("rows", formula("COUNT(months.rows)")),
                    QueryItem::secret("access", "api key"),
                    QueryItem::new("limit", 20.0),
                ],
                pagination: Pagination::page("page", "size", 50),
                ..Operation::new("list", Purpose::List, Method::Get, "/items")
            }
            .rows_at("data.items"),
            Operation::new("add", Purpose::Create, Method::Post, "/items").body(Value::record([
                ("title", input("title")),
                ("nested", Value::record([("price", input("price"))])),
                ("fixed", Value::List(vec![1.0.into(), "a".into()])),
            ])),
            Operation::new(
                "change",
                Purpose::Update,
                Method::Patch,
                "/items/{input.id}",
            )
            .body(formula("input")),
            Operation::new(
                "remove",
                Purpose::Delete,
                Method::Delete,
                "/items/{input.id}",
            ),
            Operation {
                name: "more by offset".into(),
                ..page(Pagination::offset("from", "count", 10))
            },
            Operation {
                name: "move".into(),
                ..page(Pagination::cursor("after", "next.cursor"))
            },
            Operation::new("log in", Purpose::Other, Method::Post, "/login").body(formula("input")),
            Operation {
                body_kind: BodyKind::Form,
                ..Operation::new("send a form", Purpose::Other, Method::Post, "/form")
            }
            .body(Value::record([("title", input("title"))])),
            Operation {
                body_kind: BodyKind::Multipart,
                files: vec!["file".into()],
                ..Operation::new("send a file", Purpose::Other, Method::Post, "/files")
            }
            .body(formula("input")),
        ],
        extra: Default::default(),
    };
    let mut items = DataSource::new("items", SourceKind::Rest(rest));
    items.fields = vec![
        field("title", VariableKind::Text),
        field("price", VariableKind::Number),
        field("url", VariableKind::Text),
    ];
    let bare = RestSource {
        base_url: "https://open.example.org".into(),
        operations: vec![Operation::new("list", Purpose::List, Method::Get, "/news")],
        ..RestSource::default()
    };
    let news = DataSource::new("silka", SourceKind::Rest(bare));
    let base = |table: &str| DatabaseSource {
        table: table.into(),
        password: "shop password".into(),
        ..DatabaseSource::new(DatabaseEngine::Postgres, "db.example.com", "shop", "app")
    };
    let mut orders = DataSource::new("orders", SourceKind::Database(base("order \"lines\"")));
    orders.fields = vec![
        field("total", VariableKind::Number),
        field("day", VariableKind::Date),
        field("paid", VariableKind::YesNo),
        field("extra", VariableKind::Record),
    ];
    let questions = DatabaseSource {
        user: DatabaseUser::AskEachPerson,
        queries: vec![
            DatabaseQuery::new(
                "by title",
                "SELECT * FROM orders\nWHERE title = :title AND 1 < :n",
            )
            .parameter("title", formula("title"))
            .parameter("n", formula("input.n")),
            DatabaseQuery::new("clean up", "DELETE FROM orders WHERE total < :total")
                .parameter("total", formula("input.total"))
                .changes_data(),
        ],
        ..base("")
    };
    let mut totals = DataSource::new("totals", SourceKind::Database(questions));
    totals.fields = vec![field("total", VariableKind::Number)];
    let read_only = DatabaseSource {
        engine: DatabaseEngine::SqlServer,
        host: "127.0.0.1".into(),
        encryption: Encryption::Off,
        read_only: true,
        queries: vec![DatabaseQuery::new("never", "DELETE FROM a").changes_data()],
        ..base("archive")
    };
    let archive = DataSource::new("archive", SourceKind::Database(read_only));
    vec![customers, months, items, news, orders, totals, archive]
}

/// A value for a prop, once written down and once worked out.
fn values(spec: &PropSpec) -> Vec<Value> {
    let columns = Column::list_to(&[
        Column::new("month", "Month"),
        Column {
            format: "currency".into(),
            width: Some(120.0),
            align: ColumnAlign::End,
            ..Column::new("sales", "Sales")
        },
        Column {
            badge: true,
            align: ColumnAlign::Center,
            value: Some(Formula::new("IF(item.open, \"Open\", title)")),
            ..Column::new("", "State")
        },
    ]);
    match spec.editor {
        Editor::Text | Editor::LongText => vec![
            "Some “text” with \\ and\ttab".into(),
            "Hello {title}, {amount} {{braces}}".into(),
            formula("title & amount"),
            formula("person.name"),
        ],
        Editor::Number { min, max, .. } => {
            let some = 7.0_f64.clamp(min, max);
            vec![
                some.into(),
                formula("amount"),
                formula("person.age / 2"),
                formula("COUNT(things)"),
            ]
        }
        Editor::Switch => vec![
            true.into(),
            false.into(),
            formula("ready"),
            formula("amount > 3"),
        ],
        Editor::Choice(options) => {
            let mut all: Vec<Value> = options.iter().map(|(key, _)| (*key).into()).collect();
            all.push(formula(&format!("IF(ready, \"{}\", title)", options[0].0)));
            all
        }
        Editor::Color => vec!["accent".into(), "#1a2B3c".into(), formula("Color")],
        Editor::Icon => vec!["star".into(), formula("IF(ready, \"check\", \"\")")],
        Editor::Image => vec!["assets/logo.png".into(), formula("title & \".png\"")],
        Editor::Options => vec![
            Value::List(vec!["a".into(), "b".into()]),
            formula("things"),
            formula("\"x, y\""),
        ],
        Editor::Columns => vec![columns],
        Editor::Series => vec![Series::list_to(&[
            Series::new("sales", "Sales"),
            Series {
                color: Some("#336699".into()),
                ..Series::new("Costs total", "Costs")
            },
            Series {
                color: Some("success".into()),
                ..Series::new("sales", "")
            },
        ])],
        Editor::Source => vec![
            "Months".into(),
            "customers".into(),
            "items".into(),
            formula("months.rows"),
            formula("things"),
            Value::List(vec![
                Value::record([("month", Value::text("May")), ("sales", 3.0.into())]),
                Value::record([("month", Value::text("June")), ("sales", 4.0.into())]),
            ]),
        ],
        Editor::Field => vec!["month".into(), "sales".into(), "".into()],
        Editor::Variable => vec![
            "title".into(),
            "amount".into(),
            "ready".into(),
            "day".into(),
            "things".into(),
            "person".into(),
            "type".into(),
        ],
        Editor::Formula => match spec.key {
            "filter" => vec![formula("item.sales > amount"), formula("item.open")],
            "valid_when" => vec![formula("ready"), formula("AND(LEN(title) > 2, amount < 5)")],
            _ => vec![
                5.0.into(),
                formula("title"),
                formula("SUM(months.rows.sales) / amount"),
            ],
        },
    }
}

/// A page with a kind of component in every shape it can have.
fn kind_page(kind: &str, inside_list: bool) -> Page {
    let spec = studio_model::catalog::component(kind).expect("a known kind");
    let mut nodes = vec![spec.sample()];
    for prop in spec.props {
        for value in values(prop) {
            let mut node = spec.sample();
            node.props.insert(prop.key.to_string(), value);
            nodes.push(node);
        }
    }
    let mut hidden = spec.sample();
    hidden.visible_when = Some(Formula::new("ready"));
    hidden.enabled_when = Some(Formula::new("AND(amount > 1, title <> \"\")"));
    nodes.push(hidden);
    let mut styled = spec.sample();
    styled.layout = Layout {
        width: Size::Fixed(200.0),
        height: Size::Fixed(180.0),
        max_width: Some(190.0),
        padding: Edges {
            top: 1.0,
            right: 2.0,
            bottom: 3.0,
            left: 4.5,
        },
        background: Some("#EEE".into()),
        radius: Some("md".into()),
        ..styled.layout
    };
    nodes.push(styled);
    if !spec.events.is_empty() {
        let mut busy = spec.sample();
        for event in spec.events {
            let mut steps = vec![
                Action::new(Step::ShowMessage {
                    text: "It happened {amount}".into(),
                    tone: Tone::Info,
                }),
                Action::new(Step::Refresh {
                    source: "Months".into(),
                }),
            ];
            if event.gives_item {
                steps.push(Action::new(Step::SetVariable {
                    variable: "person".into(),
                    value: formula("item"),
                }));
            }
            busy.events.insert(event.key.into(), steps);
        }
        nodes.push(busy);
        let mut simple = spec.sample();
        for event in spec.events {
            simple
                .events
                .insert(event.key.into(), vec![Action::new(Step::GoBack)]);
        }
        nodes.push(simple);
    }
    let where_ = if inside_list { "rows" } else { "page" };
    let mut page = Page::new(format!("{kind}-{where_}"), format!("{kind} in {where_}"));
    page.root.children = if inside_list {
        let list = node("list", "outer", &[("source", "Months".into())]);
        let mut column = Node::new("column");
        column.children = nodes;
        column.children.push(node(
            "text",
            "about",
            &[("text", "{item.month}: {item.sales}".into())],
        ));
        vec![within(list, vec![column])]
    } else {
        nodes
    };
    page
}

fn action(step: Step) -> Action {
    Action::new(step)
}

fn say(text: &str) -> Action {
    action(Step::ShowMessage {
        text: text.into(),
        tone: Tone::Error,
    })
}

/// Every step, with values that are written down and values worked out.
/// `item` is a record formulas can use.
fn steps(item: &str, page: &str) -> Vec<Action> {
    let input = |pairs: &[(&str, Value)]| record(pairs);
    let mut all = vec![
        Step::GoToPage {
            page: "inputs".into(),
        },
        Step::GoToPage {
            page: "only-admins".into(),
        },
        Step::GoBack,
        Step::ShowMessage {
            text: "Done".into(),
            tone: Tone::Success,
        },
        Step::ShowMessage {
            text: formula("result"),
            tone: Tone::Warning,
        },
        Step::OpenDialog {
            dialog: format!("{page}-dialog"),
        },
        Step::CloseDialog {
            dialog: Some(format!("{page}-dialog")),
        },
        Step::CloseDialog { dialog: None },
        Step::ValidateForm { form: None },
        Step::ValidateForm {
            form: Some(format!("{page}-form")),
        },
        Step::ClearForm { form: None },
        Step::ClearForm {
            form: Some(format!("{page}-form")),
        },
        Step::CreateRecord {
            source: "customers".into(),
            values: input(&[("name", formula("email.value")), ("total", 5.0.into())]),
        },
        Step::UpdateRecord {
            source: "Months".into(),
            key: formula(&format!("{item}.id")),
            values: input(&[("sales", formula("amount + 1"))]),
        },
        Step::DeleteRecord {
            source: "items".into(),
            key: formula(&format!("{item}.id")),
        },
        Step::SelectRecord {
            source: "Months".into(),
            record: formula(item),
        },
        Step::SelectRecord {
            source: "customers".into(),
            record: Value::Empty,
        },
        Step::SelectRecord {
            source: "customers".into(),
            record: formula("FIRST(customers.rows)"),
        },
        Step::Refresh {
            source: "customers".into(),
        },
        Step::CallSource {
            source: "items".into(),
            operation: "move".into(),
            input: input(&[("id", 3.0.into())]),
        },
        Step::CallSource {
            source: "items".into(),
            operation: "change".into(),
            input: input(&[("id", formula("amount")), ("title", formula("title"))]),
        },
        Step::OpenLink {
            url: "https://example.com/{title}".into(),
        },
        Step::OpenLink {
            url: "mailto:somebody@example.com".into(),
        },
        Step::SignIn {
            input: input(&[
                ("email", formula("email.value")),
                ("password", formula("password.value")),
            ]),
            stay: formula("ready"),
        },
        Step::SignIn {
            input: input(&[]),
            stay: true.into(),
        },
        Step::SignOut,
    ];
    for format in [FileFormat::Text, FileFormat::Csv, FileFormat::Json] {
        for content in [
            formula("customers.rows"),
            formula("title"),
            formula("things"),
        ] {
            all.push(Step::SaveFile {
                name: "export {title}.csv".into(),
                content,
                format,
            });
        }
    }
    let kinds: [(&str, &[&str]); 7] = [
        (
            "title",
            &["title", "amount", "ready", "things", "result", "TODAY()"],
        ),
        (
            "amount",
            &[
                "title",
                "amount",
                "ready",
                "customers.count",
                "result",
                "person.age",
            ],
        ),
        (
            "ready",
            &["title", "amount", "ready", "customers.selected", "result"],
        ),
        ("day", &["title", "day", "TODAY()", "NOW()", "result"]),
        ("things", &["things", "customers.rows", "result", "title"]),
        (
            "person",
            &["person", "customers.selected", "result", "user"],
        ),
        ("kept_amount", &["kept_amount + 1"]),
    ];
    for (variable, values) in kinds {
        for value in values
            .iter()
            .map(|text| formula(text))
            .chain([Value::Empty])
        {
            all.push(Step::SetVariable {
                variable: variable.into(),
                value,
            });
        }
    }
    let mut actions: Vec<Action> = all.into_iter().map(action).collect();
    actions.push(action(Step::Confirm {
        title: "Really, {title}?".into(),
        text: "".into(),
        confirm_label: "Yes".into(),
        cancel_label: "No".into(),
        danger: true,
        then: vec![say("Yes")],
        otherwise: vec![say("No")],
    }));
    actions.push(action(Step::If {
        when: Formula::new("OR(ready, amount > 4)"),
        then: vec![say("Then")],
        otherwise: Vec::new(),
    }));
    actions.push(action(Step::If {
        when: Formula::new("ready"),
        then: Vec::new(),
        otherwise: vec![say("Otherwise")],
    }));
    actions
}

fn button(name: &str, steps: Vec<Action>) -> Node {
    on(
        node("button", name, &[("label", "Press".into())]),
        "click",
        steps,
    )
}

/// Buttons whose events use the steps alone, followed by others, with an
/// answer for failures, inside branches and around each other.
fn action_buttons(item: &str, page: &str) -> Vec<Node> {
    let all = steps(item, page);
    let mut nodes = Vec::new();
    for (at, step) in all.iter().enumerate() {
        nodes.push(button(&format!("single_{at}"), vec![step.clone()]));
        nodes.push(button(
            &format!("then_{at}"),
            vec![step.clone(), say("After {result}")],
        ));
        let caught = step.clone().or_else(vec![say("It failed: {result}")]);
        nodes.push(button(&format!("caught_{at}"), vec![caught.clone()]));
        nodes.push(button(
            &format!("caught_then_{at}"),
            vec![caught.clone(), say("After {result}")],
        ));
        nodes.push(button(
            &format!("inside_{at}"),
            vec![
                action(Step::If {
                    when: Formula::new("ready"),
                    then: vec![step.clone(), say("Then")],
                    otherwise: vec![caught],
                })
                .or_else(vec![step.clone(), say("Around: {result}")]),
                say("After {result}"),
            ],
        ));
    }
    let everything: Vec<Action> = all
        .iter()
        .map(|step| step.clone().or_else(vec![say("{result}")]))
        .collect();
    nodes.push(button("everything", everything));
    nodes
}

fn actions_page(id: &str, in_rows: bool) -> Page {
    let mut page = Page::new(id, format!("Actions {id}"));
    page.on_open = vec![
        action(Step::Refresh {
            source: "customers".into(),
        })
        .or_else(vec![say("{result}")]),
        action(Step::ShowMessage {
            text: "Welcome".into(),
            tone: Tone::Info,
        }),
    ];
    let required = ("required", Value::Bool(true));
    let mut form = within(
        node("card", "the_form", &[]),
        vec![
            node(
                "text_field",
                "email",
                &[
                    ("label", "Email".into()),
                    ("mode", "email".into()),
                    required.clone(),
                ],
            ),
            node(
                "text_field",
                "password",
                &[
                    ("label", "Password".into()),
                    ("mode", "password".into()),
                    required.clone(),
                ],
            ),
            node(
                "number_field",
                "age",
                &[
                    ("label", formula("title")),
                    ("min", 1.0.into()),
                    ("max", formula("amount")),
                ],
            ),
        ],
    );
    form.id = format!("{id}-form");
    let mut dialog = within(
        node("dialog", "the_dialog", &[("title", "A dialog".into())]),
        vec![
            node("text", "inside", &[("text", "Inside".into())]),
            button("close_it", vec![action(Step::CloseDialog { dialog: None })]),
        ],
    );
    dialog.id = format!("{id}-dialog");
    dialog.events.insert("open".into(), vec![say("It opened")]);
    dialog.events.insert("close".into(), vec![say("It closed")]);
    let mut children = vec![form];
    if in_rows {
        let list = node("list", "rows_here", &[("source", "Months".into())]);
        let mut column = Node::new("column");
        column.children = action_buttons("item", id);
        column.children.insert(
            0,
            node("text_field", "note", &[("label", "Note".into()), required]),
        );
        children.push(within(list, vec![column]));
    } else {
        children.extend(action_buttons("months.selected", id));
    }
    children.push(dialog);
    page.root.children = children;
    page
}

/// The project with everything, in several pages.
pub fn everything() -> Project {
    let mut project = Project::new("Every Thing");
    project.navigation = Navigation::Sidebar;
    project.variables = variables();
    project.sources = sources();
    project.pages.clear();
    for spec in catalog() {
        match spec.kind {
            "page" => {}
            // Only possible in one place.
            "tab" | "dialog" => {
                let mut page =
                    Page::new(format!("{}-page", spec.kind), format!("{} page", spec.kind));
                let nodes = std::mem::take(&mut kind_page(spec.kind, false).root.children);
                page.root.children = match spec.kind {
                    "tab" => vec![within(node("tabs", "all", &[]), nodes)],
                    _ => nodes,
                };
                project.pages.push(page);
            }
            kind => {
                project.pages.push(kind_page(kind, false));
                project.pages.push(kind_page(kind, true));
            }
        }
    }
    project.pages.push(actions_page("actions", false));
    project.pages.push(actions_page("actions-rows", true));

    let mut inputs = Page::new("inputs", "Inputs");
    let mut children = Vec::new();
    for spec in catalog().iter().filter(|spec| spec.is_input()) {
        let mut node = spec.sample();
        node.name = format!("my_{}", spec.kind);
        node.props.insert("label".into(), "Label".into());
        children.push(node);
        let read = format!("my_{}.value & \"\"", spec.kind);
        children.push(self::node(
            "text",
            &format!("read_{}", spec.kind),
            &[("text", formula(&read))],
        ));
    }
    inputs.root.children = children;
    project.pages.push(inputs);
    let mut looks = Page::new("looks", "Looks");
    for color in studio_model::style::COLORS {
        let mut card = within(
            node("card", "", &[]),
            vec![node(
                "text",
                "",
                &[("text", color.token.into()), ("color", color.token.into())],
            )],
        );
        card.layout.background = Some(color.token.into());
        looks.root.children.push(card);
    }
    for (radius, _) in studio_model::style::RADII {
        let mut column = Node::new("column");
        column.layout.radius = Some((*radius).into());
        column.layout.background = Some("accent".into());
        looks.root.children.push(column);
    }
    for icon in studio_model::style::ICONS {
        looks
            .root
            .children
            .push(node("icon", "", &[("icon", (*icon).into())]));
    }
    for align in [Align::Start, Align::Center, Align::End, Align::Stretch] {
        for justify in [
            Justify::Start,
            Justify::Center,
            Justify::End,
            Justify::SpaceBetween,
            Justify::SpaceAround,
            Justify::SpaceEvenly,
        ] {
            for kind in ["row", "column"] {
                let sized = |width, height| {
                    let mut text = node("text", "", &[("text", "x".into())]);
                    (text.layout.width, text.layout.height) = (width, height);
                    text
                };
                let mut group = within(
                    Node::new(kind),
                    vec![
                        sized(Size::Fill, Size::Hug),
                        sized(Size::Hug, Size::Fill),
                        sized(Size::Fixed(40.0), Size::Fixed(20.5)),
                    ],
                );
                (group.layout.align, group.layout.justify) = (align, justify);
                looks.root.children.push(group);
            }
        }
    }
    project.pages.push(looks);
    let mut admins = Page::new("only-admins", "Only admins");
    admins.roles = vec!["admin".into(), "owner \"x\"".into()];
    admins.root.children = vec![node("text", "text", &[("text", "Hi {user.name}".into())])];
    project.pages.push(admins);
    // Names that mean something in Rust, twice, or in other letters.
    for (id, name) in [
        ("self", "self"),
        ("self2", "Self"),
        ("mod", "mod"),
        ("ja", "設定"),
        ("n", "2 fast"),
    ] {
        let mut page = Page::new(id, name);
        page.icon = Some("star".into());
        for name in [
            "app",
            "fn",
            "view",
            "State",
            "button",
            "table",
            "名前",
            "row",
            "input",
            "email",
            "email_value",
        ] {
            let mut field = node("text_field", name, &[("required", true.into())]);
            field.props.insert("label".into(), name.into());
            page.root.children.push(field);
        }
        page.root.children.push(node(
            "text",
            "sum",
            &[("text", "{email.value}{email_value.value}".into())],
        ));
        project.pages.push(page);
    }
    project.sign_in = Some(SignIn::new("items", "log in", "self"));
    project.start_page = "inputs".into();
    finish(&mut project);
    project
}

/// A project whose pages, variables and title are named in ways Rust does not
/// accept, or uses itself.
pub fn difficult_names() -> Project {
    let mut project = studio_model::templates::blank("123 — größe & 日本 \"quoted\"\n");
    let page = project.pages[0].clone();
    for name in [
        "Self",
        "async",
        "My  page!",
        "my page",
        "日本",
        "",
        "State",
        "crate",
        "Überblick",
    ] {
        let mut page = page.clone();
        page.id = format!("page-{}", project.pages.len());
        page.name = name.into();
        page.root.id = format!("{}-root", page.id);
        project.pages.push(page);
    }
    for name in ["type", "größe", "app", "self", "_1"] {
        project
            .variables
            .push(Variable::new(name, VariableKind::Text));
    }
    project
}
