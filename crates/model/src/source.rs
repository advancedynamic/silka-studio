//! Where data comes from: a web service, a table on this computer, or rows
//! typed into the Studio.

use serde::{Deserialize, Serialize};

use crate::document::{Extra, PageId, Record, Value, VariableKind};
use crate::formula::{self, ExprKind, TemplatePart};

/// A named source of rows. In formulas `customers.rows`, `.selected`,
/// `.loading`, `.error` and `.count` are available under its name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DataSource {
    /// A formula name, see [`crate::names::is_name`].
    pub name: String,
    pub kind: SourceKind,
    /// The field that identifies a row. A [`SourceKind::Table`] fills it by
    /// itself with 1, 2, 3 and so on; it is not listed in `fields`.
    #[serde(default = "id_field")]
    pub key_field: String,
    /// What a row looks like. For a table this is its complete definition;
    /// for the others it only helps the Studio to suggest names.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<Field>,
    /// Shown on the canvas instead of calling out. Plain values: a formula in
    /// a row is not worked out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sample_rows: Vec<Record>,
    #[serde(flatten)]
    pub extra: Extra,
}

fn id_field() -> String {
    "id".into()
}

/// One kind of source with its settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    Rest(RestSource),
    Table(TableSource),
    Sample(SampleSource),
}

/// One field of a row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Field {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    pub kind: VariableKind,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub required: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Field {
    pub fn new(name: impl Into<String>, title: impl Into<String>, kind: VariableKind) -> Self {
        Self {
            name: name.into(),
            title: title.into(),
            kind,
            required: false,
            extra: Extra::new(),
        }
    }

    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }
}

/// A local SQLite table in the data folder of the user. It is created from
/// [`DataSource::fields`]; lists and records are stored as JSON text.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct TableSource {
    /// See [`is_table_name`].
    pub table: String,
    #[serde(flatten)]
    pub extra: Extra,
}

/// Rows that are part of the project. Changes last until the application
/// closes.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SampleSource {
    pub rows: Vec<Record>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A web service that speaks JSON.
///
/// Texts in `headers`, `path`, `query` and `body` may embed formulas. Besides
/// variables and `user` they can use `input`: what the action passed in. For
/// [`crate::action::Step::CreateRecord`] that is the record, for an update the
/// record with its key, for a delete a record with only the key. Values put
/// into `path` and `query` are percent-encoded by the runtime.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RestSource {
    /// For example `https://api.example.com/v1`.
    pub base_url: String,
    /// Sent with every request of this source.
    pub headers: Vec<Header>,
    pub operations: Vec<Operation>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl RestSource {
    /// The operation that is used for a purpose: the first one that has it.
    pub fn operation_for(&self, purpose: Purpose) -> Option<&Operation> {
        self.operations.iter().find(|op| op.purpose == purpose)
    }

    pub fn operation(&self, name: &str) -> Option<&Operation> {
        self.operations.iter().find(|op| op.name == name)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Header {
    pub name: String,
    pub value: HeaderValue,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Header {
    pub fn new(name: impl Into<String>, value: HeaderValue) -> Self {
        Self {
            name: name.into(),
            value,
            extra: Extra::new(),
        }
    }
}

/// The value of a header, in JSON a text or `{"secret": "api key"}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum HeaderValue {
    Text(String),
    /// Asked from the person who uses the application and kept in the keychain
    /// of the system. The project holds only the name.
    Secret {
        secret: String,
        /// Put before the secret, for example `Bearer `.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        prefix: String,
        #[serde(flatten)]
        extra: Extra,
    },
}

impl HeaderValue {
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text(text.into())
    }

    /// A secret by the name it is asked for, never the secret itself.
    pub fn secret(name: impl Into<String>, prefix: impl Into<String>) -> Self {
        Self::Secret {
            secret: name.into(),
            prefix: prefix.into(),
            extra: Extra::new(),
        }
    }
}

/// One request a web service understands.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Operation {
    /// Shown in the Studio, for example `List customers`.
    pub name: String,
    #[serde(default)]
    pub purpose: Purpose,
    #[serde(default)]
    pub method: Method,
    /// Added to the base address, for example `/customers/{input.id}`.
    pub path: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub query: Vec<QueryItem>,
    /// Sent as JSON; nothing when empty.
    #[serde(default, skip_serializing_if = "crate::value::Value::is_empty")]
    pub body: Value,
    /// Where the rows are in the answer, for example `data.items`. Empty when
    /// the answer is the list itself. See [`Value::at_path`].
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub rows_path: String,
    #[serde(default, skip_serializing_if = "Pagination::is_none")]
    pub pagination: Pagination,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Operation {
    pub fn new(
        name: impl Into<String>,
        purpose: Purpose,
        method: Method,
        path: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            purpose,
            method,
            path: path.into(),
            query: Vec::new(),
            body: Value::Empty,
            rows_path: String::new(),
            pagination: Pagination::None,
            extra: Extra::new(),
        }
    }

    pub fn body(mut self, body: impl Into<Value>) -> Self {
        self.body = body.into();
        self
    }

    pub fn rows_at(mut self, path: impl Into<String>) -> Self {
        self.rows_path = path.into();
        self
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QueryItem {
    pub name: String,
    /// Left out of the address when it is empty.
    pub value: Value,
    #[serde(flatten)]
    pub extra: Extra,
}

impl QueryItem {
    pub fn new(name: impl Into<String>, value: impl Into<Value>) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
            extra: Extra::new(),
        }
    }
}

