//! Data sources from what people already have: the description of a web
//! service, a Postman collection, a command that was copied from a
//! documentation, an answer of a service, or a table of a database.
//!
//! What is read here comes from somewhere else. Keys and passwords in it are
//! never taken over; their place becomes a secret with a name. Texts are taken
//! as texts, so that nothing in them runs as a formula.

mod curl;
mod openapi;
mod postman;
mod shape;

use std::collections::BTreeSet;
use std::fmt;

use crate::database::{ColumnInfo, DatabaseSource, TableInfo};
use crate::document::{Record, Value, VariableKind};
use crate::names::{clean_name, free_name, singular};
use crate::source::{
    looks_secret, names_secret, origin, BodyKind, DataSource, Field, Header, HeaderValue, Method,
    OAuth, Operation, Pagination, Purpose, QueryItem, RestSource, SourceKind,
};
use shape::{field_kind, fields_of, find_rows, Property, Shape};

/// What was read. The names of the sources are free among themselves, not in
/// a project; see [`Imported::fit`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Imported {
    /// One for every kind of record the service has.
    pub sources: Vec<DataSource>,
    /// Signing in through the browser, when the service describes it. It can
    /// go into [`crate::source::SignIn::oauth`].
    pub oauth: Option<OAuth>,
    /// What still has to be done or was left out, in sentences for the user.
    pub notes: Vec<String>,
}

impl Imported {
    /// Gives every source a name that is free in a project.
    pub fn fit(&mut self, taken: &dyn Fn(&str) -> bool) {
        let mut used: BTreeSet<String> = BTreeSet::new();
        for source in &mut self.sources {
            source.name = free_name(&source.name, &|name| taken(name) || used.contains(name));
            used.insert(source.name.clone());
        }
    }

    fn note(&mut self, text: impl Into<String>) {
        let text = text.into();
        if !self.notes.contains(&text) {
            self.notes.push(text);
        }
    }
}

/// Why something cannot be read, as a sentence for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportError(pub String);

impl fmt::Display for ImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ImportError {}

fn error(text: impl Into<String>) -> ImportError {
    ImportError(text.into())
}

/// Finds out what a pasted text or an opened file is, and reads it.
pub fn import(text: &str) -> Result<Imported, ImportError> {
    let text = text.trim_start_matches('\u{feff}').trim();
    if text.is_empty() {
        return Err(error("There is nothing to read. Paste a text first."));
    }
    if curl::is_curl(text) {
        return curl(text);
    }
    let looks_json = text.starts_with(['{', '[']);
    if looks_json {
        let json: serde_json::Value = serde_json::from_str(text).map_err(|why| {
            error(format!(
                "This text is not complete: something is wrong in line {}.",
                why.line()
            ))
        })?;
        if openapi::is_description(&json) {
            return openapi::read(&json);
        }
        if postman::is_collection(&json) {
            return postman::read(&json);
        }
        return answer(text, "");
    }
    if text
        .lines()
        .any(|line| line.starts_with("openapi:") || line.starts_with("swagger:"))
    {
        return open_api(text);
    }
    Err(error(
        "This is not something that can be read. Paste a curl command, the JSON answer of a \
         service, a Postman collection, or an OpenAPI description.",
    ))
}

/// An OpenAPI 3 description, as JSON or YAML.
pub fn open_api(text: &str) -> Result<Imported, ImportError> {
    let json: serde_json::Value = if text.trim_start().starts_with('{') {
        serde_json::from_str(text).map_err(|why| (why.line(), why.to_string()))
    } else {
        serde_yaml_ng::from_str(text).map_err(|why| {
            let line = why.location().map_or(1, |place| place.line());
            (line, why.to_string())
        })
    }
    .map_err(|(line, _)| {
        error(format!(
            "The description cannot be read: something is wrong in line {line}."
        ))
    })?;
    openapi::read(&json)
}

/// A collection that was exported from Postman, version 2.0 or 2.1.
pub fn postman(text: &str) -> Result<Imported, ImportError> {
    let json = serde_json::from_str(text)
        .map_err(|_| error("This is not a Postman collection. Export it again as JSON."))?;
    postman::read(&json)
}

