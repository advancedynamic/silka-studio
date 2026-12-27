//! MySQL and MariaDB.

use std::time::Duration;

use mysql_async::consts::{ColumnFlags, ColumnType};
use mysql_async::prelude::Queryable;
use mysql_async::{Conn, DriverError, Error, IoError, Opts, OptsBuilder, Params, SslOpts};

use super::access::{Access, Trust};
use super::cell::{self, Family, Param};
use super::model::{ColumnInfo, ColumnRef, DatabaseEngine, TableInfo, Value};
use super::problem::{kind_of_code, of_connection, whole_text, Problem, ProblemKind};
use super::statement::Column;
use super::{Answer, Limits, Table, Want};

pub(super) struct Link {
    connection: Conn,
    opts: Opts,
    is_mariadb: bool,
}

impl Link {
    pub async fn open(access: &Access, limits: Limits) -> Result<Self, Problem> {
        // Tells an address nobody listens at from everything later, and gives
        // the address behind the name only once.
        let stream = access.tcp(limits.connect).await?;
        let address = stream
            .peer_addr()
            .map_err(|error| Problem::of(ProblemKind::Lost).details(error.to_string()))?;
        drop(stream);
        let ssl = if access.trust == Trust::Unprotected {
            None
        } else {
            let roots = access.trusted()?;
            Some(
                SslOpts::default()
                    .with_disable_built_in_roots(true)
                    .with_root_certs(roots.into_iter().map(Into::into).collect()),
            )
        };
        let opts = OptsBuilder::default()
            .ip_or_hostname(access.host.as_str())
            .resolved_ips(Some(vec![address.ip()]))
            .tcp_port(access.port)
            .user(Some(access.user.as_str()))
            .pass(Some(access.password.as_str()))
            .db_name((!access.database.is_empty()).then_some(access.database.as_str()))
            // A socket would leave the settings of the project aside.
            .prefer_socket(false)
            .ssl_opts(ssl)
            // Else a change that changes nothing looks like a missing record.
            .client_found_rows(true)
            .stmt_cache_size(16);
        let opts = Opts::from(opts);
        let connection = Conn::new(opts.clone())
            .await
            .map_err(|error| explain(&error))?;
        let mut link = Self {
            connection,
            opts,
            is_mariadb: false,
        };
        link.simple("SET NAMES utf8mb4").await?;
        // Quotes and faulty values mean the same on every server.
        link.simple(
            "SET SESSION sql_mode = \
             'STRICT_TRANS_TABLES,NO_ZERO_IN_DATE,ERROR_FOR_DIVISION_BY_ZERO,NO_ENGINE_SUBSTITUTION'",
        )
        .await?;
        let millis = limits.request.as_millis();
        // Each of the two knows only its own name for the time limit.
        if link
            .simple(&format!("SET SESSION max_execution_time = {millis}"))
            .await
            .is_err()
        {
            let seconds = limits.request.as_secs_f64();
            link.simple(&format!("SET SESSION max_statement_time = {seconds}"))
                .await?;
            link.is_mariadb = true;
        }
        Ok(link)
    }

    pub async fn simple(&mut self, sql: &str) -> Result<(), Problem> {
        self.connection
            .query_drop(sql)
            .await
            .map_err(|error| explain(&error))
    }

    pub async fn run(
        &mut self,
        sql: &str,
        params: &[Param],
        want: Want,
    ) -> Result<Answer, Problem> {
        let params = if params.is_empty() {
            Params::Empty
        } else {
            Params::Positional(params.iter().map(value).collect())
        };
        let mut result = self
            .connection
            .exec_iter(sql, params)
            .await
            .map_err(|error| explain(&error))?;
        let columns = result.columns_ref();
        let mut answer = Answer::new(
            columns
                .iter()
                .map(|column| column.name_str().into_owned())
                .collect(),
        );
        let kinds: Vec<Kind> = columns.iter().map(Kind::of).collect();
        while let Some(row) = result.next().await.map_err(|error| explain(&error))? {
            let cells = row
                .unwrap()
                .into_iter()
                .zip(&kinds)
                .map(|(value, kind)| kind.read(value))
                .collect();
            if !answer.add(cells, want) {
                return Ok(answer);
            }
        }
        answer.changed = result.affected_rows();
        answer.last_id = result.last_insert_id();
        // A procedure can answer more than once; only the first counts.
        result
            .drop_result()
            .await
            .map_err(|error| explain(&error))?;
        Ok(answer)
    }

