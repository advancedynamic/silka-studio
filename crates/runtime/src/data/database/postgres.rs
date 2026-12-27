//! PostgreSQL.

use std::error::Error as StdError;
use std::future::Future;
use std::io;
use std::pin::{pin, Pin};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio_postgres::config::SslMode;
use tokio_postgres::tls::{ChannelBinding, NoTls, TlsConnect, TlsStream};
use tokio_postgres::types::private::BytesMut;
use tokio_postgres::types::{Format, FromSql, IsNull, Kind, ToSql, Type};
use tokio_postgres::{Client, Config};
use tokio_rustls::rustls::pki_types::ServerName;
use tokio_rustls::rustls::ClientConfig;
use tokio_rustls::TlsConnector;

use super::access::{Access, Trust};
use super::cell::{self, Family, Param};
use super::model::{ColumnInfo, ColumnRef, DatabaseEngine, TableInfo, Value};
use super::problem::{kind_of_code, of_connection, whole_text, Problem, ProblemKind};
use super::statement::Column;
use super::{Answer, Limits, Table, Want};

pub(super) struct Link {
    client: Client,
    access: Access,
}

impl Link {
    pub async fn open(access: &Access, limits: Limits) -> Result<Self, Problem> {
        let mut config = Config::new();
        config
            .user(&access.user)
            .password(&access.password)
            .application_name("silka")
            // There is one in every installation, to ask what others there are.
            .dbname(match access.database.as_str() {
                "" => "postgres",
                name => name,
            });
        let stream = access.tcp(limits.connect).await?;
        let client = if access.trust == Trust::Unprotected {
            config.ssl_mode(SslMode::Disable);
            let (client, connection) = config
                .connect_raw(stream, NoTls)
                .await
                .map_err(|error| explain(&error))?;
            // Ends by itself when the client is dropped.
            tokio::spawn(connection);
            client
        } else {
            config.ssl_mode(SslMode::Require);
            let (client, connection) = config
                .connect_raw(stream, Tls::new(access)?)
                .await
                .map_err(|error| explain(&error))?;
            tokio::spawn(connection);
            client
        };
        let mut link = Self {
            client,
            access: access.clone(),
        };
        // A server that nobody waits for any more stops by itself.
        link.simple(&format!(
            "SET statement_timeout = {}",
            limits.request.as_millis()
        ))
        .await?;
        Ok(link)
    }

    pub async fn simple(&mut self, sql: &str) -> Result<(), Problem> {
        self.client
            .batch_execute(sql)
            .await
            .map_err(|error| explain(&error))
    }

    pub async fn run(
        &mut self,
        sql: &str,
        params: &[Param],
        want: Want,
    ) -> Result<Answer, Problem> {
        let failed = |error: tokio_postgres::Error| explain(&error);
        let statement = self.client.prepare(sql).await.map_err(failed)?;
        let columns: Vec<String> = statement
            .columns()
            .iter()
            .map(|column| column.name().to_string())
            .collect();
        for column in statement.columns() {
            if !is_known(column.type_()) {
                return Err(Problem::new(
                    ProblemKind::BadQuery,
                    format!(
                        "The field “{0}” has the type {1}, which cannot be shown. Write “{0}::text” \
                         in the query.",
                        column.name(),
                        column.type_()
                    ),
                ));
            }
        }
        if statement.params().len() != params.len() {
            return Err(Problem::of(ProblemKind::BadQuery));
        }
        let params: Vec<&(dyn ToSql + Sync)> = params
            .iter()
            .map(|param| param as &(dyn ToSql + Sync))
            .collect();
        let stream = self
            .client
            .query_raw(&statement, params)
            .await
            .map_err(failed)?;
        let mut stream = pin!(stream);
        let mut answer = Answer::new(columns);
        while let Some(row) = next(&mut stream).await {
            let row = row.map_err(failed)?;
            let mut cells = Vec::with_capacity(row.len());
            for index in 0..row.len() {
                let cell: Option<Cell> = row.try_get(index).map_err(failed)?;
                cells.push(cell.map_or(Value::Empty, |cell| cell.0));
            }
            if !answer.add(cells, want) {
                return Ok(answer);
            }
        }
        answer.changed = stream.rows_affected().unwrap_or(0);
        Ok(answer)
    }

