//! Formulas and texts as models write them, put in the form the Studio uses.

use studio_model::formula::{parse, parse_template, BinaryOp, Expr, ExprKind, Function};
use studio_model::{Project, Value, VariableKind};

/// Reads a formula, with or without the `=` in front. What everybody means is
/// put right: `COUNT(orders)` counts the rows of `orders`.
pub(crate) fn formula(project: &Project, text: &str) -> Result<String, String> {
    let text = text.trim();
    let text = text.strip_prefix('=').unwrap_or(text).trim();
    let bare = text
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'));
    let text = bare.unwrap_or(text).trim();
    if text.is_empty() {
        return Err("the formula is empty.".into());
    }
    for (sign, instead) in [
        ("&&", "AND(a, b)"),
        ("||", "OR(a, b)"),
        (" ? ", "IF(a, b, c)"),
    ] {
        if outside_quotes(text).contains(sign) {
            return Err(format!(
                "the formula “{text}” uses “{}”. Write {instead}.",
                sign.trim()
            ));
        }
    }
    let expr = parse(text).map_err(|error| format!("the formula “{text}”: {error}"))?;
    let mut insert = Vec::new();
    let mut wrong = None;
    expr.walk(&mut |part| {
        let ExprKind::Call { function, args } = &part.kind else {
            return;
        };
        let Some(list) = args.first().filter(|_| takes_a_list(*function)) else {
            return;
        };
        if let ExprKind::Name(name) = &list.kind {
            if project.source(name).is_some() {
                insert.push(list.end);
            }
        }
        if wrong.is_none() {
            wrong = wrong_field(project, *function, list, args);
        }
    });
    if let Some(wrong) = wrong {
        return Err(format!("the formula “{text}”: {wrong}"));
    }
    let mut text = text.to_string();
    insert.sort_unstable();
    insert.dedup();
    for at in insert.into_iter().rev() {
        text.insert_str(at, ".rows");
    }
    let is_yes_no = |name: &str| {
        let fields = || project.sources.iter().flat_map(|source| &source.fields);
        let kinds = || fields().filter(|field| field.name.eq_ignore_ascii_case(name));
        kinds().next().is_some() && kinds().all(|field| field.kind == VariableKind::YesNo)
    };
    with_yes_no(&text, &is_yes_no)
}

/// `done = "No"` becomes `done = no`: a text is not the same as a no.
pub(crate) fn with_yes_no(text: &str, is_yes_no: &dyn Fn(&str) -> bool) -> Result<String, String> {
    let expr = parse(text).map_err(|error| error.to_string())?;
    let mut places = Vec::new();
    expr.walk(&mut |part| {
        let ExprKind::Binary { op, left, right } = &part.kind else {
            return;
        };
        if !matches!(op, BinaryOp::Equal | BinaryOp::NotEqual) {
            return;
        }
        for (field, value) in [(left, right), (right, left)] {
            let path = field.as_path();
            let is_field = path.is_some_and(|path| path.last().is_some_and(|name| is_yes_no(name)));
            if let (true, ExprKind::Text(text)) = (is_field, &value.kind) {
                let word = match text.to_lowercase().as_str() {
                    "yes" | "true" | "ya" => "yes",
                    "no" | "false" | "tidak" => "no",
                    _ => continue,
                };
                places.push((value.start, value.end, word));
            }
        }
    });
    let mut text = text.to_string();
    places.sort_unstable();
    for (start, end, word) in places.into_iter().rev() {
        text.replace_range(start..end, word);
    }
    Ok(text)
}

fn takes_a_list(function: Function) -> bool {
    use Function as F;
    matches!(
        function,
        F::Count | F::Sum | F::Average | F::Min | F::Max | F::FilterCount | F::First | F::Last
    )
}

