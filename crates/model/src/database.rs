//! Data that lives in a database server: PostgreSQL, MySQL, MariaDB or SQL
//! Server.

use serde::{Deserialize, Serialize};

use crate::document::{Extra, Value};
pub use crate::sql::*;

/// A table of a database server, and named questions to that server.
///
/// The password is never part of the project: `password` is only the name the
/// application asks for it with.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DatabaseSource {
    pub engine: DatabaseEngine,
    /// A name or an address, without a port.
    pub host: String,
    /// `None` is the usual one of the engine.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    pub database: String,
    pub user: DatabaseUser,
    /// The name of the secret, for example `shop password`.
    pub password: String,
    pub encryption: Encryption,
    /// Empty for the usual one: `public`, `dbo`, or the database itself.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub schema: String,
    /// Rows are listed, added, changed and deleted here. Empty when the source
    /// only has queries; its rows are then those of the first query that
    /// changes nothing.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub table: String,
    /// Refuses every change, also in queries.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub read_only: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub queries: Vec<DatabaseQuery>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl DatabaseSource {
    pub fn new(
        engine: DatabaseEngine,
        host: impl Into<String>,
        database: impl Into<String>,
        user: impl Into<String>,
    ) -> Self {
        Self {
            engine,
            host: host.into(),
            database: database.into(),
            user: DatabaseUser::Fixed(user.into()),
            password: "database password".into(),
            ..Self::default()
        }
    }

    pub fn query(&self, name: &str) -> Option<&DatabaseQuery> {
        self.queries.iter().find(|query| query.name == name)
    }

    /// The query that gives the rows when there is no table.
    pub fn list_query(&self) -> Option<&DatabaseQuery> {
        self.queries
            .iter()
            .find(|query| !query.changes_data)
            .filter(|_| self.table.is_empty())
    }

    pub fn port_or_usual(&self) -> u16 {
        self.port.unwrap_or(self.engine.usual_port())
    }

    /// Which server this is, for people and for the name of a secret:
    /// `postgres://db.example.com:5432/shop`.
    pub fn address(&self) -> String {
        let host = self.host.trim().to_lowercase();
        let host = if host.contains(':') && !host.starts_with('[') {
            format!("[{host}]")
        } else {
            host
        };
        format!(
            "{}://{host}:{}/{}",
            self.engine.key(),
            self.port_or_usual(),
            self.database.trim()
        )
    }
}

/// Who the application is for the database.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DatabaseUser {
    /// The same user for everybody who has the application.
    Fixed(String),
    /// Each person enters a user name and a password of their own.
    AskEachPerson,
}

impl Default for DatabaseUser {
    fn default() -> Self {
        Self::Fixed(String::new())
    }
}

/// How the connection to the server is protected.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Encryption {
    /// Encrypted, and the certificate must be one the computer trusts.
    #[default]
    Verified,
    /// Encrypted, and trusted because of this certificate in the project: that
    /// of the authority that signed the one of the server. An asset path to a
    /// PEM file.
    ServerCertificate(String),
    /// Not encrypted. Only for this computer or a private address.
    Off,
}

/// A question to the database with a name. Actions run it with `CallSource`,
/// and its rows are the result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DatabaseQuery {
    pub name: String,
    /// One statement, with parameters such as `:city`.
    pub sql: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parameters: Vec<QueryParameter>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub changes_data: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

impl DatabaseQuery {
    pub fn new(name: impl Into<String>, sql: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            sql: sql.into(),
            parameters: Vec::new(),
            changes_data: false,
            extra: Extra::new(),
        }
    }

    pub fn parameter(mut self, name: impl Into<String>, value: impl Into<Value>) -> Self {
        self.parameters.push(QueryParameter::new(name, value));
        self
    }

    pub fn changes_data(mut self) -> Self {
        self.changes_data = true;
        self
    }
}

/// What to put in the place of `:name`. It travels beside the SQL and is never
/// a part of it. Like a request of a web service it may use `input`, what the
/// action passed in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QueryParameter {
    pub name: String,
    pub value: Value,
    #[serde(flatten)]
    pub extra: Extra,
}

impl QueryParameter {
    pub fn new(name: impl Into<String>, value: impl Into<Value>) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
            extra: Extra::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use DatabaseEngine::Postgres;

    #[test]
    fn unknown_fields_are_kept() {
        let json = serde_json::json!({
            "engine": "sql_server", "host": "db", "port": 1, "database": "d",
            "user": {"fixed": "u"}, "password": "p", "encryption": {"server_certificate": "assets/a.pem"},
            "schema": "s", "table": "t", "read_only": true, "later": 1,
            "queries": [{"name": "q", "sql": "SELECT :a", "changes_data": true, "later": 1,
                "parameters": [{"name": "a", "value": {"$formula": "input.a"}, "later": 1}]}]
        });
        let source: DatabaseSource = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(serde_json::to_value(&source).unwrap(), json);
        let least: DatabaseSource = serde_json::from_str("{}").unwrap();
        assert_eq!(least, DatabaseSource::default());
        assert_eq!(least.encryption, Encryption::Verified);
        let ask = serde_json::to_value(DatabaseUser::AskEachPerson).unwrap();
        assert_eq!(ask, "ask_each_person");
    }

    #[test]
    fn addresses() {
        let mut source = DatabaseSource::new(Postgres, "DB.example.com", "Shop", "ana");
        assert_eq!(source.address(), "postgres://db.example.com:5432/Shop");
        source.host = "::1".into();
        source.port = Some(1);
        assert_eq!(source.address(), "postgres://[::1]:1/Shop");
    }
}
