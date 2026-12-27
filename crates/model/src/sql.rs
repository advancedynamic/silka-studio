//! What is known about the SQL of the three kinds of servers. An exported
//! application has a copy of this file.

use std::net::IpAddr;

use serde::{Deserialize, Serialize};

use crate::document::VariableKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
pub enum DatabaseEngine {
    #[default]
    #[serde(rename = "postgres")]
    Postgres,
    /// Also MariaDB.
    #[serde(rename = "mysql")]
    MySql,
    #[serde(rename = "sql_server")]
    SqlServer,
}

impl DatabaseEngine {
    pub const ALL: [Self; 3] = [Self::Postgres, Self::MySql, Self::SqlServer];

    pub fn title(self) -> &'static str {
        match self {
            Self::Postgres => "PostgreSQL",
            Self::MySql => "MySQL or MariaDB",
            Self::SqlServer => "SQL Server",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Postgres => "postgres",
            Self::MySql => "mysql",
            Self::SqlServer => "sql_server",
        }
    }

    pub fn usual_port(self) -> u16 {
        match self {
            Self::Postgres => 5432,
            Self::MySql => 3306,
            Self::SqlServer => 1433,
        }
    }

    /// The longest name of a table or column.
    fn longest_name(self) -> usize {
        match self {
            Self::Postgres => 63,
            Self::MySql => 64,
            Self::SqlServer => 128,
        }
    }

    /// A name the way SQL writes it: in quotes, with quotes inside doubled, so
    /// that it can never be anything but a name. `None` for a text that no
    /// table or column can have as its name.
    pub fn quoted(self, name: &str) -> Option<String> {
        if !self.is_name(name) {
            return None;
        }
        Some(match self {
            Self::Postgres => format!("\"{}\"", name.replace('"', "\"\"")),
            Self::MySql => format!("`{}`", name.replace('`', "``")),
            Self::SqlServer => format!("[{}]", name.replace(']', "]]")),
        })
    }

    /// Whether a table, schema or column of this engine can have this name.
    pub fn is_name(self, name: &str) -> bool {
        let length = match self {
            Self::Postgres => name.len(),
            Self::MySql => name.chars().count(),
            Self::SqlServer => name.encode_utf16().count(),
        };
        (1..=self.longest_name()).contains(&length) && !name.contains(char::is_control)
    }
}

/// A piece of the SQL of a query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SqlPart {
    Text(String),
    /// `:name`, without the colon.
    Parameter(String),
}

/// Finds the parameters of a query. A colon inside a text, a quoted name or a
/// comment is left alone. More than one statement is refused.
pub fn sql_parts(engine: DatabaseEngine, sql: &str) -> Result<Vec<SqlPart>, String> {
    let bytes = sql.as_bytes();
    let mut parts = Vec::new();
    let mut text_from = 0;
    let mut at = 0;
    let mut ended = false;
    let mut empty = true;
    while at < bytes.len() {
        let rest = &sql[at..];
        let skipped = skipped(engine, rest)?;
        if skipped > 0 {
            let comment = rest.starts_with("--") || rest.starts_with("/*") || rest.starts_with('#');
            if ended && !comment {
                return Err(ONE_STATEMENT.into());
            }
            empty &= comment;
            at += skipped;
            continue;
        }
        let byte = bytes[at];
        if byte.is_ascii_whitespace() {
            at += 1;
            continue;
        }
        if byte == b';' {
            ended = true;
            at += 1;
            continue;
        }
        if ended {
            return Err(ONE_STATEMENT.into());
        }
        empty = false;
        if byte == b':' {
            // `::` is a conversion in PostgreSQL, `:=` an assignment in MySQL.
            if matches!(bytes.get(at + 1), Some(b':' | b'=')) {
                at += 2;
                continue;
            }
            let name: String = rest[1..]
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            if !name.is_empty() && !name.starts_with(|c: char| c.is_ascii_digit()) {
                if text_from < at {
                    parts.push(SqlPart::Text(sql[text_from..at].into()));
                }
                at += 1 + name.len();
                text_from = at;
                parts.push(SqlPart::Parameter(name));
                continue;
            }
        }
        // A whole word, so that the `$` in `a$b$` does not start a text.
        let word = rest
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '$')
            .map(char::len_utf8)
            .sum::<usize>();
        let one = rest.chars().next().map_or(1, char::len_utf8);
        at += if byte == b'$' { one } else { word.max(one) };
    }
    if empty {
        return Err("The query is empty.".into());
    }
    if text_from < sql.len() {
        parts.push(SqlPart::Text(sql[text_from..].into()));
    }
    Ok(parts)
}

