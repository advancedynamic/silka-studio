//! Tables on this computer, in one SQLite file in the data folder of the user.
//!
//! Values always go in as parameters. Names cannot, so they are checked with
//! `is_table_name` first and are only ever those of the project.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use rusqlite::types::{Value as Sql, ValueRef};
use rusqlite::{params_from_iter, Connection, OptionalExtension};
use studio_model::source::is_table_name;
use studio_model::{DataSource, Record, SourceKind, Value, VariableKind};

const FILE: &str = "data.sqlite";

/// The number of a row. SQLite also knows it as `rowid`, but a project may have
/// a field of that name; no name in a project starts with `_`.
const NUMBER: &str = "_rowid_";

/// The database of an application. Shared by the threads that work on it.
pub(crate) struct Database {
    folder: Option<PathBuf>,
    connection: Mutex<Option<Connection>>,
    /// Counts the changes in the order they were made.
    made: AtomicU64,
}

/// What [`Database::work`] did.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Worked {
    /// The record the change is about; empty after a removal.
    pub record: Value,
    pub rows: Vec<Value>,
    /// Larger for later rows. Threads may tell their results in another order
    /// than they did the work.
    pub order: u64,
}

/// What a table looks like, checked.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Shape {
    title: String,
    table: String,
    key: String,
    fields: Vec<Column>,
}

#[derive(Debug, Clone, PartialEq)]
struct Column {
    name: String,
    title: String,
    kind: VariableKind,
    required: bool,
}

/// One change of a table.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Change {
    /// Only reads.
    None,
    Create(Record),
    Update(Value, Record),
    Delete(Value),
}

impl Shape {
    pub fn of(source: &DataSource) -> Result<Self, String> {
        let SourceKind::Table(table) = &source.kind else {
            return Err(format!("“{}” is not a table.", source.name));
        };
        let names = std::iter::once(&table.table)
            .chain([&source.key_field])
            .chain(source.fields.iter().map(|field| &field.name));
        for name in names {
            if !is_table_name(name) {
                return Err(format!(
                    "“{name}” cannot be a name in the table “{}”. Use small letters, digits and _.",
                    source.name
                ));
            }
        }
        let fields: Vec<Column> = source
            .fields
            .iter()
            .filter(|field| field.name != source.key_field)
            .map(|field| Column {
                name: field.name.clone(),
                title: if field.title.is_empty() {
                    field.name.clone()
                } else {
                    field.title.clone()
                },
                kind: field.kind,
                required: field.required,
            })
            .collect();
        for (index, field) in fields.iter().enumerate() {
            if fields[..index].iter().any(|other| other.name == field.name) {
                return Err(format!(
                    "The table has two fields with the name “{}”.",
                    field.name
                ));
            }
        }
        Ok(Self {
            title: source.name.clone(),
            table: table.table.clone(),
            key: source.key_field.clone(),
            fields,
        })
    }

    /// The columns that are given, in the order of the table.
    fn values(&self, record: &Record, all: bool) -> Result<Vec<(&Column, Sql)>, String> {
        for name in record.keys() {
            if *name != self.key && !self.fields.iter().any(|field| field.name == *name) {
                return Err(format!("“{}” has no field “{name}”.", self.title));
            }
        }
        let mut values = Vec::new();
        for field in &self.fields {
            let given = record.get(&field.name);
            if field.required && given.map_or(all, Value::is_empty) {
                return Err(format!("“{}” may not be empty.", field.title));
            }
            if let Some(value) = given {
                values.push((field, to_sql(value, field)?));
            }
        }
        Ok(values)
    }
}

fn to_sql(value: &Value, field: &Column) -> Result<Sql, String> {
    if matches!(value, Value::Empty) {
        return Ok(Sql::Null);
    }
    let wrong = |wanted: &str| format!("“{}” must be {wanted}.", field.title);
    Ok(match field.kind {
        VariableKind::Text => Sql::Text(value.to_text()),
        VariableKind::Date => {
            let text = value.to_text();
            if text.is_empty() {
                Sql::Null
            } else if studio_model::formula::is_date(&text) {
                Sql::Text(text)
            } else {
                return Err(wrong("a date"));
            }
        }
        VariableKind::Number => match value {
            Value::Text(text) if text.trim().is_empty() => Sql::Null,
            Value::Number(number) => Sql::Real(*number),
            Value::Bool(yes) => Sql::Real(f64::from(u8::from(*yes))),
            Value::Text(text) => Sql::Real(
                text.trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|number| number.is_finite())
                    .ok_or_else(|| wrong("a number"))?,
            ),
            _ => return Err(wrong("a number")),
        },
        VariableKind::YesNo => Sql::Integer(i64::from(studio_model::formula::truthy(value))),
        VariableKind::List | VariableKind::Record => Sql::Text(value.to_json().to_string()),
    })
}

