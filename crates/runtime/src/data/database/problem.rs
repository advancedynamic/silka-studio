//! What can go wrong with a database, in words for the person at the computer.

use std::error::Error;

use super::model::DatabaseEngine;

/// What kind of problem it is, so that the Studio can point at the field to
/// correct.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProblemKind {
    /// The settings cannot be used as they are.
    Settings,
    /// No server has this name.
    UnknownServer,
    /// Nothing answers at this address and port.
    NotReachable,
    /// The connection was there and is not any more.
    Lost,
    /// The user or the password is wrong.
    WrongPassword,
    UnknownDatabase,
    /// The certificate of the server is not one this computer trusts.
    NotTrusted,
    /// The server offers no encryption.
    NoEncryption,
    /// The server refuses a connection without encryption.
    NeedsEncryption,
    /// The user may not do this.
    NotAllowed,
    /// A table or a column that is not there (any more).
    NotThere,
    /// Something like it exists already.
    Exists,
    /// Another table needs this row, or lacks the row it points to.
    Linked,
    /// A field that must be filled in is empty.
    Missing,
    /// A value does not fit its field.
    BadValue,
    /// The source or the server only allows reading.
    ReadOnly,
    /// The SQL has a mistake.
    BadQuery,
    TooSlow,
    /// Too many connections, or somebody else is changing the same.
    Busy,
    TooLarge,
    Stopped,
    Other,
}

/// Why something did not work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub kind: ProblemKind,
    /// What happened and what to do. Never has a password or a value.
    pub message: String,
    /// The words of the server, for somebody who writes a query. They can
    /// repeat values and names, so an application does not show them.
    pub details: String,
}

impl Problem {
    pub(crate) fn new(kind: ProblemKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            details: String::new(),
        }
    }

    pub(super) fn details(mut self, details: impl Into<String>) -> Self {
        self.details = details.into();
        self
    }

    /// The usual words for a kind.
    pub(super) fn of(kind: ProblemKind) -> Self {
        use ProblemKind as Kind;
        Self::new(
            kind,
            match kind {
                Kind::Settings => "The settings of the database are not complete.",
                Kind::UnknownServer => {
                    "There is no server with this name. Check the name and your network connection."
                }
                Kind::NotReachable => {
                    "The database server does not answer. Check its name and port, whether it is \
                     running, and whether you need a VPN or a firewall blocks it."
                }
                Kind::Lost => "The connection to the database was lost. Try again.",
                Kind::WrongPassword => {
                    "The database does not accept this user and password. Check both and try again."
                }
                Kind::UnknownDatabase => {
                    "The server has no database with this name, or this user may not open it."
                }
                Kind::NotTrusted => {
                    "The certificate of the server is not trusted by this computer. When the \
                     server has a certificate of your own organization, choose that certificate \
                     file in the settings."
                }
                Kind::NoEncryption => {
                    "The server does not offer an encrypted connection. Ask the person who manages \
                     it to turn on TLS."
                }
                Kind::NeedsEncryption => {
                    "The server only accepts encrypted connections. Turn on encryption in the \
                     settings."
                }
                Kind::NotAllowed => {
                    "This user may not do this in the database. Ask the person who manages it."
                }
                Kind::NotThere => {
                    "The table or a field does not exist in the database any more. Read the fields \
                     from the database again."
                }
                Kind::Exists => "There is already a record with this value. Use another one.",
                Kind::Linked => {
                    "This is linked to other data: something else still needs it, or what it \
                     points to does not exist."
                }
                Kind::Missing => "A field that has to be filled in is empty.",
                Kind::BadValue => "A value does not fit its field in the database.",
                Kind::ReadOnly => "The data can only be read, not changed.",
                Kind::BadQuery => "The query has a mistake.",
                Kind::TooSlow => {
                    "The database took too long to answer. Try again, or ask for less at once."
                }
                Kind::Busy => "The database is busy. Try again in a moment.",
                Kind::TooLarge => "The answer of the database is too large. Ask for less at once.",
                Kind::Stopped => "Stopped.",
                Kind::Other => "The database refused this.",
            },
        )
    }

    /// Whether the connection cannot be used any more.
    pub(super) fn is_lost(&self) -> bool {
        matches!(self.kind, ProblemKind::Lost | ProblemKind::NotReachable)
    }
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for Problem {}

