//! Talks to a database server: PostgreSQL, MySQL, MariaDB or SQL Server.
//!
//! [`Database`] is one server with one user. Every function waits for the
//! answer, so it is called away from the thread that draws. All of them take a
//! `stopped` that is asked several times a second whether to go on.
//!
//! - Values always travel beside the SQL, and names only in quotes.
//! - A change is made whole or not at all, and only to exactly one record.
//! - A question that is not marked as changing something runs where the server
//!   refuses or takes back every change.
//! - Up to three connections stay open for a while and are used again. One that
//!   got lost is replaced; what only reads is then tried once more.

mod access;
mod cell;
mod model;
mod mysql;
mod postgres;
mod problem;
mod sqlserver;
mod statement;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use tokio::runtime::Runtime;
use tokio::sync::Semaphore;

pub use access::{Access, Trust};
pub use model::{ColumnInfo, ColumnRef, DatabaseEngine, TableInfo};
pub use problem::{Problem, ProblemKind};

use cell::{Family, Param};
use model::{changes_data, sql_parts, text_of, Record, SqlPart, Value};
use statement::{find, mark, place, quoted, selected, Column, Statement};

/// Asked again and again whether the answer is still wanted.
pub type Stopped<'a> = &'a (dyn Fn() -> bool + Sync);

/// How long and how much.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// To reach the server.
    pub connect: Duration,
    /// For everything one call does, also on the server.
    pub request: Duration,
    /// Rows of one answer.
    pub rows: usize,
    /// Roughly how much memory one answer takes.
    pub bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(10),
            request: Duration::from_secs(30),
            rows: 50_000,
            bytes: 64 << 20,
        }
    }
}

const CONNECTIONS: usize = 3;
/// An unused connection is closed after this, because servers and the network
/// in between close them without a word.
const UNUSED: Duration = Duration::from_secs(240);
/// Used again without asking whether it still works.
const FRESH: Duration = Duration::from_secs(5);

/// A table with the field that tells its rows apart.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Table {
    /// Empty only for MySQL and MariaDB.
    pub schema: String,
    pub name: String,
    /// Empty when there is none; then rows cannot be changed or deleted.
    pub key: String,
}

/// Which rows of a table, and which part of them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Ask {
    /// Only rows with this text in one of their fields.
    pub search: String,
    /// The fields to look in; empty for all.
    pub fields: Vec<String>,
    pub condition: Option<Condition>,
    /// A field, and whether the largest comes first.
    pub sort: Option<(String, bool)>,
    pub offset: usize,
    pub limit: usize,
    /// Also counts all rows that fit.
    pub count: bool,
}

/// A condition the server can check, with the meaning it has in a formula.
#[derive(Debug, Clone, PartialEq)]
pub enum Condition {
    Always(bool),
    All(Vec<Condition>),
    Any(Vec<Condition>),
    Not(Box<Condition>),
    Is {
        field: String,
        compare: Compare,
        value: Value,
    },
    /// A text field has this in it, without regard to capitals.
    Contains {
        field: String,
        text: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compare {
    Equal,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
}

/// Rows as an answer.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Page {
    pub rows: Vec<Value>,
    /// All rows that fit, when that was asked and could be counted in time.
    pub total: Option<usize>,
    /// There is more than what is here.
    pub more: bool,
    /// The answer ended early because it got too large.
    pub cut: bool,
    /// How many records a query changed.
    pub changed: u64,
}

/// One server with one user. A copy of it shares the connections.
#[derive(Clone)]
pub struct Database(Arc<Inner>);

/// What is known about a table.
type Columns = Arc<Vec<Column>>;

struct Inner {
    access: Access,
    limits: Limits,
    room: Semaphore,
    unused: Mutex<Vec<(Link, Instant)>>,
    columns: Mutex<HashMap<(String, String), Columns>>,
}

impl Database {
    /// Connects only when it is asked something.
    pub fn new(access: Access, limits: Limits) -> Self {
        Self(Arc::new(Inner {
            access,
            limits,
            room: Semaphore::new(CONNECTIONS),
            unused: Mutex::default(),
            columns: Mutex::default(),
        }))
    }