    /// Asks the server to stop what it is doing for a connection nobody waits
    /// for any more.
    pub async fn stop(self) {
        let token = self.client.cancel_token();
        let Ok(stream) = self.access.tcp(Duration::from_secs(5)).await else {
            return;
        };
        // Nothing can be done when this does not work either; the server has
        // its own time limit.
        let _ = match Tls::new(&self.access) {
            _ if self.access.trust == Trust::Unprotected => {
                token.cancel_query_raw(stream, NoTls).await
            }
            Ok(tls) => token.cancel_query_raw(stream, tls).await,
            Err(_) => return,
        };
    }
}

async fn next(
    stream: &mut Pin<&mut tokio_postgres::RowStream>,
) -> Option<Result<tokio_postgres::Row, tokio_postgres::Error>> {
    use futures_core::Stream;
    std::future::poll_fn(|context| stream.as_mut().poll_next(context)).await
}

fn explain(error: &tokio_postgres::Error) -> Problem {
    if let Some(answer) = error.as_db_error() {
        let words = answer.message();
        let kind = if words.contains("no encryption") || words.contains("SSL off") {
            ProblemKind::NeedsEncryption
        } else {
            kind_of_code(DatabaseEngine::Postgres, answer.code().code())
        };
        return Problem::of(kind).details(words);
    }
    let text = whole_text(error);
    if text.contains("server does not support TLS") {
        return Problem::of(ProblemKind::NoEncryption).details(text);
    }
    if text.contains("password authentication failed") || text.contains("invalid server signature")
    {
        return Problem::of(ProblemKind::WrongPassword).details(text);
    }
    if text.contains("error serializing parameter") {
        return Problem::of(ProblemKind::BadValue).details(text);
    }
    if text.contains("error deserializing") {
        return Problem::of(ProblemKind::Other).details(text);
    }
    of_connection(text)
}

// Values

impl ToSql for Param {
    fn to_sql(
        &self,
        _: &Type,
        out: &mut BytesMut,
    ) -> Result<IsNull, Box<dyn StdError + Sync + Send>> {
        let text = match self {
            Self::Null => return Ok(IsNull::Yes),
            Self::Bool(yes) => yes.to_string(),
            Self::Int(number) => number.to_string(),
            Self::Number(number) => number.to_string(),
            Self::Text(text) => {
                // The server would refuse it with words about encodings.
                if text.contains('\0') {
                    return Err("a text has a character that cannot be kept".into());
                }
                out.extend_from_slice(text.as_bytes());
                return Ok(IsNull::No);
            }
            Self::Bytes(bytes) => {
                let mut text = String::from("\\x");
                for byte in bytes {
                    text.push_str(&format!("{byte:02x}"));
                }
                text
            }
        };
        out.extend_from_slice(text.as_bytes());
        Ok(IsNull::No)
    }

    fn accepts(_: &Type) -> bool {
        true
    }

    /// As text, so that the server reads every type the way it reads it in
    /// SQL, also those this program does not know.
    fn encode_format(&self, _: &Type) -> Format {
        Format::Text
    }

    fn to_sql_checked(
        &self,
        ty: &Type,
        out: &mut BytesMut,
    ) -> Result<IsNull, Box<dyn StdError + Sync + Send>> {
        self.to_sql(ty, out)
    }
}

struct Cell(Value);

const MICROS: i64 = 1_000_000;

impl<'a> FromSql<'a> for Cell {
    fn from_sql(ty: &Type, raw: &'a [u8]) -> Result<Self, Box<dyn StdError + Sync + Send>> {
        read(ty, raw).map(Self)
    }

    fn accepts(ty: &Type) -> bool {
        is_known(ty)
    }
}

