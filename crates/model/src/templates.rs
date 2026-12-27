//! Projects to start from.

use std::collections::{BTreeMap, HashSet};

use crate::action::{Action, FileFormat, Step, Tone};
use crate::catalog::{node, Column, ColumnAlign, Series};
use crate::document::{
    Align, Edges, Extra, Formula, Justify, Layout, Navigation, Node, Page, Project, Record, Size,
    Value, Variable, VariableKind,
};
use crate::names::free_name;
use crate::source::{
    DataSource, Field, Method, Operation, Purpose, RestSource, SampleSource, SignIn, SourceKind,
    TableSource,
};

/// A project the starting screen offers.
pub struct Template {
    /// Also the folder name in `templates/`.
    pub key: &'static str,
    pub title: &'static str,
    pub summary: &'static str,
    /// One of [`crate::style::ICONS`].
    pub icon: &'static str,
    make: fn(&str) -> Project,
}

impl Template {
    /// A new project with this name. The same name gives the same project.
    pub fn project(&self, name: &str) -> Project {
        (self.make)(name)
    }
}

/// Every template, in the order of the starting screen.
pub const TEMPLATES: &[Template] = &[
    Template {
        key: "blank",
        title: "Blank",
        summary: "One empty page.",
        icon: "plus",
        make: blank,
    },
    Template {
        key: "form",
        title: "Form",
        summary: "Collects answers in a table on this computer.",
        icon: "check",
        make: form,
    },
    Template {
        key: "dashboard",
        title: "Dashboard",
        summary: "Key figures and charts with a filter.",
        icon: "star",
        make: dashboard,
    },
    Template {
        key: "admin",
        title: "Admin",
        summary: "Signing in, customers to add, change and delete, and roles.",
        icon: "user",
        make: admin,
    },
];

/// Finds a template by its key.
pub fn template(key: &str) -> Option<&'static Template> {
    TEMPLATES.iter().find(|template| template.key == key)
}

/// One empty page.
pub fn blank(name: &str) -> Project {
    Project::new(name)
}