/// Whether a query says that it changes something. A net for mistakes and not
/// a lock: a function can change data, too. The lock is the read-only
/// transaction the runtime puts around a query that is not marked.
pub fn changes_data(engine: DatabaseEngine, sql: &str) -> bool {
    const WORDS: &[&str] = &[
        "insert", "update", "delete", "merge", "replace", "drop", "alter", "create", "truncate",
        "grant", "revoke", "exec", "execute", "call", "into", "rename", "copy", "load",
    ];
    // Words that are also something harmless count only as the first one:
    // `REPLACE(a, 'x', 'y')` is a function.
    const FIRST: &[&str] = &[
        "replace", "rename", "copy", "load", "execute", "call", "create",
    ];
    let mut first = true;
    let mut before = String::new();
    let mut at = 0;
    while at < sql.len() {
        let rest = &sql[at..];
        match skipped(engine, rest) {
            Ok(length) if length > 0 => {
                at += length;
                continue;
            }
            Ok(_) => {}
            Err(_) => return false,
        }
        let word: String = rest
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        if word.is_empty() {
            at += rest.chars().next().map_or(1, char::len_utf8);
            continue;
        }
        at += word.len();
        let word = word.to_lowercase();
        // `SELECT … FOR UPDATE` only locks.
        let locks = word == "update" && before == "for";
        if WORDS.contains(&word.as_str()) && !locks && (first || !FIRST.contains(&word.as_str())) {
            return true;
        }
        first = false;
        before = word;
    }
    false
}

const ONE_STATEMENT: &str =
    "A query can have only one statement. Make another query for what comes after the “;”.";

/// The length of the text, quoted name or comment that starts here.
fn skipped(engine: DatabaseEngine, sql: &str) -> Result<usize, String> {
    let to_end = |start: usize, end: &str| -> Result<usize, String> {
        sql[start..]
            .find(end)
            .map(|at| start + at + end.len())
            .ok_or_else(|| format!("The query has a {} without its end.", &sql[..start]))
    };
    if sql.starts_with("--") || (engine == DatabaseEngine::MySql && sql.starts_with('#')) {
        // In MySQL `--` is a comment only before a space: `5--3` is 8.
        let comment = engine != DatabaseEngine::MySql
            || sql.starts_with('#')
            || sql[2..].starts_with(|c: char| c.is_whitespace() || c.is_control())
            || sql.len() == 2;
        if comment {
            return Ok(sql.find('\n').map_or(sql.len(), |at| at + 1));
        }
        return Ok(0);
    }
    if sql.starts_with("/*") {
        if engine == DatabaseEngine::MySql {
            // `/*! … */` is run by the server, so it is no comment at all.
            if sql.starts_with("/*!") || sql.starts_with("/*M!") {
                return Err(
                    "The query has a comment that starts with /*!, which cannot be used \
                            here."
                        .into(),
                );
            }
            return to_end(2, "*/");
        }
        // These two count comments inside comments.
        let (mut depth, mut at) = (1, 2);
        while depth > 0 {
            let rest = &sql.as_bytes()[at..];
            if rest.starts_with(b"/*") {
                (depth, at) = (depth + 1, at + 2);
            } else if rest.starts_with(b"*/") {
                (depth, at) = (depth - 1, at + 2);
            } else if rest.is_empty() {
                return Err("The query has a /* without its end.".into());
            } else {
                at += 1;
            }
        }
        return Ok(at);
    }
    let first = sql.chars().next().unwrap_or(' ');
    let escapes = match engine {
        DatabaseEngine::MySql => matches!(first, '\'' | '"'),
        DatabaseEngine::Postgres => sql.starts_with("E'") || sql.starts_with("e'"),
        DatabaseEngine::SqlServer => false,
    };
    let (start, quote) = match (engine, first) {
        (DatabaseEngine::Postgres, 'E' | 'e') if escapes => (2, b'\''),
        (_, '\'') => (1, b'\''),
        (_, '"') => (1, b'"'),
        (DatabaseEngine::MySql, '`') => (1, b'`'),
        (DatabaseEngine::SqlServer, '[') => (1, b']'),
        (DatabaseEngine::Postgres, '$') => {
            // `$$ … $$` or `$tag$ … $tag$`
            let tag: usize = sql[1..]
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .map(char::len_utf8)
                .sum();
            if sql[1 + tag..].starts_with('$') && !sql[1..].starts_with(|c: char| c.is_numeric()) {
                return to_end(tag + 2, &sql[..tag + 2]);
            }
            return Ok(0);
        }
        _ => return Ok(0),
    };
    let bytes = sql.as_bytes();
    let mut at = start;
    while at < bytes.len() {
        if escapes && bytes[at] == b'\\' {
            at += 2;
        } else if bytes[at] == quote {
            // Two of them are one that belongs to the text.
            if bytes.get(at + 1) != Some(&quote) {
                return Ok(at + 1);
            }
            at += 2;
        } else {
            at += 1;
        }
    }
    Err("The query has a quote without its end.".into())
}