fn is_known(ty: &Type) -> bool {
    match ty.kind() {
        Kind::Array(member) => is_known(member),
        Kind::Domain(inner) => is_known(inner),
        Kind::Enum(_) => true,
        _ => {
            matches!(
                *ty,
                Type::BOOL
                    | Type::INT2
                    | Type::INT4
                    | Type::INT8
                    | Type::OID
                    | Type::FLOAT4
                    | Type::FLOAT8
                    | Type::NUMERIC
                    | Type::TEXT
                    | Type::VARCHAR
                    | Type::BPCHAR
                    | Type::NAME
                    | Type::CHAR
                    | Type::UNKNOWN
                    | Type::XML
                    | Type::JSON
                    | Type::JSONB
                    | Type::UUID
                    | Type::BYTEA
                    | Type::DATE
                    | Type::TIME
                    | Type::TIMESTAMP
                    | Type::TIMESTAMPTZ
                    | Type::VOID
            ) || ty.name() == "citext"
        }
    }
}

fn read(ty: &Type, raw: &[u8]) -> Result<Value, Box<dyn StdError + Sync + Send>> {
    match ty.kind() {
        Kind::Domain(inner) => return read(inner, raw),
        Kind::Array(_) => {
            let items = Vec::<Option<Cell>>::from_sql(ty, raw)?;
            return Ok(Value::List(
                items
                    .into_iter()
                    .map(|item| item.map_or(Value::Empty, |cell| cell.0))
                    .collect(),
            ));
        }
        _ => {}
    }
    let long = || -> Result<i64, Box<dyn StdError + Sync + Send>> {
        Ok(i64::from_be_bytes(raw.try_into()?))
    };
    Ok(match *ty {
        Type::BOOL => Value::Bool(raw.first() == Some(&1)),
        Type::INT2 => cell::whole(i16::from_be_bytes(raw.try_into()?).into()),
        Type::INT4 => cell::whole(i32::from_be_bytes(raw.try_into()?).into()),
        Type::INT8 => cell::whole(long()?),
        Type::OID => cell::whole(u32::from_be_bytes(raw.try_into()?).into()),
        Type::FLOAT4 => cell::short_float(f32::from_be_bytes(raw.try_into()?)),
        Type::FLOAT8 => cell::float(f64::from_be_bytes(raw.try_into()?)),
        Type::NUMERIC => cell::decimal(&numeric(raw).ok_or("a number that cannot be read")?),
        Type::JSON => cell::json(raw),
        Type::JSONB => cell::json(raw.get(1..).unwrap_or_default()),
        Type::BYTEA => cell::binary(raw),
        Type::VOID => Value::Empty,
        Type::UUID => {
            let hex: String = raw.iter().map(|byte| format!("{byte:02x}")).collect();
            if hex.len() != 32 {
                return Err("a uuid that cannot be read".into());
            }
            Value::from(format!(
                "{}-{}-{}-{}-{}",
                &hex[..8],
                &hex[8..12],
                &hex[12..16],
                &hex[16..20],
                &hex[20..]
            ))
        }
        Type::DATE => {
            let days = i32::from_be_bytes(raw.try_into()?);
            match i64::from(days)
                .checked_mul(24 * 3600 * MICROS)
                .and_then(moment)
            {
                Some(moment) if days.abs() != i32::MAX => Value::from(moment.date().to_string()),
                _ => endless(i64::from(days)),
            }
        }
        Type::TIME => {
            let micros = long()?;
            Value::from(cell::clock(micros / MICROS, micros % MICROS))
        }
        Type::TIMESTAMP | Type::TIMESTAMPTZ => {
            let micros = long()?;
            match moment(micros) {
                None => endless(micros),
                Some(moment) if *ty == Type::TIMESTAMP => cell::date_time(moment),
                Some(moment) => cell::local(moment.and_utc()),
            }
        }
        _ => Value::from(String::from_utf8_lossy(raw).into_owned()),
    })
}

fn endless(value: i64) -> Value {
    Value::from(if value > 0 { "infinity" } else { "-infinity" })
}

/// From microseconds since the year 2000.
fn moment(micros: i64) -> Option<chrono::NaiveDateTime> {
    if matches!(micros, i64::MIN | i64::MAX) {
        return None;
    }
    let start = chrono::NaiveDate::from_ymd_opt(2000, 1, 1)?.and_hms_opt(0, 0, 0)?;
    start.checked_add_signed(chrono::TimeDelta::microseconds(micros))
}