/// A curl command, as documentations and browsers give it.
pub fn curl(text: &str) -> Result<Imported, ImportError> {
    curl::read(text)
}

/// An answer of a service, and where it came from. The address may be empty.
pub fn answer(text: &str, address: &str) -> Result<Imported, ImportError> {
    let json: serde_json::Value = serde_json::from_str(text).map_err(|why| {
        error(format!(
            "This is not the JSON answer of a service: something is wrong in line {}.",
            why.line()
        ))
    })?;
    let mut request = Request::new("List", Method::Get, address.trim());
    let value = Value::from_json(json);
    let shape = Shape::of(&value);
    if find_rows(&shape).is_none() {
        return Err(error(
            "There is no list of records in this answer. Paste the answer to a request that \
             gives a list.",
        ));
    }
    request.answer = Some(shape);
    request.sample = value;
    let mut result = Imported::default();
    if address.trim().is_empty() {
        result.note("Enter the address of the service.");
    }
    build("Records", vec![request], &mut result)?;
    Ok(result)
}

/// A source that is ready to use, from the description of a table.
/// `connection` says how to reach the server; its table is replaced.
pub fn from_table(
    connection: &DatabaseSource,
    table: &TableInfo,
    columns: &[ColumnInfo],
) -> DataSource {
    let mut base = connection.clone();
    base.schema.clone_from(&table.schema);
    base.table.clone_from(&table.name);
    base.read_only |= table.is_view;
    let name = free_name(&table.name, &|_| false);
    let mut source = DataSource::new(name, SourceKind::Database(base));
    let key = columns.iter().find(|column| column.is_key);
    source.key_field = key.map(|key| key.name.clone()).unwrap_or_default();
    source.fields = columns
        .iter()
        // The key is always known; it is listed when somebody has to enter it.
        .filter(|column| !(column.is_key && column.automatic))
        .map(|column| {
            let mut field = Field::new(&column.name, titled(&column.name), column.kind);
            field.required = column.required;
            field.automatic = column.automatic;
            let kind = column.type_name.to_lowercase();
            field.with_time = column.kind == VariableKind::Date
                && (kind.contains("time") || kind.contains("stamp"));
            field
        })
        .collect();
    source.sample_rows = invented_rows(&source);
    source
}

/// Rows to design with, made up from the fields. Real rows are not taken: what
/// is in a project is copied and shared, and these could be about people.
fn invented_rows(source: &DataSource) -> Vec<Record> {
    let text = |n: u32, field: &Field| match field.kind {
        VariableKind::Text => Value::text(format!("{} {n}", field.title)),
        VariableKind::Number => Value::Number(f64::from(n)),
        VariableKind::YesNo => Value::Bool(n % 2 == 1),
        VariableKind::Date if field.with_time => Value::text(format!("2026-01-0{n}T09:00:00")),
        VariableKind::Date => Value::text(format!("2026-01-0{n}")),
        VariableKind::List | VariableKind::Record => Value::Empty,
    };
    (1..=3)
        .map(|n| {
            let mut row: Record = source
                .fields
                .iter()
                .map(|field| (field.name.clone(), text(n, field)))
                .collect();
            if !source.key_field.is_empty() {
                row.entry(source.key_field.clone())
                    .or_insert(Value::Number(f64::from(n)));
            }
            row
        })
        .collect()
}

/// `first_name` and `firstName` → `First name`
pub(crate) fn titled(name: &str) -> String {
    let mut text = String::new();
    let mut small = false;
    for c in name.chars() {
        if c.is_whitespace() || matches!(c, '_' | '-' | '.') {
            if !text.is_empty() && !text.ends_with(' ') {
                text.push(' ');
            }
            small = false;
            continue;
        }
        if c.is_uppercase() && small {
            text.push(' ');
            text.extend(c.to_lowercase());
        } else if text.is_empty() {
            text.extend(c.to_uppercase());
        } else {
            text.push(c);
        }
        small = c.is_lowercase() || c.is_ascii_digit();
    }
    text.trim_end().to_string()
}