/// A form that stores answers in a local table, and a page to read them.
pub fn form(name: &str) -> Project {
    let mut project = Project::new(name);
    project.navigation = Navigation::Tabs;
    let mut answers = DataSource::new(
        "answers",
        SourceKind::Table(TableSource {
            table: "answers".into(),
            extra: Extra::new(),
        }),
    );
    answers.fields = vec![
        Field::new("name", "Name", VariableKind::Text).required(),
        Field::new("email", "Email", VariableKind::Text).required(),
        Field::new("rating", "Rating", VariableKind::Text),
        Field::new("message", "Message", VariableKind::Text),
        Field::new("contact", "May contact", VariableKind::YesNo),
        Field::new("sent", "Sent", VariableKind::Date),
    ];
    answers.sample_rows = rows(
        [
            "id", "name", "email", "rating", "message", "contact", "sent",
        ],
        [
            [
                1.into(),
                "Ana Putri".into(),
                "ana@example.com".into(),
                "Very good".into(),
                "Easy to use.".into(),
                true.into(),
                "2026-01-12".into(),
            ],
            [
                2.into(),
                "Ben Carter".into(),
                "ben@example.com".into(),
                "Good".into(),
                "More colors, please.".into(),
                false.into(),
                "2026-01-14".into(),
            ],
        ],
    );
    project.sources.push(answers);

    let mut page = Page::new("home", "Feedback");
    page.icon = Some("star".into());
    page.root.layout.align = Align::Center;
    let send = vec![
        Step::ValidateForm {
            form: Some(id("home", "feedback_form")),
        }
        .into(),
        Step::CreateRecord {
            source: "answers".into(),
            values: values([
                ("name", "name.value"),
                ("email", "email.value"),
                ("rating", "rating.value"),
                ("message", "message.value"),
                ("contact", "contact.value"),
                ("sent", "TODAY()"),
            ]),
        }
        .into(),
        Step::ClearForm {
            form: Some(id("home", "feedback_form")),
        }
        .into(),
        message("Thank you! Your answer was saved.", Tone::Success),
    ];
    let mut card = named("card", "feedback_form", [("title", "Your feedback".into())]);
    card.props
        .insert("subtitle".into(), "It takes less than a minute.".into());
    card.layout = Layout {
        width: Size::Fill,
        max_width: Some(560.0),
        padding: Edges::all(6.0),
        gap: 4.0,
        ..Layout::default()
    };
    card.children = vec![
        input("text_field", "name", "Name", [("required", true.into())]),
        input(
            "text_field",
            "email",
            "Email",
            [
                ("mode", "email".into()),
                ("placeholder", "you@example.com".into()),
                ("required", true.into()),
            ],
        ),
        input(
            "radio",
            "rating",
            "How do you like it?",
            [
                (
                    "options",
                    Value::from(vec!["Very good", "Good", "Not so good"]),
                ),
                ("value", "Good".into()),
                ("direction", "horizontal".into()),
            ],
        ),
        input(
            "text_area",
            "message",
            "What should we improve?",
            [("max_length", 1000.into())],
        ),
        input("checkbox", "contact", "You may contact me about this", []),
        clickable(
            named("button", "send_button", [("label", "Send".into())]),
            send,
        ),
    ];
    page.root.children = vec![card];
    let mut list = Page::new("answers", "Answers");
    list.icon = Some("menu".into());
    let export = Step::SaveFile {
        name: "answers.csv".into(),
        content: Value::formula("answers.rows"),
        format: FileFormat::Csv,
    };
    let mut export = clickable(
        named(
            "button",
            "export_button",
            [
                ("label", "Export".into()),
                ("icon", "download".into()),
                ("variant", "secondary".into()),
            ],
        ),
        vec![export.into()],
    );
    export.enabled_when = Some(Formula::new("answers.count > 0"));
    let columns = [
        Column {
            format: "date".into(),
            width: Some(120.0),
            ..Column::new("sent", "Date")
        },
        Column::new("name", "Name"),
        Column::new("email", "Email"),
        Column {
            badge: true,
            ..Column::new("rating", "Rating")
        },
        Column::new("message", "Message"),
    ];
    list.root.children = vec![
        header("Answers", vec![export]),
        table("answer_table", "answers", &columns, "No answers yet"),
    ];
    project.pages = vec![finished(page, &project), finished(list, &project)];
    project
}

/// Key figures and charts over example rows, with a filter by region.
pub fn dashboard(name: &str) -> Project {
    let mut project = Project::new(name);
    project.navigation = Navigation::None;
    let mut region = Variable::new("region", VariableKind::Text);
    region.initial = "All".into();
    region.remember = true;
    project.variables.push(region);

    let mut months = DataSource::new("months", SourceKind::Sample(SampleSource::default()));
    months.key_field = "month".into();
    months.fields = vec![
        Field::new("month", "Month", VariableKind::Text),
        Field::new("sales", "Sales", VariableKind::Number),
        Field::new("costs", "Costs", VariableKind::Number),
    ];
    set_rows(
        &mut months,
        rows(
            ["month", "sales", "costs"],
            [
                ["Jan".into(), 12_400.into(), 8_100.into()],
                ["Feb".into(), 13_900.into(), 8_600.into()],
                ["Mar".into(), 13_100.into(), 9_200.into()],
                ["Apr".into(), 16_800.into(), 9_900.into()],
                ["May".into(), 18_200.into(), 10_400.into()],
                ["Jun".into(), 21_500.into(), 11_300.into()],
            ],
        ),
    );
    project.sources.push(months);
    project.sources.push(example_orders());

    let mut page = Page::new("home", "Overview");
    page.icon = Some("star".into());
    let mut filter = input(
        "select",
        "region_filter",
        "Region",
        [
            (
                "options",
                Value::from(vec!["All", "Asia", "Europe", "America"]),
            ),
            ("value", Value::formula("region")),
            ("save_to", "region".into()),
        ],
    );
    filter.layout.width = Size::Fixed(200.0);
    let in_region = "OR(region = \"All\", item.region = region)";
    page.root.children = vec![
        header("Overview", vec![filter]),
        grid(
            4,
            vec![
                stat("Sales this year", "SUM(months.rows.sales)", "currency"),
                stat(
                    "Profit",
                    "SUM(months.rows.sales) - SUM(months.rows.costs)",
                    "currency",
                ),
                stat(
                    "Orders",
                    &format!("FILTER_COUNT(orders.rows, {in_region})"),
                    "integer",
                ),
                stat("Average order", "AVERAGE(orders.rows.total)", "currency"),
            ],
        ),
        grid(
            2,
            vec![
                chart(
                    "line_chart",
                    "sales_chart",
                    "Sales and costs",
                    "months",
                    "month",
                    &[Series::new("sales", "Sales"), Series::new("costs", "Costs")],
                ),
                {
                    let mut pie = named(
                        "pie_chart",
                        "region_chart",
                        [
                            ("title", "Orders by region".into()),
                            ("source", region_totals()),
                            ("category", "region".into()),
                            ("value", "total".into()),
                            ("donut", true.into()),
                            ("format", "currency".into()),
                        ],
                    );
                    pie.layout.width = Size::Fill;
                    pie.layout.height = Size::Fixed(280.0);
                    pie
                },
            ],
        ),
        {
            let mut table = table(
                "order_table",
                "orders",
                &order_columns(),
                "No orders in this region",
            );
            table
                .props
                .insert("filter".into(), Value::formula(in_region));
            table
        },
    ];
    project.pages = vec![finished(page, &project)];
    project
}

