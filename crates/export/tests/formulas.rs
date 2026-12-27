//! Exported formulas and actions do what the Studio does.
//!
//! Hundreds of formulas become buttons of an exported project. A test inside
//! that project presses them all with several sets of values and writes down
//! the results, which are compared with those of the evaluator.

#[path = "common/build.rs"]
mod build;
mod common;

use std::collections::BTreeMap;

use build::{cargo, exported, Folder};
use common::{node, on};
use studio_model::templates::blank;
use studio_model::{
    eval, eval_text, parse, Action, DataSource, Field, Formula, Project, Record, SampleSource,
    Scope, SourceKind, Step, Tone, Value, Variable, VariableKind,
};

const PER_PAGE: usize = 60;

/// Everything a formula may be about: every type, and nothing.
const ATOMS: &[&str] = &[
    "n",
    "s",
    "b",
    "d",
    "things",
    "person",
    "person.missing",
    "person.age",
    "items.rows",
    "2",
    "\"12\"",
];

const FORMULAS: &[&str] = &[
    "EMPTY(items.selected.name)",
    "DEFAULT(items.selected.name, \"-\")",
    "items.selected.name = \"\"",
    "items.selected.name = s",
    "items.selected.name & s",
    "LEN(items.selected.name)",
    "FORMAT(items.selected.name, \"date\")",
    "items.selected.total + 1",
    "1 + 2 * 3",
    "(1 + 2) * 3",
    "-n",
    "-s",
    "--n",
    "50%",
    "n%",
    "s%",
    "n + 2 * n - n / 4",
    "7 / 2",
    "0.1 + 0.2",
    "1e308 * 10",
    "n / (3 - 3)",
    "2 - 3 - 4",
    "2 / 4 / 2",
    "-n * -2",
    "1 < 2 = true",
    "\"a\" & 1 + 2",
    "IF(n > 2, \"High\", \"Low\")",
    "IF(n > 2, \"High\")",
    "IF(b, n, s)",
    "IF(b, things, n)",
    "IF(s, 1, 1/0)",
    "IF(b, 1/0, 2)",
    "IF(person.missing, 1, n + 1)",
    "IF(n, IF(b, 1, 2), IF(b, 3, 4))",
    "AND(n > 1, b)",
    "AND(false, 1/0)",
    "AND(true, 1/0)",
    "AND(1, b, \"x\")",
    "OR(b, 1/0)",
    "OR(1, 1/0)",
    "OR(0, \"\", \"no\")",
    "OR(b, n > 3, s = \"Ana\")",
    "NOT(b)",
    "NOT(s)",
    "NOT(person.missing)",
    "NOT(AND(b, b))",
    "SUM(1, 2, 3)",
    "SUM(items.rows.total)",
    "SUM(items.rows, \"total\")",
    "SUM(items.rows, s)",
    "SUM(items.rows)",
    "SUM(n, person.age, 1)",
    "SUM(items.rows.name)",
    "AVERAGE(items.rows.total)",
    "AVERAGE(1, 2)",
    "MIN(3, n, 2)",
    "MAX(3, n, 2)",
    "MAX(items.rows, \"total\")",
    "MIN(items.rows.name)",
    "MAX(items.rows.total)",
    "MAX(d, \"2025-12-31\")",
    "MIN(n, s)",
    "MIN(items.rows.paid)",
    "COUNT(items.rows.total)",
    "COUNT(items)",
    "ROUND(2.5)",
    "ROUND(-2.5)",
    "ROUND(1.005, 2)",
    "ROUND(1234, -2)",
    "ROUND(n / 3, 2)",
    "ROUND(1.5, 9999)",
    "ROUND(n, n)",
    "ROUND(s, 1)",
    "ABS(-n)",
    "CONCAT(s, \" \", n, b, d)",
    "CONCAT(things)",
    "CONCAT(n)",
    "CONTAINS(s, \"NA\")",
    "CONTAINS(things, \"TWO\")",
    "CONTAINS(items.rows.name, s)",
    "CONTAINS(n, 2)",
    "CONTAINS(person.missing, \"a\")",
    "CONTAINS(s, \"\")",
    "CONTAINS(items.rows, \"Ben\")",
    "DATE_ADD(d, 1)",
    "DATE_ADD(d, n)",
    "DATE_ADD(d, 1, \"months\")",
    "DATE_ADD(d, -1, \"year\")",
    "DATE_ADD(d, 2, \"hours\")",
    "DATE_ADD(d, 1, \"decades\")",
    "DATE_ADD(s, 1)",
    "DATE_ADD(d, 1, s)",
    "DATE_ADD(TODAY(), 1e8, \"years\")",
    "DATE_ADD(d, 90, \"minutes\")",
    "DATE_ADD(d, 2, \"weeks\")",
    "DATE_ADD(person.missing, 1)",
    "TODAY()",
    "TODAY() - d",
    "d + 7",
    "7 + d",
    "d - 31",
    "d - \"2026-01-01\"",
    "d + \" (today)\"",
    "d * 2",
    "d + 1e9",
    "\"2026-01-31T10:00:00\" - d",
    "FILTER_COUNT(items.rows, item.paid)",
    "FILTER_COUNT(items.rows, item.total > n)",
    "FILTER_COUNT(items.rows, \"name\", \"Ben\")",
    "FILTER_COUNT(items.rows, \"name\", s)",
    "FILTER_COUNT(items.rows, item.name = s)",
    "FILTER_COUNT(things, item = \"two\")",
    "FILTER_COUNT(n, 1/0)",
    "FILTER_COUNT(items.rows, item.total > AVERAGE(items.rows.total))",
    "FILTER_COUNT(items.rows, item.total / 0)",
    "FORMAT(n, \"currency\")",
    "FORMAT(n, \"currency\", \"Rp \")",
    "FORMAT(n, \"percent\")",
    "FORMAT(n, \"number\")",
    "FORMAT(n, \"integer\")",
    "FORMAT(n, \"0.00\")",
    "FORMAT(n, \"#,##0.##\")",
    "FORMAT(n, \"0%\")",
    "FORMAT(n, s)",
    "FORMAT(1e300, \"currency\")",
    "FORMAT(-0.001, \"currency\")",
    "FORMAT(person.missing, \"currency\")",
    "FORMAT(s, \"currency\")",
    "FORMAT(d, \"date\")",
    "FORMAT(d, \"long date\")",
    "FORMAT(d, \"time\")",
    "FORMAT(d, \"dd/MM/yyyy HH:mm\")",
    "FORMAT(d, \"date and time\")",
    "FORMAT(s, \"date\")",
    "FORMAT(n, \"money\")",
    "FORMAT(b, \"yes/no\")",
    "FORMAT(\"2026-01-01T23:30:00Z\", \"date and time\")",
    "FORMAT(b, \"number\")",
    "DEFAULT(person.missing, \"-\")",
    "DEFAULT(s, 1/0)",
    "DEFAULT(s, n)",
    "DEFAULT(person.missing, 1/0)",
    "EMPTY(\"  \")",
    "EMPTY",
    "items.count",
    "items.selected",
    "items.selected.name",
    "items.loading",
    "items.error",
    "items.rows[1].name",
    "items.rows[0]",
    "items.rows[99].name",
    "items.rows[n].name",
    "things[1]",
    "things[s]",
    "person.name.first",
    "person.name",
    "person[\"name\"]",
    "person[s]",
    "n.x",
    "s.length",
    "items.rows.missing",
    "items.nothing",
    "things.x",
    "FIRST(items.rows).total",
    "LAST(items.rows)",
    "FIRST(items.rows.name)",
    "LAST(things)",
    "FIRST(n)",
    "UPPER(s) & LOWER(s)",
    "LEN(s) > 2",
    "TRIM(\"  a b \") & s",
    "s = \"ANA\"",
    "things = things",
    "person = person",
    "items.rows = items.rows",
];