/// A text that stays as it is where formulas may be embedded.
fn plain(text: &str) -> String {
    text.replace('{', "{{").replace('}', "}}")
}

/// `{input.id}`, for a value the action has to give.
fn from_input(name: &str) -> String {
    format!("{{{}}}", crate::formula::field_path("input", name))
}

/// One request, wherever it was described.
struct Request {
    name: String,
    method: Method,
    /// The whole address without the query. Values from the application are
    /// embedded formulas.
    address: String,
    query: Vec<QueryItem>,
    headers: Vec<Header>,
    body: Value,
    body_kind: BodyKind,
    files: Vec<String>,
    /// What the fields of the body are, when that is known.
    sends: Option<Shape>,
    answer: Option<Shape>,
    /// An answer that was there, for example rows.
    sample: Value,
}

impl Request {
    fn new(name: &str, method: Method, address: &str) -> Self {
        Self {
            name: name.into(),
            method,
            address: address.into(),
            query: Vec::new(),
            headers: Vec::new(),
            body: Value::Empty,
            body_kind: BodyKind::Json,
            files: Vec::new(),
            sends: None,
            answer: None,
            sample: Value::Empty,
        }
    }

    /// Takes a header of a request, without what the runtime sends by itself
    /// and without the value of a key.
    fn header(&mut self, name: &str, value: &str, notes: &mut Imported) {
        let name = name.trim();
        let value = value.trim();
        let small = name.to_lowercase();
        const BY_ITSELF: &[&str] = &[
            "accept-encoding",
            "accept-language",
            "connection",
            "content-length",
            "content-type",
            "dnt",
            "host",
            "origin",
            "postman-token",
            "priority",
            "referer",
            "user-agent",
        ];
        let usual = small == "accept" && (value.contains("application/json") || value == "*/*");
        if name.is_empty()
            || usual
            || BY_ITSELF.contains(&small.as_str())
            || small.starts_with("sec-")
        {
            return;
        }
        if small == "cookie" {
            notes.note(
                "The request had cookies of a browser. They were left out, because they stop \
                 working after a while. Use a key of the service or signing in.",
            );
            return;
        }
        let is_secret = names_secret(name) || looks_secret(value);
        let value = if is_secret {
            let (prefix, title) = match value.split_once(' ') {
                Some((kind, _)) if small == "authorization" => (
                    format!("{kind} "),
                    if kind.eq_ignore_ascii_case("basic") {
                        "user and password in Base64".to_string()
                    } else {
                        "access token".to_string()
                    },
                ),
                _ => (String::new(), secret_name(name)),
            };
            notes.note(kept_out(&title));
            HeaderValue::secret(title, prefix)
        } else {
            HeaderValue::text(value)
        };
        self.headers.push(Header::new(name, value));
    }

    fn query_item(&mut self, name: &str, value: Value, notes: &mut Imported) {
        let text = match &value {
            Value::Text(text) => text.clone(),
            _ => String::new(),
        };
        if names_secret(name) || looks_secret(&text) {
            let title = secret_name(name);
            notes.note(kept_out(&title));
            self.query.push(QueryItem::secret(name, title));
        } else {
            self.query.push(QueryItem::new(name, value));
        }
    }

    /// The parts of the path behind the server.
    fn parts(&self) -> Vec<&str> {
        path_of(&self.address)
            .split('/')
            .filter(|part| !part.is_empty())
            .collect()
    }

    /// Whether it is about one record and not about all of them.
    fn is_one(&self) -> bool {
        self.parts().last().is_some_and(|part| part.contains('{'))
    }

    /// The words of the path, which say what it is about.
    fn about(&self) -> Vec<String> {
        self.parts()
            .into_iter()
            .filter(|part| !part.contains('{') && !is_common(part))
            .map(str::to_string)
            .collect()
    }
}