/// Signing in, an overview, customers with everything one does to them, a page
/// for administrators only, and the account of the user.
///
/// Customers are in a table on this computer, so they work at once. Signing in
/// needs a web service; its address is an example the user has to replace, and
/// the sign-in page says so.
pub fn admin(name: &str) -> Project {
    let mut project = Project::new(name);
    project.start_page = "overview".into();
    project.sources = vec![account(), customers(), example_orders(), team()];
    let mut sign_in = SignIn::new("account", "Sign in", "sign-in");
    sign_in.token_path = "token".into();
    project.sign_in = Some(sign_in);

    let mut pages = vec![overview(), customers_page(), team_page(), account_page()];
    for page in &mut pages {
        page.needs_sign_in = true;
    }
    pages.push(sign_in_page());
    project.pages = pages
        .into_iter()
        .map(|page| finished(page, &project))
        .collect();
    project
}

fn account() -> DataSource {
    let mut sign_in = Operation::new("Sign in", Purpose::Other, Method::Post, "/sign-in");
    sign_in.body = Value::record([
        ("email", Value::formula("input.email")),
        ("password", Value::formula("input.password")),
    ]);
    DataSource::new(
        "account",
        SourceKind::Rest(RestSource {
            base_url: "https://api.example.com".into(),
            headers: Vec::new(),
            operations: vec![sign_in],
            extra: Extra::new(),
        }),
    )
}

fn customers() -> DataSource {
    let mut customers = DataSource::new(
        "customers",
        SourceKind::Table(TableSource {
            table: "customers".into(),
            extra: Extra::new(),
        }),
    );
    customers.fields = vec![
        Field::new("name", "Name", VariableKind::Text).required(),
        Field::new("email", "Email", VariableKind::Text).required(),
        Field::new("phone", "Phone", VariableKind::Text),
        Field::new("status", "Status", VariableKind::Text).required(),
        Field::new("since", "Customer since", VariableKind::Date),
    ];
    customers.sample_rows = rows(
        ["id", "name", "email", "phone", "status", "since"],
        [
            [
                1.into(),
                "Ana Putri".into(),
                "ana@example.com".into(),
                "555 0101".into(),
                "Active".into(),
                "2025-03-02".into(),
            ],
            [
                2.into(),
                "Ben Carter".into(),
                "ben@example.com".into(),
                "555 0102".into(),
                "Active".into(),
                "2025-06-18".into(),
            ],
            [
                3.into(),
                "Chen Wei".into(),
                "chen@example.com".into(),
                "555 0103".into(),
                "Paused".into(),
                "2025-11-27".into(),
            ],
        ],
    );
    customers
}