fn formulas() -> Vec<String> {
    let mut all: Vec<String> = FORMULAS.iter().map(|text| text.to_string()).collect();
    for one in ATOMS {
        all.push(one.to_string());
        for function in [
            "COUNT", "SUM", "AVERAGE", "MIN", "MAX", "ROUND", "ABS", "CONCAT", "UPPER", "LOWER",
            "TRIM", "LEN", "FIRST", "LAST", "EMPTY", "NOT",
        ] {
            all.push(format!("{function}({one})"));
        }
        for other in ATOMS {
            for operator in ["+", "-", "*", "/", "&", "=", "<>", "<", ">="] {
                all.push(format!("{one} {operator} {other}"));
            }
        }
    }
    // One that cannot be read is reported by the export and is no formula.
    all.retain(|text| parse(text).is_ok());
    all
}

const TEMPLATES: &[&str] = &[
    "Hello {s}",
    "{s}{n}",
    "{{s}} } }}",
    "{IF(n > 1, \"a}b\", '{')}",
    "",
    "日本 {s} 👋",
    "{things} and {person}",
    "{n / 0} here",
    "{b}, {person.missing}, {d}",
    "{items.count} rows",
    "{ROUND(n, 1)}%",
    "\"{s}\"\n\\{n}",
];

/// The values the formulas are tried with.
fn inputs() -> Vec<Record> {
    let one = |n: f64, s: &str, b: bool, d: &str, things: Vec<Value>, person: Record| {
        let pairs = [
            ("n", n.into()),
            ("s", s.into()),
            ("b", b.into()),
            ("d", d.into()),
            ("things", Value::List(things)),
            ("person", Value::Record(person)),
        ];
        pairs
            .map(|(name, value): (&str, Value)| (name.to_string(), value))
            .into()
    };
    let record = |pairs: &[(&str, Value)]| -> Record {
        pairs
            .iter()
            .map(|(name, value)| (name.to_string(), value.clone()))
            .collect()
    };
    vec![
        one(
            2.5,
            "Ana",
            true,
            "2026-01-31",
            vec!["one".into(), "two".into()],
            record(&[("name", "Ana".into()), ("age", 41.0.into())]),
        ),
        one(0.0, "", false, "", vec![], Record::new()),
        one(
            -1234.565,
            "12.50",
            true,
            "2024-02-29T13:05:09",
            vec![3.0.into(), Value::Empty, true.into(), "3".into()],
            record(&[
                ("name", record(&[("first", "Çelik".into())]).into_value()),
                ("age", "7".into()),
            ]),
        ),
        one(
            1e15,
            "straße no 👋",
            false,
            "yesterday",
            vec![1.0.into(), 2.0.into(), 4.5.into()],
            record(&[
                ("12", 1.0.into()),
                ("age", Value::Empty),
                ("straße no 👋", 5.0.into()),
            ]),
        ),
        one(
            3.0,
            "no",
            true,
            "2026-12-31T23:59:00Z",
            vec!["Ben".into()],
            record(&[("age", (-0.5).into())]),
        ),
    ]
}

