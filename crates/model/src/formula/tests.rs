use std::collections::BTreeMap;

use super::*;
use crate::names::{names_at, NamePlace};
use crate::value::Value;

struct Names(BTreeMap<String, Value>);

impl Scope for Names {
    fn get(&self, name: &str) -> Option<Value> {
        self.0.get(name).cloned()
    }
    fn names(&self) -> Vec<String> {
        self.0.keys().cloned().collect()
    }
    fn now(&self) -> Moment {
        Moment {
            year: 2026,
            month: 1,
            day: 31,
            hour: 9,
            minute: 5,
            second: 0,
        }
    }
    fn utc_offset_minutes(&self) -> i32 {
        420
    }
}

fn scope() -> Names {
    let json = serde_json::json!({
        "total": 250, "name": "Ana", "none": null, "price": "12.50", "yes_no": true,
        "größe": 3,
        "customers": {
            "rows": [
                {"name": "Ana", "status": "Active", "total": 10, "first name": "A"},
                {"name": "Ben", "status": "Paused", "total": 20.5},
                {"name": "Chen", "status": "active", "total": null}
            ],
            "selected": {"name": "Ben", "address": {"city": "Oslo"}},
            "count": 3
        }
    });
    let Value::Record(fields) = Value::from_json(json) else {
        unreachable!()
    };
    Names(fields)
}

fn run(source: &str) -> Result<Value, FormulaError> {
    eval(&parse(source)?, &scope())
}

fn good(source: &str) -> Value {
    run(source).unwrap_or_else(|error| panic!("{source}: {error}"))
}

fn shows(source: &str, text: &str) {
    assert_eq!(good(source).to_text(), text, "{source}");
}

fn fails(source: &str, part: &str) -> FormulaError {
    let error = match run(source) {
        Err(error) => error,
        Ok(value) => panic!("{source} gave {value:?}"),
    };
    assert!(
        error.message.contains(part),
        "{source}: {:?} does not say {part:?}",
        error.message
    );
    assert!(error.start <= error.end && error.end <= source.len());
    assert!(source.is_char_boundary(error.start) && source.is_char_boundary(error.end));
    error
}

#[test]
fn arithmetic_and_order_of_operators() {
    for (source, text) in [
        ("=1 + 2 * 3", "7"),
        ("(1 + 2) * 3", "9"),
        ("10 - 4 - 3", "3"),
        ("100 / 10 / 2", "5"),
        ("-2 * -3", "6"),
        ("--5", "5"),
        ("2 - -1", "3"),
        ("200 * 10%", "20"),
        ("-50%", "-0.5"),
        ("1.5e3 + .5", "1500.5"),
        ("0.1 + 0.2", "0.3"),
        ("0.1 + 0.2 = 0.3", "Yes"),
        ("0.1 + 0.2 > 0.3", "No"),
        ("0.1 + 0.2 - 0.3", "0"),
        ("SUM(0.1, 0.2, -0.3)", "0"),
        ("SUM(0.000000001)", "0.000000001"),
        ("9007199254740991 = 9007199254740990", "No"),
        ("9007199254740991 - 9007199254740990", "1"),
        ("\"\" + \"\"", ""),
        ("\" \" + 1", "1"),
        ("price * 2", "25"),
        ("price + 1", "13.5"),
        ("none + 1", "1"),
        ("1 + 1 & \" apples\"", "2 apples"),
        ("name + \"!\"", "Ana!"),
        ("1 < 2 = true", "Yes"),
        ("2 × 3 ÷ 6 − 1", "0"),
        ("größe * 2", "6"),
        ("GRÖßE + 0", "3"),
    ] {
        shows(source, text);
    }
}

#[test]
fn comparisons() {
    for (source, yes) in [
        ("name = \"ANA\"", true),
        ("name <> \"Ben\"", true),
        ("name != 'Ben'", true),
        ("name == \"Ana\"", true),
        ("price > 9", true),
        ("\"10\" > \"9\"", true),
        ("\"b\" > \"A\"", true),
        ("none = \"\"", true),
        ("none = 0", false),
        ("none < 1", true),
        ("yes_no = \"yes\"", true),
        ("yes_no = 1", true),
        ("\"2026-02-01\" > TODAY()", true),
        ("total ≥ 250", true),
        ("total ≤ 249", false),
    ] {
        assert_eq!(good(source), Value::Bool(yes), "{source}");
    }
    fails("customers.rows > 3", "cannot be compared");
    fails("name > 3", "cannot be compared");
}

