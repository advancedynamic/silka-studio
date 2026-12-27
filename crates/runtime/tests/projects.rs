//! Applications people would really make, used the way they would use them, and
//! projects with something wrong in them.

mod common;

use std::time::Instant;

use common::{load, Window};
use silka::core::input::NamedKey;
use studio_model::source::{SampleSource, TableSource};
use studio_model::{
    Action, Align, Column, DataSource, Edges, Field, Formula, Justify, Node, Page, Project, Record,
    Series, Size, SourceKind, Step, Tone, Value, VariableKind,
};
use studio_runtime::Services;

fn node<const N: usize>(kind: &str, name: &str, props: [(&str, Value); N]) -> Node {
    let mut node = Node::new(kind);
    node.id = name.into();
    node.name = name.into();
    for (key, value) in props {
        node.props.insert(key.into(), value);
    }
    node
}

fn text(name: &str, content: &str) -> Node {
    node("text", name, [("text", content.into())])
}

fn button(label: &str, actions: Vec<Action>) -> Node {
    let name = label.to_lowercase().replace(' ', "_");
    let mut node = node("button", &name, [("label", label.into())]);
    node.events.insert("click".into(), actions);
    node
}

fn within(kind: &str, name: &str, children: Vec<Node>) -> Node {
    let mut node = node(kind, name, []);
    node.children = children;
    node
}

fn fill(mut node: Node) -> Node {
    node.layout.width = Size::Fill;
    node.layout.height = Size::Fill;
    node
}

fn message(content: &str) -> Action {
    Step::ShowMessage {
        text: content.into(),
        tone: Tone::Info,
    }
    .into()
}

fn project(children: Vec<Node>) -> Project {
    let mut project = Project::new("Test");
    let mut page = Page::new("home", "Home");
    page.root.children = children;
    page.root.layout.padding = Edges::all(4.0);
    page.root.layout.gap = 3.0;
    page.root.layout.align = Align::Stretch;
    project.pages = vec![page];
    project.start_page = "home".into();
    project
}

fn table(name: &str, fields: Vec<Field>) -> DataSource {
    let mut source = DataSource::new(
        name,
        SourceKind::Table(TableSource {
            table: "orders".into(),
            ..TableSource::default()
        }),
    );
    source.fields = fields;
    source
}

fn values<const N: usize>(list: [(&str, &str); N]) -> std::collections::BTreeMap<String, Value> {
    list.into_iter()
        .map(|(key, formula)| (key.to_string(), Value::formula(formula)))
        .collect()
}

fn orders() -> Project {
    let fields = || {
        vec![
            Field::new("product", "Product", VariableKind::Text).required(),
            Field::new("amount", "Amount", VariableKind::Number),
            Field::new("price", "Price", VariableKind::Number),
            Field::new("rush", "Rush", VariableKind::YesNo),
            // A plausible name that means something else to SQLite.
            Field::new("rowid", "Row", VariableKind::Text),
        ]
    };
    let form = within(
        "card",
        "order",
        vec![
            node(
                "text_field",
                "product",
                [("label", "Product".into()), ("required", true.into())],
            ),
            node(
                "number_field",
                "amount",
                [
                    ("label", "Amount".into()),
                    ("value", 1.0.into()),
                    ("min", 1.0.into()),
                ],
            ),
            node(
                "number_field",
                "price",
                [("label", "Price".into()), ("decimals", 2.0.into())],
            ),
            node("checkbox", "rush", [("label", "Rush".into())]),
            text(
                "total",
                "Total: {FORMAT(amount.value * price.value, \"currency\")}",
            ),
            button(
                "Place order",
                vec![
                    Step::ValidateForm {
                        form: Some("order".into()),
                    }
                    .into(),
                    Step::CreateRecord {
                        source: "orders".into(),
                        values: values([
                            ("product", "product.value"),
                            ("amount", "amount.value"),
                            ("price", "price.value"),
                            ("rush", "rush.value"),
                            ("rowid", "\"shelf \" + amount.value"),
                        ]),
                    }
                    .into(),
                    message("Ordered as number {result.id}"),
                    Step::ClearForm {
                        form: Some("order".into()),
                    }
                    .into(),
                ],
            ),
        ],
    );
    let list = node("table", "list", [("source", "orders".into())]);
    let mut project = project(vec![
        form,
        list,
        text(
            "sum",
            "{orders.count} orders, {SUM(orders.rows.amount)} pieces, {again.count} again",
        ),
        text(
            "chosen",
            "Chosen: {orders.selected.product} on {orders.selected.rowid}",
        ),
        button(
            "Remove",
            vec![Step::DeleteRecord {
                source: "orders".into(),
                key: Value::formula("orders.selected.id"),
            }
            .into()],
        ),
    ]);
    // Two sources that show the same table.
    project.sources = vec![table("orders", fields()), table("again", fields())];
    project
}

