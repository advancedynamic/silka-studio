//! Tables in a small database file on this computer.
//!
//! The names of tables and columns come only from the constants in `data`;
//! everything a person types is passed as a parameter.

use std::path::Path;
use std::time::Duration;

use rusqlite::types::{Value as Sql, ValueRef};
use rusqlite::{params_from_iter, Connection, Row};

use super::formula::{Error, Result, Value};

/// How a column is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    Number,
    /// 1 or 0.
    YesNo,
    /// A list or a record, as JSON.
    Json,
}

/// The number of a row. SQLite also knows it as `rowid`, but a table may have a
/// column of that name; no name in `data` starts with `_`. The key can so get
/// another name without losing the rows.
const NUMBER: &str = "_rowid_";

pub struct Table {
    pub name: &'static str,
    /// Filled by the database with 1, 2, 3 and so on.
    pub key: &'static str,
    pub columns: &'static [(&'static str, Kind)],
    /// The columns that may not be empty.
    pub required: &'static [&'static str],
}

impl Table {
    pub fn list(&self, file: &Path) -> Result<Vec<Value>> {
        let database = self.open(file)?;
        let sql = format!("{} ORDER BY {NUMBER}", self.select());
        let mut statement = database.prepare(&sql).map_err(failed)?;
        let rows = statement
            .query_map([], |row| self.record(row))
            .map_err(failed)?;
        rows.collect::<rusqlite::Result<_>>().map_err(failed)
    }

    pub fn create(&self, file: &Path, record: &Value) -> Result<Value> {
        self.check(record, true)?;
        let database = self.open(file)?;
        let (names, values) = self.columns_of(record)?;
        let sql = if names.is_empty() {
            format!("INSERT INTO \"{}\" DEFAULT VALUES", self.name)
        } else {
            format!(
                "INSERT INTO \"{}\" (\"{}\") VALUES ({})",
                self.name,
                names.join("\", \""),
                vec!["?"; names.len()].join(", ")
            )
        };
        database
            .execute(&sql, params_from_iter(values))
            .map_err(failed)?;
        self.find(&database, Sql::Integer(database.last_insert_rowid()))
    }

    pub fn update(&self, file: &Path, key: &Value, changes: &Value) -> Result<Value> {
        self.check(changes, false)?;
        let database = self.open(file)?;
        let (names, mut values) = self.columns_of(changes)?;
        if !names.is_empty() {
            let sql = format!(
                "UPDATE \"{}\" SET \"{}\" = ? WHERE {NUMBER} = ?",
                self.name,
                names.join("\" = ?, \"")
            );
            values.push(to_sql(key));
            database
                .execute(&sql, params_from_iter(values))
                .map_err(failed)?;
        }
        self.find(&database, to_sql(key))
    }

    pub fn delete(&self, file: &Path, key: &Value) -> Result {
        let database = self.open(file)?;
        let sql = format!("DELETE FROM \"{}\" WHERE {NUMBER} = ?", self.name);
        match database.execute(&sql, [to_sql(key)]).map_err(failed)? {
            0 => Err(gone()),
            _ => Ok(()),
        }
    }