#[test]
fn names_fields_and_lists() {
    for (source, text) in [
        ("customers.selected.name", "Ben"),
        ("Customers.Selected.Address.City", "Oslo"),
        ("customers.selected.missing.deeper", ""),
        ("none.name", ""),
        ("customers.rows.name", "Ana, Ben, Chen"),
        ("customers.rows[2].name", "Ben"),
        ("customers.rows[9].name", ""),
        ("customers.rows[1][\"first name\"]", "A"),
        ("FIRST(customers.rows).name", "Ana"),
        ("LAST(customers.rows).name", "Chen"),
    ] {
        shows(source, text);
    }
    let error = fails("customer.count", "Did you mean “customers”?");
    assert_eq!((error.start, error.end), (0, 8));
    fails("total.name", "has no field called “name”");
    fails("customers.rows[0]", "first item of a list is number 1");
    fails("customers.rows[1.5]", "number 1");
    fails("name[1]", "is not a list");
}

#[test]
fn every_function() {
    for (source, text) in [
        ("IF(total > 100, \"High\", \"Low\")", "High"),
        ("IF(total > 1000, \"High\")", ""),
        ("if(yes; 1; 1/0)", "1"),
        ("AND(1, yes_no, \"x\")", "Yes"),
        ("AND(false, 1/0)", "No"),
        ("OR(0, \"\", \"no\")", "No"),
        ("OR(1, 1/0)", "Yes"),
        ("NOT(none)", "Yes"),
        ("COUNT(customers.rows)", "3"),
        ("COUNT(none)", "0"),
        ("SUM(1, 2, 3)", "6"),
        ("SUM(customers.rows.total)", "30.5"),
        ("SUM(customers.rows, \"total\")", "30.5"),
        ("SUM(none)", "0"),
        ("AVERAGE(customers.rows.total)", "15.25"),
        ("AVERAGE(none)", ""),
        ("MIN(3, 1, 2)", "1"),
        ("MAX(customers.rows, \"total\")", "20.5"),
        ("MAX(\"2026-01-02\", \"2025-12-31\")", "2026-01-02"),
        ("MIN(none)", ""),
        ("ROUND(2.5)", "3"),
        ("ROUND(-2.5)", "-3"),
        ("ROUND(1.005, 2)", "1.01"),
        ("ROUND(1234, -2)", "1200"),
        ("ROUND(1.5, 9999)", "1.5"),
        ("ABS(-3)", "3"),
        ("CONCAT(name, \" \", 1)", "Ana 1"),
        ("UPPER(\"straße\")", "STRASSE"),
        ("LOWER(\"ÀB\")", "àb"),
        ("TRIM(\"  a b \")", "a b"),
        ("LEN(\"héllo 👋\")", "7"),
        ("CONTAINS(name, \"NA\")", "Yes"),
        ("CONTAINS(customers.rows.status, \"paused\")", "Yes"),
        ("CONTAINS(none, \"a\")", "No"),
        ("TODAY()", "2026-01-31"),
        ("NOW()", "2026-01-31T09:05:00"),
        ("DATE_ADD(TODAY(), 1, \"months\")", "2026-02-28"),
        ("DATE_ADD(TODAY(), 1)", "2026-02-01"),
        ("DATE_ADD(\"2024-02-29\", -1, \"year\")", "2023-02-28"),
        ("DATE_ADD(TODAY(), 2, \"hours\")", "2026-01-31T02:00:00"),
        ("DATE_ADD(none, 1)", ""),
        (
            "FILTER_COUNT(customers.rows, item.status = \"Active\")",
            "2",
        ),
        ("FILTER_COUNT(customers.rows, \"status\", \"Paused\")", "1"),
        ("FILTER_COUNT(none, 1/0)", "0"),
        ("EMPTY(\"  \")", "Yes"),
        ("EMPTY(0)", "No"),
        ("EMPTY", ""),
        ("DEFAULT(none, \"-\")", "-"),
        ("DEFAULT(name, 1/0)", "Ana"),
    ] {
        shows(source, text);
    }
}