    pub fn access(&self) -> &Access {
        &self.0.access
    }

    fn engine(&self) -> DatabaseEngine {
        self.0.access.engine
    }

    /// Connects and gives the kind and version of the server.
    pub fn test(&self, stopped: Stopped) -> Result<String, Problem> {
        let sql = match self.engine() {
            DatabaseEngine::Postgres => postgres::VERSION,
            DatabaseEngine::MySql => mysql::VERSION,
            DatabaseEngine::SqlServer => sqlserver::VERSION,
        };
        Ok(self.names(sql, stopped)?.pop().unwrap_or_default())
    }

    /// The databases this user may open.
    pub fn databases(&self, stopped: Stopped) -> Result<Vec<String>, Problem> {
        let sql = match self.engine() {
            DatabaseEngine::Postgres => postgres::DATABASES,
            DatabaseEngine::MySql => mysql::DATABASES,
            DatabaseEngine::SqlServer => sqlserver::DATABASES,
        };
        self.names(sql, stopped)
    }

    /// The schemas of the database, the usual one first. None for MySQL, where
    /// a schema and a database are the same.
    pub fn schemas(&self, stopped: Stopped) -> Result<Vec<String>, Problem> {
        match self.engine() {
            DatabaseEngine::Postgres => self.names(postgres::SCHEMAS, stopped),
            DatabaseEngine::MySql => Ok(Vec::new()),
            DatabaseEngine::SqlServer => self.names(sqlserver::SCHEMAS, stopped),
        }
    }

    fn names(&self, sql: &str, stopped: Stopped) -> Result<Vec<String>, Problem> {
        let answer = self.with(false, stopped, async |link| {
            link.run(sql, &[], Want::ALL).await
        })?;
        Ok(answer
            .rows
            .into_iter()
            .map(|row| Cells(row).text(0))
            .collect())
    }

    /// The tables and views of a schema; an empty one is the usual one.
    pub fn tables(&self, schema: &str, stopped: Stopped) -> Result<Vec<TableInfo>, Problem> {
        let (sql, read): (_, fn(&Cells) -> TableInfo) = match self.engine() {
            DatabaseEngine::Postgres => (postgres::TABLES, postgres::table_info),
            DatabaseEngine::MySql => (mysql::TABLES, mysql::table_info),
            DatabaseEngine::SqlServer => (sqlserver::TABLES, sqlserver::table_info),
        };
        let schema = [Param::Text(self.schema(schema))];
        let answer = self.with(false, stopped, async |link| {
            link.run(sql, &schema, Want::ALL).await
        })?;
        Ok(answer
            .rows
            .into_iter()
            .map(|row| read(&Cells(row)))
            .collect())
    }

    fn schema(&self, schema: &str) -> String {
        match (self.engine(), schema.trim()) {
            (DatabaseEngine::Postgres, "") => "public".into(),
            (DatabaseEngine::SqlServer, "") => "dbo".into(),
            (_, schema) => schema.into(),
        }
    }

    fn whole(&self, table: &Table) -> Table {
        Table {
            schema: self.schema(&table.schema),
            name: table.name.trim().into(),
            key: table.key.clone(),
        }
    }

    /// The columns of a table, asked from the server every time.
    pub fn columns(
        &self,
        schema: &str,
        table: &str,
        stopped: Stopped,
    ) -> Result<Vec<ColumnInfo>, Problem> {
        let table = self.whole(&Table {
            schema: schema.into(),
            name: table.into(),
            key: String::new(),
        });
        self.forget(&table);
        let columns = self.with(false, stopped, async |link| {
            self.described(link, &table).await
        })?;
        Ok(columns.iter().map(|column| column.info.clone()).collect())
    }

    async fn described(&self, link: &mut Link, table: &Table) -> Result<Arc<Vec<Column>>, Problem> {
        let name = (table.schema.clone(), table.name.clone());
        if let Some(columns) = lock(&self.0.columns).get(&name) {
            return Ok(columns.clone());
        }
        let columns = match &mut link.kind {
            Kind::Postgres(link) => postgres::columns(link, table).await?,
            Kind::MySql(link) => mysql::columns(link, table).await?,
            Kind::SqlServer(link) => sqlserver::columns(link, table).await?,
        };
        if columns.is_empty() {
            return Err(Problem::new(
                ProblemKind::NotThere,
                format!(
                    "The database has no table “{}”, or this user may not see it.",
                    table.name
                ),
            ));
        }
        let columns = Arc::new(columns);
        lock(&self.0.columns).insert(name, columns.clone());
        Ok(columns)
    }