/// The digits of a `numeric`, which arrives in groups of four.
fn numeric(raw: &[u8]) -> Option<String> {
    let mut parts = raw
        .chunks(2)
        .filter_map(|two| Some(i16::from_be_bytes(two.try_into().ok()?)));
    let (groups, weight) = (parts.next()? as usize, parts.next()?);
    let (sign, scale) = (parts.next()? as u16, parts.next()? as usize);
    match sign {
        0xC000 => return Some("NaN".into()),
        0xD000 => return Some("Infinity".into()),
        0xF000 => return Some("-Infinity".into()),
        _ => {}
    }
    let groups: Vec<i16> = parts.take(groups).collect();
    let group = |at: i32| -> i16 {
        usize::try_from(at)
            .ok()
            .and_then(|at| groups.get(at))
            .copied()
            .unwrap_or(0)
    };
    let weight = i32::from(weight);
    let mut text = String::new();
    for at in 0..=weight {
        text.push_str(&format!("{:04}", group(at)));
    }
    let whole = text.trim_start_matches('0');
    let mut text = if whole.is_empty() { "0" } else { whole }.to_string();
    if scale > 0 {
        let mut digits = String::new();
        let mut at = weight + 1;
        while digits.len() < scale {
            digits.push_str(&format!("{:04}", group(at)));
            at += 1;
        }
        text.push('.');
        text.push_str(&digits[..scale]);
    }
    if sign == 0x4000 {
        text.insert(0, '-');
    }
    Some(text)
}

// What there is

pub(super) const DATABASES: &str = "SELECT datname FROM pg_database \
     WHERE datallowconn AND NOT datistemplate AND has_database_privilege(oid, 'CONNECT') \
     ORDER BY datname";

pub(super) const SCHEMAS: &str = "SELECT nspname FROM pg_namespace \
     WHERE nspname NOT LIKE 'pg\\_%' AND nspname <> 'information_schema' \
     AND has_schema_privilege(oid, 'USAGE') ORDER BY nspname <> 'public', nspname";

pub(super) const TABLES: &str = "SELECT n.nspname, c.relname, c.relkind IN ('v', 'm') \
     FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
     WHERE c.relkind IN ('r', 'p', 'v', 'm', 'f') AND NOT c.relispartition \
     AND n.nspname = $1 ORDER BY c.relname";

pub(super) const VERSION: &str = "SELECT 'PostgreSQL ' || current_setting('server_version')";

