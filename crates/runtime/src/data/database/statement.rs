//! Writes the SQL. Values never become a part of it, and names only in quotes.

use super::cell::{Family, Param, SHOWN_BYTES};
use super::model::{is_date, ColumnInfo, DatabaseEngine, Value};
use super::problem::{Problem, ProblemKind};
use super::{Ask, Compare, Condition, Table};

/// A column with what writing SQL needs to know.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Column {
    pub info: ColumnInfo,
    pub family: Family,
    /// The server never accepts a value for it.
    pub fixed: bool,
}

/// A statement and the values beside it.
pub(super) struct Statement {
    engine: DatabaseEngine,
    pub text: String,
    pub params: Vec<Param>,
}

impl Statement {
    pub fn new(engine: DatabaseEngine, text: impl Into<String>) -> Self {
        Self {
            engine,
            text: text.into(),
            params: Vec::new(),
        }
    }

    pub fn push(&mut self, text: &str) {
        self.text.push_str(text);
    }

    /// The mark of a value.
    pub fn bind(&mut self, value: Param) -> String {
        self.params.push(value);
        mark(self.engine, self.params.len())
    }

    /// The mark of a value with the type of a column.
    pub fn bind_for(&mut self, column: &Column, value: Param) -> String {
        if value == Param::Null {
            return "NULL".into();
        }
        let mark = self.bind(value);
        // A conversion would cut a text that is too long, and say nothing.
        let as_it_is = matches!(column.family, Family::Text | Family::Binary);
        match self.engine {
            DatabaseEngine::Postgres | DatabaseEngine::SqlServer if !as_it_is => {
                format!("CAST({mark} AS {})", column.info.type_name)
            }
            _ => mark,
        }
    }
}

pub(super) fn mark(engine: DatabaseEngine, number: usize) -> String {
    match engine {
        DatabaseEngine::Postgres => format!("${number}"),
        DatabaseEngine::MySql => "?".into(),
        DatabaseEngine::SqlServer => format!("@P{number}"),
    }
}

pub(super) fn quoted(engine: DatabaseEngine, name: &str) -> Result<String, Problem> {
    engine.quoted(name).ok_or_else(|| {
        Problem::new(
            ProblemKind::Settings,
            format!("“{name}” cannot be the name of a table or a field."),
        )
    })
}

/// The table with its schema.
pub(super) fn place(engine: DatabaseEngine, table: &Table) -> Result<String, Problem> {
    let name = quoted(engine, &table.name)?;
    if table.schema.is_empty() {
        return Ok(name);
    }
    Ok(format!("{}.{name}", quoted(engine, &table.schema)?))
}

pub(super) fn find<'a>(columns: &'a [Column], name: &str) -> Option<&'a Column> {
    columns.iter().find(|column| column.info.name == name)
}

/// Everything of a row, in a form the reader understands.
pub(super) fn selected(engine: DatabaseEngine, columns: &[Column]) -> Result<String, Problem> {
    let mut parts = Vec::new();
    for column in columns {
        let name = quoted(engine, &column.info.name)?;
        parts.push(match (engine, column.family) {
            (DatabaseEngine::Postgres, Family::Other) => format!("{name}::text AS {name}"),
            (DatabaseEngine::Postgres, Family::Binary) => format!(
                "CASE WHEN octet_length({name}) > {SHOWN_BYTES} THEN '(' || \
                 ceil(octet_length({name}) / 1024.0)::text || ' KB of data)' \
                 ELSE '0x' || encode({name}, 'hex') END AS {name}"
            ),
            (DatabaseEngine::MySql, Family::Other) => {
                format!("CONVERT({name} USING utf8mb4) AS {name}")
            }
            (DatabaseEngine::MySql, Family::Binary) => format!(
                "CASE WHEN LENGTH({name}) > {SHOWN_BYTES} THEN CONCAT('(', \
                 CEIL(LENGTH({name}) / 1024), ' KB of data)') \
                 ELSE CONCAT('0x', LOWER(HEX({name}))) END AS {name}"
            ),
            (DatabaseEngine::SqlServer, Family::Binary) => format!(
                "CASE WHEN DATALENGTH({name}) > {SHOWN_BYTES} THEN CONCAT('(', \
                 CEILING(DATALENGTH({name}) / 1024.0), ' KB of data)') \
                 ELSE LOWER(CONVERT(varchar(max), CAST({name} AS varbinary(max)), 1)) END \
                 AS {name}"
            ),
            // These three only know how to write themselves.
            (DatabaseEngine::SqlServer, Family::Other)
                if ["geography", "geometry", "hierarchyid"]
                    .contains(&column.info.type_name.as_str()) =>
            {
                format!("{name}.ToString() AS {name}")
            }
            (DatabaseEngine::SqlServer, Family::Other) => {
                format!("CAST({name} AS nvarchar(max)) AS {name}")
            }
            (DatabaseEngine::SqlServer, Family::Number)
                if column.info.type_name.ends_with("money") =>
            {
                format!("CAST({name} AS decimal(19, 4)) AS {name}")
            }
            _ => name,
        });
    }
    Ok(parts.join(", "))
}