    fn forget(&self, table: &Table) {
        lock(&self.0.columns).remove(&(table.schema.clone(), table.name.clone()));
    }

    /// Runs something with a table, and once more when the table turns out to
    /// be different from what was known.
    fn with_table<T>(
        &self,
        table: &Table,
        changes: bool,
        stopped: Stopped,
        work: impl AsyncFn(&mut Link, &[Column]) -> Result<T, Problem>,
    ) -> Result<T, Problem> {
        let known = lock(&self.0.columns).contains_key(&(table.schema.clone(), table.name.clone()));
        let run = || {
            self.with(changes, stopped, async |link| {
                let columns = self.described(link, table).await?;
                work(link, &columns).await
            })
        };
        match run() {
            Err(problem) if problem.kind == ProblemKind::NotThere => {
                self.forget(table);
                if known {
                    run()
                } else {
                    Err(problem)
                }
            }
            other => other,
        }
    }

    /// Rows of a table. `None` when the server cannot give exactly the rows
    /// and the order that are meant; then the caller takes all of them and
    /// picks by itself.
    pub fn rows(
        &self,
        table: &Table,
        ask: &Ask,
        stopped: Stopped,
    ) -> Result<Option<Page>, Problem> {
        let engine = self.engine();
        let table = self.whole(table);
        let limit = ask.limit.clamp(1, self.0.limits.rows);
        self.with_table(&table, false, stopped, async |link, columns| {
            let from = place(engine, &table)?;
            let Some(order) = statement::order(engine, columns, ask)? else {
                return Ok(None);
            };
            let mut select = Statement::new(
                engine,
                format!("SELECT {} FROM {from}", selected(engine, columns)?),
            );
            if statement::chosen(&mut select, columns, ask)?.is_none() {
                return Ok(None);
            }
            select.push(&order);
            // One more, to know whether there is more.
            select.push(&statement::part(engine, ask.offset, limit + 1));
            let answer = link
                .run(&select.text, &select.params, self.want(limit + 1))
                .await?;
            let mut page = answer.page_of(columns);
            if page.cut {
                return Ok(Some(page));
            }
            page.more = page.rows.len() > limit;
            page.rows.truncate(limit);
            if !page.more && (ask.offset == 0 || !page.rows.is_empty()) {
                page.total = Some(ask.offset + page.rows.len());
            } else if ask.count {
                let mut count = Statement::new(engine, format!("SELECT COUNT(*) FROM {from}"));
                statement::chosen(&mut count, columns, ask)?;
                let answer = link.run(&count.text, &count.params, Want::ALL).await?;
                page.total = answer
                    .rows
                    .into_iter()
                    .next()
                    .and_then(|row| usize::try_from(Cells(row).number(0)).ok());
            }
            Ok(Some(page))
        })
    }

    fn want(&self, rows: usize) -> Want {
        Want {
            rows,
            bytes: self.0.limits.bytes,
            to_end: false,
        }
    }

