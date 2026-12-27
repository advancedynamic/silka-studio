//! SQL Server.

use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, NaiveTime, Timelike};
use tiberius::{error::Error, QueryItem, QueryStream};
use tiberius::{AuthMethod, Client, ColumnData, Config, EncryptionLevel, FromSql, Query};
use tokio::net::TcpStream;
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt};

use super::access::{Access, Trust};
use super::cell::{self, Family, Param};
use super::model::{ColumnInfo, ColumnRef, DatabaseEngine, TableInfo, Value};
use super::problem::{kind_of_code, of_connection, Problem, ProblemKind};
use super::statement::Column;
use super::{Answer, Limits, Table, Want};

pub(super) struct Link(Client<Compat<TcpStream>>);

impl Link {
    pub async fn open(access: &Access, limits: Limits) -> Result<Self, Problem> {
        // A server in the cloud may send the program on to another one.
        let mut access = access.clone();
        for _ in 0..3 {
            let mut config = Config::new();
            config.host(&access.host);
            config.port(access.port);
            if !access.database.is_empty() {
                config.database(&access.database);
            }
            config.application_name("silka");
            config.authentication(AuthMethod::sql_server(&access.user, &access.password));
            config.encryption(EncryptionLevel::Required);
            match &access.trust {
                Trust::System => {}
                Trust::Certificate(pem) => config.trust_cert_ca_bundle(pem.clone()),
                Trust::Unprotected => config.encryption(EncryptionLevel::NotSupported),
            }
            let stream = access.tcp(limits.connect).await?;
            match Client::connect(config, stream.compat_write()).await {
                Ok(client) => {
                    let mut link = Self(client);
                    link.simple("SET LOCK_TIMEOUT 10000").await?;
                    return Ok(link);
                }
                Err(Error::Routing { host, port }) => {
                    access.host = host;
                    access.port = port;
                }
                Err(error) => return Err(explain(&error)),
            }
        }
        Err(Problem::of(ProblemKind::NotReachable))
    }

    pub async fn simple(&mut self, sql: &str) -> Result<(), Problem> {
        self.0
            .simple_query(sql)
            .await
            .map_err(|error| explain(&error))?
            .into_results()
            .await
            .map(drop)
            .map_err(|error| explain(&error))
    }

    pub async fn run(
        &mut self,
        sql: &str,
        params: &[Param],
        want: Want,
    ) -> Result<Answer, Problem> {
        let mut query = Query::new(sql);
        for param in params {
            match param {
                Param::Null => query.bind(None::<String>),
                Param::Bool(yes) => query.bind(*yes),
                Param::Int(number) => query.bind(*number),
                Param::Number(number) => query.bind(*number),
                Param::Text(text) => query.bind(text.clone()),
                Param::Bytes(bytes) => query.bind(bytes.clone()),
            }
        }
        let mut stream = query
            .query(&mut self.0)
            .await
            .map_err(|error| explain(&error))?;
        let mut answer = Answer::new(Vec::new());
        while let Some(item) = next(&mut stream).await {
            match item.map_err(|error| explain(&error))? {
                // Only the first answer that has rows counts.
                QueryItem::Metadata(data) if answer.columns.is_empty() => {
                    answer.columns = data
                        .columns()
                        .iter()
                        .map(|column| column.name().to_string())
                        .collect();
                }
                QueryItem::Row(row) if row.result_index() == 0 => {
                    let cells = row.into_iter().map(read).collect();
                    if !answer.add(cells, want) {
                        return Ok(answer);
                    }
                }
                _ => {}
            }
        }
        Ok(answer)
    }
}

async fn next(stream: &mut QueryStream<'_>) -> Option<Result<QueryItem, Error>> {
    use futures_core::Stream;
    std::future::poll_fn(|context| std::pin::Pin::new(&mut *stream).poll_next(context)).await
}

fn explain(error: &Error) -> Problem {
    match error {
        Error::Server(answer) => Problem::of(kind_of_code(
            DatabaseEngine::SqlServer,
            &answer.code().to_string(),
        ))
        .details(answer.message()),
        Error::Tls(text) if text.to_lowercase().contains("not support") => {
            Problem::of(ProblemKind::NoEncryption).details(text)
        }
        Error::Io { message, .. } => of_connection(message.clone()),
        Error::Tls(text) => {
            let problem = of_connection(text.clone());
            if problem.kind == ProblemKind::Lost {
                return Problem::of(ProblemKind::NotTrusted).details(text);
            }
            problem
        }
        Error::Protocol(text) if text.contains("encryption") => {
            Problem::of(ProblemKind::NoEncryption).details(text.to_string())
        }
        other => Problem::of(ProblemKind::Other).details(other.to_string()),
    }
}