/// Everything an error says, with the errors behind it.
pub(super) fn whole_text(error: &(dyn Error + 'static)) -> String {
    let mut text = error.to_string();
    let mut next = error.source();
    while let Some(error) = next {
        let more = error.to_string();
        if !text.contains(&more) {
            text.push_str(": ");
            text.push_str(&more);
        }
        next = error.source();
    }
    text
}

/// A problem of the connection itself, from what the TLS library or the
/// computer says about it.
pub(super) fn of_connection(text: String) -> Problem {
    let small = text.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| small.contains(word));
    if has(&["not valid for name", "notvalidforname", "name mismatch"]) {
        return Problem::new(
            ProblemKind::NotTrusted,
            "The certificate of the server is made for another name. Enter the server with the \
             name in its certificate.",
        )
        .details(text);
    }
    if has(&["certificate expired", "certexpired", "expired"]) && small.contains("certificate") {
        return Problem::new(
            ProblemKind::NotTrusted,
            "The certificate of the server has expired. Ask the person who manages it to renew it.",
        )
        .details(text);
    }
    let kind = if has(&[
        "certificate",
        "unknownissuer",
        "unknown issuer",
        "not trusted",
    ]) {
        ProblemKind::NotTrusted
    } else if has(&[
        "failed to lookup",
        "nodename nor servname",
        "name or service not known",
        "no such host",
    ]) {
        ProblemKind::UnknownServer
    } else if has(&["refused", "unreachable", "no route"]) {
        ProblemKind::NotReachable
    } else if has(&["timed out", "timeout"]) {
        ProblemKind::TooSlow
    } else {
        ProblemKind::Lost
    };
    Problem::of(kind).details(text)
}

/// What the number or code of an error of a server means.
pub(super) fn kind_of_code(engine: DatabaseEngine, code: &str) -> ProblemKind {
    use ProblemKind as Kind;
    match engine {
        DatabaseEngine::Postgres => match code {
            "28P01" | "28000" => Kind::WrongPassword,
            "3D000" => Kind::UnknownDatabase,
            "42501" => Kind::NotAllowed,
            "42P01" | "42703" | "3F000" | "42883" => Kind::NotThere,
            "23505" | "23P01" => Kind::Exists,
            "23503" => Kind::Linked,
            "23502" => Kind::Missing,
            "25006" => Kind::ReadOnly,
            "57014" => Kind::TooSlow,
            "53300" | "53200" | "40001" | "40P01" | "55P03" | "57P03" => Kind::Busy,
            "57P01" | "57P02" => Kind::Lost,
            "23514" => Kind::BadValue,
            code if code.starts_with("22") => Kind::BadValue,
            "42804" => Kind::BadValue,
            code if code.starts_with("08") => Kind::Lost,
            code if code.starts_with("42") => Kind::BadQuery,
            _ => Kind::Other,
        },
        DatabaseEngine::MySql => match code {
            "1045" | "1698" | "1862" => Kind::WrongPassword,
            "1044" | "1049" | "1046" => Kind::UnknownDatabase,
            "1142" | "1143" | "1227" | "1370" => Kind::NotAllowed,
            "1146" | "1054" | "1305" | "1051" => Kind::NotThere,
            "1062" | "1586" => Kind::Exists,
            "1451" | "1452" | "1216" | "1217" => Kind::Linked,
            "1048" | "1364" => Kind::Missing,
            "1792" | "1290" | "1836" => Kind::ReadOnly,
            "1317" | "3024" | "1969" => Kind::TooSlow,
            "1040" | "1203" | "1205" | "1213" | "1226" => Kind::Busy,
            "1053" | "1927" => Kind::Lost,
            "3159" => Kind::NeedsEncryption,
            "1406" | "1292" | "1366" | "1264" | "1265" | "1411" | "3140" | "3819" | "4025"
            | "1690" => Kind::BadValue,
            "1064" | "1149" => Kind::BadQuery,
            _ => Kind::Other,
        },
        DatabaseEngine::SqlServer => match code {
            "18456" | "18452" | "18470" | "18487" | "18488" => Kind::WrongPassword,
            "4060" | "911" => Kind::UnknownDatabase,
            "229" | "230" | "262" | "297" | "300" | "916" => Kind::NotAllowed,
            "208" | "207" => Kind::NotThere,
            "2627" | "2601" => Kind::Exists,
            "547" => Kind::Linked,
            "515" => Kind::Missing,
            "3906" => Kind::ReadOnly,
            "1205" | "1222" | "17809" | "10928" | "10929" | "40501" => Kind::Busy,
            "8152" | "2628" | "245" | "241" | "242" | "8114" | "8115" | "8169" | "295" | "220"
            | "248" | "6522" | "6609" | "9420" | "13609" => Kind::BadValue,
            "2812" | "102" | "105" | "156" | "319" | "8155" | "8120" | "137" => Kind::BadQuery,
            _ => Kind::Other,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connection_problems_are_told_apart() {
        for (text, kind) in [
            (
                "invalid peer certificate: UnknownIssuer",
                ProblemKind::NotTrusted,
            ),
            (
                "invalid peer certificate: certificate not valid for name \"db\"",
                ProblemKind::NotTrusted,
            ),
            (
                "Connection refused (os error 61)",
                ProblemKind::NotReachable,
            ),
            (
                "failed to lookup address information: nodename nor servname provided",
                ProblemKind::UnknownServer,
            ),
            ("connection reset by peer", ProblemKind::Lost),
        ] {
            assert_eq!(of_connection(text.into()).kind, kind, "{text}");
        }
        assert!(of_connection("certificate not valid for name".into())
            .message
            .contains("another name"));
    }
}