    /// Opens the database and makes sure the table has every column, also when
    /// an older version of the application created it.
    fn open(&self, file: &Path) -> Result<Connection> {
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder)
                .map_err(|error| Error(format!("The data folder cannot be used: {error}")))?;
        }
        let database = Connection::open(file).map_err(failed)?;
        database
            .busy_timeout(Duration::from_secs(5))
            .map_err(failed)?;
        let columns: String = self
            .columns
            .iter()
            .map(|(name, kind)| format!(", \"{name}\" {}", sql_type(*kind)))
            .collect();
        let sql = format!(
            "CREATE TABLE IF NOT EXISTS \"{}\" (\"{}\" INTEGER PRIMARY KEY AUTOINCREMENT{columns})",
            self.name, self.key
        );
        database.execute(&sql, []).map_err(failed)?;
        let there: Vec<(String, bool)> = database
            .prepare("SELECT name, pk > 0 FROM pragma_table_info(?)")
            .and_then(|mut statement| {
                statement
                    .query_map([self.name], |row| Ok((row.get(0)?, row.get(1)?)))?
                    .collect()
            })
            .map_err(failed)?;
        for (name, kind) in self.columns {
            if there
                .iter()
                .any(|(column, is_key)| column == name && *is_key)
            {
                // Writing to it would give the row another number.
                return Err(Error(format!(
                    "“{name}” was the key of this table before. Choose another name for the field."
                )));
            }
            if !there.iter().any(|(column, _)| column == name) {
                let kind = sql_type(*kind);
                let sql = format!("ALTER TABLE \"{}\" ADD COLUMN \"{name}\" {kind}", self.name);
                database.execute(&sql, []).map_err(failed)?;
            }
        }
        Ok(database)
    }

    /// `all`: a column that is not there counts as empty.
    fn check(&self, record: &Value, all: bool) -> Result {
        for name in self.required {
            if record.get(name).map_or(all, Value::is_empty) {
                return Err(Error(format!("“{name}” may not be empty.")));
            }
        }
        Ok(())
    }

    fn select(&self) -> String {
        let columns: String = self
            .columns
            .iter()
            .map(|(name, _)| format!(", \"{name}\""))
            .collect();
        format!("SELECT {NUMBER}{columns} FROM \"{}\"", self.name)
    }

    fn find(&self, database: &Connection, key: Sql) -> Result<Value> {
        let sql = format!("{} WHERE {NUMBER} = ?", self.select());
        match database.query_row(&sql, [key], |row| self.record(row)) {
            Err(rusqlite::Error::QueryReturnedNoRows) => Err(gone()),
            other => other.map_err(failed),
        }
    }

    fn record(&self, row: &Row<'_>) -> rusqlite::Result<Value> {
        let mut record = Value::record().with(self.key, from_sql(row.get_ref(0)?, Kind::Number));
        for (index, (name, kind)) in self.columns.iter().enumerate() {
            record = record.with(name, from_sql(row.get_ref(index + 1)?, *kind));
        }
        Ok(record)
    }

    fn columns_of(&self, record: &Value) -> Result<(Vec<&'static str>, Vec<Sql>)> {
        let mut names = Vec::new();
        let mut values = Vec::new();
        if let Value::Record(fields) = record {
            for (name, value) in fields {
                let column = self.columns.iter().find(|(column, _)| column == name);
                let Some((column, _)) = column else {
                    // The database fills the key by itself.
                    if name == self.key {
                        continue;
                    }
                    return Err(Error(format!("The table has no field called “{name}”.")));
                };
                names.push(*column);
                values.push(to_sql(value));
            }
        }
        Ok((names, values))
    }
}

fn sql_type(kind: Kind) -> &'static str {
    match kind {
        Kind::Text | Kind::Json => "TEXT",
        Kind::Number => "REAL",
        Kind::YesNo => "INTEGER",
    }
}

fn to_sql(value: &Value) -> Sql {
    match value {
        Value::Empty => Sql::Null,
        Value::Text(text) => Sql::Text(text.clone()),
        Value::Number(number) if number.fract() == 0.0 && number.abs() < 9e15 => {
            Sql::Integer(*number as i64)
        }
        Value::Number(number) => Sql::Real(*number),
        Value::Bool(value) => Sql::Integer(i64::from(*value)),
        Value::List(_) | Value::Record(_) => Sql::Text(value.to_json().to_string()),
    }
}

fn from_sql(value: ValueRef<'_>, kind: Kind) -> Value {
    match value {
        ValueRef::Null | ValueRef::Blob(_) => Value::Empty,
        ValueRef::Integer(number) if kind == Kind::YesNo => Value::Bool(number != 0),
        ValueRef::Integer(number) => Value::from(number),
        ValueRef::Real(number) => Value::Number(number),
        ValueRef::Text(text) => {
            let text = String::from_utf8_lossy(text).into_owned();
            match serde_json::from_str(&text) {
                Ok(json) if kind == Kind::Json => Value::from_json(json),
                _ => Value::Text(text),
            }
        }
    }
}

fn failed(error: rusqlite::Error) -> Error {
    Error(format!("The data on this computer cannot be used: {error}"))
}

fn gone() -> Error {
    Error("This record is no longer there.".into())
}