fn team() -> DataSource {
    let mut team = DataSource::new("team", SourceKind::Sample(SampleSource::default()));
    team.fields = vec![
        Field::new("name", "Name", VariableKind::Text),
        Field::new("role", "Role", VariableKind::Text),
    ];
    set_rows(
        &mut team,
        rows(
            ["id", "name", "role"],
            [
                [1.into(), "Dewi Lestari".into(), "admin".into()],
                [2.into(), "Omar Haddad".into(), "editor".into()],
                [3.into(), "Sofia Rossi".into(), "viewer".into()],
            ],
        ),
    );
    team
}

fn sign_in_page() -> Page {
    let mut page = Page::new("sign-in", "Sign in");
    page.icon = Some("user".into());
    page.in_menu = false;
    page.root.layout.align = Align::Center;
    page.root.layout.justify = Justify::Center;
    let form = id("sign-in", "sign_in_form");
    let actions = vec![
        Step::ValidateForm {
            form: Some(form.clone()),
        }
        .into(),
        Action::new(Step::SignIn {
            input: values([("email", "email.value"), ("password", "password.value")]),
            stay: Value::formula("stay.value"),
        })
        .or_else(vec![message(
            "Signing in did not work: {result}",
            Tone::Error,
        )]),
        Step::ClearForm { form: Some(form) }.into(),
        go_to("overview"),
    ];
    let mut card = named(
        "card",
        "sign_in_form",
        [
            ("title", "Welcome back".into()),
            ("subtitle", "Sign in to continue.".into()),
        ],
    );
    card.layout = Layout {
        width: Size::Fill,
        max_width: Some(400.0),
        padding: Edges::all(6.0),
        gap: 4.0,
        ..Layout::default()
    };
    let mut password = input(
        "text_field",
        "password",
        "Password",
        [("mode", "password".into()), ("required", true.into())],
    );
    password.events.insert("submit".into(), actions.clone());
    let mut button = clickable(
        named("button", "sign_in_button", [("label", "Sign in".into())]),
        actions,
    );
    button.layout.width = Size::Fill;
    let mut hint = named(
        "alert",
        "address_hint",
        [
            ("title", "Connect your own service".into()),
            (
                "text",
                "The address for signing in is still an example. Enter yours under Data, account, then remove this notice."
                    .into(),
            ),
        ],
    );
    hint.layout.width = Size::Fill;
    card.children = vec![
        hint,
        input(
            "text_field",
            "email",
            "Email",
            [("mode", "email".into()), ("required", true.into())],
        ),
        password,
        input("checkbox", "stay", "Stay signed in", []),
        button,
    ];
    page.root.children = vec![card];
    page
}

fn overview() -> Page {
    let mut page = Page::new("overview", "Overview");
    page.icon = Some("star".into());
    let mut recent = table("order_table", "orders", &order_columns(), "No orders yet");
    recent.props.insert("sort_by".into(), "date".into());
    recent.props.insert("descending".into(), true.into());
    page.root.children = vec![
        header("Hello {DEFAULT(user.name, \"there\")}", vec![]),
        grid(
            4,
            vec![
                stat("Customers", "customers.count", "integer"),
                stat(
                    "Active customers",
                    "FILTER_COUNT(customers.rows, item.status = \"Active\")",
                    "integer",
                ),
                stat("Orders", "orders.count", "integer"),
                stat("Revenue", "SUM(orders.rows.total)", "currency"),
            ],
        ),
        {
            let mut chart = chart(
                "bar_chart",
                "revenue_chart",
                "Revenue by order",
                "orders",
                "customer",
                &[Series::new("total", "Revenue")],
            );
            chart.props.insert("legend".into(), false.into());
            chart
        },
        recent,
    ];
    page
}