/// Takes the body of a request. A password in it becomes a value the
/// application has to give, and so does the name that goes with it: the one in
/// the example is not that of the person who will sign in.
fn sent(request: &mut Request, body: Value) {
    let names_person = |name: &str| {
        let name = name.to_lowercase();
        let parts = ["mail", "user", "login", "phone", "account"];
        name == "name" || parts.iter().any(|part| name.contains(part))
    };
    fn without_secrets(name: &str, value: Value) -> Value {
        match value {
            Value::Record(fields) => Value::Record(
                fields
                    .into_iter()
                    .map(|(name, value)| {
                        let value = without_secrets(&name, value);
                        (name, value)
                    })
                    .collect(),
            ),
            Value::List(items) => Value::List(
                items
                    .into_iter()
                    .map(|item| without_secrets(name, item))
                    .collect(),
            ),
            Value::Text(text) if names_secret(name) || looks_secret(&text) => {
                Value::formula(crate::formula::field_path("input", name))
            }
            value => value,
        }
    }
    let shape = Shape::of(&body);
    request.sends = matches!(shape, Shape::Record(_)).then_some(shape);
    request.body = without_secrets("value", body);
    if let Value::Record(fields) = &mut request.body {
        let has_password = fields
            .iter()
            .any(|(name, value)| names_secret(name) && matches!(value, Value::Formula(_)));
        for (name, value) in fields.iter_mut().filter(|_| has_password) {
            if matches!(value, Value::Text(_)) && names_person(name) {
                *value = Value::formula(crate::formula::field_path("input", name));
            }
        }
    }
}

fn kept_out(title: &str) -> String {
    format!(
        "The key for “{title}” was not taken over. The application asks each person for it and \
         keeps it in the keychain."
    )
}

fn secret_name(name: &str) -> String {
    let mut words = titled(name).to_lowercase();
    if let Some(rest) = words.strip_prefix("x ") {
        words = rest.to_string();
    }
    words
}

fn path_of(address: &str) -> &str {
    let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
    if rest.len() == address.len() {
        return rest;
    }
    rest.find('/').map_or("", |at| &rest[at..])
}

/// Parts of an address that are in front of everything a service has.
fn is_common(part: &str) -> bool {
    let small = part.to_lowercase();
    let is_version = small.strip_prefix('v').is_some_and(|rest| {
        rest.starts_with(|c: char| c.is_ascii_digit())
            && rest.chars().all(|c| c.is_ascii_digit() || c == '.')
    });
    is_version || ["api", "rest", "public", "json"].contains(&small.as_str())
}

/// Sorts requests into sources, each with the records of one kind.
fn build(title: &str, requests: Vec<Request>, result: &mut Imported) -> Result<(), ImportError> {
    if requests.is_empty() {
        return Err(error("There is no request in it that can be used."));
    }
    let lists = |request: &Request| {
        request.method == Method::Get
            && !request.is_one()
            && request
                .answer
                .as_ref()
                .is_none_or(|shape| find_rows(shape).is_some())
    };
    // Everything belongs to the list with the longest path in front of it.
    let list_paths: Vec<(String, Vec<String>)> = requests
        .iter()
        .filter(|request| lists(request))
        .map(|request| (server_of(&request.address), request.about()))
        .collect();
    let mut groups: Vec<(String, Vec<String>, Vec<Request>)> = Vec::new();
    for request in requests {
        let server = server_of(&request.address);
        let about = request.about();
        let home = list_paths
            .iter()
            .filter(|(other, path)| *other == server && about.starts_with(path))
            .map(|(_, path)| path.clone())
            .max_by_key(Vec::len);
        let home = home.unwrap_or_else(|| about.iter().take(1).cloned().collect());
        match groups
            .iter_mut()
            .find(|(other, path, _)| *other == server && *path == home)
        {
            Some((_, _, all)) => all.push(request),
            None => groups.push((server, home, vec![request])),
        }
    }
    let mut names: BTreeSet<String> = BTreeSet::new();
    for (_, about, requests) in groups {
        let wanted = about.last().map_or(title, String::as_str);
        let wanted = match clean_name(wanted).is_empty() {
            true => title,
            false => wanted,
        };
        let name = free_name(wanted, &|name| names.contains(name));
        names.insert(name.clone());
        let source = source_of(name, requests, &lists, result);
        result.sources.push(source);
    }
    Ok(())
}

fn server_of(address: &str) -> String {
    let path = path_of(address);
    address[..address.len() - path.len()].to_lowercase()
}