/// What an operation is for. The record actions and the loading of rows find
/// their operation by it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    List,
    Create,
    Update,
    Delete,
    /// Only used by name, in `CallSource` and to sign in.
    #[default]
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Method {
    #[default]
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

impl Method {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
        }
    }
}

/// How a long list is asked for in parts. Pages are loaded one after another
/// until a part comes back short, or the runtime's limit is reached.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(tag = "by", rename_all = "snake_case")]
pub enum Pagination {
    #[default]
    None,
    /// `?page=2&per_page=50`
    Page {
        page_param: String,
        size_param: String,
        size: u32,
        /// The number of the first page, 0 or 1.
        first: u32,
        #[serde(flatten)]
        extra: Extra,
    },
    /// `?offset=50&limit=50`
    Offset {
        offset_param: String,
        limit_param: String,
        limit: u32,
        #[serde(flatten)]
        extra: Extra,
    },
    /// `?cursor=abc`, where the answer says what comes next.
    Cursor {
        cursor_param: String,
        next_path: String,
        #[serde(flatten)]
        extra: Extra,
    },
}

impl Pagination {
    /// Parts by number, starting at 1.
    pub fn page(page_param: impl Into<String>, size_param: impl Into<String>, size: u32) -> Self {
        Self::Page {
            page_param: page_param.into(),
            size_param: size_param.into(),
            size,
            first: 1,
            extra: Extra::new(),
        }
    }

    pub fn offset(
        offset_param: impl Into<String>,
        limit_param: impl Into<String>,
        limit: u32,
    ) -> Self {
        Self::Offset {
            offset_param: offset_param.into(),
            limit_param: limit_param.into(),
            limit,
            extra: Extra::new(),
        }
    }

    pub fn cursor(cursor_param: impl Into<String>, next_path: impl Into<String>) -> Self {
        Self::Cursor {
            cursor_param: cursor_param.into(),
            next_path: next_path.into(),
            extra: Extra::new(),
        }
    }

    pub fn is_none(&self) -> bool {
        *self == Self::None
    }
}

/// How people sign in. The token goes only to the origin of `source`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SignIn {
    /// A [`SourceKind::Rest`] source.
    pub source: String,
    /// The operation that takes `input` and answers with a token.
    pub operation: String,
    /// Where the token is in the answer, for example `data.token`.
    pub token_path: String,
    /// Where the user is in the answer; becomes `user` in formulas.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub user_path: String,
    /// Where the roles are in the answer: a list of texts, or one text.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub roles_path: String,
    /// The page shown to people who are not signed in.
    pub page: PageId,
    /// The header that carries the token.
    #[serde(default = "authorization")]
    pub header: String,
    /// Put before the token.
    #[serde(default = "bearer")]
    pub prefix: String,
    #[serde(flatten)]
    pub extra: Extra,
}

fn authorization() -> String {
    "Authorization".into()
}