trait IntoValue {
    fn into_value(self) -> Value;
}

impl IntoValue for Record {
    fn into_value(self) -> Value {
        Value::Record(self)
    }
}

fn rows() -> Vec<Record> {
    [
        ("Ana", Some(10.0), true),
        ("Ben", Some(20.5), false),
        ("Chen", None, true),
    ]
    .into_iter()
    .map(|(name, total, paid)| {
        let total = total.map_or(Value::Empty, Value::from);
        [
            ("name".into(), name.into()),
            ("total".into(), total),
            ("paid".into(), paid.into()),
        ]
        .into()
    })
    .collect()
}

struct Names(Record);

impl Scope for Names {
    fn get(&self, name: &str) -> Option<Value> {
        self.0.get(name).cloned()
    }

    fn names(&self) -> Vec<String> {
        self.0.keys().cloned().collect()
    }
}

/// The values of one run, with what the runtime says about a loaded source.
fn scope(input: &Record) -> Names {
    let rows: Vec<Value> = rows().into_iter().map(Value::Record).collect();
    let items: Record = [
        ("count".into(), 3.0.into()),
        ("rows".into(), Value::List(rows)),
        ("selected".into(), Value::Empty),
        ("loading".into(), false.into()),
        ("error".into(), Value::Empty),
    ]
    .into();
    let mut all = input.clone();
    all.insert("items".into(), Value::Record(items));
    Names(all)
}

