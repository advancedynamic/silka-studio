//! The questions of a data source to its database.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use silka::core::task::Cancel;
use studio_model::formula::resolve_template;
use studio_model::{DataSource, DatabaseQuery, DatabaseSource, Record, Scope, Value};

use super::database::{self, Access, Ask, Database, Page, Problem, ProblemKind, Table};
use super::{Failure, Limits};

/// How long the server gets to answer while somebody still types.
const PAUSE: Duration = Duration::from_millis(250);

/// Waits until somebody probably stopped typing.
pub(crate) fn wait(cancel: &Cancel) {
    let start = std::time::Instant::now();
    while start.elapsed() < PAUSE && !cancel.is_cancelled() {
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// What a source asks its database.
#[derive(Clone)]
pub(crate) enum Question {
    /// Rows for a table on the screen, after a short pause when somebody is
    /// still typing.
    Rows {
        ask: Ask,
        pause: bool,
    },
    Query {
        sql: String,
        values: Vec<(String, Value)>,
        changes: bool,
    },
    Create(Record),
    Update(Value, Record),
    Delete(Value),
}

impl Question {
    /// What is asked, for somebody who watches. No value is in it.
    pub fn title(&self) -> &'static str {
        match self {
            Self::Rows { .. } => "Read",
            Self::Query { .. } => "Query",
            Self::Create(_) => "Add",
            Self::Update(..) => "Change",
            Self::Delete(_) => "Delete",
        }
    }

    /// Whether it can change data.
    pub fn changes(&self) -> bool {
        match self {
            Self::Rows { .. } => false,
            Self::Query { changes, .. } => *changes,
            _ => true,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Reply {
    pub page: Page,
    pub record: Value,
    /// The server cannot do it exactly as it is meant.
    pub not_there: bool,
}

/// A connection to the database of one source.
#[derive(Clone)]
pub(crate) struct Connection {
    database: Database,
    table: Table,
    read_only: bool,
}

pub(crate) fn connection(
    definition: &DataSource,
    source: &DatabaseSource,
    folder: &Path,
    login: (&str, &str),
    limits: Limits,
) -> Result<Connection, Failure> {
    let access =
        Access::of(source, folder, login.0, login.1).map_err(|p| failure(definition, &p))?;
    let limits = database::Limits {
        connect: limits.connect,
        request: limits.request,
        rows: limits.rows,
        ..database::Limits::default()
    };
    Ok(Connection {
        database: Database::new(access, limits),
        table: Table {
            schema: source.schema.trim().into(),
            name: source.table.trim().into(),
            key: definition.key_field.clone(),
        },
        read_only: source.read_only,
    })
}

impl Connection {
    pub fn ask(&self, question: &Question, cancel: &Cancel) -> Result<Reply, Problem> {
        let stopped = || cancel.is_cancelled();
        let stopped: database::Stopped = &stopped;
        if question.changes() && self.read_only {
            return Err(Problem::new(
                ProblemKind::ReadOnly,
                "This data can only be read here, not changed.",
            ));
        }
        let mut reply = Reply::default();
        match question {
            Question::Rows { ask, pause } => {
                if *pause {
                    wait(cancel);
                    if cancel.is_cancelled() {
                        return Err(Problem::new(ProblemKind::Stopped, "Stopped."));
                    }
                }
                match self.database.rows(&self.table, ask, stopped)? {
                    Some(page) => reply.page = page,
                    None => reply.not_there = true,
                }
            }
            Question::Query {
                sql,
                values,
                changes,
            } => reply.page = self.database.query(sql, values, *changes, stopped)?,
            Question::Create(record) => {
                let record = Value::Record(record.clone());
                reply.record = self.database.create(&self.table, &record, stopped)?;
            }
            Question::Update(key, record) => {
                let record = Value::Record(record.clone());
                reply.record = self.database.update(&self.table, key, &record, stopped)?;
            }
            Question::Delete(key) => self.database.delete(&self.table, key, stopped)?,
        }
        Ok(reply)
    }
}

/// Works out the values of a query while they are at hand.
pub(crate) fn question(query: &DatabaseQuery, scope: &dyn Scope) -> Result<Question, Failure> {
    let values = query
        .parameters
        .iter()
        .map(|parameter| {
            let value = resolve_template(&parameter.value, scope).map_err(|error| {
                Failure::new(format!(
                    "The value “{}” of “{}” cannot be worked out: {}",
                    parameter.name, query.name, error.message
                ))
            })?;
            Ok((parameter.name.clone(), value))
        })
        .collect::<Result<_, Failure>>()?;
    Ok(Question::Query {
        sql: query.sql.clone(),
        values,
        changes: query.changes_data,
    })
}

/// A problem in words for the person who uses the application. What the server
/// wrote stays out: it can repeat values of other people.
pub(crate) fn failure(definition: &DataSource, problem: &Problem) -> Failure {
    Failure {
        message: match problem.kind {
            // Somebody has to know which of several databases it is.
            ProblemKind::BadQuery | ProblemKind::Settings | ProblemKind::NotThere => {
                format!("“{}”: {}", definition.name, problem.message)
            }
            _ => problem.message.clone(),
        },
        refused: problem.kind == ProblemKind::WrongPassword,
    }
}

pub(crate) type Shared = Arc<Connection>;