    pub async fn stop(self) {
        let id = self.connection.id();
        let opts = self.opts.clone();
        let ask = async {
            if let Ok(mut other) = Conn::new(opts).await {
                let _ = other.query_drop(format!("KILL {id}")).await;
                let _ = other.disconnect().await;
            }
        };
        // The server has a time limit of its own when this does not work.
        let _ = tokio::time::timeout(Duration::from_secs(5), ask).await;
    }
}

fn value(param: &Param) -> mysql_async::Value {
    use mysql_async::Value as Theirs;
    match param {
        Param::Null => Theirs::NULL,
        Param::Bool(yes) => Theirs::Int((*yes).into()),
        Param::Int(number) => Theirs::Int(*number),
        Param::Number(number) => Theirs::Double(*number),
        Param::Text(text) => Theirs::Bytes(text.clone().into_bytes()),
        Param::Bytes(bytes) => Theirs::Bytes(bytes.clone()),
    }
}

fn explain(error: &Error) -> Problem {
    match error {
        Error::Server(answer) => Problem::of(kind_of_code(
            DatabaseEngine::MySql,
            &answer.code.to_string(),
        ))
        .details(answer.message.as_str()),
        Error::Driver(DriverError::NoClientSslFlagFromServer) => {
            Problem::of(ProblemKind::NoEncryption)
        }
        // MySQL also asks for a way to sign in that hardly anybody has when it
        // does not know the user, so that nobody learns which users there are.
        Error::Driver(
            DriverError::UnknownAuthPlugin { .. }
            | DriverError::CleartextPluginDisabled
            | DriverError::MysqlOldPasswordDisabled,
        ) => Problem::new(
            ProblemKind::WrongPassword,
            "The database does not accept this user and password. Check both. If they are right, \
             ask the person who manages the database to let this user sign in with \
             caching_sha2_password.",
        )
        .details(error.to_string()),
        Error::Driver(DriverError::PacketTooLarge) => Problem::of(ProblemKind::TooLarge),
        Error::Driver(DriverError::StmtParamsMismatch { .. }) => {
            Problem::of(ProblemKind::BadQuery).details(error.to_string())
        }
        Error::Io(IoError::Tls(why)) => {
            let text = whole_text(why);
            let problem = of_connection(text.clone());
            if problem.kind == ProblemKind::Lost {
                // Nothing but encryption was at work here.
                return Problem::of(ProblemKind::NotTrusted).details(text);
            }
            problem
        }
        other => of_connection(whole_text(other)),
    }
}

/// How the values of a column are read.
#[derive(Clone, Copy)]
enum Kind {
    Text,
    Bool,
    Decimal,
    Bit,
    Json,
    Day,
    Binary,
    Plain,
}

impl Kind {
    fn of(column: &mysql_async::Column) -> Self {
        const BINARY: u16 = 63;
        match column.column_type() {
            // How both servers keep yes and no.
            ColumnType::MYSQL_TYPE_TINY
                if column.column_length() == 1
                    && !column.flags().contains(ColumnFlags::UNSIGNED_FLAG) =>
            {
                Self::Bool
            }
            ColumnType::MYSQL_TYPE_BIT if column.column_length() == 1 => Self::Bool,
            ColumnType::MYSQL_TYPE_BIT => Self::Bit,
            ColumnType::MYSQL_TYPE_DECIMAL | ColumnType::MYSQL_TYPE_NEWDECIMAL => Self::Decimal,
            ColumnType::MYSQL_TYPE_JSON => Self::Json,
            ColumnType::MYSQL_TYPE_DATE | ColumnType::MYSQL_TYPE_NEWDATE => Self::Day,
            ColumnType::MYSQL_TYPE_TINY_BLOB
            | ColumnType::MYSQL_TYPE_MEDIUM_BLOB
            | ColumnType::MYSQL_TYPE_LONG_BLOB
            | ColumnType::MYSQL_TYPE_BLOB
            | ColumnType::MYSQL_TYPE_STRING
            | ColumnType::MYSQL_TYPE_VAR_STRING
            | ColumnType::MYSQL_TYPE_VARCHAR
                if column.character_set() == BINARY =>
            {
                Self::Binary
            }
            ColumnType::MYSQL_TYPE_GEOMETRY => Self::Binary,
            ColumnType::MYSQL_TYPE_STRING
            | ColumnType::MYSQL_TYPE_VAR_STRING
            | ColumnType::MYSQL_TYPE_VARCHAR => Self::Text,
            _ => Self::Plain,
        }
    }

