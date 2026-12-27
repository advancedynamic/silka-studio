//! Talking to a database server while designing: only when somebody presses a
//! button for it, and away from the window.

use std::sync::Arc;

use studio_model::document::Value;
use studio_model::{ColumnInfo, TableInfo};
use studio_runtime::database::{
    Access, Ask, Database, Limits, Page, Problem, Stopped, Table as TableName,
};

/// What the Studio asks a server. A trait, so that tests need none.
pub trait Server: Send + Sync {
    /// Connects and gives the kind and version of the server.
    fn test(&self, stopped: Stopped) -> Result<String, Problem>;
    fn databases(&self, stopped: Stopped) -> Result<Vec<String>, Problem>;
    fn schemas(&self, stopped: Stopped) -> Result<Vec<String>, Problem>;
    fn tables(&self, schema: &str, stopped: Stopped) -> Result<Vec<TableInfo>, Problem>;
    fn columns(
        &self,
        schema: &str,
        table: &str,
        stopped: Stopped,
    ) -> Result<Vec<ColumnInfo>, Problem>;
    /// The first rows of a table.
    fn first_rows(
        &self,
        schema: &str,
        table: &str,
        count: usize,
        stopped: Stopped,
    ) -> Result<Vec<Value>, Problem>;
    fn query(
        &self,
        sql: &str,
        values: &[(String, Value)],
        changes: bool,
        stopped: Stopped,
    ) -> Result<Page, Problem>;
}

impl Server for Database {
    fn test(&self, stopped: Stopped) -> Result<String, Problem> {
        Database::test(self, stopped)
    }

    fn databases(&self, stopped: Stopped) -> Result<Vec<String>, Problem> {
        Database::databases(self, stopped)
    }

    fn schemas(&self, stopped: Stopped) -> Result<Vec<String>, Problem> {
        Database::schemas(self, stopped)
    }

    fn tables(&self, schema: &str, stopped: Stopped) -> Result<Vec<TableInfo>, Problem> {
        Database::tables(self, schema, stopped)
    }

    fn columns(
        &self,
        schema: &str,
        table: &str,
        stopped: Stopped,
    ) -> Result<Vec<ColumnInfo>, Problem> {
        Database::columns(self, schema, table, stopped)
    }

    fn first_rows(
        &self,
        schema: &str,
        table: &str,
        count: usize,
        stopped: Stopped,
    ) -> Result<Vec<Value>, Problem> {
        let table = TableName {
            schema: schema.into(),
            name: table.into(),
            key: String::new(),
        };
        let ask = Ask {
            limit: count,
            ..Ask::default()
        };
        let page = self.rows(&table, &ask, stopped)?;
        Ok(page.map(|page| page.rows).unwrap_or_default())
    }

    fn query(
        &self,
        sql: &str,
        values: &[(String, Value)],
        changes: bool,
        stopped: Stopped,
    ) -> Result<Page, Problem> {
        Database::query(self, sql, values, changes, stopped)
    }
}

/// Makes the way to a server. It connects when it is asked something.
pub type Connect = Arc<dyn Fn(Access) -> Arc<dyn Server> + Send + Sync>;

/// The real servers. Somebody waits in front of the window, so it gives up
/// sooner than the finished application does.
pub(crate) fn real() -> Connect {
    Arc::new(|access| {
        let limits = Limits {
            rows: 200,
            ..Limits::default()
        };
        Arc::new(Database::new(access, limits))
    })
}