#[test]
fn an_order_form_with_a_table_of_its_own() {
    let mut window = Window::sized(orders(), Services::in_memory(), 1100.0, 1000.0);
    window.expect("0 orders, 0 pieces, 0 again");
    window.click("Place order").expect("Fill this in.");
    window.enter("Product", "Robert'); DROP TABLE orders;--");
    window
        .enter("Amount", "3")
        .enter("Price", "2.5")
        .expect("7.50");
    window.click("Place order").expect("Ordered as number 1");
    window.expect("1 orders, 3 pieces, 1 again");
    window.enter("Product", "Tea").click("Place order");
    window.expect("Ordered as number 2");
    window.expect("2 orders, 4 pieces, 2 again");
    window.picture("project-orders");
    window
        .click("Robert'); DROP TABLE orders;--")
        .expect("DROP TABLE orders;-- on shelf 3");
    window.click("Remove");
    window.expect("1 orders, 1 pieces, 1 again");
    window.click("Tea").expect("Chosen: Tea on shelf 1");
}

fn stock(count: usize) -> DataSource {
    let kinds = ["Tools", "Paint", "Garden", "Light"];
    let rows = (0..count).map(|index| {
        Record::from([
            ("id".to_string(), Value::Number(index as f64 + 1.0)),
            ("name".into(), Value::Text(format!("Article {index}"))),
            ("kind".into(), kinds[index % 4].into()),
            ("amount".into(), Value::Number((index * 7 % 50) as f64)),
            ("price".into(), Value::Number(1.0 + (index % 90) as f64)),
        ])
    });
    let mut source = DataSource::new(
        "stock",
        SourceKind::Sample(SampleSource {
            rows: rows.collect(),
            ..SampleSource::default()
        }),
    );
    source.key_field = "id".into();
    source
}

fn stock_list(count: usize) -> Project {
    let mut worth = Column::new("price", "Worth");
    worth.value = Some(Formula::new("item.amount * item.price"));
    worth.format = "currency".into();
    let mut state = Column::new("", "State");
    state.value = Some(Formula::new("IF(item.amount < 10, \"Low\", \"Fine\")"));
    state.badge = true;
    let columns = vec![Column::new("name", "Name"), worth, state];
    let list = node(
        "table",
        "articles",
        [
            ("source", "stock".into()),
            ("search", Value::formula("find.value")),
            (
                "filter",
                Value::formula("OR(kind.value = \"\", item.kind = kind.value)"),
            ),
            ("columns", Column::list_to(&columns)),
        ],
    );
    let chart = node(
        "bar_chart",
        "chart",
        [
            ("source", Value::formula("stock.rows")),
            ("category", "name".into()),
            (
                "series",
                Series::list_to(&[Series::new("amount", "Amount")]),
            ),
        ],
    );
    let mut project = project(vec![
        node("text_field", "find", [("label", "Find".into())]),
        node(
            "select",
            "kind",
            [
                ("label", "Kind".into()),
                ("options", Value::List(vec!["Tools".into(), "Paint".into()])),
            ],
        ),
        text("shown", "Shown: {articles.count} of {stock.count}"),
        node("text_field", "remark", [("label", "Remark".into())]),
        text("echo", "Remark: {remark.value}"),
        list,
    ]);
    if count < 100 {
        project.pages[0].root.children.push(chart);
    }
    project.sources = vec![stock(count)];
    project
}

#[test]
fn a_stock_list_with_formulas_and_a_chart() {
    let mut window = Window::sized(stock_list(12), Services::in_memory(), 1000.0, 1000.0);
    window.expect("Shown: 12 of 12").expect("Low");
    window.picture("project-stock");
    window.enter("Find", "article 1").expect("Shown: 3 of 12");
    window.enter("Find", "").click("Kind").click_last("Paint");
    window.expect("Shown: 3 of 12").expect_not("Article 0\"");
}