/// The text of a column, to look for something in it.
fn as_text(engine: DatabaseEngine, column: &Column) -> Option<String> {
    let name = engine.quoted(&column.info.name)?;
    let date = matches!(
        column.family,
        Family::Date | Family::Moment | Family::Instant
    );
    let plain = matches!(
        column.family,
        Family::Text | Family::Number | Family::Uuid | Family::Time
    );
    if !date && !plain {
        return None;
    }
    Some(match engine {
        DatabaseEngine::Postgres => format!("{name}::text"),
        DatabaseEngine::MySql => format!("CONVERT({name} USING utf8mb4)"),
        DatabaseEngine::SqlServer if date => format!("CONVERT(nvarchar(40), {name}, 126)"),
        DatabaseEngine::SqlServer => format!("CAST({name} AS nvarchar(max))"),
    })
}

/// Whether a text has another one in it, without regard to capitals. Not LIKE,
/// where `%` and `_` in the wanted text would mean something.
fn has_text(statement: &mut Statement, place: &str, wanted: &str) -> String {
    let mark = statement.bind(Param::Text(wanted.to_lowercase()));
    match statement.engine {
        DatabaseEngine::Postgres => format!("strpos(lower({place}), {mark}::text) > 0"),
        DatabaseEngine::MySql => format!("LOCATE({mark}, LOWER({place})) > 0"),
        DatabaseEngine::SqlServer => format!("CHARINDEX({mark}, LOWER({place})) > 0"),
    }
}

/// The part after `FROM`. `None` when the server would not give exactly the
/// rows the formula means.
pub(super) fn chosen(
    statement: &mut Statement,
    columns: &[Column],
    ask: &Ask,
) -> Result<Option<()>, Problem> {
    let mut parts = Vec::new();
    let wanted = ask.search.trim();
    if !wanted.is_empty() {
        let places: Vec<String> = columns
            .iter()
            .filter(|column| ask.fields.is_empty() || ask.fields.contains(&column.info.name))
            .filter_map(|column| as_text(statement.engine, column))
            .collect();
        let found: Vec<String> = places
            .iter()
            .map(|place| has_text(statement, place, wanted))
            .collect();
        parts.push(if found.is_empty() {
            "1 = 0".to_string()
        } else {
            format!("({})", found.join(" OR "))
        });
    }
    if let Some(condition) = &ask.condition {
        match test(statement, columns, condition)? {
            Some(text) => parts.push(text),
            None => return Ok(None),
        }
    }
    if !parts.is_empty() {
        statement.push(" WHERE ");
        statement.push(&parts.join(" AND "));
    }
    Ok(Some(()))
}