fn from_sql(value: ValueRef<'_>, kind: VariableKind) -> Value {
    let value = match value {
        ValueRef::Null | ValueRef::Blob(_) => return Value::Empty,
        ValueRef::Integer(number) => Value::Number(number as f64),
        ValueRef::Real(number) => Value::Number(number),
        ValueRef::Text(text) => Value::Text(String::from_utf8_lossy(text).into_owned()),
    };
    // A field may have had another kind when the row was written.
    match (kind, value) {
        (VariableKind::YesNo, Value::Number(number)) => Value::Bool(number != 0.0),
        (VariableKind::Number, Value::Text(text)) => {
            text.trim().parse().map_or(Value::Text(text), Value::Number)
        }
        (VariableKind::Text | VariableKind::Date, value) => Value::Text(value.to_text()),
        (VariableKind::List | VariableKind::Record, Value::Text(text)) => {
            serde_json::from_str(&text).map_or(Value::Text(text), Value::from_json)
        }
        (_, value) => value,
    }
}

impl Database {
    /// In a folder, or only in memory.
    pub fn new(folder: Option<PathBuf>) -> Self {
        Self {
            folder,
            connection: Mutex::new(None),
            made: AtomicU64::new(0),
        }
    }

    /// Makes one change and gives the record it is about and all rows after it.
    pub fn work(&self, shape: &Shape, change: Change) -> Result<Worked, String> {
        let mut guard = self.open()?;
        let connection = guard.as_mut().ok_or("The data cannot be opened.")?;
        let failed = |error: rusqlite::Error| explain(&shape.title, &error);
        let old_key = prepare(connection, shape).map_err(failed)?;
        // Writing to it would give the row another number.
        if let Some(field) = shape.fields.iter().find(|field| field.name == old_key) {
            return Err(format!(
                "“{}” cannot have a field “{}”: it was the key of this table before. Choose \
                 another name for the field.",
                shape.title, field.name
            ));
        }
        let work = connection.transaction().map_err(failed)?;
        let table = &shape.table;
        let key = match change {
            Change::None => None,
            Change::Create(record) => {
                let values = shape.values(&record, true)?;
                let names: Vec<String> = values
                    .iter()
                    .map(|(field, _)| format!("\"{}\"", field.name))
                    .collect();
                let places: Vec<String> = (1..=values.len())
                    .map(|index| format!("?{index}"))
                    .collect();
                let sql = if values.is_empty() {
                    format!("INSERT INTO \"{table}\" DEFAULT VALUES")
                } else {
                    format!(
                        "INSERT INTO \"{table}\" ({}) VALUES ({})",
                        names.join(", "),
                        places.join(", ")
                    )
                };
                work.execute(
                    &sql,
                    params_from_iter(values.into_iter().map(|(_, value)| value)),
                )
                .map_err(failed)?;
                Some(work.last_insert_rowid())
            }
            Change::Update(key, record) => {
                let key = row_key(shape, &key)?;
                let values = shape.values(&record, false)?;
                let set: Vec<String> = values
                    .iter()
                    .enumerate()
                    .map(|(index, (field, _))| format!("\"{}\" = ?{}", field.name, index + 2))
                    .collect();
                let changed = if set.is_empty() {
                    exists(&work, table, key).map_err(failed)?
                } else {
                    let set = set.join(", ");
                    let sql = format!("UPDATE \"{table}\" SET {set} WHERE {NUMBER} = ?1");
                    let values = std::iter::once(Sql::Integer(key))
                        .chain(values.into_iter().map(|(_, value)| value));
                    work.execute(&sql, params_from_iter(values))
                        .map_err(failed)?
                        > 0
                };
                if !changed {
                    return Err(gone(shape));
                }
                Some(key)
            }
            Change::Delete(key) => {
                let key = row_key(shape, &key)?;
                let sql = format!("DELETE FROM \"{table}\" WHERE {NUMBER} = ?1");
                if work.execute(&sql, [key]).map_err(failed)? == 0 {
                    return Err(gone(shape));
                }
                None
            }
        };
        let rows = read(&work, shape).map_err(failed)?;
        work.commit().map_err(failed)?;
        let record = key
            .and_then(|key| {
                let key = Value::Number(key as f64);
                rows.iter().find(|row| row.field(&shape.key) == Some(&key))
            })
            .cloned()
            .unwrap_or_default();
        Ok(Worked {
            record,
            rows,
            order: self.made.fetch_add(1, Ordering::Relaxed) + 1,
        })
    }