fn read(data: ColumnData<'static>) -> Value {
    fn some<T>(value: Option<T>, make: impl FnOnce(T) -> Value) -> Value {
        value.map_or(Value::Empty, make)
    }
    match &data {
        ColumnData::U8(value) => some(*value, |value| cell::whole(value.into())),
        ColumnData::I16(value) => some(*value, |value| cell::whole(value.into())),
        ColumnData::I32(value) => some(*value, |value| cell::whole(value.into())),
        ColumnData::I64(value) => some(*value, cell::whole),
        ColumnData::F32(value) => some(*value, cell::short_float),
        ColumnData::F64(value) => some(*value, cell::float),
        ColumnData::Bit(value) => some(*value, Value::Bool),
        ColumnData::String(value) => some(value.as_deref(), |text| Value::from(text.to_string())),
        ColumnData::Guid(value) => some(*value, |value| Value::from(value.to_string())),
        ColumnData::Binary(value) => some(value.as_deref(), cell::binary),
        ColumnData::Numeric(value) => some(*value, |value| {
            cell::decimal(&digits(value.value(), value.scale().into()))
        }),
        ColumnData::Xml(value) => some(value.as_deref(), |xml| {
            Value::from(xml.as_ref().to_string())
        }),
        ColumnData::Date(_) => some(NaiveDate::from_sql(&data).ok().flatten(), |day| {
            Value::from(day.to_string())
        }),
        ColumnData::Time(_) => some(NaiveTime::from_sql(&data).ok().flatten(), |time| {
            Value::from(cell::clock(
                time.num_seconds_from_midnight().into(),
                (time.nanosecond() / 1000).into(),
            ))
        }),
        // The driver takes the distance to UTC off twice when it is asked for
        // UTC itself.
        ColumnData::DateTimeOffset(_) => some(
            DateTime::<FixedOffset>::from_sql(&data).ok().flatten(),
            |moment| cell::local(moment.to_utc()),
        ),
        ColumnData::DateTime(_) | ColumnData::SmallDateTime(_) | ColumnData::DateTime2(_) => some(
            NaiveDateTime::from_sql(&data).ok().flatten(),
            cell::date_time,
        ),
    }
}

fn digits(value: i128, scale: usize) -> String {
    let mut text = format!("{:0>width$}", value.unsigned_abs(), width = scale + 1);
    if scale > 0 {
        text.insert(text.len() - scale, '.');
    }
    if value < 0 {
        text.insert(0, '-');
    }
    text
}

// What there is

pub(super) const DATABASES: &str = "SELECT name FROM sys.databases \
     WHERE database_id > 4 AND HAS_DBACCESS(name) = 1 ORDER BY name";

pub(super) const SCHEMAS: &str = "SELECT s.name FROM sys.schemas s \
     WHERE s.name = 'dbo' OR EXISTS (SELECT 1 FROM sys.objects o \
       WHERE o.schema_id = s.schema_id AND o.type IN ('U', 'V') AND o.is_ms_shipped = 0) \
     ORDER BY CASE WHEN s.name = 'dbo' THEN 0 ELSE 1 END, s.name";

pub(super) const TABLES: &str = "SELECT s.name AS s, o.name AS name, \
     CAST(CASE WHEN o.type = 'V' THEN 1 ELSE 0 END AS bit) AS is_view \
     FROM sys.objects o JOIN sys.schemas s ON s.schema_id = o.schema_id \
     WHERE o.type IN ('U', 'V') AND o.is_ms_shipped = 0 AND s.name = @P1 ORDER BY o.name";

pub(super) const VERSION: &str =
    "SELECT CONCAT('SQL Server ', CAST(SERVERPROPERTY('ProductVersion') AS nvarchar(100)))";