#[test]
fn formats() {
    for (source, text) in [
        ("FORMAT(1234.5, \"currency\")", "$1,234.50"),
        ("FORMAT(-1234.5, \"currency\", \"Rp \")", "-Rp 1,234.50"),
        ("FORMAT(-0.001, \"currency\")", "$0.00"),
        ("FORMAT(0.125, \"percent\")", "12.5%"),
        ("FORMAT(1234567, \"number\")", "1,234,567"),
        ("FORMAT(12.5, \"integer\")", "13"),
        ("FORMAT(\"12.5\", \"0.00\")", "12.50"),
        ("FORMAT(1234.5, \"#,##0.##\")", "1,234.5"),
        ("FORMAT(0.5, \"0%\")", "50%"),
        ("FORMAT(1e300, \"currency\")", "$1e300"),
        ("FORMAT(none, \"currency\")", ""),
        ("FORMAT(\"2026-01-05\", \"date\")", "5 Jan 2026"),
        (
            "FORMAT(\"2026-01-05\", \"long date\")",
            "Monday, 5 January 2026",
        ),
        ("FORMAT(NOW(), \"time\")", "09:05"),
        ("FORMAT(NOW(), \"dd/MM/yyyy HH:mm\")", "31/01/2026 09:05"),
        // 23:30 in London is the next morning seven hours further east.
        (
            "FORMAT(\"2026-01-01T23:30:00Z\", \"date and time\")",
            "2 Jan 2026, 06:30",
        ),
    ] {
        shows(source, text);
    }
    fails("FORMAT(name, \"currency\")", "is not a number");
    fails("FORMAT(name, \"date\")", "is not a date");
    let error = fails("FORMAT(1, \"money\")", "is not a way to show");
    assert_eq!(error.start, 10);
}

#[test]
fn problems_have_a_place_and_plain_words() {
    let error = fails("total / (3 - 3)", "divides by zero");
    assert_eq!((error.start, error.end), (8, 15));
    fails("1 / none", "divides by zero");
    fails("1e308 * 10", "too large");
    fails("1e999", "not a number");
    fails("name * 2", "“Ana” is not a number");
    fails("customers.rows + 1", "not a number");
    fails("SUM(customers.rows)", "Say which field");
    fails("SUM(name)", "“Ana” is not a number");
    fails("COUNT(customers)", "Add .rows");
    fails("DATE_ADD(name, 1)", "is not a date");
    fails("DATE_ADD(TODAY(), 1, \"decades\")", "is not a unit of time");
    fails("DATE_ADD(TODAY(), 1e8, \"years\")", "too far away");
    fails("DATE_ADD(TODAY(), 99999999)", "too far away");

    fails("", "empty");
    fails(" = ", "empty");
    fails("1 +", "missing at the end");
    fails("* 2", "A value is missing before “*”");
    fails("(1 + 2", "closing parenthesis is missing");
    fails("1 + 2)", "no opening one");
    fails("name total", "Something is missing before “total”");
    fails("\"abc", "no closing quote");
    fails("total..name", "name of a field after the dot");
    fails("total.", "name of a field after the dot");
    fails("IF(1)", "IF needs more values");
    fails("ABS(1, 2)", "ABS needs fewer values");
    fails("SUME(1)", "Did you mean SUM?");
    fails("rows[1", "closing ] is missing");
    fails("a # b", "“#” cannot be used here");
    fails("!a", "NOT(");
    fails("a || b", "OR(");
}

#[test]
fn positions_after_wide_characters() {
    let source = "\"日本👋\" & missing";
    let error = fails(source, "nothing called");
    assert_eq!(&source[error.start..error.end], "missing");
    assert_eq!(error.column(source), 9);

    let template = "日本 {total} {oops}";
    let error = eval_text(template, &scope()).unwrap_err();
    assert_eq!(&template[error.start..error.end], "oops");

    let source = " = é + 1";
    let error = fails(source, "nothing called");
    assert_eq!(&source[error.start..error.end], "é");
}

#[test]
fn templates() {
    for (template, text) in [
        ("Hello {name}", "Hello Ana"),
        ("{name}{total}", "Ana250"),
        ("no formulas", "no formulas"),
        ("{{name}} } }}", "{name} } }"),
        ("{IF(total > 1, \"a}b\", '{')}", "a}b"),
        ("", ""),
        ("日本 {name} 👋", "日本 Ana 👋"),
        ("{{{name}}}", "{Ana}"),
    ] {
        assert_eq!(eval_text(template, &scope()).unwrap(), text, "{template}");
    }
    for bad in ["a {name", "{", "{}", "{ }", "{1 +}", "{\"a}"] {
        assert!(eval_text(bad, &scope()).is_err(), "{bad}");
    }
}

