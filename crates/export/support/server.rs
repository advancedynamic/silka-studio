//! Tables and queries of a database server.
//!
//! Names and SQL come only from the constants in `data`; everything a person
//! types travels beside the SQL.

use silka::prelude::*;

use super::database::{Access, Ask, Database, Limits, Page, Problem, ProblemKind, Trust};
use super::formula::{Error, Result, Value};
use super::rest::online;
use crate::state::App;

pub use super::database::{DatabaseEngine as Engine, Table as Place};

/// How the connection is protected.
#[derive(Debug, Clone, Copy)]
pub enum Protection {
    /// The certificate must be one this computer trusts.
    Trusted,
    /// The certificate of the authority that signed the one of the server.
    Certificate(&'static [u8]),
    /// Nothing. Only for this computer or a private address.
    Open,
}

/// One database on a server.
#[derive(Debug, Clone, Copy)]
pub struct Server {
    pub engine: Engine,
    pub host: &'static str,
    pub port: u16,
    pub database: &'static str,
    /// Empty when each person has a user name of their own.
    pub user: &'static str,
    /// What the password is called when the application asks for it.
    pub password: &'static str,
    /// What people call the database.
    pub title: &'static str,
    pub protection: Protection,
}

/// The connections that are open. Sources of the same database share them.
#[derive(Clone, Copy)]
pub struct Servers(Signal<Vec<(String, Database)>>);

impl Servers {
    pub fn new(rt: &Runtime) -> Self {
        Self(rt.signal(Vec::new()))
    }
}

/// A table and the column that tells its rows apart.
#[derive(Debug, Clone, Copy)]
pub struct TableName {
    pub schema: &'static str,
    pub name: &'static str,
    pub key: &'static str,
}

impl TableName {
    fn place(self) -> Place {
        Place {
            schema: self.schema.into(),
            name: self.name.into(),
            key: self.key.into(),
        }
    }
}

const USER: &str = "user name";

impl Server {
    /// All rows of a table, up to a limit.
    pub async fn list(self, app: App, table: TableName) -> Result<Vec<Value>> {
        let page = self
            .ask(app, move |database| {
                let ask = Ask {
                    limit: usize::MAX,
                    ..Ask::default()
                };
                database.rows(&table.place(), &ask, &|| false)
            })
            .await?;
        Ok(rows(app, page.unwrap_or_default()))
    }

    pub async fn create(self, app: App, table: TableName, record: Value) -> Result<Value> {
        self.ask(app, move |database| {
            database.create(&table.place(), &record, &|| false)
        })
        .await
    }

    pub async fn update(
        self,
        app: App,
        table: TableName,
        key: Value,
        changes: Value,
    ) -> Result<Value> {
        self.ask(app, move |database| {
            database.update(&table.place(), &key, &changes, &|| false)
        })
        .await
    }

    pub async fn delete(self, app: App, table: TableName, key: Value) -> Result {
        self.ask(app, move |database| {
            database.delete(&table.place(), &key, &|| false)
        })
        .await
    }

    /// The rows a query gives. `values` are put in the place of `:name`.
    pub async fn query(
        self,
        app: App,
        sql: &'static str,
        values: Vec<(String, Value)>,
    ) -> Result<Vec<Value>> {
        let page = self
            .ask(app, move |database| {
                database.query(sql, &values, false, &|| false)
            })
            .await?;
        Ok(rows(app, page))
    }

    /// Runs a query that changes something. Gives its rows, or how many
    /// records it changed.
    pub async fn change(
        self,
        app: App,
        sql: &'static str,
        values: Vec<(String, Value)>,
    ) -> Result<Value> {
        let page = self
            .ask(app, move |database| {
                database.query(sql, &values, true, &|| false)
            })
            .await?;
        Ok(match page.rows.is_empty() && page.changed > 0 {
            true => Value::from(page.changed as f64),
            false => rows(app, page).into(),
        })
    }

    /// Asks the database on another thread.
    async fn ask<T: Send + 'static>(
        self,
        app: App,
        work: impl FnOnce(&Database) -> Result<T, Problem> + Send + 'static,
    ) -> Result<T> {
        online(app)?;
        let user = match self.user {
            "" => app.secrets.get_shown(app.ui, USER, self.title).await?,
            user => user.to_string(),
        };
        let password = app.secrets.get(app.ui, self.password, self.title).await?;
        let (name, database) = self.connected(app, user, password)?;
        let result = app.ui.background(move || Ok(work(&database))).await?;
        result.map_err(|problem| {
            if problem.kind == ProblemKind::WrongPassword {
                // Asked for again the next time.
                app.servers
                    .0
                    .update(|all| all.retain(|(known, _)| *known != name));
                app.secrets.forget(self.password, self.title);
                app.secrets.forget(USER, self.title);
            }
            Error(problem.message)
        })
    }

    fn connected(self, app: App, user: String, password: String) -> Result<(String, Database)> {
        let name = format!(
            "{:?} {}:{}/{} {user}",
            self.engine, self.host, self.port, self.database
        );
        let access = Access {
            engine: self.engine,
            host: self.host.into(),
            port: self.port,
            database: self.database.into(),
            user,
            password,
            trust: match self.protection {
                Protection::Trusted => Trust::System,
                Protection::Certificate(bytes) => Trust::Certificate(bytes.to_vec()),
                Protection::Open => Trust::Unprotected,
            },
        };
        access.check().map_err(|problem| Error(problem.message))?;
        let database = app.servers.0.update(|all| {
            if let Some((_, database)) = all.iter().find(|(known, _)| *known == name) {
                return database.clone();
            }
            let database = Database::new(access, Limits::default());
            all.push((name.clone(), database.clone()));
            database
        });
        Ok((name, database))
    }
}

/// The rows of an answer. The person hears when there are more.
fn rows(app: App, page: Page) -> Vec<Value> {
    if page.more || page.cut {
        let message = format!("Only the first {} rows are used here.", page.rows.len());
        app.ui.tell(ToastTone::Warning, message);
    }
    page.rows
}