    /// Adds a row and gives it the way the database has it now.
    pub fn create(
        &self,
        table: &Table,
        record: &Value,
        stopped: Stopped,
    ) -> Result<Value, Problem> {
        let engine = self.engine();
        let table = self.whole(table);
        self.with_table(&table, true, stopped, async |link, columns| {
            let from = place(engine, &table)?;
            let mut insert = Statement::new(engine, String::new());
            let (mut names, mut marks) = (Vec::new(), Vec::new());
            let mut given = Vec::new();
            let mut key = None;
            for (column, value) in written(columns, record)? {
                // A running number is given by the server.
                if column.fixed || column.info.automatic && value.is_empty() {
                    continue;
                }
                let title = &column.info.name;
                let param = Param::of(value, column.family, engine, title)?;
                if param == Param::Null {
                    // Leaves the usual value to the server.
                    continue;
                }
                given.push(title);
                if *title == table.key {
                    key = Some(param.clone());
                }
                names.push(quoted(engine, title)?);
                marks.push(insert.bind_for(column, param));
            }
            let empty = columns
                .iter()
                .find(|column| column.info.required && !given.contains(&&column.info.name));
            if let Some(column) = empty {
                return Err(missing(&column.info.name));
            }
            let own_key = find(columns, &table.key);
            let values = if names.is_empty() {
                match engine {
                    DatabaseEngine::MySql => " () VALUES ()".to_string(),
                    _ => " DEFAULT VALUES".to_string(),
                }
            } else {
                format!(" VALUES ({})", marks.join(", "))
            };
            let list = match names.is_empty() {
                true => String::new(),
                false => format!(" ({})", names.join(", ")),
            };
            insert.text = match (engine, own_key) {
                (DatabaseEngine::Postgres, Some(column)) => format!(
                    "INSERT INTO {from}{list}{values} RETURNING {}",
                    quoted(engine, &column.info.name)?
                ),
                // Straight into the answer is not allowed on a table with a
                // trigger.
                (DatabaseEngine::SqlServer, Some(column)) => format!(
                    "SET NOCOUNT ON; DECLARE @key TABLE (k {}); \
                     INSERT INTO {from}{list} OUTPUT inserted.{} INTO @key{values}; \
                     SELECT k FROM @key",
                    column.info.type_name,
                    quoted(engine, &column.info.name)?
                ),
                _ => format!("INSERT INTO {from}{list}{values}"),
            };
            link.simple(begin(engine)).await?;
            let answer = link.run(&insert.text, &insert.params, Want::ALL).await?;
            if let Some(column) = own_key {
                let given = answer.rows.into_iter().next();
                let given = given.and_then(|row| row.into_iter().next());
                if let Some(value) = given.filter(|value| !value.is_empty()) {
                    key = Some(Param::of(&value, column.family, engine, &column.info.name)?);
                } else if let Some(id) = answer.last_id.filter(|_| column.info.automatic) {
                    key = i64::try_from(id).ok().map(Param::Int);
                }
            }
            let row = match (own_key, key) {
                (Some(column), Some(key)) => self.one(link, &from, columns, column, key).await?,
                _ => None,
            };
            link.simple("COMMIT").await.map_err(unsure)?;
            Ok(row.unwrap_or_else(|| record.clone()))
        })
    }

    async fn one(
        &self,
        link: &mut Link,
        from: &str,
        columns: &[Column],
        key: &Column,
        value: Param,
    ) -> Result<Option<Value>, Problem> {
        let engine = self.engine();
        let mut select = Statement::new(engine, String::new());
        let mark = select.bind_for(key, value);
        select.text = format!(
            "SELECT {} FROM {from} WHERE {} = {mark}",
            selected(engine, columns)?,
            quoted(engine, &key.info.name)?
        );
        let answer = link.run(&select.text, &select.params, Want::ALL).await?;
        Ok(answer.page_of(columns).rows.pop())
    }

    /// Changes the fields that are in `changes` and gives the whole row.
    pub fn update(
        &self,
        table: &Table,
        key: &Value,
        changes: &Value,
        stopped: Stopped,
    ) -> Result<Value, Problem> {
        let engine = self.engine();
        let table = self.whole(table);
        self.with_table(&table, true, stopped, async |link, columns| {
            let from = place(engine, &table)?;
            let (own_key, old) = key_of(engine, columns, &table, key)?;
            let mut new = old.clone();
            let mut update = Statement::new(engine, format!("UPDATE {from} SET "));
            let mut parts = Vec::new();
            for (column, value) in written(columns, changes)? {
                let title = &column.info.name;
                // Data that was too large to show was not changed either.
                if column.fixed || column.family == Family::Binary && cell::is_stand_in(value) {
                    continue;
                }
                let param = Param::of(value, column.family, engine, title)?;
                if *title == table.key {
                    if param == old || param == Param::Null {
                        continue;
                    }
                    new = param.clone();
                }
                if param == Param::Null && column.info.required {
                    return Err(missing(title));
                }
                let mark = update.bind_for(column, param);
                parts.push(format!("{} = {mark}", quoted(engine, title)?));
            }
            if !parts.is_empty() {
                update.push(&parts.join(", "));
                let mark = update.bind_for(own_key, old.clone());
                update.push(&format!(" WHERE {} = {mark}", quoted(engine, &table.key)?));
                link.simple(begin(engine)).await?;
                self.change_one(link, update).await?;
            }
            let row = self.one(link, &from, columns, own_key, new).await?;
            if !parts.is_empty() {
                link.simple("COMMIT").await.map_err(unsure)?;
            }
            row.ok_or_else(gone)
        })
    }