fn bearer() -> String {
    "Bearer ".into()
}

impl SignIn {
    pub fn new(
        source: impl Into<String>,
        operation: impl Into<String>,
        page: impl Into<PageId>,
    ) -> Self {
        Self {
            source: source.into(),
            operation: operation.into(),
            token_path: "token".into(),
            user_path: "user".into(),
            roles_path: "user.roles".into(),
            page: page.into(),
            header: authorization(),
            prefix: bearer(),
            extra: Extra::new(),
        }
    }
}

impl DataSource {
    pub fn new(name: impl Into<String>, kind: SourceKind) -> Self {
        Self {
            name: name.into(),
            kind,
            key_field: id_field(),
            fields: Vec::new(),
            sample_rows: Vec::new(),
            extra: Extra::new(),
        }
    }

    /// The rows to show while designing.
    pub fn design_rows(&self) -> &[Record] {
        match &self.kind {
            SourceKind::Sample(sample) if self.sample_rows.is_empty() => &sample.rows,
            _ => &self.sample_rows,
        }
    }

    /// The names of the fields that are known: the key, the listed fields, and
    /// whatever the example rows have.
    pub fn known_fields(&self) -> Vec<String> {
        let mut names = Vec::new();
        let listed = self.fields.iter().map(|field| &field.name);
        let rows = self.design_rows().iter().flat_map(|row| row.keys());
        if !self.fields.is_empty() || !self.design_rows().is_empty() {
            for name in std::iter::once(&self.key_field).chain(listed).chain(rows) {
                if !name.is_empty() && !names.contains(name) {
                    names.push(name.clone());
                }
            }
        }
        names
    }

    pub(crate) fn defect(&self) -> Option<&'static str> {
        let own: &[Record] = match &self.kind {
            SourceKind::Sample(sample) => &sample.rows,
            _ => &[],
        };
        own.iter()
            .chain(&self.sample_rows)
            .flat_map(|row| row.values())
            .chain(self.request_values())
            .find_map(Value::defect)
    }

    fn request_values(&self) -> impl Iterator<Item = &Value> {
        let operations: &[Operation] = match &self.kind {
            SourceKind::Rest(rest) => &rest.operations,
            _ => &[],
        };
        operations
            .iter()
            .flat_map(|op| op.query.iter().map(|item| &item.value).chain([&op.body]))
    }
}

/// Whether a text can be the name of a local table or one of its fields:
/// small letters, digits and `_`, at most 63 of them. The runtime uses no other
/// text as a name in SQL.
pub fn is_table_name(name: &str) -> bool {
    (1..=63).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        && name.as_bytes()[0].is_ascii_lowercase()
        && !name.starts_with("sqlite_")
}

/// The part of an address that says who is asked: `https://api.example.com`,
/// with the port only when it is unusual. `None` when it is not a web address,
/// or when it carries a user name.
pub fn origin(url: &str) -> Option<String> {
    let (scheme, rest) = url.trim().split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    let usual = match scheme.as_str() {
        "https" => "443",
        "http" => "80",
        _ => return None,
    };
    let end = rest.find(['/', '?', '#', '\\']).unwrap_or(rest.len());
    let authority = rest[..end].to_ascii_lowercase();
    if authority.contains('@') {
        return None;
    }
    let (host, port) = split_port(&authority)?;
    if host.is_empty() || host.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    if port.is_empty() || port == usual {
        Some(format!("{scheme}://{host}"))
    } else {
        Some(format!("{scheme}://{host}:{port}"))
    }
}

fn split_port(authority: &str) -> Option<(&str, &str)> {
    // The colons inside `[::1]` do not start a port.
    let after = authority.rfind(']').map_or(0, |end| end + 1);
    match authority[after..].find(':') {
        Some(colon) => {
            let (host, port) = authority.split_at(after + colon);
            let port = &port[1..];
            (!port.is_empty() && port.parse::<u16>().is_ok()).then_some((host, port))
        }
        None => Some((authority, "")),
    }
}

/// Whether what is sent to this address cannot be read on the way: HTTPS, or
/// this same computer.
pub fn is_private_address(url: &str) -> bool {
    let Some(origin) = origin(url) else {
        return false;
    };
    if origin.starts_with("https://") {
        return true;
    }
    let host = origin.trim_start_matches("http://");
    let host = split_port(host).map_or(host, |(host, _)| host);
    matches!(host, "localhost" | "127.0.0.1" | "[::1]")
}