fn action(step: Step) -> Action {
    Action::new(step)
}

fn set(variable: &str, value: Value) -> Step {
    Step::SetVariable {
        variable: variable.into(),
        value,
    }
}

fn project(cases: &[Value]) -> Project {
    let mut project = blank("Formulas");
    for (name, kind) in [
        ("n", VariableKind::Number),
        ("s", VariableKind::Text),
        ("b", VariableKind::YesNo),
        ("d", VariableKind::Date),
        ("things", VariableKind::List),
        ("person", VariableKind::Record),
        ("out", VariableKind::Record),
        ("failed", VariableKind::Text),
    ] {
        project.variables.push(Variable::new(name, kind));
    }
    let fields = vec![
        Field::new("name", "Name", VariableKind::Text),
        Field::new("total", "Total", VariableKind::Number),
        Field::new("paid", "Paid", VariableKind::YesNo),
    ];
    let sample = SampleSource {
        rows: rows(),
        ..SampleSource::default()
    };
    let mut items = DataSource::new("items", SourceKind::Sample(sample));
    items.fields = fields;
    project.sources.push(items);

    let empty = project.pages[0].clone();
    project.pages.clear();
    for (number, cases) in cases.chunks(PER_PAGE).enumerate() {
        let mut page = empty.clone();
        page.id = match number {
            0 => empty.id.clone(),
            _ => format!("page{number}"),
        };
        page.name = format!("Page {number}");
        page.root.id = format!("root{number}");
        page.root.children = cases
            .iter()
            .enumerate()
            .map(|(at, value)| {
                let at = number * PER_PAGE + at;
                // Wrapped into a record, because that keeps the type.
                let value = Value::Record([("v".to_string(), value.clone())].into());
                let step = action(set("out", value))
                    .or_else(vec![action(set("failed", Value::formula("result")))]);
                let button = node(
                    "button",
                    &format!("b{at}"),
                    &[("label", format!("b{at}").into())],
                );
                let mut button = on(button, "click", vec![step]);
                button.id = format!("b{at}");
                button
            })
            .collect();
        project.pages.push(page);
    }
    project
}

/// A value as code for the exported project.
fn code(value: &Value) -> String {
    match value {
        Value::Text(text) => format!("Value::from({text:?})"),
        Value::Number(number) => format!("Value::from({number:?}_f64)"),
        Value::Bool(yes) => format!("Value::from({yes})"),
        Value::List(items) => format!(
            "Value::List(vec![{}])",
            items.iter().map(code).collect::<Vec<_>>().join(", ")
        ),
        Value::Record(fields) => {
            let fields = fields
                .iter()
                .map(|(name, value)| format!(".with({name:?}, {})", code(value)));
            format!("Value::record(){}", fields.collect::<String>())
        }
        _ => "Value::Empty".into(),
    }
}