fn customers_page() -> Page {
    let mut page = Page::new("customers", "Customers");
    page.icon = Some("heart".into());
    let dialog = id("customers", "customer_dialog");
    let form = || Step::ClearForm {
        form: Some(id("customers", "customer_dialog")),
    };
    let open = || {
        Action::new(Step::OpenDialog {
            dialog: id("customers", "customer_dialog"),
        })
    };
    let has_selection = || Some(Formula::new("NOT(EMPTY(customers.selected))"));

    let mut search = input(
        "text_field",
        "search",
        "Search",
        [
            ("mode", "search".into()),
            ("placeholder", "Name, email or phone".into()),
        ],
    );
    search.layout.width = Size::Fixed(260.0);
    let new = clickable(
        named(
            "button",
            "new_button",
            [("label", "New customer".into()), ("icon", "plus".into())],
        ),
        vec![
            // With nothing selected the form is empty, and saving adds.
            Step::SelectRecord {
                source: "customers".into(),
                record: Value::Empty,
            }
            .into(),
            form().into(),
            open(),
        ],
    );

    let mut edit = clickable(
        named(
            "button",
            "edit_button",
            [("label", "Edit".into()), ("variant", "secondary".into())],
        ),
        vec![form().into(), open()],
    );
    edit.enabled_when = has_selection();
    let mut delete = clickable(
        named(
            "button",
            "delete_button",
            [
                ("label", "Delete".into()),
                ("icon", "trash".into()),
                ("variant", "destructive".into()),
            ],
        ),
        vec![Step::Confirm {
            title: "Delete {customers.selected.name}?".into(),
            text: "This cannot be undone.".into(),
            confirm_label: "Delete".into(),
            cancel_label: "Keep".into(),
            danger: true,
            then: vec![
                Step::DeleteRecord {
                    source: "customers".into(),
                    key: Value::formula("customers.selected.id"),
                }
                .into(),
                message("The customer was deleted.", Tone::Success),
            ],
            otherwise: Vec::new(),
        }
        .into()],
    );
    delete.enabled_when = has_selection();
    delete.visible_when = Some(Formula::new("CONTAINS(user.roles, \"admin\")"));

    let mut customer_table = table(
        "customer_table",
        "customers",
        &[
            Column::new("name", "Name"),
            Column::new("email", "Email"),
            Column::new("phone", "Phone"),
            Column {
                badge: true,
                width: Some(120.0),
                ..Column::new("status", "Status")
            },
            Column {
                format: "date".into(),
                width: Some(140.0),
                ..Column::new("since", "Customer since")
            },
        ],
        "No customers found",
    );
    customer_table
        .props
        .insert("search".into(), Value::formula("search.value"));
    customer_table
        .events
        .insert("open".into(), vec![form().into(), open()]);

    page.root.children = vec![
        header("Customers", vec![search, new]),
        customer_table,
        row("row_buttons", Justify::Start, vec![edit, delete]),
        customer_dialog(&dialog),
    ];
    page
}

fn customer_dialog(dialog: &str) -> Node {
    let fields = || {
        values([
            ("name", "customer_name.value"),
            ("email", "customer_email.value"),
            ("phone", "customer_phone.value"),
            ("status", "customer_status.value"),
            ("since", "customer_since.value"),
        ])
    };
    let save = vec![
        Step::ValidateForm {
            form: Some(dialog.into()),
        }
        .into(),
        Step::If {
            when: Formula::new("EMPTY(customers.selected)"),
            then: vec![Step::CreateRecord {
                source: "customers".into(),
                values: fields(),
            }
            .into()],
            otherwise: vec![Step::UpdateRecord {
                source: "customers".into(),
                key: Value::formula("customers.selected.id"),
                values: fields(),
            }
            .into()],
        }
        .into(),
        Step::CloseDialog {
            dialog: Some(dialog.into()),
        }
        .into(),
        message("{customer_name.value} was saved.", Tone::Success),
    ];
    let cancel = clickable(
        named(
            "button",
            "cancel_button",
            [("label", "Cancel".into()), ("variant", "secondary".into())],
        ),
        vec![Step::CloseDialog {
            dialog: Some(dialog.into()),
        }
        .into()],
    );
    let save = clickable(
        named("button", "save_button", [("label", "Save".into())]),
        save,
    );
    let mut node = named(
        "dialog",
        "customer_dialog",
        [(
            "title",
            "{IF(EMPTY(customers.selected), \"New customer\", \"Edit customer\")}".into(),
        )],
    );
    node.layout.gap = 4.0;
    let now = |field: &str| Value::formula(format!("customers.selected.{field}"));
    node.children = vec![
        input(
            "text_field",
            "customer_name",
            "Name",
            [("value", now("name")), ("required", true.into())],
        ),
        input(
            "text_field",
            "customer_email",
            "Email",
            [
                ("value", now("email")),
                ("mode", "email".into()),
                ("required", true.into()),
            ],
        ),
        input(
            "text_field",
            "customer_phone",
            "Phone",
            [("value", now("phone")), ("mode", "phone".into())],
        ),
        input(
            "select",
            "customer_status",
            "Status",
            [
                ("options", Value::from(vec!["Active", "Paused", "Closed"])),
                (
                    "value",
                    Value::formula("DEFAULT(customers.selected.status, \"Active\")"),
                ),
                ("required", true.into()),
            ],
        ),
        input(
            "date_picker",
            "customer_since",
            "Customer since",
            [(
                "value",
                Value::formula("DEFAULT(customers.selected.since, TODAY())"),
            )],
        ),
        row("dialog_buttons", Justify::End, vec![cancel, save]),
    ];
    node
}