/// A table or a view as the server describes it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TableInfo {
    /// Empty where the engine has none, as in MySQL.
    pub schema: String,
    pub name: String,
    /// Made from other tables, so it can usually only be read.
    pub is_view: bool,
}

/// One column of a table as the server describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnInfo {
    pub name: String,
    pub kind: VariableKind,
    /// How the server calls its type, for example `numeric(12,2)`.
    pub type_name: String,
    /// It has to be given for a new row.
    pub required: bool,
    /// The server fills it in by itself: a running number, or something it
    /// works out.
    pub automatic: bool,
    /// It alone tells the rows apart: the primary key, or something else that
    /// is different for every row.
    pub is_key: bool,
    /// The row of another table it points to.
    pub refers_to: Option<ColumnRef>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnRef {
    pub schema: String,
    pub table: String,
    pub column: String,
}

/// Whether a server is on this computer or in the network around it, as far as
/// its name says. The runtime looks at the address behind the name as well.
pub fn is_private_host(host: &str) -> bool {
    let host = host.trim().trim_start_matches('[').trim_end_matches(']');
    if let Ok(address) = host.parse::<IpAddr>() {
        return is_private_ip(address);
    }
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    !host.is_empty()
        && (!host.contains('.')
            || [".local", ".localhost", ".lan", ".internal", ".home.arpa"]
                .iter()
                .any(|end| host.ends_with(end)))
}