#[test]
fn values_are_resolved_inside_lists_and_records() {
    let value = Value::record([
        ("a", Value::formula("total * 2")),
        ("b", Value::List(vec![Value::text("{name}")])),
    ]);
    let plain = resolve(&value, &scope()).unwrap();
    assert_eq!(plain.at_path("a"), Some(&500.into()));
    assert_eq!(plain.at_path("b.0"), Some(&"{name}".into()));
    let filled = resolve_template(&value, &scope()).unwrap();
    assert_eq!(filled.at_path("b.0"), Some(&"Ana".into()));
}

#[test]
fn calculating_with_dates() {
    for (source, text) in [
        ("TODAY() + 7", "2026-02-07"),
        ("7 + TODAY()", "2026-02-07"),
        ("TODAY() - 31", "2025-12-31"),
        ("NOW() + 1", "2026-02-01T09:05:00"),
        ("TODAY() - \"2026-01-01\"", "30"),
        ("\"2026-01-01\" - TODAY()", "-30"),
        ("NOW() - (TODAY() + 1) < 0", "Yes"),
        ("TODAY() - none", ""),
        ("none - TODAY()", ""),
        ("TODAY() & \"!\"", "2026-01-31!"),
        ("TODAY() + \" (today)\"", "2026-01-31 (today)"),
    ] {
        shows(source, text);
    }
    fails("TODAY() + 1e9", "too far away");
    fails("TODAY() * 2", "is not a number");
    fails("TODAY() - name", "is not a number");
}

#[test]
fn conditions_that_use_the_whole_list_are_fast() {
    let rows: Vec<Value> = (0..5_000)
        .map(|n| {
            Value::record([
                ("id", Value::from(n)),
                ("total", (n % 10).into()),
                ("kind", "a".into()),
            ])
        })
        .collect();
    let mut scope = scope();
    scope.0.insert("big".into(), Value::List(rows.clone()));
    let count = |source: &str| eval(&parse(source).unwrap(), &scope);
    let started = std::time::Instant::now();
    for (source, wanted) in [
        ("FILTER_COUNT(big, item.total > AVERAGE(big.total))", 2_500),
        ("FILTER_COUNT(big, item.id = LAST(big).id)", 1),
        // The inner count is the same for every row of the outer one.
        (
            "FILTER_COUNT(big, FILTER_COUNT(big, item.id = 1) = item.id)",
            1,
        ),
        // Here it is not: the inner list depends on the outer row.
        (
            "FILTER_COUNT(customers.rows, FILTER_COUNT(item, item.total > 5) > 0)",
            -1,
        ),
        (
            "FILTER_COUNT(customers.rows, FILTER_COUNT(customers.rows, item.total > 15) = 1)",
            3,
        ),
    ] {
        match count(source) {
            Ok(value) => assert_eq!(value, Value::from(wanted), "{source}"),
            Err(error) => assert!(wanted == -1 && error.message.contains("is not a list")),
        }
    }
    assert!(count("FILTER_COUNT(big, CONTAINS(big.id, item.id))").is_err());
    assert!(started.elapsed().as_secs() < 10, "{:?}", started.elapsed());

    let filter = parse("item.total > AVERAGE(big.total)").unwrap();
    let pick = RowPick {
        filter: Some(&filter),
        ..RowPick::default()
    };
    assert_eq!(pick_rows(&rows, &pick, &scope).unwrap().len(), 2_500);
}