    pub fn delete(&self, table: &Table, key: &Value, stopped: Stopped) -> Result<(), Problem> {
        let engine = self.engine();
        let table = self.whole(table);
        self.with_table(&table, true, stopped, async |link, columns| {
            let from = place(engine, &table)?;
            let (own_key, value) = key_of(engine, columns, &table, key)?;
            let mut delete = Statement::new(engine, format!("DELETE FROM {from} WHERE "));
            let mark = delete.bind_for(own_key, value);
            delete.push(&format!("{} = {mark}", quoted(engine, &table.key)?));
            link.simple(begin(engine)).await?;
            self.change_one(link, delete).await?;
            link.simple("COMMIT").await.map_err(unsure)
        })
    }

    /// Runs a change that must hit exactly one row.
    async fn change_one(&self, link: &mut Link, mut change: Statement) -> Result<(), Problem> {
        if self.engine() == DatabaseEngine::SqlServer {
            // Taken right behind the change, so that a trigger is not counted.
            change.text = format!(
                "SET NOCOUNT ON; {}; SELECT @@ROWCOUNT AS changed",
                change.text
            );
        }
        let answer = link.run(&change.text, &change.params, Want::ALL).await?;
        let changed = match answer.rows.into_iter().next() {
            Some(row) => u64::try_from(Cells(row).number(0)).unwrap_or(0),
            None => answer.changed,
        };
        match changed {
            1 => Ok(()),
            0 => Err(gone()),
            _ => Err(Problem::new(
                ProblemKind::Settings,
                "Nothing was changed, because more than one record has the same key. Choose a \
                 field as the key that is different for every record.",
            )),
        }
    }

    /// Runs a query somebody wrote, with `:name` for its values. When it is
    /// not marked as changing something, nothing it does stays.
    pub fn query(
        &self,
        sql: &str,
        values: &[(String, Value)],
        changes: bool,
        stopped: Stopped,
    ) -> Result<Page, Problem> {
        let engine = self.engine();
        let bad = |message: String| Problem::new(ProblemKind::BadQuery, message);
        let parts = sql_parts(engine, sql).map_err(bad)?;
        if !changes && changes_data(engine, sql) {
            return Err(Problem::new(
                ProblemKind::ReadOnly,
                "This query changes data. Turn on “Changes data” for it, or write one that only \
                 reads.",
            ));
        }
        let mut statement = Statement::new(engine, String::new());
        let mut used: Vec<&str> = Vec::new();
        for part in &parts {
            match part {
                SqlPart::Text(text) => statement.push(text),
                SqlPart::Parameter(name) => {
                    // Only MySQL needs the same value again for every use.
                    let known = used.iter().position(|used| used == name);
                    let mark = match known.filter(|_| engine != DatabaseEngine::MySql) {
                        Some(at) => mark(engine, at + 1),
                        None => {
                            let (_, value) =
                                values.iter().find(|(known, _)| known == name).ok_or_else(
                                    || bad(format!("The query has no value for “:{name}”.")),
                                )?;
                            used.push(name);
                            statement.bind(Param::free(value))
                        }
                    };
                    statement.push(&mark);
                }
            }
        }
        // What comes after it must not change what it does.
        let text = statement.text.trim_end().trim_end_matches(';').to_string();
        let mut want = self.want(self.0.limits.rows);
        want.to_end = changes;
        self.with(changes, stopped, async |link| {
            link.simple(match (engine, changes) {
                (DatabaseEngine::Postgres, false) => "BEGIN READ ONLY",
                (DatabaseEngine::MySql, false) => "START TRANSACTION READ ONLY",
                _ => begin(engine),
            })
            .await?;
            let mut run = text.clone();
            if engine == DatabaseEngine::SqlServer && changes {
                run.push_str("\n; SELECT @@ROWCOUNT AS changed");
            }
            let mut answer = link.run(&run, &statement.params, want).await?;
            if engine == DatabaseEngine::SqlServer && changes && answer.columns == ["changed"] {
                let row = answer.rows.pop().map(Cells);
                answer.changed = row
                    .and_then(|row| u64::try_from(row.number(0)).ok())
                    .unwrap_or(0);
                answer.rows.clear();
            }
            let mut page = answer.page();
            if !changes {
                // Some servers count the rows they only read.
                page.changed = 0;
            }
            if changes {
                link.simple("COMMIT").await.map_err(unsure)?;
            } else if !link.spent {
                link.simple(rollback(engine)).await?;
            }
            Ok(page)
        })
    }