const COLUMNS: &str = "SELECT c.name, COALESCE(TYPE_NAME(c.system_type_id), \
       TYPE_NAME(c.user_type_id)) AS kind, \
     CAST(c.max_length AS int) AS length, CAST(c.precision AS int) AS digits, \
     CAST(c.scale AS int) AS scale, c.is_nullable, c.is_identity, \
     CAST(CASE WHEN c.is_computed = 1 OR c.generated_always_type <> 0 \
       OR c.system_type_id = 189 THEN 1 ELSE 0 END AS bit) AS made, \
     CAST(CASE WHEN c.default_object_id <> 0 THEN 1 ELSE 0 END AS bit) AS has_default, \
     (SELECT MAX(CASE WHEN i.is_primary_key = 1 THEN 2 ELSE 1 END) FROM sys.indexes i \
       JOIN sys.index_columns k ON k.object_id = i.object_id AND k.index_id = i.index_id \
         AND k.is_included_column = 0 \
       WHERE i.object_id = c.object_id AND i.is_unique = 1 AND i.has_filter = 0 \
       AND i.is_disabled = 0 AND k.column_id = c.column_id AND c.is_nullable = 0 \
       AND (SELECT COUNT(*) FROM sys.index_columns o WHERE o.object_id = i.object_id \
         AND o.index_id = i.index_id AND o.is_included_column = 0) = 1) AS key_kind, \
     f.s, f.t, f.c \
     FROM sys.columns c JOIN sys.objects t ON t.object_id = c.object_id \
     JOIN sys.schemas s ON s.schema_id = t.schema_id \
     OUTER APPLY (SELECT TOP 1 SCHEMA_NAME(rt.schema_id) AS s, rt.name AS t, rc.name AS c \
       FROM sys.foreign_key_columns k \
       JOIN sys.objects rt ON rt.object_id = k.referenced_object_id \
       JOIN sys.columns rc ON rc.object_id = k.referenced_object_id \
         AND rc.column_id = k.referenced_column_id \
       WHERE k.parent_object_id = c.object_id AND k.parent_column_id = c.column_id \
       AND (SELECT COUNT(*) FROM sys.foreign_key_columns o \
         WHERE o.constraint_object_id = k.constraint_object_id) = 1) f \
     WHERE s.name = @P1 AND t.name = @P2 AND t.type IN ('U', 'V') ORDER BY c.column_id";

pub(super) async fn columns(link: &mut Link, table: &Table) -> Result<Vec<Column>, Problem> {
    let params = [
        Param::Text(table.schema.clone()),
        Param::Text(table.name.clone()),
    ];
    let answer = link.run(COLUMNS, &params, Want::ALL).await?;
    let mut keys = Vec::new();
    let mut columns = Vec::new();
    for row in answer.rows {
        let row = super::Cells(row);
        let kind = row.text(1);
        let (length, digits, scale) = (row.number(2), row.number(3), row.number(4));
        let sized = |length: i64| match length {
            -1 => format!("{kind}(max)"),
            length => format!("{kind}({length})"),
        };
        let type_name = match kind.as_str() {
            "char" | "varchar" | "binary" | "varbinary" => sized(length),
            "nchar" | "nvarchar" => sized(if length < 0 { length } else { length / 2 }),
            "decimal" | "numeric" => format!("{kind}({digits},{scale})"),
            "datetime2" | "datetimeoffset" | "time" => format!("{kind}({scale})"),
            _ => kind.clone(),
        };
        let family = match kind.as_str() {
            "bit" => Family::Bool,
            "tinyint" | "smallint" | "int" | "bigint" | "decimal" | "numeric" | "money"
            | "smallmoney" | "float" | "real" => Family::Number,
            "char" | "varchar" | "nchar" | "nvarchar" | "text" | "ntext" => Family::Text,
            "uniqueidentifier" => Family::Uuid,
            "date" => Family::Date,
            "datetime" | "datetime2" | "smalldatetime" => Family::Moment,
            "datetimeoffset" => Family::Instant,
            "time" => Family::Time,
            "binary" | "varbinary" | "image" | "timestamp" => Family::Binary,
            "json" => Family::Json,
            _ => Family::Other,
        };
        let automatic = row.yes(6) || row.yes(7);
        keys.push(row.number(9));
        columns.push(Column {
            family,
            fixed: automatic,
            info: ColumnInfo {
                name: row.text(0),
                kind: family.kind(),
                type_name,
                required: !row.yes(5) && !automatic && !row.yes(8),
                automatic,
                is_key: false,
                refers_to: (!row.text(11).is_empty()).then(|| ColumnRef {
                    schema: row.text(10),
                    table: row.text(11),
                    column: row.text(12),
                }),
            },
        });
    }
    super::mark_key(&mut columns, &keys);
    Ok(columns)
}

pub(super) fn table_info(row: &super::Cells) -> TableInfo {
    TableInfo {
        schema: row.text(0),
        name: row.text(1),
        is_view: row.yes(2),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimals_are_written_out() {
        for (value, scale, text) in [
            (1990, 2, "19.90"),
            (-5, 4, "-0.0005"),
            (12, 0, "12"),
            (0, 2, "0.00"),
        ] {
            assert_eq!(digits(value, scale), text);
        }
    }
}