/// The test inside the exported project.
fn driver(inputs: &[Record]) -> String {
    let mut tries = String::new();
    for (number, input) in inputs.iter().enumerate() {
        let typed = |name: &str| match &input[name] {
            Value::Text(text) => format!("{text:?}.to_string()"),
            Value::Number(number) => format!("{number:?}"),
            Value::Bool(yes) => yes.to_string(),
            other => code(other),
        };
        tries.push_str("    {\n");
        for name in ["n", "s", "b", "d", "things", "person"] {
            tries.push_str(&format!("        app.vars.{name}.set({});\n", typed(name)));
        }
        tries.push_str(&format!(
            "        run({number}, &mut window, app, &mut out);\n    }}\n"
        ));
    }
    format!(
        r#"use std::fmt::Write;

use formulas::kit::formula::Value;
use formulas::kit::place::Place;
use formulas::pages::Page;
use formulas::state::App;
use silka::core::access::AccessRole;
use silka::paint::Point;
use silka::testing::Simulator;

#[test]
fn presses_every_button() {{
    let place = Place::for_test("formulas");
    let mut window = formulas::app::window(place).test(formulas::app::view).size(400.0, 9000.0);
    window.advance(5);
    let app: App = window.ui().env().expect("the window provides it");
    let mut out = String::new();
{tries}    std::fs::write("results.txt", out).expect("the results are written");
}}

fn run(input: usize, window: &mut Simulator, app: App, out: &mut String) {{
    for page in Page::ALL {{
        app.page.set(page);
        page.opened(app);
        window.advance(5);
        let tree = window.access_tree();
        let buttons: Vec<(String, Point)> = tree
            .entries()
            .iter()
            .filter(|entry| entry.node.role == AccessRole::Button)
            .filter_map(|entry| {{
                let (at, size) = (entry.bounds.origin, entry.bounds.size);
                let middle = Point::new(at.x + size.width / 2.0, at.y + size.height / 2.0);
                Some((entry.node.label.clone()?, middle))
            }})
            .filter(|(label, _)| label.starts_with('b'))
            .collect();
        for (label, middle) in buttons {{
            app.vars.out.set(Value::Empty);
            app.vars.failed.set("nothing happened".into());
            window.click(middle);
            window.advance(2);
            let result = match app.vars.out.peek() {{
                Value::Record(fields) => format!("{{:?}}", fields["v"]),
                _ => format!("failed: {{}}", app.vars.failed.peek()),
            }};
            writeln!(out, "{{input}} {{label}} {{}}", result.replace('\n', "\\n")).expect("a text takes it");
        }}
    }}
}}
"#
    )
}