fn source_of(
    name: String,
    mut requests: Vec<Request>,
    lists: &dyn Fn(&Request) -> bool,
    result: &mut Imported,
) -> DataSource {
    let base = common_base(&requests);
    // The shortest path is the list itself, and not one of a special kind.
    let list = (0..requests.len())
        .filter(|at| lists(&requests[*at]))
        .min_by_key(|at| requests[*at].parts().len());

    let row: Option<(String, Vec<Property>)> = list
        .and_then(|at| requests[at].answer.as_ref())
        .and_then(find_rows)
        .or_else(|| {
            let sent = requests.iter().filter_map(|request| {
                let changes = matches!(request.method, Method::Post | Method::Put | Method::Patch);
                fields_of(request.sends.as_ref().filter(|_| changes)?)
            });
            sent.max_by_key(Vec::len)
                .map(|fields| (String::new(), fields))
        });
    let (rows_path, properties) = row.unwrap_or_default();
    let key = key_of(&name, &properties, &requests);

    let mut source = DataSource::new(name, SourceKind::Rest(RestSource::default()));
    if let Some(key) = &key {
        source.key_field.clone_from(key);
    } else if list.is_some() && !properties.is_empty() {
        result.note(format!(
            "Choose the field of “{}” that is different for every record.",
            source.name
        ));
    }
    let created = requests
        .iter()
        .find(|request| request.method == Method::Post && !request.is_one())
        .and_then(|request| fields_of(request.sends.as_ref()?));
    source.fields = properties
        .iter()
        .filter(|property| property.name != source.key_field)
        .map(|property| {
            let mut field = Field::new(
                &property.name,
                titled(&property.name),
                field_kind(&property.shape),
            );
            field.with_time = property.shape == Shape::Moment;
            match &created {
                Some(sent) => match sent.iter().find(|one| one.name == property.name) {
                    Some(sent) => field.required = sent.required,
                    None => field.automatic = true,
                },
                None => field.automatic = property.automatic,
            }
            field
        })
        .collect();
    if let Some(at) = list {
        let rows = requests[at].sample.at_path(&rows_path).cloned();
        if let Some(Value::List(rows)) = rows {
            source.sample_rows = rows.into_iter().filter_map(example).take(5).collect();
        }
        if source.sample_rows.iter().all(Record::is_empty) {
            source.sample_rows = invented_rows(&source);
        }
    }

    let mut rest = RestSource {
        base_url: base.clone(),
        ..RestSource::default()
    };
    let mut used: BTreeSet<Purpose> = BTreeSet::new();
    let has_patch = requests
        .iter()
        .any(|request| request.method == Method::Patch && request.is_one());
    let mut operations = Vec::new();
    for (at, request) in requests.iter_mut().enumerate() {
        let one = request.is_one();
        let wanted = match request.method {
            Method::Get if list == Some(at) => Purpose::List,
            Method::Post if !one && creates(request, list.is_some()) => Purpose::Create,
            Method::Patch if one => Purpose::Update,
            Method::Put if one && !has_patch => Purpose::Update,
            Method::Delete if one => Purpose::Delete,
            _ => Purpose::Other,
        };
        let purpose = if wanted == Purpose::Other || used.insert(wanted) {
            wanted
        } else {
            Purpose::Other
        };
        for header in std::mem::take(&mut request.headers) {
            let known = rest
                .headers
                .iter()
                .any(|known| known.name.eq_ignore_ascii_case(&header.name));
            if !known {
                rest.headers.push(header);
            }
        }
        operations.push(operation_of(
            request,
            purpose,
            &base,
            &source,
            &rows_path,
            key.as_deref(),
            result,
        ));
    }
    // The list first, then what is done with a record.
    operations.sort_by_key(|operation| operation.purpose);
    let mut titles: BTreeSet<String> = BTreeSet::new();
    for operation in &mut operations {
        let wanted = operation.name.clone();
        let mut number = 2;
        while !titles.insert(operation.name.clone()) {
            operation.name = format!("{wanted} {number}");
            number += 1;
        }
    }
    rest.operations = operations;
    if origin(&rest.base_url).is_none() && !rest.base_url.is_empty() {
        result.note(format!(
            "Enter the address of the service for “{}”: “{}” is not a complete one.",
            source.name, rest.base_url
        ));
    }
    source.kind = SourceKind::Rest(rest);
    source
}