/// Something that must not be written into a project, because everybody who
/// gets the project or the application could read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExposedSecret {
    pub message: String,
    pub fix: String,
}

/// The passwords, tokens and keys that are written out in a data source. They
/// are recognised by the name of the place they are in, or by their own look;
/// it is a safety net, not a proof that there are none.
pub fn exposed_secrets(source: &DataSource) -> Vec<ExposedSecret> {
    const AS_SECRET: &str =
        "Turn it into a secret. The application then asks for it and keeps it safe.";
    const AS_HEADER: &str =
        "Send it in a header that is a secret, or let the person enter it in an input.";
    let SourceKind::Rest(rest) = &source.kind else {
        return Vec::new();
    };
    let mut found = Vec::new();
    let mut add = |what: String, fix: &str| {
        found.push(ExposedSecret {
            message: format!(
                "{what} holds a secret that everybody who gets the application can read."
            ),
            fix: fix.into(),
        });
    };
    for header in &rest.headers {
        let name = &header.name;
        match &header.value {
            HeaderValue::Text(text) => {
                if names_secret(name) && holds_literal(text) || looks_secret(text) {
                    add(format!("The header “{name}”"), AS_SECRET);
                }
            }
            HeaderValue::Secret { secret, prefix, .. } => {
                if is_key_like(secret) || looks_secret(prefix) {
                    add(
                        format!("The header “{name}”"),
                        "Enter only a name for the secret, such as “api key”. The application asks for the secret itself.",
                    );
                }
            }
        }
    }
    let authority = rest.base_url.split("://").nth(1).unwrap_or_default();
    let authority = authority.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.contains('@') || address_has_secret(&rest.base_url) {
        add(format!("The address of “{}”", source.name), AS_HEADER);
    }
    for operation in &rest.operations {
        let name = &operation.name;
        if address_has_secret(&operation.path) {
            add(format!("The path of “{name}”"), AS_HEADER);
        }
        for item in &operation.query {
            if value_has_secret(&item.name, &item.value) {
                add(format!("“{}” in “{name}”", item.name), AS_HEADER);
            }
        }
        if value_has_secret("", &operation.body) {
            add(format!("What “{name}” sends"), AS_HEADER);
        }
    }
    found
}

/// Whether something with this name usually holds a secret: `X-Api-Key`,
/// `accessToken`, `password`; but not `token_type` or `author`.
pub(crate) fn names_secret(name: &str) -> bool {
    let mut words: Vec<String> = Vec::new();
    let mut small = false;
    for c in name.chars() {
        if !c.is_alphanumeric() {
            words.push(String::new());
            small = false;
            continue;
        }
        if words.is_empty() || (c.is_uppercase() && small) {
            words.push(String::new());
        }
        small = c.is_lowercase();
        if let Some(word) = words.last_mut() {
            word.extend(c.to_lowercase());
        }
    }
    words.retain(|word| !word.is_empty());
    const SECRET: &[&str] = &[
        "authorization",
        "token",
        "secret",
        "password",
        "passwd",
        "passcode",
        "passphrase",
        "pwd",
        "cookie",
        "apikey",
    ];
    const ABOUT: &[&str] = &[
        "type", "path", "url", "count", "limit", "name", "field", "hint", "help", "label",
        "length", "required", "enabled", "consent",
    ];
    let last = words.last().map(String::as_str).unwrap_or_default();
    if ABOUT.contains(&last) {
        return false;
    }
    words.iter().any(|word| SECRET.contains(&word.as_str()))
        || words.windows(2).any(|pair| {
            pair[1] == "key"
                && ["api", "access", "private", "auth", "secret"].contains(&pair[0].as_str())
        })
}