    fn open(&self) -> Result<MutexGuard<'_, Option<Connection>>, String> {
        // A thread that panicked in a transaction has rolled it back.
        let mut guard = self
            .connection
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.is_none() {
            let failed = |why: &dyn std::fmt::Display| {
                format!("The data of this application cannot be opened: {why}.")
            };
            let connection = match &self.folder {
                Some(folder) => {
                    studio_model::store::private_folder(folder).map_err(|error| failed(&error))?;
                    Connection::open(folder.join(FILE)).map_err(|error| failed(&error))?
                }
                None => Connection::open_in_memory().map_err(|error| failed(&error))?,
            };
            // The same application may be open twice.
            connection
                .busy_timeout(Duration::from_secs(5))
                .map_err(|error| failed(&error))?;
            *guard = Some(connection);
        }
        Ok(guard)
    }
}

/// Creates the table, or adds the fields that are new in the project. Nothing
/// is ever removed: an older version of the project can still read its data.
/// Gives the name of the key in the file.
fn prepare(connection: &Connection, shape: &Shape) -> rusqlite::Result<String> {
    let table = &shape.table;
    let there: Vec<(String, bool)> = connection
        .prepare_cached("SELECT name, pk > 0 FROM pragma_table_info(?1)")?
        .query_map([table], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let column = |field: &Column| {
        let kind = match field.kind {
            VariableKind::Number => "REAL",
            VariableKind::YesNo => "INTEGER",
            _ => "TEXT",
        };
        format!("\"{}\" {kind}", field.name)
    };
    if there.is_empty() {
        let mut columns = vec![format!(
            "\"{}\" INTEGER PRIMARY KEY AUTOINCREMENT",
            shape.key
        )];
        columns.extend(shape.fields.iter().map(column));
        connection.execute(
            &format!(
                "CREATE TABLE IF NOT EXISTS \"{table}\" ({})",
                columns.join(", ")
            ),
            [],
        )?;
        return Ok(shape.key.clone());
    }
    for field in &shape.fields {
        if !there.iter().any(|(name, _)| *name == field.name) {
            connection.execute(
                &format!("ALTER TABLE \"{table}\" ADD COLUMN {}", column(field)),
                [],
            )?;
        }
    }
    let key = there.into_iter().find(|(_, is_key)| *is_key);
    Ok(key.map_or(String::new(), |(name, _)| name))
}

/// The number of the row is read as such and not by the name of the key, so
/// the key can get another name in the project.
fn read(connection: &Connection, shape: &Shape) -> rusqlite::Result<Vec<Value>> {
    let names: String = shape
        .fields
        .iter()
        .map(|field| format!(", \"{}\"", field.name))
        .collect();
    let sql = format!(
        "SELECT {NUMBER}{names} FROM \"{}\" ORDER BY {NUMBER}",
        shape.table
    );
    let mut statement = connection.prepare(&sql)?;
    let mut rows = statement.query([])?;
    let mut found = Vec::new();
    while let Some(row) = rows.next()? {
        let mut record = Record::new();
        for (index, field) in shape.fields.iter().enumerate() {
            let value = from_sql(row.get_ref(index + 1)?, field.kind);
            record.insert(field.name.clone(), value);
        }
        let key: i64 = row.get(0)?;
        record.insert(shape.key.clone(), Value::Number(key as f64));
        found.push(Value::Record(record));
    }
    Ok(found)
}

fn exists(connection: &Connection, table: &str, key: i64) -> rusqlite::Result<bool> {
    connection
        .query_row(
            &format!("SELECT 1 FROM \"{table}\" WHERE {NUMBER} = ?1"),
            [key],
            |_| Ok(()),
        )
        .optional()
        .map(|found| found.is_some())
}

fn row_key(shape: &Shape, key: &Value) -> Result<i64, String> {
    if key.is_empty() {
        return Err(format!("Choose a row of “{}” first.", shape.title));
    }
    let number = match key {
        Value::Number(number) => Some(*number),
        Value::Text(text) => text.trim().parse().ok(),
        _ => None,
    };
    number
        .filter(|number| number.fract() == 0.0 && number.abs() < 9e15)
        .map(|number| number as i64)
        .ok_or_else(|| gone(shape))
}

fn gone(shape: &Shape) -> String {
    format!("This row of “{}” does not exist any more.", shape.title)
}

fn explain(title: &str, error: &rusqlite::Error) -> String {
    use rusqlite::ErrorCode as Code;
    let why = match error.sqlite_error_code() {
        Some(Code::DatabaseBusy | Code::DatabaseLocked) => {
            "another program is using it. Try again in a moment"
        }
        Some(Code::DiskFull) => "the disk is full",
        Some(Code::ReadOnly | Code::PermissionDenied | Code::CannotOpen) => {
            "this program may not write there"
        }
        Some(Code::DatabaseCorrupt | Code::NotADatabase) => "its file is damaged",
        _ => "the database refused it",
    };
    format!("“{title}” cannot be used: {why}.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use studio_model::source::TableSource;
    use studio_model::Field;

    fn source(fields: Vec<Field>) -> DataSource {
        let mut source = DataSource::new(
            "people",
            SourceKind::Table(TableSource {
                table: "people".into(),
                ..TableSource::default()
            }),
        );
        source.fields = fields;
        source
    }

    fn every_kind() -> Vec<Field> {
        vec![
            Field::new("name", "Name", VariableKind::Text).required(),
            Field::new("age", "Age", VariableKind::Number),
            Field::new("active", "", VariableKind::YesNo),
            Field::new("born", "Born", VariableKind::Date),
            Field::new("tags", "", VariableKind::List),
            Field::new("home", "", VariableKind::Record),
        ]
    }

    impl Database {
        fn done(&self, shape: &Shape, change: Change) -> (Value, Vec<Value>) {
            let worked = self.work(shape, change).unwrap();
            (worked.record, worked.rows)
        }
    }

    fn record(json: serde_json::Value) -> Record {
        Value::from_json(json).as_record().unwrap().clone()
    }

    #[test]
    fn every_kind_of_value_comes_back_as_it_went_in() {
        let base = Database::new(None);
        let shape = Shape::of(&source(every_kind())).unwrap();
        let given = record(serde_json::json!({
            "name": "O'Brien \"x\"); DROP TABLE people;--", "age": 41.5, "active": true,
            "born": "1984-02-29", "tags": ["a", 1], "home": {"city": "Oslo"}
        }));
        let (new, rows) = base.done(&shape, Change::Create(given.clone()));
        assert_eq!(rows, std::slice::from_ref(&new));
        let mut expected = given;
        expected.insert("id".into(), 1.into());
        assert_eq!(new, Value::Record(expected));

        let (_, rows) = base.done(
            &shape,
            Change::Create(record(serde_json::json!({"name": "B"}))),
        );
        assert_eq!(rows[1].field("age"), Some(&Value::Empty));
        assert_eq!(rows[1].field("id"), Some(&Value::Number(2.0)));
    }

    #[test]
    fn changing_and_removing() {
        let base = Database::new(None);
        let shape = Shape::of(&source(every_kind())).unwrap();
        let add = |name: &str| Change::Create([("name".to_string(), name.into())].into());
        base.done(&shape, add("A"));
        base.done(&shape, add("B"));
        let change = Change::Update("2".into(), [("age".to_string(), "7".into())].into());
        let (row, _) = base.done(&shape, change);
        assert_eq!(row.field("age"), Some(&Value::Number(7.0)));
        assert_eq!(row.field("name"), Some(&Value::text("B")));
        let (_, rows) = base.done(&shape, Change::Delete(2.into()));
        assert_eq!(rows.len(), 1);
        // The number of a removed row is not given out again.
        let (row, _) = base.done(&shape, add("C"));
        assert_eq!(row.field("id"), Some(&Value::Number(3.0)));

        let error = |change| base.work(&shape, change).unwrap_err();
        assert!(error(Change::Delete(2.into())).contains("does not exist any more"));
        assert!(error(Change::Delete(Value::Empty)).contains("Choose a row"));
        assert!(error(Change::Update(
            1.into(),
            [("name".into(), "".into())].into()
        ))
        .contains("“Name” may not be empty"));
        assert!(error(Change::Create(Record::new())).contains("“Name” may not be empty"));
        assert!(error(Change::Update(
            1.into(),
            [("nmae".into(), "x".into())].into()
        ))
        .contains("no field “nmae”"));
        assert!(error(Change::Update(
            1.into(),
            [("age".into(), "old".into())].into()
        ))
        .contains("“Age” must be a number"));
    }

    #[test]
    fn a_new_field_is_added_to_the_table_that_is_there() {
        let folder = std::env::temp_dir().join(format!("studio-runtime-{}", std::process::id()));
        let name = || Field::new("name", "Name", VariableKind::Text);
        let first = Shape::of(&source(vec![name()])).unwrap();
        let base = Database::new(Some(folder.clone()));
        base.done(
            &first,
            Change::Create([("name".to_string(), "A".into())].into()),
        );
        drop(base);

        let later = vec![name(), Field::new("city", "City", VariableKind::Text)];
        let base = Database::new(Some(folder.clone()));
        let (_, rows) = base.done(&Shape::of(&source(later)).unwrap(), Change::None);
        assert_eq!(rows[0].field("name"), Some(&Value::text("A")));
        assert_eq!(rows[0].field("city"), Some(&Value::Empty));
        // And back again: the older project still reads its fields.
        assert_eq!(base.done(&first, Change::None).1.len(), 1);
        drop(base);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn names_with_a_meaning_for_the_database_are_ordinary_fields() {
        let base = Database::new(None);
        let names = ["rowid", "oid", "select", "order", "index", "table", "null"];
        let fields = names.map(|name| Field::new(name, "", VariableKind::Text));
        let shape = Shape::of(&source(fields.to_vec())).unwrap();
        let given: Record = names.map(|name| (name.to_string(), name.into())).into();
        let (row, _) = base.done(&shape, Change::Create(given.clone()));
        assert_eq!(row.field("id"), Some(&Value::Number(1.0)));
        for name in names {
            assert_eq!(row.field(name), Some(&Value::text(name)));
        }
        let change = Change::Update(1.into(), [("rowid".to_string(), "7".into())].into());
        assert_eq!(
            base.done(&shape, change).0.field("rowid"),
            Some(&"7".into())
        );
        assert!(base.done(&shape, Change::Delete(1.into())).1.is_empty());
    }

    #[test]
    fn the_key_can_get_another_name() {
        let base = Database::new(None);
        let name = || Field::new("name", "Name", VariableKind::Text);
        let mut people = source(vec![name()]);
        let add = Change::Create([("name".to_string(), "A".into())].into());
        base.done(&Shape::of(&people).unwrap(), add);
        people.key_field = "number".into();
        let (_, rows) = base.done(&Shape::of(&people).unwrap(), Change::None);
        assert_eq!(rows[0].field("number"), Some(&Value::Number(1.0)));
        // The old name still is the number of the row in the file.
        people
            .fields
            .push(Field::new("id", "Id", VariableKind::Text));
        let error = base.work(&Shape::of(&people).unwrap(), Change::None);
        assert!(error.unwrap_err().contains("Choose another name"));
    }

    #[test]
    fn a_name_that_is_not_checked_never_reaches_sql() {
        for name in ["na\"me", "Name", "sqlite_x", "a b", ""] {
            let bad = source(vec![Field::new(name, "", VariableKind::Text)]);
            assert!(Shape::of(&bad).is_err(), "{name}");
        }
        let mut bad = source(Vec::new());
        bad.key_field = "id; --".into();
        assert!(Shape::of(&bad).is_err());
    }
}