#[test]
fn rows_are_searched_filtered_and_sorted() {
    let rows = [
        Value::record([("n", Value::text("10")), ("name", "ben".into())]),
        Value::record([("n", Value::Empty), ("name", "Ana".into())]),
        Value::record([("n", Value::from(9)), ("name", "ana maria".into())]),
        Value::record([("n", Value::text("x")), ("name", "Chen".into())]),
        Value::record([("name", Value::record([("first", "Ana")]))]),
    ];
    let shown = |search: &str, filter: Option<&str>, sort_by: &str, descending: bool| {
        let filter = filter.map(|source| parse(source).unwrap());
        let pick = RowPick {
            search,
            filter: filter.as_ref(),
            sort_by,
            descending,
        };
        pick_rows(&rows, &pick, &scope())
    };
    assert_eq!(shown("", None, "", false).unwrap(), [0, 1, 2, 3, 4]);
    assert_eq!(shown(" ANA ", None, "", false).unwrap(), [1, 2, 4]);
    assert_eq!(shown("", None, "n", false).unwrap(), [2, 0, 3, 1, 4]);
    assert_eq!(shown("", None, "n", true).unwrap(), [3, 0, 2, 1, 4]);
    assert_eq!(shown("", None, "name", false).unwrap(), [1, 2, 0, 3, 4]);
    assert_eq!(shown("", None, "name.first", false).unwrap()[0], 4);
    assert_eq!(shown("a", Some("item.n > 5"), "", false).unwrap(), [2]);
    assert!(shown("", Some("nobody"), "", false).is_err());

    // A sort must not see contradictions, or it stops the application.
    let mut dice = crate::testing::Dice(3);
    let mut any = || match dice.roll(9) {
        0 => Value::Empty,
        1 => Value::text(""),
        2 => Value::Number(dice.roll(5) as f64 / 3.0),
        3 => Value::text(dice.roll(5).to_string()),
        4 => Value::text(["b", "A", "é", "2026-01-01"][dice.roll(4)]),
        5 => Value::Number(f64::NAN),
        6 => Value::Bool(true),
        7 => Value::from(vec!["b", "a"]),
        _ => Value::record([("a", 1)]),
    };
    for _ in 0..50 {
        let rows: Vec<Value> = (0..200).map(|_| Value::record([("v", any())])).collect();
        for descending in [false, true] {
            let pick = RowPick {
                sort_by: "v",
                descending,
                ..RowPick::default()
            };
            assert_eq!(pick_rows(&rows, &pick, &scope()).unwrap().len(), 200);
        }
    }
}

#[test]
fn data_with_braces_is_not_evaluated_again() {
    let mut scope = scope();
    scope.0.insert("name".into(), Value::text("{total} =1+1"));
    assert_eq!(eval_text("{name}", &scope).unwrap(), "{total} =1+1");
}

#[test]
fn huge_and_deep_input_is_refused_quickly() {
    for source in [
        "(".repeat(10_000),
        "-".repeat(10_000) + "1",
        "NOT(".repeat(5_000),
        "a.".repeat(5_000) + "a",
        "a[".repeat(5_000),
        "1".to_string() + &"+1".repeat(5_000),
        "1".to_string() + &"%".repeat(5_000),
        "1=(".repeat(3_000),
        "x".repeat(MAX_SOURCE + 1),
    ] {
        assert!(parse(&source).is_err(), "{}…", &source[..20]);
    }
    let fine = "(".repeat(MAX_DEPTH - 1) + "1" + &")".repeat(MAX_DEPTH - 1);
    assert_eq!(good(&fine), Value::Number(1.0));
    let fine = "1".to_string() + &"+1".repeat(MAX_DEPTH - 1);
    assert_eq!(good(&fine), Value::Number(MAX_DEPTH as f64));
    assert_eq!(good(&"1".repeat(300)).to_text(), "1.1111111111111112e299");
    let wide = format!("SUM({}1)", "1,".repeat(9_000));
    assert_eq!(good(&wide), Value::Number(9_001.0));
}

#[test]
fn work_and_length_are_limited() {
    let row = Value::record([("a", 1)]);
    let mut scope = scope();
    scope.0.insert("big".into(), Value::List(vec![row; 3_000]));
    scope
        .0
        .insert("long".into(), Value::Text("x".repeat(MAX_TEXT / 2)));
    let started = std::time::Instant::now();
    let nested = "FILTER_COUNT(big, CONTAINS(big.a, item.a + 1))";
    let error = eval(&parse(nested).unwrap(), &scope).unwrap_err();
    assert!(error.message.contains("takes too long"));
    let error = eval(&parse("long & long & long").unwrap(), &scope).unwrap_err();
    assert!(error.message.contains("too long"));
    assert!(eval_text("{long}{long}{long}", &scope).is_err());
    assert!(started.elapsed().as_secs() < 20);
    let fine = "FILTER_COUNT(big, item.a = 1)";
    assert_eq!(eval(&parse(fine).unwrap(), &scope).unwrap(), 3_000.into());
}