fn team_page() -> Page {
    let mut page = Page::new("team", "Team");
    page.icon = Some("user".into());
    page.roles = vec!["admin".into()];
    page.root.children = vec![
        header("Team", vec![]),
        named(
            "text",
            "team_text",
            [
                (
                    "text",
                    "Only people with the role admin see this page.".into(),
                ),
                ("color", "secondary_label".into()),
            ],
        ),
        table(
            "team_table",
            "team",
            &[
                Column::new("name", "Name"),
                Column {
                    badge: true,
                    ..Column::new("role", "Role")
                },
            ],
            "Nobody here yet",
        ),
    ];
    page
}

fn account_page() -> Page {
    let mut page = Page::new("account", "Account");
    page.icon = Some("info".into());
    let mut card = named("card", "account_card", [("title", "Your account".into())]);
    card.layout = Layout {
        width: Size::Fill,
        max_width: Some(480.0),
        padding: Edges::all(5.0),
        gap: 3.0,
        ..Layout::default()
    };
    card.children = vec![
        named(
            "text",
            "account_name",
            [("text", "Name: {user.name}".into())],
        ),
        named(
            "text",
            "account_email",
            [("text", "Email: {user.email}".into())],
        ),
        named(
            "text",
            "account_roles",
            [("text", "Roles: {DEFAULT(user.roles, \"none\")}".into())],
        ),
        clickable(
            named(
                "button",
                "sign_out_button",
                [
                    ("label", "Sign out".into()),
                    ("variant", "secondary".into()),
                ],
            ),
            vec![Step::SignOut.into()],
        ),
    ];
    page.root.children = vec![header("Account", vec![]), card];
    page
}

fn example_orders() -> DataSource {
    let mut orders = DataSource::new("orders", SourceKind::Sample(SampleSource::default()));
    orders.fields = vec![
        Field::new("date", "Date", VariableKind::Date),
        Field::new("customer", "Customer", VariableKind::Text),
        Field::new("region", "Region", VariableKind::Text),
        Field::new("total", "Total", VariableKind::Number),
    ];
    let row = |id: i32, date: &str, customer: &str, region: &str, total: f64| {
        [
            id.into(),
            date.into(),
            customer.into(),
            region.into(),
            total.into(),
        ]
    };
    set_rows(
        &mut orders,
        rows(
            ["id", "date", "customer", "region", "total"],
            [
                row(1001, "2026-05-28", "Ana Putri", "Asia", 420.0),
                row(1002, "2026-05-30", "Ben Carter", "America", 189.5),
                row(1003, "2026-06-02", "Chen Wei", "Asia", 960.0),
                row(1004, "2026-06-03", "Elif Demir", "Europe", 75.25),
                row(1005, "2026-06-05", "Lars Berg", "Europe", 310.0),
            ],
        ),
    );
    orders
}

fn region_totals() -> Value {
    Value::List(
        rows(
            ["region", "total"],
            [
                ["Asia".into(), 1380.into()],
                ["Europe".into(), 385.25.into()],
                ["America".into(), 189.5.into()],
            ],
        )
        .into_iter()
        .map(Value::Record)
        .collect(),
    )
}