    // Connections

    /// Runs something with a connection, away from the thread that waits.
    fn with<T>(
        &self,
        changes: bool,
        stopped: Stopped,
        work: impl AsyncFn(&mut Link) -> Result<T, Problem>,
    ) -> Result<T, Problem> {
        let engine = self.engine();
        let answer = async {
            let closed = |_| Problem::of(ProblemKind::Stopped);
            let _room = self.0.room.acquire().await.map_err(closed)?;
            for attempt in 0.. {
                let (link, used) = self.link(changes).await?;
                let mut held = Held(Some(link));
                let Some(link) = held.0.as_mut() else {
                    break;
                };
                match work(link).await {
                    Ok(value) => {
                        if !link.spent {
                            self.keep(held.release());
                        }
                        return Ok(value);
                    }
                    Err(problem) if problem.is_lost() => {
                        drop(held);
                        // The others went the same way.
                        lock(&self.0.unused).clear();
                        if used && !changes && attempt == 0 {
                            continue;
                        }
                        return Err(problem);
                    }
                    Err(problem) => {
                        // Also takes back what a change did until here.
                        if link.simple(rollback(engine)).await.is_ok() {
                            self.keep(held.release());
                        }
                        return Err(problem);
                    }
                }
            }
            Err(Problem::of(ProblemKind::Lost))
        };
        let asked = async {
            while !stopped() {
                tokio::time::sleep(Duration::from_millis(40)).await;
            }
        };
        runtime()?.block_on(async {
            tokio::select! {
                biased;
                answer = answer => answer,
                () = asked => Err(Problem::of(ProblemKind::Stopped)),
                () = tokio::time::sleep(self.0.limits.request) => {
                    Err(Problem::of(ProblemKind::TooSlow))
                }
            }
        })
    }

    /// A connection, and whether it was used before.
    async fn link(&self, changes: bool) -> Result<(Link, bool), Problem> {
        loop {
            let kept = lock(&self.0.unused).pop();
            let Some((mut link, since)) = kept else {
                break;
            };
            let age = since.elapsed();
            if age > UNUSED {
                continue;
            }
            // A change is not tried twice, so the connection must be good.
            if (changes || age > FRESH) && link.simple("SELECT 1").await.is_err() {
                continue;
            }
            return Ok((link, true));
        }
        let access = &self.0.access;
        let limits = self.0.limits;
        let open = async {
            Ok(match access.engine {
                DatabaseEngine::Postgres => {
                    Kind::Postgres(Box::new(postgres::Link::open(access, limits).await?))
                }
                DatabaseEngine::MySql => {
                    Kind::MySql(Box::new(mysql::Link::open(access, limits).await?))
                }
                DatabaseEngine::SqlServer => {
                    Kind::SqlServer(Box::new(sqlserver::Link::open(access, limits).await?))
                }
            })
        };
        // Something can take the connection and then never say a word.
        match tokio::time::timeout(limits.connect * 2, open).await {
            Ok(kind) => {
                let kind = kind?;
                Ok((Link { kind, spent: false }, false))
            }
            Err(_) => Err(Problem::of(ProblemKind::NotReachable)),
        }
    }