/// Whether a request to a place without a record adds one there.
fn creates(request: &Request, has_list: bool) -> bool {
    const OTHER: &[&str] = &[
        "auth",
        "authenticate",
        "login",
        "logout",
        "oauth",
        "query",
        "refresh",
        "search",
        "session",
        "sessions",
        "sign-in",
        "signin",
        "token",
    ];
    let last = request.about().last().map(|part| part.to_lowercase());
    let last = last.unwrap_or_default();
    if OTHER.contains(&last.as_str()) {
        return false;
    }
    // Behind a record there is usually something to do with it.
    let parts = request.parts();
    let after_one = parts.iter().any(|part| part.contains('{'));
    !(after_one && has_list)
}

/// The start all addresses share: the server, and a part such as `/api/v1`.
fn common_base(requests: &[Request]) -> String {
    let Some(first) = requests.first() else {
        return String::new();
    };
    let server = &first.address[..first.address.len() - path_of(&first.address).len()];
    let mut base = server.to_string();
    for (at, part) in first.parts().into_iter().enumerate() {
        let same = requests
            .iter()
            .all(|request| request.parts().get(at) == Some(&part));
        if !same || !is_common(part) {
            break;
        }
        base.push('/');
        base.push_str(part);
    }
    base
}

fn key_of(name: &str, properties: &[Property], requests: &[Request]) -> Option<String> {
    let known = |wanted: &str| {
        properties
            .iter()
            .find(|property| property.name.eq_ignore_ascii_case(wanted))
            .map(|property| property.name.clone())
    };
    // `/customers/{customerNumber}` names it, when a record has it.
    let named = requests
        .iter()
        .filter(|request| request.is_one())
        .find_map(|request| input_name(request.parts().last()?));
    let one = singular(name);
    ["id", "_id", "uuid", "guid"]
        .into_iter()
        .map(str::to_string)
        .chain(named.clone())
        .chain([
            format!("{one}_id"),
            format!("{one}id"),
            "key".into(),
            "code".into(),
        ])
        .find_map(|wanted| known(&wanted))
        .or(named.filter(|_| properties.is_empty()))
}

/// The name in `{input.name}` or `{input["name"]}`.
fn input_name(part: &str) -> Option<String> {
    let start = part.find("{input")?;
    let inside = part[start + 6..].split('}').next()?;
    Some(
        inside
            .trim_start_matches(['.', '['])
            .trim_end_matches(']')
            .trim_matches('"')
            .to_string(),
    )
}

fn operation_of(
    request: &mut Request,
    purpose: Purpose,
    base: &str,
    source: &DataSource,
    rows_path: &str,
    key: Option<&str>,
    result: &mut Imported,
) -> Operation {
    let mut path = request.address[base.len()..].to_string();
    if let (Some(key), true) = (key, request.is_one()) {
        // The record actions give the key under its own name.
        if let Some(at) = path.rfind('/') {
            let last = &path[at + 1..];
            if last.starts_with('{') && last.ends_with('}') {
                path = format!("{}/{}", &path[..at], from_input(key));
            }
        }
    }
    let mut operation = Operation::new(request.name.trim(), purpose, request.method, path);
    if operation.name.is_empty() {
        operation.name = match purpose {
            Purpose::List => "List".into(),
            Purpose::Create => "Add".into(),
            Purpose::Update => "Change".into(),
            Purpose::Delete => "Delete".into(),
            Purpose::Other => titled(&format!(
                "{} {}",
                request.method.as_str().to_lowercase(),
                request.about().join(" ")
            )),
        };
    }
    operation.query = std::mem::take(&mut request.query);
    if purpose == Purpose::List {
        operation.rows_path = rows_path.into();
        operation.pagination = pagination(&mut operation.query, request.answer.as_ref());
        if operation.path.contains("{input") {
            result.note(format!(
                "The list of “{}” needs a value in its path “{}”. Replace it with a variable or \
                 a text.",
                source.name, operation.path
            ));
        }
        for item in &mut operation.query {
            // A list has no input. An empty value is left out of the address.
            if matches!(&item.value, Value::Formula(formula) if formula.0.starts_with("input")) {
                item.value = Value::Empty;
            }
        }
    }
    operation.body_kind = request.body_kind;
    operation.files = std::mem::take(&mut request.files);
    let changes = matches!(purpose, Purpose::Create | Purpose::Update);
    operation.body = if request.method == Method::Get {
        Value::Empty
    } else if changes {
        wrapper(request, source)
    } else {
        std::mem::take(&mut request.body)
    };
    operation
}