fn order_columns() -> [Column; 4] {
    [
        Column {
            format: "date".into(),
            width: Some(130.0),
            ..Column::new("date", "Date")
        },
        Column::new("customer", "Customer"),
        Column::new("region", "Region"),
        Column {
            format: "currency".into(),
            align: ColumnAlign::End,
            width: Some(130.0),
            ..Column::new("total", "Total")
        },
    ]
}

fn rows<const FIELDS: usize, const ROWS: usize>(
    names: [&str; FIELDS],
    cells: [[Value; FIELDS]; ROWS],
) -> Vec<Record> {
    cells
        .into_iter()
        .map(|row| names.iter().map(|name| name.to_string()).zip(row).collect())
        .collect()
}

fn set_rows(source: &mut DataSource, rows: Vec<Record>) {
    source.kind = SourceKind::Sample(SampleSource {
        rows,
        extra: Extra::new(),
    });
}

fn values<const COUNT: usize>(pairs: [(&str, &str); COUNT]) -> BTreeMap<String, Value> {
    pairs
        .into_iter()
        .map(|(field, formula)| (field.to_string(), Value::formula(formula)))
        .collect()
}

fn message(text: &str, tone: Tone) -> Action {
    Step::ShowMessage {
        text: text.into(),
        tone,
    }
    .into()
}

fn go_to(page: &str) -> Action {
    Step::GoToPage { page: page.into() }.into()
}

fn named<'a>(kind: &str, name: &str, props: impl IntoIterator<Item = (&'a str, Value)>) -> Node {
    let mut node = node(kind, props);
    node.name = name.into();
    node
}

fn input<'a>(
    kind: &str,
    name: &str,
    label: &str,
    props: impl IntoIterator<Item = (&'a str, Value)>,
) -> Node {
    let mut node = named(kind, name, props);
    node.props.insert("label".into(), label.into());
    node.layout.width = Size::Fill;
    node
}

fn clickable(mut node: Node, actions: Vec<Action>) -> Node {
    node.events.insert("click".into(), actions);
    node
}

fn row(name: &str, justify: Justify, children: Vec<Node>) -> Node {
    let mut row = named("row", name, []);
    row.layout = Layout {
        width: Size::Fill,
        gap: 3.0,
        align: Align::Center,
        justify,
        ..Layout::default()
    };
    row.children = children;
    row
}

/// The title of a page, with controls at the other end of the line.
fn header(title: &str, controls: Vec<Node>) -> Node {
    let mut heading = named(
        "heading",
        "title",
        [("text", title.into()), ("level", "title1".into())],
    );
    heading.layout.width = Size::Fill;
    let mut children = vec![heading];
    children.extend(controls);
    let mut header = row("header", Justify::SpaceBetween, children);
    // Inputs carry their label above, so the buttons line up at the bottom.
    header.layout.align = Align::End;
    header
}

fn grid(columns: i32, children: Vec<Node>) -> Node {
    let mut grid = node(
        "grid",
        [
            ("columns", columns.into()),
            ("min_column_width", 200.into()),
        ],
    );
    grid.layout.width = Size::Fill;
    grid.layout.gap = 4.0;
    grid.children = children;
    grid
}

fn stat(label: &str, formula: &str, format: &str) -> Node {
    let mut stat = node(
        "stat",
        [
            ("label", label.into()),
            ("value", Value::formula(formula)),
            ("format", format.into()),
        ],
    );
    stat.layout.width = Size::Fill;
    stat
}

fn chart(
    kind: &str,
    name: &str,
    title: &str,
    source: &str,
    category: &str,
    series: &[Series],
) -> Node {
    let mut chart = named(
        kind,
        name,
        [
            ("title", title.into()),
            ("source", source.into()),
            ("category", category.into()),
            ("series", Series::list_to(series)),
            ("format", "currency".into()),
        ],
    );
    chart.layout.width = Size::Fill;
    chart.layout.height = Size::Fixed(280.0);
    chart
}