    fn keep(&self, link: Option<Link>) {
        if let Some(link) = link {
            lock(&self.0.unused).push((link, Instant::now()));
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One small set of threads for all databases.
fn runtime() -> Result<&'static Runtime, Problem> {
    static RUNTIME: OnceLock<Option<Runtime>> = OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .max_blocking_threads(4)
                .thread_name("database")
                .enable_all()
                .build()
                .ok()
        })
        .as_ref()
        .ok_or_else(|| {
            Problem::new(
                ProblemKind::Other,
                "This computer has no room for more work. Close other applications and try again.",
            )
        })
}

fn begin(engine: DatabaseEngine) -> &'static str {
    match engine {
        DatabaseEngine::Postgres => "BEGIN",
        DatabaseEngine::MySql => "START TRANSACTION",
        DatabaseEngine::SqlServer => "SET XACT_ABORT ON; BEGIN TRANSACTION",
    }
}

fn rollback(engine: DatabaseEngine) -> &'static str {
    match engine {
        DatabaseEngine::SqlServer => "IF @@TRANCOUNT > 0 ROLLBACK",
        _ => "ROLLBACK",
    }
}

/// Lost at the very end: nobody knows whether the server got it.
fn unsure(problem: Problem) -> Problem {
    if !problem.is_lost() {
        return problem;
    }
    Problem::new(
        ProblemKind::Lost,
        "The connection was lost while saving. Check whether the change is there before you try \
         again.",
    )
    .details(problem.details)
}

fn missing(field: &str) -> Problem {
    Problem::new(
        ProblemKind::Missing,
        format!("“{field}” has to be filled in."),
    )
}

fn gone() -> Problem {
    Problem::new(
        ProblemKind::NotThere,
        "This record is no longer in the database.",
    )
}

/// The columns a record has values for.
fn written<'a>(
    columns: &'a [Column],
    record: &'a Value,
) -> Result<Vec<(&'a Column, &'a Value)>, Problem> {
    let Value::Record(fields) = record else {
        return Err(Problem::new(
            ProblemKind::BadValue,
            "What is saved must be a record with fields.",
        ));
    };
    fields
        .iter()
        .map(|(name, value)| match find(columns, name) {
            Some(column) => Ok((column, value)),
            None => Err(Problem::new(
                ProblemKind::BadValue,
                format!("The table has no field “{name}”."),
            )),
        })
        .collect()
}

fn key_of<'a>(
    engine: DatabaseEngine,
    columns: &'a [Column],
    table: &Table,
    key: &Value,
) -> Result<(&'a Column, Param), Problem> {
    let column = find(columns, &table.key).ok_or_else(|| {
        Problem::new(
            ProblemKind::Settings,
            "This table has no field that tells its records apart, so they can only be read and \
             added.",
        )
    })?;
    let value = Param::of(key, column.family, engine, &table.key)?;
    if value == Param::Null {
        return Err(Problem::new(
            ProblemKind::BadValue,
            "Choose a record first.",
        ));
    }
    Ok((column, value))
}

/// Marks the primary key, or else the first field that is unique. `keys` has a
/// 2 for the one and a 1 for the other.
fn mark_key(columns: &mut [Column], keys: &[i64]) {
    let best = keys.iter().copied().max().unwrap_or(0);
    if best > 0 {
        if let Some(at) = keys.iter().position(|key| *key == best) {
            columns[at].info.is_key = true;
        }
    }
}

/// An open connection.
struct Link {
    kind: Kind,
    /// An answer was left half read, so nothing else can be asked.
    spent: bool,
}

enum Kind {
    Postgres(Box<postgres::Link>),
    MySql(Box<mysql::Link>),
    SqlServer(Box<sqlserver::Link>),
}

impl Link {
    async fn simple(&mut self, sql: &str) -> Result<(), Problem> {
        match &mut self.kind {
            Kind::Postgres(link) => link.simple(sql).await,
            Kind::MySql(link) => link.simple(sql).await,
            Kind::SqlServer(link) => link.simple(sql).await,
        }
    }