    fn read(self, value: mysql_async::Value) -> Value {
        use mysql_async::Value as Theirs;
        match value {
            Theirs::NULL => Value::Empty,
            Theirs::Int(number) if matches!(self, Self::Bool) => Value::Bool(number != 0),
            Theirs::Int(number) => cell::whole(number),
            Theirs::UInt(number) => {
                i64::try_from(number).map_or_else(|_| Value::from(number.to_string()), cell::whole)
            }
            Theirs::Float(number) => cell::short_float(number),
            Theirs::Double(number) => cell::float(number),
            // Some old tables have days that never were.
            Theirs::Date(0, ..) => Value::Empty,
            Theirs::Date(year, month, day, h, m, s, micros) => {
                let day = format!("{year:04}-{month:02}-{day:02}");
                if matches!(self, Self::Day) {
                    return Value::from(day);
                }
                let seconds = i64::from(h) * 3600 + i64::from(m) * 60 + i64::from(s);
                Value::from(format!("{day}T{}", cell::clock(seconds, micros.into())))
            }
            Theirs::Time(minus, days, h, m, s, micros) => {
                let hours = i64::from(days) * 24 + i64::from(h);
                let seconds = hours * 3600 + i64::from(m) * 60 + i64::from(s);
                let sign = if minus { "-" } else { "" };
                Value::from(format!("{sign}{}", cell::clock(seconds, micros.into())))
            }
            Theirs::Bytes(bytes) => match self {
                Self::Bool => Value::Bool(bytes.iter().any(|byte| *byte != 0)),
                Self::Bit => {
                    let number = bytes
                        .iter()
                        .fold(0_u64, |all, byte| all << 8 | u64::from(*byte));
                    i64::try_from(number)
                        .map_or_else(|_| Value::from(number.to_string()), cell::whole)
                }
                Self::Decimal => cell::decimal(&String::from_utf8_lossy(&bytes)),
                Self::Json => cell::json(&bytes),
                Self::Binary => cell::binary(&bytes),
                Self::Text | Self::Plain | Self::Day => {
                    Value::from(String::from_utf8_lossy(&bytes).into_owned())
                }
            },
        }
    }
}

// What there is

pub(super) const DATABASES: &str = "SELECT CONVERT(schema_name USING utf8mb4) AS name \
     FROM information_schema.schemata \
     WHERE schema_name NOT IN ('mysql', 'information_schema', 'performance_schema', 'sys') \
     ORDER BY 1";

pub(super) const TABLES: &str = "SELECT '' AS s, CONVERT(table_name USING utf8mb4) AS name, \
     table_type LIKE '%VIEW' AS is_view FROM information_schema.tables \
     WHERE table_schema = COALESCE(NULLIF(?, ''), DATABASE()) ORDER BY 2";

pub(super) const VERSION: &str =
    "SELECT CASE WHEN VERSION() LIKE '%MariaDB%' THEN VERSION() ELSE CONCAT('MySQL ', VERSION()) END";