/// What one letter costs. The budgets are wide, because this is a debug build
/// on a computer that may be busy; they catch work that grows with the rows.
#[test]
fn ten_thousand_rows() {
    let mut window = Window::new(stock_list(10_000));
    window.expect("Shown: 10000 of 10000");
    // Nothing happens, so nothing is built or drawn.
    for _ in 0..10 {
        let frame = window.ui.frame();
        assert!(frame.is_noop(), "{frame:?}");
    }
    window.click("Remark");
    let started = Instant::now();
    window.ui.type_text("a");
    let built: usize = (0..5).map(|_| window.ui.frame().rebuilt).sum();
    let took = started.elapsed();
    window.expect("Remark: a");
    println!("another field: {built} built in {took:?}");
    assert!(built <= 6, "{built}");
    assert!(took.as_millis() < 200, "{took:?}");

    window.click("Find");
    let started = Instant::now();
    window.ui.type_text("9999");
    let built: usize = (0..5).map(|_| window.ui.frame().rebuilt).sum();
    println!("searching: {built} built in {:?}", started.elapsed());
    window.expect("Shown: 2 of 10000");
    window.enter("Find", "");
    let started = Instant::now();
    window.click("Worth");
    println!("sorting: {:?}", started.elapsed());
    let started = Instant::now();
    let place = window.ui.require_center("Article 0");
    window.ui.move_to(place);
    for _ in 0..40 {
        window.ui.scroll_by(0.0, -400.0);
    }
    println!("scrolling 40 times: {:?}", started.elapsed());
}

/// Containers in containers with every mix of sizes: nothing may panic, get an
/// endless size or push the rest out of the window.
#[test]
fn containers_in_containers_with_every_size() {
    let sizes = [Size::Hug, Size::Fill, Size::Fixed(180.0)];
    let kinds = ["row", "column", "grid", "card", "scroll", "split", "tabs"];
    let leaf = |id: String| {
        let mut one = text(&id, "A few words that need some room");
        one.name.clear();
        let mut many = node(
            "table",
            &format!("{id}-table"),
            [("source", "stock".into())],
        );
        many.name.clear();
        vec![one, many]
    };
    for outer in kinds {
        for inner in kinds {
            let mut children = Vec::new();
            for (at, width) in sizes.iter().enumerate() {
                for (also, height) in sizes.iter().enumerate() {
                    let id = format!("{outer}-{inner}-{at}{also}");
                    let wrapped = |id: String, kind: &str, content: Vec<Node>| {
                        let mut node = Node::new(kind);
                        node.id = id.clone();
                        node.layout.width = *width;
                        node.layout.height = *height;
                        node.layout.gap = 2.0;
                        node.layout.justify = Justify::SpaceBetween;
                        node.children = if kind == "tabs" {
                            let mut tab = Node::new("tab");
                            tab.id = format!("{id}-tab");
                            tab.props.insert("title".into(), "One".into());
                            tab.children = content;
                            vec![tab]
                        } else {
                            content
                        };
                        node
                    };
                    let inside = wrapped(format!("{id}-in"), inner, leaf(id.clone()));
                    children.push(wrapped(id, outer, vec![inside]));
                }
            }
            let mut project = project(children);
            project.sources = vec![stock(3)];
            let window = Window::sized(project, Services::in_memory(), 700.0, 500.0);
            let tree = window.ui.access_tree();
            for entry in tree.entries() {
                let area = entry.bounds;
                assert!(
                    area.size.width.is_finite()
                        && area.size.height.is_finite()
                        && area.size.height < 20_000.0,
                    "{outer} in {inner}: {area:?}"
                );
            }
            window.expect_not("cannot be shown");
        }
    }
}

/// As deep as the model allows, on a thread as small as the main thread of
/// Windows.
#[test]
fn the_deepest_project_fits_on_a_small_stack() {
    let deep = |kinds: &'static [&'static str]| {
        let mut inside = text("deep", "Down here");
        // The page is the first level and the text the last one.
        for level in (2..studio_model::MAX_NODE_DEPTH).rev() {
            let kind = kinds[level % kinds.len()];
            inside = fill(within(kind, &format!("level_{level}"), vec![inside]));
        }
        project(vec![inside])
    };
    for kinds in [
        &["card"][..],
        &["grid", "scroll"],
        &["split", "row", "column"],
    ] {
        let project = deep(kinds);
        studio_model::document::validate(&project).unwrap();
        std::thread::Builder::new()
            // A build for testing needs more than the real program.
            .stack_size(if cfg!(debug_assertions) { 8 } else { 1 } << 20)
            .spawn(move || {
                Window::new(project).expect("Down here");
            })
            .unwrap()
            .join()
            .unwrap();
    }
}

#[test]
fn very_long_texts_stay_in_their_place() {
    let long = "Donaudampfschifffahrtsgesellschaft".repeat(300);
    let words = "many words ".repeat(5_000);
    let mut row = within(
        "row",
        "row",
        vec![
            text("long", &long),
            button(&long, Vec::new()),
            node("badge", "badge", [("text", long.clone().into())]),
        ],
    );
    row.layout.width = Size::Fill;
    let mut window = Window::new(project(vec![
        node("heading", "title", [("text", long.clone().into())]),
        row,
        text("words", &words),
        node(
            "text_field",
            "field",
            [("label", "Field".into()), ("value", long.clone().into())],
        ),
        node(
            "stat",
            "stat",
            [("label", long.clone().into()), ("value", long.into())],
        ),
        text("end", "The end"),
    ]));
    window.expect("The end");
    window.picture("project-long-texts");
    let page = window.ui.bounds_of("The end").unwrap();
    assert!(page.size.width <= common::WIDTH, "{page:?}");
}