/// Whether a template has text of its own besides its formulas and the words
/// that say what kind of token follows.
fn holds_literal(template: &str) -> bool {
    let mut literal = String::new();
    match formula::parse_template(template) {
        Ok(parts) => {
            for part in parts {
                match part {
                    TemplatePart::Text(text) => literal.push_str(&text),
                    TemplatePart::Formula(expr) => {
                        if let ExprKind::Text(text) = expr.kind {
                            literal.push_str(&text);
                        }
                    }
                }
            }
        }
        Err(_) => literal.push_str(template),
    }
    literal.split_whitespace().any(|word| {
        !["bearer", "basic", "token", "apikey", "key"].contains(&word.to_lowercase().as_str())
    })
}

/// The way well-known services write their keys.
fn looks_secret(text: &str) -> bool {
    const STARTS: &[&str] = &[
        "sk_live_",
        "sk_test_",
        "sk-",
        "rk_live_",
        "ghp_",
        "gho_",
        "github_pat_",
        "glpat-",
        "xoxb-",
        "xoxp-",
        "AKIA",
        "AIza",
        "eyJ",
    ];
    text.split_whitespace()
        .any(|word| word.len() >= 12 && STARTS.iter().any(|start| word.starts_with(start)))
}

/// Whether a name for a secret is more likely the secret itself.
fn is_key_like(name: &str) -> bool {
    let name = name.trim();
    looks_secret(name)
        || (name.len() >= 16
            && !name.contains(char::is_whitespace)
            && name.bytes().filter(u8::is_ascii_digit).count() >= 3
            && name.bytes().any(|b| b.is_ascii_alphabetic()))
}

fn address_has_secret(address: &str) -> bool {
    let Some((_, query)) = address.split_once('?') else {
        return false;
    };
    query.split('&').any(|pair| {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        names_secret(name) && holds_literal(value) || looks_secret(value)
    })
}