/// `SUM(orders.rows, "totl")` gives nothing at all instead of an error, so
/// nobody would notice.
fn wrong_field(
    project: &Project,
    function: Function,
    list: &Expr,
    args: &[Expr],
) -> Option<String> {
    use Function as F;
    if !matches!(function, F::Sum | F::Average | F::Min | F::Max) {
        return None;
    }
    let path = list.as_path()?;
    let source = project.source(path.first()?)?;
    if path.len() > 2 || path.get(1).is_some_and(|name| *name != "rows") {
        return None;
    }
    let known = source.known_fields();
    let field = match args.get(1).map(|arg| &arg.kind) {
        Some(ExprKind::Text(field)) if args.len() == 2 => field,
        _ => {
            return Some(format!(
                "{name} takes a table and the name of one field in quotes, for example \
                 {name}({table}.rows, \"{example}\"). For the sum of a calculation or of some \
                 rows only, give the table a field with a formula first.",
                name = function.name(),
                table = source.name,
                example = known.last().map_or("total", String::as_str),
            ))
        }
    };
    if !known.is_empty() && !known.contains(field) {
        return Some(format!(
            "“{}” has no field “{field}”. It has: {}.",
            source.name,
            known.join(", ")
        ));
    }
    let kind = source.fields.iter().find(|one| one.name == *field)?.kind;
    let numbers: Vec<&str> = source
        .fields
        .iter()
        .filter(|one| one.kind == VariableKind::Number)
        .map(|one| one.name.as_str())
        .collect();
    (kind == VariableKind::Text && !numbers.is_empty()).then(|| {
        format!(
            "“{field}” is a text, so {name} says nothing useful. It takes a number: {numbers}. To \
             name the best one, use a list with source {source}, filter \"=item.{first} = \
             MAX({source}.rows, \\\"{first}\\\")\" and in it a stat with the value \
             \"=item.{field}\".",
            name = function.name(),
            numbers = numbers.join(", "),
            source = source.name,
            first = numbers.last().unwrap_or(&"total"),
        )
    })
}

fn outside_quotes(text: &str) -> String {
    let mut quote = None;
    text.chars()
        .filter(|c| match quote {
            Some(open) => {
                if *c == open {
                    quote = None;
                }
                false
            }
            None if matches!(c, '"' | '\'') => {
                quote = Some(*c);
                false
            }
            None => true,
        })
        .collect()
}

/// A text that can have formulas in braces.
pub(crate) fn template(project: &Project, text: &str) -> Result<Value, String> {
    if text.trim_start().starts_with('=') {
        return formula(project, text).map(Value::formula);
    }
    if !text.contains('{') {
        return Ok(Value::text(text));
    }
    // `{{name}}` is how many other tools write it.
    let mut result = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('{') {
        result.push_str(&rest[..at]);
        rest = &rest[at..];
        let (open, close) = match rest.starts_with("{{") {
            true => ("{{", "}}"),
            false => ("{", "}"),
        };
        let inside = rest[open.len()..].split_once(close);
        match inside.map(|(inside, after)| (formula(project, inside), inside, after)) {
            Some((Ok(inside), _, after)) => {
                result.push_str(&format!("{{{inside}}}"));
                rest = after;
            }
            Some((Err(error), inside, _)) if open == "{" || is_code(inside) => {
                return Err(error);
            }
            _ => {
                result.push_str(open);
                rest = &rest[open.len()..];
            }
        }
    }
    result.push_str(rest);
    parse_template(&result).map_err(|error| format!("the text “{text}”: {error}"))?;
    Ok(Value::text(result))
}

fn is_code(text: &str) -> bool {
    text.contains(['.', '('])
}

/// A value where a formula is as likely as a plain one: `email.value` without
/// the `=` is meant as a formula when there is something called `email`.
pub(crate) fn value(
    project: &Project,
    names: &dyn Fn(&str) -> bool,
    text: &str,
) -> Result<Value, String> {
    if text.trim_start().starts_with('=') || text.contains('{') {
        return template(project, text);
    }
    if let Ok(expr) = parse(text) {
        let mut paths = 0;
        let mut calls = 0;
        expr.walk(&mut |part| match &part.kind {
            ExprKind::Field { .. } => {
                if let Some(path) = part.as_path() {
                    let first = path[0].to_lowercase();
                    paths += usize::from(first == "item" || names(&first));
                }
            }
            ExprKind::Call { .. } => calls += 1,
            _ => {}
        });
        if paths > 0 || calls > 0 {
            return formula(project, text).map(Value::formula);
        }
    }
    Ok(Value::text(text))
}