/// Whether an address cannot be reached from the internet.
pub fn is_private_ip(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(ip) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
        IpAddr::V6(ip) => match ip.to_ipv4_mapped() {
            Some(ip) => is_private_ip(IpAddr::V4(ip)),
            None => {
                let first = ip.segments()[0];
                ip.is_loopback() || first & 0xfe00 == 0xfc00 || first & 0xffc0 == 0xfe80
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use DatabaseEngine::{MySql, Postgres, SqlServer};

    fn names(engine: DatabaseEngine, sql: &str) -> Vec<String> {
        let parts = sql_parts(engine, sql).unwrap();
        let mut whole = String::new();
        let mut names = Vec::new();
        for part in parts {
            match part {
                SqlPart::Text(text) => whole.push_str(&text),
                SqlPart::Parameter(name) => {
                    whole.push(':');
                    whole.push_str(&name);
                    names.push(name);
                }
            }
        }
        assert_eq!(whole, sql, "nothing of the query gets lost");
        names
    }

    #[test]
    fn parameters_are_found_only_where_they_are_one() {
        for engine in DatabaseEngine::ALL {
            assert_eq!(
                names(
                    engine,
                    "SELECT ':no', \":no\", a FROM t -- :no\n WHERE b=:yes /* :no */ AND c > :größe;"
                ),
                ["yes", "größe"]
            );
            assert_eq!(names(engine, "SELECT 'it''s :no' WHERE a = :b"), ["b"]);
            assert_eq!(names(engine, "SELECT '12:30'"), [""; 0]);
        }
        assert_eq!(names(Postgres, "SELECT :a::text, x::int"), ["a"]);
        assert_eq!(
            names(Postgres, "SELECT $$ :no $$, $t$ ; :no $$ $t$, :a"),
            ["a"]
        );
        assert_eq!(names(Postgres, "SELECT E'\\' :no', :a"), ["a"]);
        assert_eq!(names(Postgres, "SELECT '\\', :a"), ["a"]);
        assert_eq!(names(Postgres, "SELECT /* /* :no */ :no */ :a"), ["a"]);
        assert_eq!(names(MySql, "SELECT '\\' :no', `:no`, :a # :no"), ["a"]);
        assert_eq!(names(MySql, "SELECT 5--:a"), ["a"]);
        assert_eq!(names(SqlServer, "SELECT [:no]]:no], :a"), ["a"]);
    }

    #[test]
    fn one_statement_and_a_whole_one() {
        for engine in DatabaseEngine::ALL {
            for good in ["SELECT 1;", "SELECT 1 ; -- done", "SELECT ';'"] {
                assert!(sql_parts(engine, good).is_ok(), "{good}");
            }
            for bad in [
                "SELECT 1; DROP TABLE a",
                "SELECT 1;;'x'",
                "SELECT 'a",
                "SELECT /* a",
                "",
                " -- nothing",
                ";",
            ] {
                assert!(sql_parts(engine, bad).is_err(), "{bad}");
            }
        }
        assert!(sql_parts(MySql, "SELECT 1 /*! ; DROP TABLE a */").is_err());
    }

    #[test]
    fn a_query_that_changes_something_is_noticed() {
        for engine in DatabaseEngine::ALL {
            for sql in [
                "insert into a values (1)",
                "/* x */ DELETE FROM a",
                "WITH x AS (UPDATE a SET b = 1 RETURNING b) SELECT * FROM x",
                "SELECT * INTO b FROM a",
                "DROP TABLE a",
            ] {
                assert!(changes_data(engine, sql), "{sql}");
            }
            for sql in [
                "SELECT 'delete', \"update\" FROM a -- drop",
                "SELECT REPLACE(a, 'b', 'c'), updated, deleted_at FROM t",
                "SELECT * FROM a FOR UPDATE",
            ] {
                assert!(!changes_data(engine, sql), "{sql}");
            }
        }
    }

    #[test]
    fn names_stay_names() {
        assert_eq!(Postgres.quoted("a\"b").unwrap(), "\"a\"\"b\"");
        assert_eq!(MySql.quoted("a`b").unwrap(), "`a``b`");
        assert_eq!(SqlServer.quoted("a]b").unwrap(), "[a]]b]");
        assert_eq!(
            Postgres.quoted("Größe der Bestellung").unwrap(),
            "\"Größe der Bestellung\""
        );
        for engine in DatabaseEngine::ALL {
            assert_eq!(engine.quoted(""), None);
            assert_eq!(engine.quoted("a\0b"), None);
            assert_eq!(engine.quoted(&"a".repeat(129)), None);
        }
    }

    #[test]
    fn private_hosts() {
        for good in [
            "localhost",
            "127.0.0.1",
            "10.1.2.3",
            "192.168.1.4",
            "172.16.0.1",
            "::1",
            "[fd00::1]",
            "::ffff:10.0.0.1",
            "dbserver",
            "nas.local",
        ] {
            assert!(is_private_host(good), "{good}");
        }
        for bad in [
            "",
            "8.8.8.8",
            "172.32.0.1",
            "db.example.com",
            "2001:db8::1",
            "::ffff:8.8.8.8",
            "local.example.com",
        ] {
            assert!(!is_private_host(bad), "{bad}");
        }
    }
}