pub(crate) fn value_has_secret(name: &str, value: &Value) -> bool {
    match value {
        Value::Text(text) => names_secret(name) && holds_literal(text) || looks_secret(text),
        Value::Formula(formula) => {
            names_secret(name)
                && formula::parse(&formula.0)
                    .is_ok_and(|expr| matches!(expr.kind, ExprKind::Text(text) if !text.is_empty()))
        }
        Value::List(items) => items.iter().any(|item| value_has_secret(name, item)),
        Value::Record(fields) => fields.iter().any(|(key, item)| value_has_secret(key, item)),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins() {
        for (url, wanted) in [
            (
                "https://API.example.com/v1?x=1",
                Some("https://api.example.com"),
            ),
            (
                "https://api.example.com:443",
                Some("https://api.example.com"),
            ),
            ("http://localhost:3000/a:b", Some("http://localhost:3000")),
            ("http://[::1]:80/", Some("http://[::1]")),
            ("https://good.com@evil.com/", None),
            ("https://", None),
            ("https://a:99999", None),
            ("ftp://a", None),
            ("example.com", None),
        ] {
            assert_eq!(origin(url).as_deref(), wanted, "{url}");
        }
    }

    #[test]
    fn plain_http_is_private_only_at_home() {
        assert!(is_private_address("https://example.com"));
        assert!(is_private_address("http://localhost:8080/api"));
        assert!(is_private_address("http://127.0.0.1"));
        assert!(is_private_address("http://[::1]:9000"));
        assert!(!is_private_address("http://example.com"));
        assert!(!is_private_address("http://localhost.evil.com"));
        assert!(!is_private_address("http://localhost@evil.com"));
        assert!(!is_private_address("http://evil.com\\@localhost"));
    }

    #[test]
    fn sources_round_trip() {
        let mut list = Operation::new("List", Purpose::List, Method::Get, "/c").rows_at("data");
        list.query
            .push(QueryItem::new("q", Value::formula("input.q")));
        list.pagination = Pagination::page("page", "size", 50);
        let source = DataSource::new(
            "customers",
            SourceKind::Rest(RestSource {
                base_url: "https://example.com".into(),
                headers: vec![
                    Header::new("Accept", HeaderValue::Text("application/json".into())),
                    Header::new("X-Key", HeaderValue::secret("api key", "")),
                ],
                operations: vec![list],
                extra: Extra::new(),
            }),
        );
        let json = serde_json::to_value(&source).unwrap();
        assert_eq!(
            json["kind"]["rest"]["headers"][1]["value"],
            serde_json::json!({"secret": "api key"})
        );
        assert_eq!(serde_json::from_value::<DataSource>(json).unwrap(), source);
    }

    #[test]
    fn unknown_fields_of_every_part_are_kept() {
        for pagination in [
            serde_json::json!({"by": "page", "page_param": "p", "size_param": "s", "size": 5, "first": 0}),
            serde_json::json!({"by": "offset", "offset_param": "o", "limit_param": "l", "limit": 5}),
            serde_json::json!({"by": "cursor", "cursor_param": "c", "next_path": "n"}),
        ] {
            let mut json = serde_json::json!({
                "name": "s", "key_field": "id", "later": 1,
                "fields": [{"name": "a", "kind": "text", "later": 1}],
                "kind": {"rest": {
                    "base_url": "", "later": 1,
                    "headers": [
                        {"name": "a", "value": {"secret": "a", "later": 1}, "later": 1}
                    ],
                    "operations": [{
                        "name": "l", "purpose": "list", "method": "GET", "path": "", "later": 1,
                        "query": [{"name": "q", "value": "", "later": 1}],
                        "pagination": pagination
                    }]
                }}
            });
            json["kind"]["rest"]["operations"][0]["pagination"]["later"] = 1.into();
            let source: DataSource = serde_json::from_value(json.clone()).unwrap();
            assert_eq!(serde_json::to_value(&source).unwrap(), json);
        }
    }

    #[test]
    fn secrets_are_recognised_and_harmless_texts_are_not() {
        let source = |change: &dyn Fn(&mut RestSource)| {
            let mut rest = RestSource {
                base_url: "https://a.com".into(),
                operations: vec![Operation::new("l", Purpose::List, Method::Get, "/")],
                ..RestSource::default()
            };
            change(&mut rest);
            DataSource::new("s", SourceKind::Rest(rest))
        };
        let header = |name: &str, value: HeaderValue| {
            source(&|rest| rest.headers.push(Header::new(name, value.clone())))
        };
        let query = |name: &str, value: Value| {
            source(&|rest| {
                let item = QueryItem::new(name, value.clone());
                rest.operations[0].query.push(item);
            })
        };
        for (bad, source) in [
            header("Authorization", HeaderValue::text("Bearer abc")),
            header("authorization", HeaderValue::text("{\"abc\"}")),
            header("X-Api-Key", HeaderValue::text("abc")),
            header("accessToken", HeaderValue::text("a{b}")),
            header("X-Other", HeaderValue::text("sk_live_abcdef")),
            header("X-Key", HeaderValue::secret("f3a9c1d27be84410a6", "")),
            query("api_key", "abc".into()),
            query("api_key", Value::formula("\"abc\"")),
            source(&|rest| rest.base_url = "https://me:abc@a.com".into()),
            source(&|rest| rest.base_url = "https://a.com?token=abc".into()),
            source(&|rest| rest.operations[0].path = "/a?x=1&api-key=abc".into()),
            source(&|rest| {
                rest.operations[0].body =
                    Value::record([("user", Value::record([("password", "abc")]))]);
            }),
        ]
        .iter()
        .enumerate()
        {
            assert_eq!(exposed_secrets(source).len(), 1, "{bad}");
        }
        for (good, source) in [
            header("Authorization", HeaderValue::text("Bearer {api_token}")),
            header("Authorization", HeaderValue::text("Bearer ")),
            header("Authorization", HeaderValue::secret("api key", "Bearer ")),
            header("Accept", HeaderValue::text("application/json")),
            header("X-Author", HeaderValue::text("Ana")),
            query("token_type", "short".into()),
            query("max_tokens", 100.into()),
            query("token", Value::formula("input.token")),
            source(&|rest| rest.operations[0].path = "/a?token={input.token}".into()),
            source(&|rest| rest.operations[0].path = "/password?next=home".into()),
        ]
        .iter()
        .enumerate()
        {
            assert_eq!(exposed_secrets(source), [], "{good}");
        }
    }

    #[test]
    fn table_names() {
        assert!(is_table_name("order_lines2"));
        for bad in [
            "",
            "Orders",
            "a b",
            "a;drop",
            "a\"",
            "1a",
            "_a",
            "sqlite_x",
            &"a".repeat(64),
        ] {
            assert!(!is_table_name(bad), "{bad}");
        }
    }
}