const COLUMNS: &str = "SELECT a.attname, format_type(a.atttypid, a.atttypmod), \
     b.typname::text, b.typtype::text, a.attnotnull, \
     a.attgenerated <> '' OR a.attidentity = 'a', \
     a.attgenerated <> '' OR a.attidentity <> '' \
       OR coalesce(pg_get_expr(d.adbin, d.adrelid) LIKE 'nextval(%', false), \
     a.atthasdef, \
     (SELECT max(CASE WHEN i.indisprimary THEN 2 ELSE 1 END) FROM pg_index i \
       WHERE i.indrelid = c.oid AND i.indisunique AND i.indisvalid AND i.indpred IS NULL \
       AND i.indnkeyatts = 1 AND i.indkey[0] = a.attnum AND a.attnotnull), \
     f.nspname, f.relname, f.attname \
     FROM pg_attribute a \
     JOIN pg_class c ON c.oid = a.attrelid \
     JOIN pg_namespace n ON n.oid = c.relnamespace \
     JOIN pg_type t ON t.oid = a.atttypid \
     JOIN pg_type b ON b.oid = CASE WHEN t.typbasetype <> 0 THEN t.typbasetype ELSE t.oid END \
     LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum \
     LEFT JOIN LATERAL (SELECT fn.nspname, fc.relname, fa.attname FROM pg_constraint k \
       JOIN pg_class fc ON fc.oid = k.confrelid JOIN pg_namespace fn ON fn.oid = fc.relnamespace \
       JOIN pg_attribute fa ON fa.attrelid = k.confrelid AND fa.attnum = k.confkey[1] \
       WHERE k.contype = 'f' AND k.conrelid = c.oid AND cardinality(k.conkey) = 1 \
       AND k.conkey[1] = a.attnum LIMIT 1) f ON true \
     WHERE n.nspname = $1 AND c.relname = $2 AND a.attnum > 0 AND NOT a.attisdropped \
     ORDER BY a.attnum";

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
        let family = match (row.text(2).as_str(), row.text(3).as_str()) {
            (_, "e") => Family::Uuid,
            (name, _) if name.starts_with('_') => Family::Array,
            ("bool", _) => Family::Bool,
            ("int2" | "int4" | "int8" | "float4" | "float8" | "numeric" | "oid", _) => {
                Family::Number
            }
            ("text" | "varchar" | "bpchar" | "name" | "citext", _) => Family::Text,
            ("uuid", _) => Family::Uuid,
            ("json" | "jsonb", _) => Family::Json,
            ("bytea", _) => Family::Binary,
            ("date", _) => Family::Date,
            ("time", _) => Family::Time,
            ("timestamp", _) => Family::Moment,
            ("timestamptz", _) => Family::Instant,
            _ => Family::Other,
        };
        let automatic = row.yes(6);
        keys.push(row.number(8));
        columns.push(Column {
            family,
            fixed: row.yes(5),
            info: ColumnInfo {
                name: row.text(0),
                kind: family.kind(),
                type_name: row.text(1),
                required: row.yes(4) && !automatic && !row.yes(7),
                automatic,
                is_key: false,
                refers_to: (!row.text(10).is_empty()).then(|| ColumnRef {
                    schema: row.text(9),
                    table: row.text(10),
                    column: row.text(11),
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

// Encryption

#[derive(Clone)]
struct Tls {
    config: Arc<ClientConfig>,
    host: String,
}

impl Tls {
    fn new(access: &Access) -> Result<Self, Problem> {
        Ok(Self {
            config: Arc::new(access.tls()?),
            host: access.host.clone(),
        })
    }
}

type Opening = Pin<Box<dyn Future<Output = io::Result<Protected>> + Send>>;

impl TlsConnect<TcpStream> for Tls {
    type Stream = Protected;
    type Error = io::Error;
    type Future = Opening;

    fn connect(self, stream: TcpStream) -> Opening {
        Box::pin(async move {
            let name = ServerName::try_from(self.host).map_err(io::Error::other)?;
            let stream = TlsConnector::from(self.config)
                .connect(name, stream)
                .await?;
            Ok(Protected(Box::new(stream)))
        })
    }
}

struct Protected(Box<tokio_rustls::client::TlsStream<TcpStream>>);

impl TlsStream for Protected {
    fn channel_binding(&self) -> ChannelBinding {
        ChannelBinding::none()
    }
}

impl AsyncRead for Protected {
    fn poll_read(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut *self.0).poll_read(context, buffer)
    }
}

impl AsyncWrite for Protected {
    fn poll_write(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut *self.0).poll_write(context, bytes)
    }

    fn poll_flush(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut *self.0).poll_flush(context)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut *self.0).poll_shutdown(context)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_keep_all_their_digits() {
        let raw = |parts: &[i16]| -> Vec<u8> {
            parts.iter().flat_map(|part| part.to_be_bytes()).collect()
        };
        for (parts, text) in [
            (&[2, 0, 0, 2, 19, 9000][..], "19.90"),
            (&[1, -1, 0x4000, 4, 5], "-0.0005"),
            (&[1, 1, 0, 0, 12], "120000"),
            (&[0, 0, 0, 2], "0.00"),
            (&[1, -2, 0, 8, 1], "0.00000001"),
            (&[3, 1, 0, 2, 1, 0, 1000], "10000.10"),
        ] {
            assert_eq!(numeric(&raw(parts)).unwrap(), text);
        }
        assert_eq!(numeric(&[0, 1]), None);
    }
}