#[test]
fn random_text_never_panics() {
    const PARTS: &[&str] = &[
        "total",
        "customers",
        ".",
        "rows",
        "(",
        ")",
        "[",
        "]",
        "{",
        "}",
        "\"",
        "'",
        ",",
        "+",
        "-",
        "*",
        "/",
        "%",
        "=",
        "<",
        ">",
        "&",
        "1",
        "0",
        "1e9",
        ".5",
        " ",
        "é",
        "👋",
        "IF(",
        "SUM(",
        "FORMAT(",
        "DATE_ADD(",
        "\"2026-01-31\"",
        "item",
        "name",
        "“",
        "\\",
        "\n",
    ];
    let mut dice = crate::testing::Dice(7);
    let project = crate::templates::admin("A");
    let names = names_at(&project, NamePlace::default());
    let mut worked = 0;
    for _ in 0..20_000 {
        let length = dice.roll(9) + 1;
        let source: String = (0..length).map(|_| PARTS[dice.roll(PARTS.len())]).collect();
        let check = |error: FormulaError| {
            assert!(source.get(error.start..error.end).is_some(), "{source:?}");
        };
        match run(&source) {
            Ok(_) => worked += 1,
            Err(error) => check(error),
        }
        if let Err(error) = eval_text(&source, &scope()) {
            check(error);
        }
        let cursor = dice.roll(source.len() + 3);
        for list in [
            suggest(&source, cursor, &names),
            suggest_in_text(&source, cursor, &names),
        ] {
            for item in list {
                assert!(source.get(item.replace.clone()).is_some(), "{source:?}");
                assert!(item.insert.is_char_boundary(item.cursor));
            }
        }
    }
    assert!(worked > 200, "only {worked} made sense");
}

fn titles(source: &str) -> Vec<String> {
    let cursor = source.find('|').unwrap();
    let project = crate::templates::admin("A");
    let names = names_at(&project, NamePlace::default());
    let source = source.replace('|', "");
    suggest(&source, cursor, &names)
        .into_iter()
        .map(|item| {
            let mut text = source.clone();
            text.replace_range(item.replace.clone(), &item.insert);
            text.insert(item.replace.start + item.cursor, '|');
            text
        })
        .collect()
}

#[test]
fn suggestions_fit_the_place_of_the_cursor() {
    assert_eq!(titles("cust|")[0], "customers|");
    assert_eq!(titles("1 + cust|omer * 2")[0], "1 + customers| * 2");
    assert_eq!(titles("customers.sel|"), ["customers.selected|"]);
    assert_eq!(
        titles("customers.selected.|"),
        ["id", "name", "email", "phone", "status", "since"]
            .map(|field| format!("customers.selected.{field}|"))
    );
    assert_eq!(titles("rou|"), ["ROUND(|)"]);
    assert_eq!(titles("toda|"), ["TODAY()|"]);
    assert_eq!(titles("rou|(1)"), ["ROUND|(1)"]);
    assert_eq!(titles("|").len(), 5);
    for nothing in ["\"cust|", "12|", "nobody.|", "FIRST(a).|", "customers|"] {
        assert!(titles(nothing).is_empty(), "{nothing}");
    }
}

#[test]
fn suggestions_in_a_text_only_inside_braces() {
    let project = crate::templates::admin("A");
    let names = names_at(&project, NamePlace::default());
    let first = |template: &str| {
        let cursor = template.find('|').unwrap();
        let template = template.replace('|', "");
        suggest_in_text(&template, cursor, &names)
            .first()
            .map(|item| {
                let mut text = template.clone();
                text.replace_range(item.replace.clone(), &item.insert);
                text
            })
    };
    assert_eq!(first("Hi é {us|}"), Some("Hi é {user}".into()));
    assert_eq!(first("Hi é {us|"), Some("Hi é {user".into()));
    assert_eq!(first("us| {user}"), None);
    assert_eq!(first("{{us|"), None);
}

#[test]
fn renaming_changes_only_the_name_itself() {
    let to = |name: &str| (name == "email").then_some("mail");
    for (before, after) in [
        ("email.value", Some("mail.value")),
        ("=EMAIL & email", Some("=mail & mail")),
        ("user.email", None),
        ("\"email\" & x", None),
        ("emails", None),
        ("é & email +", Some("é & mail +")),
        ("\"open", None),
    ] {
        assert_eq!(rename_roots(before, &to).as_deref(), after, "{before}");
    }
    assert_eq!(
        rename_roots_in_text("email {{email}} {email.value}, {user.email}", &to).as_deref(),
        Some("email {{email}} {mail.value}, {user.email}")
    );
}