/// A condition in SQL that is always true or false and never unknown, so that
/// its opposite is right as well.
fn test(
    statement: &mut Statement,
    columns: &[Column],
    condition: &Condition,
) -> Result<Option<String>, Problem> {
    let engine = statement.engine;
    let mut join = |parts: &[Condition], word: &str, empty: &str| {
        let mut texts = Vec::new();
        for part in parts {
            match test(statement, columns, part)? {
                Some(text) => texts.push(text),
                None => return Ok(None),
            }
        }
        Ok(Some(if texts.is_empty() {
            empty.to_string()
        } else {
            format!("({})", texts.join(word))
        }))
    };
    match condition {
        Condition::Always(yes) => Ok(Some(if *yes { "1 = 1" } else { "1 = 0" }.into())),
        Condition::All(parts) => join(parts, " AND ", "1 = 1"),
        Condition::Any(parts) => join(parts, " OR ", "1 = 0"),
        Condition::Not(part) => {
            Ok(test(statement, columns, part)?.map(|text| format!("(NOT {text})")))
        }
        Condition::Contains { field, text } => {
            let Some(column) = find(columns, field) else {
                return Ok(None);
            };
            // Numbers and dates look different in the application.
            if column.family != Family::Text {
                return Ok(None);
            }
            if text.is_empty() {
                return Ok(Some("1 = 1".into()));
            }
            let place = as_text(engine, column).unwrap_or_default();
            let name = quoted(engine, field)?;
            let found = has_text(statement, &place, text);
            Ok(Some(format!("({name} IS NOT NULL AND {found})")))
        }
        Condition::Is {
            field,
            compare,
            value,
        } => {
            let Some(column) = find(columns, field) else {
                return Ok(None);
            };
            compared(statement, column, *compare, value)
        }
    }
}

fn compared(
    statement: &mut Statement,
    column: &Column,
    compare: Compare,
    value: &Value,
) -> Result<Option<String>, Problem> {
    let engine = statement.engine;
    let name = quoted(engine, &column.info.name)?;
    let sign = match compare {
        Compare::Equal => "=",
        Compare::Less => "<",
        Compare::LessOrEqual => "<=",
        Compare::Greater => ">",
        Compare::GreaterOrEqual => ">=",
    };
    let below = matches!(compare, Compare::Less | Compare::LessOrEqual);
    // Without a value counts as an empty text, and in an order as 0.
    if value.is_empty() {
        if compare != Compare::Equal {
            return Ok(None);
        }
        return Ok(match column.family {
            Family::Text if engine == DatabaseEngine::SqlServer => {
                Some(format!("({name} IS NULL OR DATALENGTH({name}) = 0)"))
            }
            Family::Text => Some(format!("({name} IS NULL OR {name} = '')")),
            Family::Number
            | Family::Bool
            | Family::Date
            | Family::Moment
            | Family::Instant
            | Family::Uuid
            | Family::Time => Some(format!("({name} IS NULL)")),
            _ => None,
        });
    }
    Ok(match (column.family, value) {
        (Family::Number, Value::Number(number)) => {
            let zero = match compare {
                Compare::Less => 0.0 < *number,
                Compare::LessOrEqual => 0.0 <= *number,
                Compare::Greater => 0.0 > *number,
                Compare::GreaterOrEqual => 0.0 >= *number,
                Compare::Equal => false,
            };
            let mark = statement.bind(Param::number(*number));
            let mark = match engine {
                // Else a whole column would turn 2.5 into 3 or refuse it.
                DatabaseEngine::Postgres => format!("CAST({mark} AS numeric)"),
                _ => mark,
            };
            let place = match engine {
                DatabaseEngine::Postgres => format!("{name}::numeric"),
                _ => name.clone(),
            };
            Some(if zero {
                format!("({name} IS NULL OR {place} {sign} {mark})")
            } else {
                format!("({name} IS NOT NULL AND {place} {sign} {mark})")
            })
        }
        (Family::Bool, Value::Bool(yes)) if compare == Compare::Equal => {
            let mark = statement.bind_for(column, Param::Bool(*yes));
            Some(format!("({name} IS NOT NULL AND {name} = {mark})"))
        }
        (Family::Text, Value::Text(text)) if compare == Compare::Equal => {
            let mark = statement.bind(Param::Text(text.to_lowercase()));
            Some(match engine {
                DatabaseEngine::Postgres => {
                    format!("({name} IS NOT NULL AND lower({name}::text) = {mark}::text)")
                }
                // The usual order of these two takes e and é for the same.
                DatabaseEngine::MySql => format!(
                    "({name} IS NOT NULL AND CAST(LOWER(CONVERT({name} USING utf8mb4)) AS BINARY) \
                     = CAST({mark} AS BINARY))"
                ),
                DatabaseEngine::SqlServer => format!(
                    "({name} IS NOT NULL AND LOWER(CAST({name} AS nvarchar(max))) \
                     COLLATE Latin1_General_100_BIN2 = {mark})"
                ),
            })
        }
        (Family::Date | Family::Moment | Family::Instant, Value::Text(text)) => {
            let text = text.trim();
            if !is_date(text) {
                return Ok(None);
            }
            let day = text.len() == 10;
            // They are compared as they are written: `2026-01-02T00:00:00`
            // comes after `2026-01-02`, and a day is never the same as a time.
            let (sign, text) = match (column.family, day) {
                (Family::Date, true) => (sign, text.to_string()),
                (Family::Date, false) => return Ok(None),
                (_, true) => match compare {
                    Compare::Equal => return Ok(Some("1 = 0".into())),
                    Compare::Less | Compare::LessOrEqual => ("<", format!("{text}T00:00:00")),
                    _ => (">=", format!("{text}T00:00:00")),
                },
                (_, false) if text.len() == 19 && text.as_bytes()[10] == b'T' => {
                    (sign, text.to_string())
                }
                _ => return Ok(None),
            };
            let value = Param::of(&Value::from(text), column.family, engine, &column.info.name)?;
            let mark = statement.bind_for(column, value);
            Some(if below {
                format!("({name} IS NULL OR {name} {sign} {mark})")
            } else {
                format!("({name} IS NOT NULL AND {name} {sign} {mark})")
            })
        }
        _ => None,
    })
}