fn table(name: &str, source: &str, columns: &[Column], empty: &str) -> Node {
    let mut table = named(
        "table",
        name,
        [
            ("source", source.into()),
            ("columns", Column::list_to(columns)),
            ("empty_text", empty.into()),
        ],
    );
    table.layout.width = Size::Fill;
    table.layout.height = Size::Fixed(320.0);
    table
}

/// The id [`finished`] gives to a component.
fn id(page: &str, name: &str) -> String {
    format!("{page}-{name}")
}

/// Fills in the names and ids that were left empty. Ids come from the names,
/// which makes the files of a template easy to read and always the same.
fn finished(mut page: Page, project: &Project) -> Page {
    let mut taken: HashSet<String> = project
        .variables
        .iter()
        .map(|variable| variable.name.clone())
        .chain(project.sources.iter().map(|source| source.name.clone()))
        .collect();
    page.root.walk(&mut |node| {
        if !node.name.is_empty() {
            taken.insert(node.name.clone());
        }
    });
    let page_id = page.id.clone();
    page.root.walk_mut(&mut |node| {
        if node.name.is_empty() {
            node.name = free_name(&node.kind, &|name| taken.contains(name));
            taken.insert(node.name.clone());
        }
        if node.id.is_empty() {
            node.id = id(&page_id, &node.name);
        }
    });
    page
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::{check, Severity};
    use crate::document::validate;
    use crate::store;
    use crate::testing::TempFolder;

    fn all() -> impl Iterator<Item = (&'static str, Project)> {
        TEMPLATES.iter().map(|t| (t.key, t.project("My shop")))
    }

    #[test]
    fn templates_are_valid_and_have_no_problems() {
        for (key, project) in all() {
            assert_eq!(validate(&project), Ok(()), "{key}");
            let problems = check(&project);
            assert!(
                problems.iter().all(|p| p.severity != Severity::Error),
                "{key}: {problems:#?}"
            );
            // The example id is the one thing every new project is told about.
            assert_eq!(problems.len(), 1, "{key}: {problems:#?}");
        }
    }

    #[test]
    fn templates_survive_saving_byte_for_byte() {
        for (key, project) in all() {
            let folder = TempFolder::new(key);
            store::save(&project, folder.path()).unwrap();
            let loaded = store::load(folder.path()).unwrap();
            assert_eq!(loaded, project, "{key}");
            let files = store::to_files(&project).unwrap();
            assert_eq!(store::to_files(&loaded).unwrap(), files, "{key}");
            for (name, bytes) in &files {
                assert_eq!(&std::fs::read(folder.path().join(name)).unwrap(), bytes);
            }
            let again = TempFolder::new(key);
            store::save(&loaded, again.path()).unwrap();
            for (name, bytes) in &files {
                assert_eq!(&std::fs::read(again.path().join(name)).unwrap(), bytes);
            }
        }
    }

    #[test]
    fn unusual_names_work() {
        for name in ["", "客户", "123", "…", "A \"quoted\" name"] {
            for template in TEMPLATES {
                assert_eq!(validate(&template.project(name)), Ok(()));
            }
        }
    }

    #[test]
    fn admin_has_what_it_promises() {
        let project = admin("Admin");
        let mut steps = HashSet::new();
        let mut kinds = HashSet::new();
        for page in &project.pages {
            page.root.walk(&mut |node| {
                kinds.insert(node.kind.clone());
                for action in node.events.values().flatten() {
                    action.walk(&mut |action| {
                        steps.insert(action.step.title());
                    });
                }
            });
        }
        for step in [
            "Sign in",
            "Sign out",
            "Add a record",
            "Change a record",
            "Delete a record",
            "Ask for confirmation",
            "Open a dialog",
        ] {
            assert!(steps.contains(step), "{step}");
        }
        for kind in ["stat", "bar_chart", "table", "dialog"] {
            assert!(kinds.contains(kind), "{kind}");
        }
        assert_eq!(project.page("team").unwrap().roles, ["admin"]);
        assert!(!project.page("sign-in").unwrap().needs_sign_in);
        assert!(project
            .pages
            .iter()
            .all(|page| page.needs_sign_in || page.id == "sign-in"));
    }
}