/// A condition: a formula that gives yes or no. A text would count as yes
/// whatever it says, and nobody would see why.
pub(crate) fn condition(project: &Project, text: &str) -> Result<String, String> {
    let formula = formula(project, text)?;
    let expr = parse(&formula).map_err(|error| error.to_string())?;
    match gives_text(&expr) {
        true => Err(format!(
            "“{formula}” gives a text, but this is a condition that is yes or no, for example \
             item.status = \"Open\" or OR(EMPTY(choice.value), item.status = choice.value)."
        )),
        false => Ok(formula),
    }
}

fn gives_text(expr: &Expr) -> bool {
    use Function as F;
    match &expr.kind {
        ExprKind::Text(text) => !matches!(text.to_lowercase().as_str(), "yes" | "no"),
        ExprKind::Binary { op, .. } => *op == BinaryOp::Join,
        ExprKind::Call { function, args } => match function {
            F::If => args.iter().skip(1).any(gives_text),
            F::Concat | F::Upper | F::Lower | F::Trim | F::Format => true,
            _ => false,
        },
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use studio_model::{DataSource, Field, SourceKind, TableSource, VariableKind};

    fn project() -> Project {
        let mut project = Project::new("Shop");
        let mut orders = DataSource::new("orders", SourceKind::Table(TableSource::default()));
        orders.fields = vec![
            Field::new("total", "Total", VariableKind::Number),
            Field::new("done", "Done", VariableKind::YesNo),
            Field::new("note", "Note", VariableKind::Text),
        ];
        project.sources.push(orders);
        project
    }

    #[test]
    fn formulas_are_put_right() {
        let project = project();
        for (text, wanted) in [
            ("=COUNT(orders)", "COUNT(orders.rows)"),
            (
                "SUM(orders, \"total\") + COUNT(orders.rows)",
                "SUM(orders.rows, \"total\") + COUNT(orders.rows)",
            ),
            ("={name.value}", "name.value"),
            ("a = \"x && y\"", "a = \"x && y\""),
            ("item.done = \"No\"", "item.done = no"),
        ] {
            assert_eq!(formula(&project, text).as_deref(), Ok(wanted), "{text}");
        }
        for (text, part) in [
            ("a.value && b.value", "AND(a, b)"),
            ("a ? 1 : 2", "IF(a, b, c)"),
            ("SUM(orders, \"totl\")", "It has: id, total, done, note."),
            ("MAX(orders, \"note\")", "is a text"),
            ("SUM(orders.rows, item.total * 2)", "a field with a formula"),
            ("", "empty"),
            ("1 +", "formula"),
        ] {
            let error = formula(&project, text).unwrap_err();
            assert!(error.contains(part), "{text}: {error}");
        }
    }

    #[test]
    fn a_condition_is_yes_or_no() {
        let project = project();
        assert!(condition(&project, "=IF(EMPTY(a.value), yes, item.b = a.value)").is_ok());
        for text in [
            "\"status = \" & a.value",
            "IF(EMPTY(a), \"\", \"b\")",
            "UPPER(a)",
        ] {
            assert!(
                condition(&project, text).unwrap_err().contains("yes or no"),
                "{text}"
            );
        }
    }

    #[test]
    fn texts_keep_their_formulas() {
        let project = project();
        let text = |text: &str| template(&project, text);
        assert_eq!(
            text("Hello {{user.name}}!"),
            Ok("Hello {user.name}!".into())
        );
        assert_eq!(
            text("{COUNT(orders)} orders"),
            Ok("{COUNT(orders.rows)} orders".into())
        );
        assert_eq!(text("=1 + 2"), Ok(Value::formula("1 + 2")));
        assert_eq!(text("a + b"), Ok("a + b".into()));
        assert!(text("{user.name").is_err());
        assert!(text("{a b}").is_err());
    }

    #[test]
    fn a_path_without_a_sign_is_a_formula_when_its_name_exists() {
        let project = project();
        let names = |name: &str| name == "email";
        let read = |text: &str| value(&project, &names, text).unwrap();
        assert_eq!(read("email.value"), Value::formula("email.value"));
        assert_eq!(read("TODAY()"), Value::formula("TODAY()"));
        assert_eq!(read("example.com"), Value::text("example.com"));
        assert_eq!(read("Open"), Value::text("Open"));
    }
}