/// The body for creating and changing: nothing to say when the record is sent
/// as it is, and `{"customer": …}` for a service that wants it wrapped.
fn wrapper(request: &Request, source: &DataSource) -> Value {
    let Some(Shape::Record(sent)) = &request.sends else {
        return Value::Empty;
    };
    let [only] = sent.as_slice() else {
        return Value::Empty;
    };
    let is_field = source.fields.iter().any(|field| field.name == only.name);
    match &only.shape {
        Shape::Record(_) if !is_field => {
            Value::Record([(only.name.clone(), Value::formula("input"))].into())
        }
        _ => Value::Empty,
    }
}

/// Finds the usual names for asking for a list in parts, and takes them out of
/// the query.
fn pagination(query: &mut Vec<QueryItem>, answer: Option<&Shape>) -> Pagination {
    fn squeezed(name: &str) -> String {
        name.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect()
    }
    let place = |query: &[QueryItem], names: &[&str]| {
        query
            .iter()
            .position(|item| names.contains(&squeezed(&item.name).as_str()))
    };
    let size = place(
        query,
        &[
            "limit",
            "perpage",
            "pagesize",
            "size",
            "take",
            "top",
            "maxresults",
        ],
    );
    let number = |item: &QueryItem| match &item.value {
        Value::Number(number) => Some(*number),
        Value::Text(text) => text.parse().ok(),
        _ => None,
    };
    let asked = size
        .and_then(|at| number(&query[at]))
        .filter(|size| (1.0..=1000.0).contains(size))
        .map_or(50, |size| size as u32);
    let size_name = size.map(|at| query[at].name.clone());
    let found = if let Some(at) = place(query, &["page", "pagenumber", "pageno", "pageindex"]) {
        let first = number(&query[at])
            .filter(|first| *first == 0.0)
            .map_or(1, |_| 0);
        size_name.map(|size_name| {
            let mut pages = Pagination::page(&query[at].name, size_name, asked);
            if let Pagination::Page { first: start, .. } = &mut pages {
                *start = first;
            }
            (at, pages)
        })
    } else if let Some(at) = place(query, &["offset", "skip", "startat"]) {
        size_name.map(|size_name| (at, Pagination::offset(&query[at].name, size_name, asked)))
    } else {
        place(
            query,
            &[
                "cursor",
                "after",
                "startingafter",
                "pagetoken",
                "continuationtoken",
            ],
        )
        .and_then(|at| {
            let next = answer?.find_text(&[
                "nextcursor",
                "nextpagetoken",
                "endcursor",
                "continuationtoken",
                "nexttoken",
                "next",
            ])?;
            Some((at, Pagination::cursor(&query[at].name, next)))
        })
    };
    let Some((at, pages)) = found else {
        return Pagination::None;
    };
    let is_cursor = matches!(pages, Pagination::Cursor { .. });
    let mut index = 0;
    query.retain(|_| {
        let here = index;
        index += 1;
        here != at && (is_cursor || Some(here) != size)
    });
    pages
}

/// A row to show while designing, without anything that looks secret.
fn example(row: Value) -> Option<Record> {
    let Value::Record(mut fields) = row else {
        return None;
    };
    fields.retain(|name, value| {
        !names_secret(name) && !matches!(value, Value::Text(text) if looks_secret(text))
    });
    Some(fields)
}

#[cfg(test)]
mod tests;