/// The order of the rows. Always the same one, so that no row is on two pages
/// or on none. `None` when the server has no order for the field.
pub(super) fn order(
    engine: DatabaseEngine,
    columns: &[Column],
    ask: &Ask,
) -> Result<Option<String>, Problem> {
    let sortable = |column: &Column| {
        matches!(
            column.family,
            Family::Text
                | Family::Number
                | Family::Bool
                | Family::Date
                | Family::Moment
                | Family::Instant
                | Family::Time
                | Family::Uuid
        ) && !matches!(column.info.type_name.as_str(), "text" | "ntext")
            || engine != DatabaseEngine::SqlServer && column.family == Family::Text
    };
    let mut parts: Vec<String> = Vec::new();
    if let Some((field, descending)) = &ask.sort {
        let Some(column) = find(columns, field).filter(|column| sortable(column)) else {
            return Ok(None);
        };
        let name = quoted(engine, field)?;
        let way = if *descending { " DESC" } else { "" };
        // Rows without a value stay at the end either way.
        parts.push(match engine {
            DatabaseEngine::Postgres => format!("{name}{way} NULLS LAST"),
            DatabaseEngine::MySql if !column.info.required => {
                format!("{name} IS NULL, {name}{way}")
            }
            DatabaseEngine::SqlServer if !column.info.required => {
                format!("CASE WHEN {name} IS NULL THEN 1 ELSE 0 END, {name}{way}")
            }
            _ => format!("{name}{way}"),
        });
    }
    let sorted = ask.sort.as_ref().map(|(field, _)| field.as_str());
    let rest: Vec<&Column> = match columns.iter().find(|column| column.info.is_key) {
        Some(key) => vec![key],
        None => columns.iter().filter(|column| sortable(column)).collect(),
    };
    for column in rest {
        if sorted != Some(column.info.name.as_str()) {
            parts.push(quoted(engine, &column.info.name)?);
        }
    }
    Ok(Some(if parts.is_empty() {
        match engine {
            DatabaseEngine::SqlServer => " ORDER BY (SELECT NULL)".into(),
            _ => String::new(),
        }
    } else {
        format!(" ORDER BY {}", parts.join(", "))
    }))
}

/// Which part of the rows.
pub(super) fn part(engine: DatabaseEngine, offset: usize, limit: usize) -> String {
    match engine {
        DatabaseEngine::SqlServer => {
            format!(" OFFSET {offset} ROWS FETCH NEXT {limit} ROWS ONLY")
        }
        _ => format!(" LIMIT {limit} OFFSET {offset}"),
    }
}