#[test]
fn what_is_missing_is_said_and_the_rest_works() {
    let mut project = project(vec![
        node(
            "image",
            "logo",
            [
                ("image", "assets/gone.png".into()),
                ("description", "Logo".into()),
            ],
        ),
        node("table", "list", [("source", "deleted".into())]),
        node("list", "cards", [("source", "deleted".into())]),
        node("line_chart", "chart", [("source", "deleted".into())]),
        node(
            "select",
            "choice",
            [
                ("label", "Choice".into()),
                ("options", Value::formula("deleted.rows.name")),
            ],
        ),
        text("count", "There are {deleted.count}"),
        text("rest", "The rest: {1 + 1}"),
        button(
            "Load",
            vec![Step::Refresh {
                source: "deleted".into(),
            }
            .into()],
        ),
        button(
            "Go",
            vec![Step::GoToPage {
                page: "gone".into(),
            }
            .into()],
        ),
        button(
            "Set",
            vec![Step::SetVariable {
                variable: "gone".into(),
                value: 1.0.into(),
            }
            .into()],
        ),
        button(
            "Open",
            vec![Step::OpenDialog {
                dialog: "gone".into(),
            }
            .into()],
        ),
    ]);
    let mut other = Page::new("other", "Other");
    other.root.children = vec![text("there", "Other page")];
    project.pages.push(other);
    let mut window = Window::sized(project, Services::in_memory(), 900.0, 1400.0);
    window.picture("project-missing");
    window
        .expect("This picture cannot be shown")
        .expect("The rest: 2");
    window
        .click("Load")
        .expect("There is no data source “deleted”");
    window.click("Go").expect("This page does not exist");
    window.click("Set").expect("There is no variable “gone”");
    window
        .click("Open")
        .expect("This dialog is not on the page");
    window.click("Other").expect("Other page");
}

/// Actions that cause each other must end, and must not take the window along.
#[test]
fn actions_in_a_circle_come_to_an_end() {
    let open = |id: &str| -> Action { Step::OpenDialog { dialog: id.into() }.into() };
    let close = |id: &str| -> Action {
        Step::CloseDialog {
            dialog: Some(id.into()),
        }
        .into()
    };
    let mut dialog = within("dialog", "box", vec![text("inside", "In the box")]);
    dialog.props.insert("title".into(), "Box".into());
    dialog.events.insert("open".into(), vec![close("box")]);
    dialog.events.insert("close".into(), vec![open("box")]);
    let mut project = project(vec![
        button("Open", vec![open("box")]),
        text("rest", "Still here"),
        dialog,
    ]);
    let mut window = Window::new(project.clone());
    window.click("Open").expect("Still here");

    // Two pages that send people to each other, by way of a dialog.
    let go = |page: &str| -> Action { Step::GoToPage { page: page.into() }.into() };
    let dialog = |id: &str, page: &str| {
        let mut dialog = within("dialog", id, Vec::new());
        dialog.events.insert("open".into(), vec![go(page)]);
        dialog
    };
    project.pages[0].root.children = vec![dialog("one", "other")];
    project.pages[0].on_open = vec![open("one")];
    let mut other = Page::new("other", "Other");
    other.root.children = vec![dialog("two", "home")];
    other.on_open = vec![open("two")];
    project.pages.push(other);
    let mut window = Window::new(project);
    let moving = (0..10).map(|_| window.ui.frame().rebuilt).sum::<usize>();
    assert_eq!(moving, 0, "the pages still send people around");
}

#[test]
fn the_keyboard_is_enough() {
    let mut window = Window::sized(orders(), Services::in_memory(), 1100.0, 1000.0);
    window.click("Product");
    window.ui.type_text("Rope");
    window.ui.tab();
    window.ui.tab();
    window.ui.type_text("4");
    window.ui.tab();
    window.ui.key(NamedKey::Space);
    window.ui.tab();
    window.ui.key(NamedKey::Enter);
    window.rest();
    window.expect("Ordered as number 1");
}

#[test]
fn everything_is_there_on_a_page_that_was_loaded_from_a_folder() {
    let project = orders();
    let folder = std::env::temp_dir().join(format!("studio-orders-{}", std::process::id()));
    studio_model::store::save(&project, &folder).unwrap();
    let there = studio_runtime::LoadedProject::open(&folder).unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
    assert_eq!(there.project, load(project).project);
}