const COLUMNS: &str = "SELECT CONVERT(c.column_name USING utf8mb4) AS name, \
     CONVERT(c.column_type USING utf8mb4) AS whole, CONVERT(c.data_type USING utf8mb4) AS kind, \
     c.is_nullable = 'NO' AS filled, \
     COALESCE(c.generation_expression, '') <> '' AS made, \
     c.extra LIKE '%auto_increment%' AS running, \
     c.column_default IS NOT NULL OR c.extra LIKE '%DEFAULT_GENERATED%' AS has_default, \
     (SELECT MAX(CASE WHEN s.index_name = 'PRIMARY' THEN 2 ELSE 1 END) \
       FROM information_schema.statistics s WHERE s.table_schema = c.table_schema \
       AND s.table_name = c.table_name AND s.column_name = c.column_name AND s.non_unique = 0 \
       AND s.sub_part IS NULL AND c.is_nullable = 'NO' \
       AND (SELECT COUNT(*) FROM information_schema.statistics o \
         WHERE o.table_schema = s.table_schema AND o.table_name = s.table_name \
         AND o.index_name = s.index_name) = 1) AS key_kind, \
     (SELECT MIN(CONCAT(k.referenced_table_name, '\\n', k.referenced_column_name)) \
       FROM information_schema.key_column_usage k WHERE k.table_schema = c.table_schema \
       AND k.table_name = c.table_name AND k.column_name = c.column_name \
       AND k.referenced_table_name IS NOT NULL \
       AND k.referenced_table_schema = c.table_schema \
       AND (SELECT COUNT(*) FROM information_schema.key_column_usage o \
         WHERE o.table_schema = k.table_schema AND o.table_name = k.table_name \
         AND o.constraint_name = k.constraint_name) = 1) AS target \
     FROM information_schema.columns c \
     WHERE c.table_schema = COALESCE(NULLIF(?, ''), DATABASE()) AND c.table_name = ? \
     ORDER BY c.ordinal_position";

/// MariaDB keeps JSON as a text with a rule.
const JSON_RULES: &str = "SELECT CONVERT(check_clause USING utf8mb4) AS rule \
     FROM information_schema.check_constraints \
     WHERE constraint_schema = COALESCE(NULLIF(?, ''), DATABASE()) AND table_name = ?";

fn json_rule(column: &str) -> String {
    format!("json_valid(`{}`)", column.replace('`', "``")).to_lowercase()
}

pub(super) async fn columns(link: &mut Link, table: &Table) -> Result<Vec<Column>, Problem> {
    let params = [
        Param::Text(table.schema.clone()),
        Param::Text(table.name.clone()),
    ];
    let answer = link.run(COLUMNS, &params, Want::ALL).await?;
    let rules = match link.is_mariadb {
        true => link.run(JSON_RULES, &params, Want::ALL).await?.rows,
        false => Vec::new(),
    };
    let rules: Vec<String> = rules
        .into_iter()
        .map(|row| super::Cells(row).text(0).to_lowercase())
        .collect();
    let mut keys = Vec::new();
    let mut columns = Vec::new();
    for row in answer.rows {
        let row = super::Cells(row);
        let whole = row.text(1);
        let family = match row.text(2).as_str() {
            _ if whole == "tinyint(1)" || whole == "bit(1)" => Family::Bool,
            "longtext" if rules.contains(&json_rule(&row.text(0))) => Family::Json,
            "tinyint" | "smallint" | "mediumint" | "int" | "bigint" | "decimal" | "float"
            | "double" | "year" | "bit" => Family::Number,
            "char" | "varchar" | "tinytext" | "text" | "mediumtext" | "longtext" => Family::Text,
            "enum" | "set" | "uuid" | "inet4" | "inet6" => Family::Uuid,
            "json" => Family::Json,
            "date" => Family::Date,
            "time" => Family::Time,
            "datetime" | "timestamp" => Family::Moment,
            _ => Family::Binary,
        };
        let automatic = row.yes(4) || row.yes(5);
        let target = row.text(8);
        keys.push(row.number(7));
        columns.push(Column {
            family,
            fixed: row.yes(4),
            info: ColumnInfo {
                name: row.text(0),
                kind: family.kind(),
                type_name: whole,
                required: row.yes(3) && !automatic && !row.yes(6),
                automatic,
                is_key: false,
                refers_to: target.split_once('\n').map(|(table, column)| ColumnRef {
                    schema: String::new(),
                    table: table.into(),
                    column: column.into(),
                }),
            },
        });
    }
    super::mark_key(&mut columns, &keys);
    Ok(columns)
}

pub(super) fn table_info(row: &super::Cells) -> TableInfo {
    TableInfo {
        schema: String::new(),
        name: row.text(1),
        is_view: row.yes(2),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_user_is_not_a_lost_connection() {
        let decoy = DriverError::UnknownAuthPlugin {
            name: "sha256_password".into(),
        };
        let problem = explain(&Error::Driver(decoy));
        assert_eq!(problem.kind, ProblemKind::WrongPassword);
        assert!(!problem.is_lost());
    }
}