    async fn run(&mut self, sql: &str, params: &[Param], want: Want) -> Result<Answer, Problem> {
        let answer = match &mut self.kind {
            Kind::Postgres(link) => link.run(sql, params, want).await,
            Kind::MySql(link) => link.run(sql, params, want).await,
            Kind::SqlServer(link) => link.run(sql, params, want).await,
        }?;
        self.spent |= answer.cut && !want.to_end;
        Ok(answer)
    }
}

/// A connection in use. Dropped before the work is done, it is not used again,
/// and the server is told to stop.
struct Held(Option<Link>);

impl Held {
    fn release(&mut self) -> Option<Link> {
        self.0.take()
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let (Some(link), Ok(runtime)) = (self.0.take(), runtime()) else {
            return;
        };
        match link.kind {
            Kind::Postgres(link) => drop(runtime.spawn(link.stop())),
            Kind::MySql(link) => drop(runtime.spawn(link.stop())),
            // Closing the connection is how it is told.
            Kind::SqlServer(link) => drop(link),
        }
    }
}

// Answers

/// How much of an answer is taken.
#[derive(Clone, Copy)]
struct Want {
    rows: usize,
    bytes: usize,
    /// Reads on without keeping anything, because the end matters.
    to_end: bool,
}

impl Want {
    /// For answers that are small by nature.
    const ALL: Self = Self {
        rows: 100_000,
        bytes: 256 << 20,
        to_end: false,
    };
}

#[derive(Default)]
struct Answer {
    columns: Vec<String>,
    rows: Vec<Vec<Value>>,
    weight: usize,
    cut: bool,
    changed: u64,
    last_id: Option<u64>,
}

impl Answer {
    fn new(columns: Vec<String>) -> Self {
        Self {
            columns,
            ..Self::default()
        }
    }

    /// Takes a row. Gives whether to go on.
    fn add(&mut self, cells: Vec<Value>, want: Want) -> bool {
        self.cut |= self.rows.len() >= want.rows || self.weight >= want.bytes;
        if self.cut {
            return want.to_end;
        }
        self.weight += cells.iter().map(cell::weight).sum::<usize>();
        self.rows.push(cells);
        true
    }

    /// The rows of a table. MariaDB does not say in its answer what is JSON.
    fn page_of(mut self, columns: &[Column]) -> Page {
        let json: Vec<usize> = (0..self.columns.len())
            .filter(|at| {
                find(columns, &self.columns[*at]).is_some_and(|column| {
                    column.family == Family::Json && column.info.type_name == "longtext"
                })
            })
            .collect();
        for row in &mut self.rows {
            for at in &json {
                if let Some(Value::Text(text)) = row.get(*at) {
                    row[*at] = cell::json(text.as_bytes());
                }
            }
        }
        self.page()
    }

    fn page(self) -> Page {
        // Two columns with one name, or one without, still are two fields.
        let mut names: Vec<String> = Vec::new();
        for (at, column) in self.columns.into_iter().enumerate() {
            let column = match column.as_str() {
                "" | "?column?" => format!("column {}", at + 1),
                _ => column,
            };
            let mut name = column.clone();
            let mut number = 2;
            while names.contains(&name) {
                name = format!("{column} {number}");
                number += 1;
            }
            names.push(name);
        }
        Page {
            rows: self
                .rows
                .into_iter()
                .map(|cells| Value::Record(names.iter().cloned().zip(cells).collect::<Record>()))
                .collect(),
            total: None,
            more: self.cut,
            cut: self.cut,
            changed: self.changed,
        }
    }
}

/// A row of an answer about the database itself.
struct Cells(Vec<Value>);

impl Cells {
    fn text(&self, at: usize) -> String {
        self.0.get(at).map(text_of).unwrap_or_default()
    }

    fn number(&self, at: usize) -> i64 {
        match self.0.get(at) {
            Some(Value::Number(number)) => *number as i64,
            Some(Value::Text(text)) => text.parse().unwrap_or(0),
            _ => 0,
        }
    }

    fn yes(&self, at: usize) -> bool {
        match self.0.get(at) {
            Some(Value::Bool(yes)) => *yes,
            _ => self.number(at) != 0,
        }
    }
}