#[test]
#[ignore = "compiles silka and a thousand formulas, which takes minutes; run it with -- --ignored"]
fn formulas_give_the_same_results() {
    let formulas = formulas();
    let count = formulas.len();
    let cases: Vec<Value> = formulas
        .iter()
        .map(Value::formula)
        .chain(TEMPLATES.iter().map(|text| Value::text(*text)))
        .collect();
    let folder = Folder::new("formulas");
    let report = exported(&project(&cases), &folder, "out");
    assert_eq!(report.todos, []);
    let inputs = inputs();
    std::fs::write(folder.join("out/tests/drive.rs"), driver(&inputs)).unwrap();
    cargo(&folder.join("out"), &["test", "--test", "drive"]);

    let results = std::fs::read_to_string(folder.join("out/results.txt")).unwrap();
    let results: BTreeMap<(usize, usize), &str> = results
        .lines()
        .map(|line| {
            let mut parts = line.splitn(3, ' ');
            let input = parts.next().unwrap().parse().unwrap();
            let case = parts.next().unwrap()[1..].parse().unwrap();
            ((input, case), parts.next().unwrap_or_default())
        })
        .collect();
    assert_eq!(
        results.len(),
        inputs.len() * cases.len(),
        "some buttons were not pressed"
    );
    let mut wrong = Vec::new();
    for (number, input) in inputs.iter().enumerate() {
        let scope = scope(input);
        for case in 0..cases.len() {
            let (source, wanted) = match formulas.get(case) {
                Some(source) => (source.as_str(), eval(&parse(source).unwrap(), &scope)),
                None => {
                    let template = TEMPLATES[case - count];
                    (template, eval_text(template, &scope).map(Value::Text))
                }
            };
            let wanted = match wanted {
                Ok(value) => format!("{value:?}"),
                Err(error) => format!("failed: {}", error.message),
            };
            let mut got = results[&(number, case)];
            // A missing text in a typed row is an empty text, where the
            // evaluator has nothing. Both show the same. The difference stays
            // when one is added with `+`, given to COUNT, FIRST or LAST, or
            // compared with an empty list or record.
            if ["items.selected.name", "items.error"].contains(&source) && got == "Text(\"\")" {
                got = "Empty";
            }
            if wanted.replace('\n', "\\n") != got {
                wrong.push(format!(
                    "{number}: {source}\n    Studio: {wanted}\n    Export: {got}"
                ));
            }
        }
    }
    println!("{} results compared, {} differ", results.len(), wrong.len());
    assert!(
        wrong.is_empty(),
        "{} differ:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// Buttons whose actions say what happened in the variable `trace`.
fn steps() -> Project {
    let mut project = blank("Steps");
    project
        .variables
        .push(Variable::new("trace", VariableKind::Text));
    project
        .variables
        .push(Variable::new("ready", VariableKind::YesNo));
    let trace = |text: &str| action(set("trace", format!("{{trace}}{text}").into()));
    let fails = || action(set("trace", Value::formula("1 / 0")));
    let branch = |then: Vec<Action>, otherwise: Vec<Action>| {
        action(Step::If {
            when: Formula::new("ready"),
            then,
            otherwise,
        })
    };
    let ask = || {
        action(Step::Confirm {
            title: "Sure?".into(),
            text: Value::Empty,
            confirm_label: "Certainly".into(),
            cancel_label: "Never".into(),
            danger: false,
            then: vec![trace("yes")],
            otherwise: vec![trace("no")],
        })
    };
    let events: Vec<(&str, Vec<Action>)> = vec![
        ("Order", vec![trace("a"), trace("b"), trace("c")]),
        ("Stops", vec![trace("a"), fails(), trace("b")]),
        (
            "Caught",
            vec![
                trace("a"),
                fails().or_else(vec![trace("({result})")]),
                trace("b"),
            ],
        ),
        (
            "Branch",
            vec![branch(vec![trace("then")], vec![trace("else")]), trace("!")],
        ),
        (
            "Around",
            vec![
                branch(
                    vec![fails().or_else(vec![trace("in")])],
                    vec![fails(), trace("never")],
                )
                .or_else(vec![trace("out")]),
                trace("!"),
            ],
        ),
        (
            "Handler",
            vec![
                fails().or_else(vec![trace("x"), fails(), trace("y")]),
                trace("z"),
            ],
        ),
        ("Ask", vec![ask(), trace("!")]),
        (
            "Away",
            vec![
                action(Step::GoToPage {
                    page: "second".into(),
                }),
                trace("went"),
            ],
        ),
        (
            "Message",
            vec![
                action(Step::ShowMessage {
                    text: "Ready: {ready}".into(),
                    tone: Tone::Success,
                }),
                trace("{result}."),
            ],
        ),
    ];
    let buttons = events.into_iter().map(|(name, actions)| {
        on(
            node("button", &name.to_lowercase(), &[("label", name.into())]),
            "click",
            actions,
        )
    });
    let mut second = project.pages[0].clone();
    project.pages[0].root.children = buttons.collect();
    second.id = "second".into();
    second.name = "Second".into();
    second.root.id = "second-root".into();
    second.on_open = vec![trace("opened ")];
    let back = on(
        node("button", "back", &[("label", "Back".into())]),
        "click",
        vec![action(Step::GoBack)],
    );
    second.root.children = vec![back];
    project.pages.push(second);
    common::finish(&mut project);
    project
}

#[test]
#[ignore = "compiles silka, which takes minutes; run it with -- --ignored"]
fn actions_run_in_the_same_order() {
    let folder = Folder::new("steps");
    assert_eq!(exported(&steps(), &folder, "out").todos, []);
    build::drive(&folder.join("out"), include_str!("drive/steps.rs"));
}
