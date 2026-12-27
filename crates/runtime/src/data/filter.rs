//! Turns the filter of a table into a condition for a database server. Only
//! what means exactly the same there: everything else is worked out here, with
//! the rows in memory.

use studio_model::formula::{eval, truthy, uses_item, BinaryOp, Expr, ExprKind, Function};
use studio_model::{Scope, Value};

use super::database::{Compare, Condition};

/// `None` when the server cannot check it. Values that do not depend on the
/// row are worked out now.
pub(crate) fn condition(expr: &Expr, scope: &dyn Scope) -> Option<Condition> {
    if !uses_item(expr) {
        return Some(Condition::Always(truthy(&eval(expr, scope).ok()?)));
    }
    match &expr.kind {
        ExprKind::Call { function, args } => match function {
            Function::And => all(args, scope).map(Condition::All),
            Function::Or => all(args, scope).map(Condition::Any),
            Function::Not => Some(Condition::Not(Box::new(condition(args.first()?, scope)?))),
            Function::If => {
                let when = args.first()?;
                let other = |at: usize| match args.get(at) {
                    Some(expr) => condition(expr, scope),
                    None => Some(Condition::Always(false)),
                };
                // The usual one: `IF(city.value = "", TRUE, item.city = …)`.
                if !uses_item(when) {
                    let yes = truthy(&eval(when, scope).ok()?);
                    return other(if yes { 1 } else { 2 });
                }
                let when = condition(when, scope)?;
                Some(Condition::Any(vec![
                    Condition::All(vec![when.clone(), other(1)?]),
                    Condition::All(vec![Condition::Not(Box::new(when)), other(2)?]),
                ]))
            }
            Function::Contains => {
                let [place, wanted] = args.as_slice() else {
                    return None;
                };
                Some(Condition::Contains {
                    field: field_of(place)?,
                    text: fixed(wanted, scope)?.to_text(),
                })
            }
            _ => None,
        },
        ExprKind::Binary { op, left, right } => {
            let (field, value, turned) = match (field_of(left), field_of(right)) {
                (Some(field), None) => (field, fixed(right, scope)?, false),
                (None, Some(field)) => (field, fixed(left, scope)?, true),
                _ => return None,
            };
            let compare = match (op, turned) {
                (BinaryOp::Equal | BinaryOp::NotEqual, _) => Compare::Equal,
                (BinaryOp::Less, false) | (BinaryOp::Greater, true) => Compare::Less,
                (BinaryOp::LessOrEqual, false) | (BinaryOp::GreaterOrEqual, true) => {
                    Compare::LessOrEqual
                }
                (BinaryOp::Greater, false) | (BinaryOp::Less, true) => Compare::Greater,
                (BinaryOp::GreaterOrEqual, false) | (BinaryOp::LessOrEqual, true) => {
                    Compare::GreaterOrEqual
                }
                _ => return None,
            };
            let is = Condition::Is {
                field,
                compare,
                value,
            };
            Some(match op {
                BinaryOp::NotEqual => Condition::Not(Box::new(is)),
                _ => is,
            })
        }
        // `item.paid` alone: only sure for yes and no, which the server knows.
        ExprKind::Field { .. } | ExprKind::Index { .. } => Some(Condition::Is {
            field: field_of(expr)?,
            compare: Compare::Equal,
            value: Value::Bool(true),
        }),
        _ => None,
    }
}

fn all(args: &[Expr], scope: &dyn Scope) -> Option<Vec<Condition>> {
    args.iter().map(|arg| condition(arg, scope)).collect()
}

fn fixed(expr: &Expr, scope: &dyn Scope) -> Option<Value> {
    if uses_item(expr) {
        return None;
    }
    eval(expr, scope).ok()
}

/// `item.name` or `item["name"]`.
fn field_of(expr: &Expr) -> Option<String> {
    let is_item = |of: &Expr| matches!(&of.kind, ExprKind::Name(name) if name == "item");
    match &expr.kind {
        ExprKind::Field { of, name } if is_item(of) => Some(name.clone()),
        ExprKind::Index { of, index } if is_item(of) => match &index.kind {
            ExprKind::Text(name) => Some(name.clone()),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use studio_model::formula::parse;

    struct City(&'static str);

    impl Scope for City {
        fn get(&self, name: &str) -> Option<Value> {
            (name == "city").then(|| Value::text(self.0))
        }
    }

    fn of(formula: &str, city: &'static str) -> Option<Condition> {
        condition(&parse(formula).unwrap(), &City(city))
    }

    fn is(field: &str, compare: Compare, value: impl Into<Value>) -> Condition {
        Condition::Is {
            field: field.into(),
            compare,
            value: value.into(),
        }
    }

    #[test]
    fn what_the_server_can_check() {
        assert_eq!(
            of("item.city = city", "Bonn"),
            Some(is("city", Compare::Equal, "Bonn"))
        );
        assert_eq!(
            of("100 < item.total", ""),
            Some(is("total", Compare::Greater, 100.0))
        );
        let or = "IF(city = \"\", TRUE, item.city = city)";
        assert_eq!(of(or, ""), Some(Condition::Always(true)));
        assert_eq!(of(or, "Bonn"), Some(is("city", Compare::Equal, "Bonn")));
        assert_eq!(
            of(
                "AND(item[\"city\"] <> \"a\", CONTAINS(item.name, city))",
                "b"
            ),
            Some(Condition::All(vec![
                Condition::Not(Box::new(is("city", Compare::Equal, "a"))),
                Condition::Contains {
                    field: "name".into(),
                    text: "b".into()
                }
            ]))
        );
    }

    #[test]
    fn everything_else_stays_here() {
        for formula in [
            "item.total * 2 > 10",
            "item.a = item.b",
            "UPPER(item.city) = \"A\"",
            "item.address.city = \"a\"",
            "item",
            "nothing = item.city",
        ] {
            assert_eq!(of(formula, ""), None, "{formula}");
        }
    }
}
