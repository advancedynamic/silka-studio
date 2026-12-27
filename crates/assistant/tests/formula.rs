//! One formula from a description.

mod common;

use common::{Fake, Reply};
use serde_json::json;
use studio_assistant::http::{HttpService, Key};
use studio_assistant::{write_formula, AssistError, Cancel, FormulaAsk, WrittenFormula};
use studio_model::names::{names_at, NamePlace};
use studio_model::{templates, Project};

fn write(fake: &Fake, project: &Project) -> Result<WrittenFormula, AssistError> {
    let service = HttpService::new(&fake.address, "small", Key::new("")).unwrap();
    let page = project.start_page.clone();
    let ask = FormulaAsk {
        request: "How many answers there are".into(),
        names: names_at(
            project,
            NamePlace {
                page: Some(&page),
                ..NamePlace::default()
            },
        ),
        ..FormulaAsk::default()
    };
    write_formula(&service, project, &ask, &Cancel::new())
}

fn give(formula: &str) -> Reply {
    let arguments = json!({"formula": formula, "explanation": "Counts the answers."});
    Reply::Calls(vec![("give_formula", arguments)])
}

#[test]
fn a_wrong_formula_goes_back() {
    let project = templates::form("Shop");
    let fake = Fake::new(vec![
        give("=COUNT("),
        give("COUNT(replies.rows)"),
        give("answers.total"),
        give("=COUNT(answers)"),
    ]);
    let written = write(&fake, &project).unwrap();
    assert_eq!(written.formula, "COUNT(answers.rows)");
    assert_eq!(written.explanation, "Counts the answers.");
    assert_eq!(fake.count(), 4);
    assert!(
        fake.told(2).contains("there is no “replies”"),
        "{}",
        fake.told(2)
    );
    assert!(
        fake.told(3).contains("“answers” has no “total”"),
        "{}",
        fake.told(3)
    );
}

#[test]
fn an_answer_without_the_tool_is_understood() {
    let fake = Fake::new(vec![Reply::Text("`answers.count`".into())]);
    let written = write(&fake, &templates::form("Shop")).unwrap();
    assert_eq!(written.formula, "answers.count");
}

#[test]
fn a_model_that_cannot_do_it_is_left() {
    let fake = Fake::new(vec![Reply::Text("I would count them all.".into())]);
    let error = write(&fake, &templates::form("Shop")).unwrap_err();
    assert!(matches!(error, AssistError::NotDone(_)), "{error}");
    assert_eq!(fake.count(), 4);
}
