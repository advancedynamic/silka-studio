//! Requests to web services that speak JSON.
//!
//! Redirects are followed here and not by the HTTP library, because keys and
//! tokens may only go to the web service they belong to.

use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use silka::prelude::ToastTone;
use ureq::http;

use super::formula::{Error, Result, Value};
use crate::state::App;

/// To reach a web service.
const CONNECT: Duration = Duration::from_secs(10);
/// For one request with its answer.
const TIMEOUT: Duration = Duration::from_secs(30);
/// For all parts of a long list together.
const LIST_TIMEOUT: Duration = Duration::from_secs(120);
/// The largest answer that is read, in bytes.
const MAX_ANSWER: usize = 20 << 20;
/// The most parts of a long list that are loaded.
const MAX_PARTS: u32 = 500;
/// The most rows of a list that are loaded.
const MAX_ROWS: usize = 50_000;
/// All files of one request together, in bytes.
const MAX_UPLOAD: u64 = 100 << 20;
const MAX_REDIRECTS: usize = 5;

/// How a long list is asked for in parts.
#[derive(Debug, Clone, Copy)]
pub enum Parts {
    /// Everything is in one answer.
    One,
    /// `?page=2&per_page=50`
    Page {
        page: &'static str,
        size_name: &'static str,
        size: u32,
        first: u32,
    },
    /// `?offset=50&limit=50`
    Offset {
        offset: &'static str,
        limit_name: &'static str,
        limit: u32,
    },
    /// `?cursor=abc`, where `next` is the place of the next one in the answer.
    Cursor {
        cursor: &'static str,
        next: &'static str,
    },
}

/// One request. It has no `Debug`, so that a key cannot end up in a log.
#[derive(Clone)]
pub struct Request {
    method: &'static str,
    address: String,
    headers: Vec<(String, String)>,
    /// These only go to the web service itself, over a private connection.
    secret_headers: Vec<(String, String)>,
    secret_query: Vec<(String, String)>,
    token: Option<Arc<SignInToken>>,
    /// Hears when the token was refused or renewed.
    notice: Option<Notice>,
    /// Carries a password or a token, which must not be read on the way.
    secret: bool,
    body: Body,
}

/// What a request carries.
#[derive(Clone)]
enum Body {
    Nothing,
    Json(Value),
    /// Fields like those of a form on a web page.
    Form(Value),
    /// A form where the fields with these names are files.
    Files(Value, &'static [&'static str]),
}

/// A body on its way.
enum Written {
    Ready(String, Vec<u8>),
    /// Files are read just before they are sent.
    Parts(Vec<Part>),
}

enum Part {
    Text(String, String),
    File(String, PathBuf),
}

/// A request to `base` + `path`. Put values into the path with [`path_part`].
pub fn request(method: &'static str, base: &str, path: &str) -> Request {
    let base = base.trim_end_matches('/');
    let separator = match path.is_empty() || path.starts_with(['/', '?']) {
        true => "",
        false => "/",
    };
    Request {
        method,
        address: format!("{base}{separator}{path}"),
        headers: Vec::new(),
        secret_headers: Vec::new(),
        secret_query: Vec::new(),
        token: None,
        notice: None,
        secret: false,
        body: Body::Nothing,
    }
}

impl Request {
    /// Adds `name=value` to the address, unless the value is empty.
    pub fn query(mut self, name: &str, value: impl Into<Value>) -> Self {
        let value = value.into().to_string();
        if !value.is_empty() {
            add_query(&mut self.address, name, &value);
        }
        self
    }

    /// The same for a key. It is in no message and goes to nobody else.
    pub fn secret_query(mut self, name: &str, value: String) -> Self {
        self.secret_query.push((name.to_string(), value));
        self
    }

    pub fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push((name.to_string(), value.into()));
        self
    }

    /// A header that is only sent where nobody else can read it.
    pub fn secret_header(mut self, name: &str, value: String) -> Self {
        self.secret_headers.push((name.to_string(), value));
        self
    }

    /// Refuses to send this where somebody on the way could read it.
    pub fn private(mut self) -> Self {
        self.secret = true;
        self
    }

    /// Says who is signed in. `notice` hears when the web service no longer
    /// accepts the token, or gave a new one.
    pub fn token(mut self, token: Arc<SignInToken>, notice: Notice) -> Self {
        self.token = Some(token);
        self.notice = Some(notice);
        self
    }

    pub fn json(mut self, body: impl Into<Value>) -> Self {
        self.body = Body::Json(body.into());
        self
    }

    /// Sends the fields of a record like a form on a web page.
    pub fn form(mut self, fields: impl Into<Value>) -> Self {
        self.body = Body::Form(fields.into());
        self
    }

    /// Sends the fields of a record as a form with files in it. A field in
    /// `files` holds the path of a file the person chose.
    pub fn files(mut self, fields: impl Into<Value>, files: &'static [&'static str]) -> Self {
        self.body = Body::Files(fields.into(), files);
        self
    }

    /// Sends it and gives the answer.
    pub async fn send(self, app: App) -> Result<Value> {
        self.done(app, |request, body| {
            request.send_now(&request.address, body, TIMEOUT, MAX_ANSWER)
        })
        .await
        .map(|(answer, _)| answer)
    }

    /// Asks for a list, part by part, and gives its rows. `path` is where they
    /// are in an answer.
    pub async fn rows(self, app: App, path: &'static str, parts: Parts) -> Result<Vec<Value>> {
        let (rows, cut) = self
            .done(app, move |request, body| {
                request.rows_now(path, parts, body)
            })
            .await?;
        if cut {
            let message = format!("Only the first {} rows are used here.", rows.len());
            app.ui.tell(ToastTone::Warning, message);
        }
        Ok(rows)
    }

    /// Does the work on another thread, and tells about the token after it.
    async fn done<T: Send + 'static>(
        self,
        app: App,
        work: impl FnOnce(&Self, Option<&Written>) -> Result<T, Failure> + Send + 'static,
    ) -> Result<T> {
        online(app)?;
        let written = self.written(&app.ui.chosen_files())?;
        let (token, notice) = (self.token.clone(), self.notice);
        let result = app
            .ui
            .background(move || Ok(work(&self, written.as_ref())))
            .await?;
        if let (Some(token), Some(notice)) = (token, notice) {
            let refused = result.as_ref().is_err_and(|failure| failure.refused);
            if refused || token.was_renewed() {
                notice(app, &token, refused);
            }
        }
        result.map_err(|failure| Error(failure.message))
    }

    /// The body in the form the web service wants. `chosen` are the files that
    /// may be sent: a text from somewhere else must not send away a file of
    /// this computer.
    fn written(&self, chosen: &BTreeSet<String>) -> Result<Option<Written>> {
        let (fields, files) = match &self.body {
            Body::Nothing => return Ok(None),
            Body::Json(body) => {
                let bytes = body.to_json().to_string().into_bytes();
                return Ok(Some(Written::Ready("application/json".into(), bytes)));
            }
            Body::Form(fields) => (fields, None),
            Body::Files(fields, files) => (fields, Some(files)),
        };
        let Value::Record(fields) = fields else {
            return Err(Error(
                "Only a record with fields can be sent as a form.".into(),
            ));
        };
        // A list is the same field several times, as in a web page.
        let mut pairs: Vec<(&String, &Value)> = Vec::new();
        for (name, value) in fields {
            match value {
                Value::List(items) => pairs.extend(items.iter().map(|item| (name, item))),
                Value::Empty => {}
                value => pairs.push((name, value)),
            }
        }
        let text = |value: &Value| match value {
            Value::Record(_) | Value::List(_) => value.to_json().to_string(),
            // What a program expects, not what a person reads.
            Value::Bool(yes) => yes.to_string(),
            value => value.to_string(),
        };
        let Some(files) = files else {
            let pairs: Vec<String> = pairs
                .iter()
                .map(|(name, value)| format!("{}={}", encoded(name), encoded(&text(value))))
                .collect();
            return Ok(Some(Written::Ready(
                "application/x-www-form-urlencoded".into(),
                pairs.join("&").into_bytes(),
            )));
        };
        let mut parts = Vec::new();
        for (name, value) in pairs {
            if !files.contains(&name.as_str()) {
                parts.push(Part::Text(name.clone(), text(value)));
                continue;
            }
            let path = value.to_string();
            if path.is_empty() {
                continue;
            }
            if !chosen.contains(&path) {
                return Err(Error(format!(
                    "Choose the file for “{name}” again. Only a file that you chose can be sent."
                )));
            }
            parts.push(Part::File(name.clone(), path.into()));
        }
        Ok(Some(Written::Parts(parts)))
    }

    /// The rows of all parts, and whether there are more than fit.
    fn rows_now(
        &self,
        path: &str,
        parts: Parts,
        body: Option<&Written>,
    ) -> Result<(Vec<Value>, bool), Failure> {
        let started = Instant::now();
        let mut rows: Vec<Value> = Vec::new();
        let mut cursor = String::new();
        // The size counts for all parts together: they end up in one list.
        let mut room = MAX_ANSWER;
        for part in 0..MAX_PARTS {
            let mut address = self.address.clone();
            // An empty name is one the web service does not know.
            let mut add = |name: &str, value: String| {
                if !name.is_empty() {
                    add_query(&mut address, name, &value);
                }
            };
            // How many rows a full part has.
            let full = match parts {
                Parts::One => None,
                Parts::Page {
                    page,
                    size_name,
                    size,
                    first,
                } => {
                    add(page, (u64::from(first) + u64::from(part)).to_string());
                    add(size_name, size.to_string());
                    Some(size as usize)
                }
                Parts::Offset {
                    offset,
                    limit_name,
                    limit,
                } => {
                    add(offset, rows.len().to_string());
                    add(limit_name, limit.to_string());
                    Some(limit as usize)
                }
                Parts::Cursor { cursor: name, .. } => {
                    if !cursor.is_empty() {
                        add(name, cursor.clone());
                    }
                    None
                }
            };
            let left = LIST_TIMEOUT.saturating_sub(started.elapsed());
            if left.is_zero() {
                return Err(too_slow());
            }
            let (answer, size) = self.send_now(&address, body, left.min(TIMEOUT), room)?;
            room = room.saturating_sub(size);
            let found = match answer.at_path(path) {
                Some(Value::List(found)) => found.as_slice(),
                None | Some(Value::Empty) => &[],
                Some(_) => {
                    return Err(failed("The web service did not answer with a list."));
                }
            };
            // A web service that ignores the number of the part repeats itself.
            let repeats = !found.is_empty() && part > 0 && rows.ends_with(found);
            if !repeats {
                rows.extend_from_slice(found);
            }
            if rows.len() > MAX_ROWS {
                rows.truncate(MAX_ROWS);
                return Ok((rows, true));
            }
            if let Parts::Cursor { next, .. } = parts {
                let after = answer.at_path(next).map(Value::to_string);
                let after = after.unwrap_or_default();
                if after.is_empty() || after == cursor {
                    return Ok((rows, false));
                }
                cursor = after;
            } else if repeats || found.is_empty() || full.is_none_or(|full| found.len() < full) {
                return Ok((rows, false));
            }
        }
        Ok((rows, true))
    }

    /// Sends one request and follows redirects. Gives the answer and its size.
    fn send_now(
        &self,
        address: &str,
        body: Option<&Written>,
        time: Duration,
        room: usize,
    ) -> Result<(Value, usize), Failure> {
        let home = origin(address).ok_or_else(|| failed(NO_ADDRESS))?;
        let secret = self.secret
            || self.token.is_some()
            || !self.secret_headers.is_empty()
            || !self.secret_query.is_empty();
        if secret && !is_private(&home) {
            return Err(failed(
                "This web service has to be asked over https, because a password or token is sent.",
            ));
        }
        let end = Instant::now() + time;
        let mut address = address.to_string();
        let mut method = self.method;
        let is_form = matches!(body, Some(Written::Parts(_)));
        let written = body.map(Written::bytes).transpose()?;
        let mut body = written.as_ref();
        let mut token = self.token.as_ref().and_then(|token| token.value(None));
        let mut renewed = false;
        for _ in 0..=MAX_REDIRECTS {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(too_slow());
            }
            let own = origin(&address).as_ref() == Some(&home);
            let mut full = address.clone();
            if own {
                for (name, value) in &self.secret_query {
                    add_query(&mut full, name, value);
                }
            }
            let mut request = http::Request::builder().method(method).uri(&full);
            // A redirect to somebody else gets nothing but the question.
            if own {
                let kind = body.map(|(kind, _)| (kind.as_str(), is_form));
                let headers = self.headers(kind, token.as_deref());
                for (name, value) in &headers.ok_or_else(|| failed(NOT_SENDABLE))? {
                    request = request.header(name, value);
                }
            }
            let agent = agent(left, address.starts_with("http:"));
            let unusable = |_| failed(NOT_SENDABLE);
            let answer = match body {
                Some((_, bytes)) => agent.run(request.body(bytes.as_slice()).map_err(unusable)?),
                None => agent.run(request.body(()).map_err(unusable)?),
            };
            let mut answer = answer.map_err(|error| explain(&error))?;
            let status = answer.status().as_u16();
            if status == 401 && own && !renewed {
                // The token may have ended earlier than the web service said.
                renewed = true;
                let shared = self.token.as_ref().zip(token.as_deref());
                let new = shared.and_then(|(shared, old)| shared.value(Some(old)));
                if new.is_some() {
                    token = new;
                    continue;
                }
            }
            if !matches!(status, 301 | 302 | 303 | 307 | 308) {
                return read(status, &mut answer, room);
            }
            let next = answer
                .headers()
                .get("location")
                .and_then(|place| place.to_str().ok())
                .and_then(|place| join(&address, place))
                .ok_or_else(|| failed("The web service sent the request nowhere."))?;
            // Some repeat the whole address, with the key in it.
            let next = without(next, &self.secret_query);
            let there = origin(&next).unwrap_or_default();
            if address.starts_with("https:") && !there.starts_with("https:") {
                return Err(failed(
                    "The web service sent the request on to an unprotected address, so it was \
                     stopped.",
                ));
            }
            // A change belongs to the web service that was asked.
            if self.method != "GET" && there != home {
                return Err(failed(
                    "The web service sent the request on to another one, so it was stopped.",
                ));
            }
            // Only these two mean "what you sent has arrived, now look there".
            if status == 303 || (status == 302 && method == "POST") {
                method = "GET";
                body = None;
            }
            address = next;
        }
        Err(failed(
            "The web service sent the request on too many times.",
        ))
    }

    /// The headers, each one once: what `data` says replaces what is usual, and
    /// a key or a token replaces both.
    fn headers(&self, body: Option<(&str, bool)>, token: Option<&str>) -> Option<http::HeaderMap> {
        let mut headers = http::HeaderMap::new();
        let mut set = |name: &str, value: &str, secret: bool| {
            let name = http::HeaderName::from_bytes(name.as_bytes()).ok()?;
            let mut value = http::HeaderValue::from_str(value).ok()?;
            value.set_sensitive(secret);
            headers.insert(name, value);
            Some(())
        };
        if let Some((kind, _)) = body {
            set("Content-Type", kind, false)?;
        }
        for (name, value) in &self.headers {
            set(name, value, false)?;
        }
        for (name, value) in &self.secret_headers {
            set(name, value, true)?;
        }
        if let Some((kind, true)) = body {
            // Nobody but this program knows the mark between the parts.
            set("Content-Type", kind, false)?;
        }
        if let Some((shared, token)) = self.token.as_ref().zip(token) {
            set(shared.header, token, true)?;
        }
        Some(headers)
    }
}

impl Written {
    fn bytes(&self) -> Result<(String, Vec<u8>), Failure> {
        let parts = match self {
            Self::Ready(kind, bytes) => return Ok((kind.clone(), bytes.clone())),
            Self::Parts(parts) => parts,
        };
        let mut loaded = Vec::new();
        let mut room = MAX_UPLOAD;
        for part in parts {
            loaded.push(match part {
                Part::Text(name, text) => (name, None, text.clone().into_bytes()),
                Part::File(name, path) => {
                    let (title, bytes) = file(path, room)?;
                    room -= bytes.len() as u64;
                    (name, Some(title), bytes)
                }
            });
        }
        // The mark between the parts must not appear in anything that is sent.
        let mut mark = String::from("silka-form-0");
        let mut number = 0;
        while loaded.iter().any(|(_, _, bytes)| {
            let mut windows = bytes.windows(mark.len());
            windows.any(|window| window == mark.as_bytes())
        }) {
            number += 1;
            mark = format!("silka-form-{number}");
        }
        let mut out = Vec::new();
        for (name, file, bytes) in loaded {
            let name = in_quotes(name);
            let head = match file {
                Some(file) => format!(
                    "{name}; filename={}\r\nContent-Type: {}",
                    in_quotes(&file),
                    kind_of(&file)
                ),
                None => name,
            };
            let start = format!("--{mark}\r\nContent-Disposition: form-data; name={head}\r\n\r\n");
            out.extend_from_slice(start.as_bytes());
            out.extend_from_slice(&bytes);
            out.extend_from_slice(b"\r\n");
        }
        out.extend_from_slice(format!("--{mark}--\r\n").as_bytes());
        Ok((format!("multipart/form-data; boundary={mark}"), out))
    }
}

/// The name and the bytes of a file, when it fits into `room`.
fn file(path: &Path, room: u64) -> Result<(String, Vec<u8>), Failure> {
    let title = path.file_name().unwrap_or_default();
    let title = title.to_string_lossy().into_owned();
    let bytes = std::fs::File::open(path).and_then(|file| {
        let mut bytes = Vec::new();
        file.take(room + 1).read_to_end(&mut bytes)?;
        Ok(bytes)
    });
    match bytes {
        Ok(bytes) if bytes.len() as u64 <= room => Ok((title, bytes)),
        Ok(_) => Err(failed(format!(
            "The file “{title}” is too large. At most {} MB can be sent.",
            MAX_UPLOAD >> 20
        ))),
        Err(_) => Err(failed(format!(
            "The file “{title}” cannot be read. Choose it again."
        ))),
    }
}

/// The way browsers write a name in a form.
fn in_quotes(name: &str) -> String {
    let name = name.replace('"', "%22");
    let name = name.replace('\r', "%0D").replace('\n', "%0A");
    format!("\"{name}\"")
}

fn kind_of(file: &str) -> &'static str {
    let ending = file.rsplit('.').next().unwrap_or_default().to_lowercase();
    match ending.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "csv" => "text/csv",
        "txt" => "text/plain",
        "json" => "application/json",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    }
}

/// The certificates of the computer decide which web services are trusted.
fn agent(time: Duration, local: bool) -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    let mut config = ureq::Agent::config_builder()
        .tls_config(tls)
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_connect(Some(CONNECT))
        .timeout_global(Some(time))
        .accept("application/json");
    if local {
        // What is meant for this computer must not travel to a proxy.
        config = config.proxy(None);
    }
    config.build().new_agent()
}

fn read(
    status: u16,
    answer: &mut http::Response<ureq::Body>,
    room: usize,
) -> Result<(Value, usize), Failure> {
    if !(200..300).contains(&status) {
        return Err(refusal(status));
    }
    let too_large = || {
        failed(format!(
            "The answer of the web service is larger than {} MB. Ask for less at once.",
            MAX_ANSWER >> 20
        ))
    };
    let mut bytes = Vec::new();
    // Counted once more, because a small answer can be packed and grow.
    let most = room as u64 + 1;
    let reader = answer.body_mut().with_config().limit(most).reader();
    reader
        .take(most)
        .read_to_end(&mut bytes)
        .map_err(|error| match ureq::Error::from(error) {
            ureq::Error::BodyExceedsLimit(_) => too_large(),
            other => explain(&other),
        })?;
    if bytes.len() > room {
        return Err(too_large());
    }
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok((Value::Empty, bytes.len()));
    }
    let json = serde_json::from_slice(&bytes)
        .map_err(|_| failed("The web service did not answer with JSON."))?;
    Ok((Value::from_json(json), bytes.len()))
}

/// What a status means. The text of the web service is left out: it can repeat
/// what was sent.
fn refusal(status: u16) -> Failure {
    let what = match status {
        400 | 422 => "did not accept what was sent. Check what you entered",
        401 => "did not accept the sign-in",
        403 => "does not allow this for you",
        404 | 410 => "cannot find this",
        408 | 504 => "took too long to answer. Try again in a moment",
        409 => "says that this was changed or exists already. Load the list again",
        413 => "says that this is too large",
        429 => "gets too many requests. Wait a moment and try again",
        500..=599 => "has a problem of its own. Try again later",
        _ => "did not do this",
    };
    Failure {
        message: format!("The web service {what} ({status})."),
        refused: status == 401,
    }
}

fn explain(error: &ureq::Error) -> Failure {
    let slow = match error {
        ureq::Error::Timeout(_) => true,
        ureq::Error::Io(error) => error.kind() == std::io::ErrorKind::TimedOut,
        _ => false,
    };
    if slow {
        return too_slow();
    }
    // The error itself can have the address in it, with a key.
    failed("The web service cannot be reached. Check the connection to the internet.")
}

fn too_slow() -> Failure {
    failed("The web service took too long to answer. Try again in a moment.")
}

const NO_ADDRESS: &str = "The address of this web service is not valid.";
const NOT_SENDABLE: &str = "The address or a header has characters that cannot be sent.";

/// Why a request did not work.
#[derive(Debug)]
struct Failure {
    message: String,
    /// The web service does not know who is asking.
    refused: bool,
}

fn failed(message: impl Into<String>) -> Failure {
    Failure {
        message: message.into(),
        refused: false,
    }
}

/// Runs when a token was refused (`true`) or renewed.
pub type Notice = fn(App, &Arc<SignInToken>, bool);

/// The token of the person who signed in. All requests share it, because one
/// of them may have to renew it. It has no `Debug`.
pub struct SignInToken {
    header: &'static str,
    prefix: &'static str,
    state: Mutex<State>,
    /// Where a new one comes from, and the id of the application there.
    renewal: Option<(&'static str, &'static str)>,
}

#[derive(Clone)]
struct State {
    access: String,
    renew: String,
    ends: Option<SystemTime>,
    /// Renewed since it was kept in the keychain.
    renewed: bool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl SignInToken {
    /// An empty one. It is sent in `header`, after `prefix`.
    pub fn new(header: &'static str, prefix: &'static str) -> Self {
        Self {
            header,
            prefix,
            state: Mutex::new(State {
                access: String::new(),
                renew: String::new(),
                ends: None,
                renewed: false,
            }),
            renewal: None,
        }
    }

    /// Gets a new one at this address shortly before it ends.
    pub fn renewed_at(self, address: &'static str, client: &'static str) -> Self {
        Self {
            renewal: Some((address, client)),
            ..self
        }
    }

    pub fn is_empty(&self) -> bool {
        lock(&self.state).access.is_empty()
    }

    /// What to keep in the keychain.
    pub fn kept(&self) -> Value {
        let mut state = lock(&self.state);
        state.renewed = false;
        let ends = state
            .ends
            .and_then(|ends| ends.duration_since(SystemTime::UNIX_EPOCH).ok());
        Value::record()
            .with("token", state.access.as_str())
            .with("renew", state.renew.as_str())
            .with("ends", ends.map(|ends| ends.as_secs() as f64))
    }

    /// Takes what [`SignInToken::kept`] gave.
    pub fn take_kept(&self, kept: &Value) {
        let ends = kept.number("ends");
        *lock(&self.state) = State {
            access: kept.text("token"),
            renew: kept.text("renew"),
            ends: ends
                .map(|ends| SystemTime::UNIX_EPOCH + Duration::from_secs(ends.max(0.0) as u64)),
            renewed: false,
        };
    }

    /// Takes the answer of the address where a token comes from.
    pub fn take_answer(&self, answer: &Value) -> Result {
        let access = answer.text("access_token");
        if access.is_empty() {
            return Err(Error("The web service answered without a token.".into()));
        }
        let mut state = lock(&self.state);
        let renew = answer.text("refresh_token");
        *state = State {
            access,
            // A web service that sends no new one keeps the old one.
            renew: match renew.is_empty() {
                true => state.renew.clone(),
                false => renew,
            },
            ends: answer
                .text("expires_in")
                .parse::<f64>()
                .ok()
                .map(|seconds| {
                    SystemTime::now() + Duration::from_secs(seconds.clamp(0.0, 1e9) as u64)
                }),
            renewed: true,
        };
        Ok(())
    }

    fn was_renewed(&self) -> bool {
        lock(&self.state).renewed
    }

    /// The value of the header, from a new token when the old one is about to
    /// end. `refused` is a value that was not accepted: `None` when there is no
    /// other one.
    fn value(&self, refused: Option<&str>) -> Option<String> {
        const EARLY: Duration = Duration::from_secs(60);
        static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
        let written = |state: &State| format!("{}{}", self.prefix, state.access);
        let state = lock(&self.state).clone();
        let now = written(&state);
        let is_old = refused == Some(now.as_str());
        if refused.is_some() && !is_old {
            return Some(now);
        }
        let ends = state
            .ends
            .is_some_and(|ends| ends <= SystemTime::now() + EARLY);
        let renewal = self.renewal.filter(|_| !state.renew.is_empty());
        if let Some((address, client)) = renewal.filter(|_| ends || is_old) {
            // Whoever comes second waits for the new token of the first.
            let _turn = lock(&ONE_AT_A_TIME);
            if lock(&self.state).access == state.access {
                let form = [
                    ("grant_type", "refresh_token"),
                    ("refresh_token", state.renew.as_str()),
                    ("client_id", client),
                ];
                let answer = ask_for_token(address, &form);
                if answer.and_then(|answer| self.take_answer(&answer)).is_err() {
                    return (!is_old).then_some(now);
                }
            }
            return Some(written(&lock(&self.state)));
        }
        (!is_old).then_some(now)
    }
}

/// Asks an address that gives tokens. Call it on another thread.
pub fn ask_for_token(address: &str, form: &[(&str, &str)]) -> Result<Value> {
    let form = form.iter().fold(Value::record(), |form, (name, value)| {
        form.with(name, *value)
    });
    // What is sent is for nobody else, so a redirect to one is refused.
    let request = request("POST", address, "").form(form).private();
    let body = request.written(&BTreeSet::new())?;
    let answer = request.send_now(address, body.as_ref(), TIMEOUT, 1 << 20);
    match answer {
        Ok((answer, _)) => Ok(answer),
        Err(failure) => Err(Error(failure.message)),
    }
}

fn add_query(address: &mut String, name: &str, value: &str) {
    address.push(if address.contains('?') { '&' } else { '?' });
    address.push_str(&format!("{}={}", encoded(name), encoded(value)));
}

/// A text as a part of an address: everything unusual is written as `%20`.
pub fn encoded(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// A value inside a path. It must not be empty: `/customers/` without a key
/// would mean all of them.
pub fn path_part(value: impl Into<Value>) -> Result<String> {
    let value = value.into().to_string();
    if value.is_empty() {
        return Err(Error("A value for the address is missing.".into()));
    }
    // Only dots would mean another folder, also when they are written as `%2E`.
    if matches!(value.as_str(), "." | "..") {
        return Err(Error("A value for the address is only dots.".into()));
    }
    Ok(encoded(&value))
}

/// Whether there may be a connection: a test has none.
pub fn online(app: App) -> Result {
    if app.place.peek_with(|place| place.live) {
        Ok(())
    } else {
        Err(Error("There is no connection in a test.".into()))
    }
}

/// The part of an address that says who is asked: `https://api.example.com`,
/// with the port only when it is unusual.
fn origin(address: &str) -> Option<String> {
    let (scheme, rest) = address.trim().split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    let usual = match scheme.as_str() {
        "https" => ":443",
        "http" => ":80",
        _ => return None,
    };
    let end = rest.find(['/', '?', '#', '\\']).unwrap_or(rest.len());
    let host = rest[..end].to_ascii_lowercase();
    let host = host.strip_suffix(usual).unwrap_or(&host);
    let wrong = |c: char| c == '@' || c.is_whitespace() || c.is_control();
    (!host.is_empty() && !host.contains(wrong)).then(|| format!("{scheme}://{host}"))
}

/// Whether nobody on the way can read what is sent to this address.
pub fn is_private(address: &str) -> bool {
    let Some(origin) = origin(address) else {
        return false;
    };
    let Some(host) = origin.strip_prefix("http://") else {
        return true;
    };
    let port = |port: &str| port.bytes().all(|byte| byte.is_ascii_digit());
    let host = match host.rsplit_once(':') {
        Some((host, end)) if port(end) => host,
        _ => host,
    };
    matches!(host, "localhost" | "127.0.0.1" | "[::1]")
}

/// The address a redirect points to.
fn join(from: &str, place: &str) -> Option<String> {
    let place = place.split('#').next().unwrap_or_default();
    if place.contains("://") {
        return origin(place).map(|_| place.to_string());
    }
    let host = from.find("://")? + 3;
    if let Some(rest) = place.strip_prefix("//") {
        let next = format!("{}{rest}", &from[..host]);
        return origin(&next).map(|_| next);
    }
    let end = from[host..].find(['/', '?', '#']);
    let (root, path) = from.split_at(end.map_or(from.len(), |at| host + at));
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let folder = path.rfind('/').map_or("", |at| &path[..at]);
    Some(if place.starts_with('/') {
        format!("{root}{place}")
    } else if place.starts_with('?') {
        format!("{root}{path}{place}")
    } else {
        format!("{root}{folder}/{place}")
    })
}

/// An address without the keys in its query.
fn without(address: String, secrets: &[(String, String)]) -> String {
    let Some((start, query)) = address.split_once('?').filter(|_| !secrets.is_empty()) else {
        return address;
    };
    let is_secret = |pair: &str| {
        let name = pair.split('=').next().unwrap_or_default();
        secrets.iter().any(|(secret, value)| {
            let value = encoded(value);
            encoded(secret) == name || secret == name || !value.is_empty() && pair.contains(&value)
        })
    };
    let kept: Vec<&str> = query.split('&').filter(|pair| !is_secret(pair)).collect();
    match kept.is_empty() {
        true => start.to_string(),
        false => format!("{start}?{}", kept.join("&")),
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::net::TcpListener;

    use super::*;

    /// A web service on this computer that gives these answers, in order, and
    /// then the requests it got. `{me}` in an answer is its own address.
    fn service(answers: Vec<String>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let me = address.clone();
        let asked = std::thread::spawn(move || {
            let mut asked = Vec::new();
            for answer in answers {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = Vec::new();
                let mut part = [0; 4096];
                loop {
                    let length = stream.read(&mut part).unwrap();
                    request.extend_from_slice(&part[..length]);
                    let text = String::from_utf8_lossy(&request).to_lowercase();
                    let Some((head, body)) = text.split_once("\r\n\r\n") else {
                        continue;
                    };
                    let wanted = head
                        .split_once("content-length: ")
                        .and_then(|(_, rest)| rest.lines().next()?.parse().ok())
                        .unwrap_or(0);
                    if body.len() >= wanted {
                        break;
                    }
                }
                asked.push(String::from_utf8_lossy(&request).into_owned());
                write!(stream, "{}", answer.replace("{me}", &me)).unwrap();
            }
            asked
        });
        (address, asked)
    }

    fn json(text: &str) -> String {
        let length = text.len();
        format!("HTTP/1.1 200 OK\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{text}")
    }

    fn other(status: u16, header: &str) -> String {
        format!("HTTP/1.1 {status} No\r\n{header}Content-Length: 0\r\nConnection: close\r\n\r\n")
    }

    fn send(request: &Request) -> Result<Value, Failure> {
        let body = request.written(&BTreeSet::new()).unwrap();
        let answer = request.send_now(&request.address, body.as_ref(), TIMEOUT, 1000);
        answer.map(|(answer, _)| answer)
    }

    fn first_line(request: &str) -> &str {
        request.lines().next().unwrap()
    }

    #[test]
    fn a_long_list_is_loaded_in_parts() {
        let (address, asked) = service(vec![json(r#"{"rows":[1,2]}"#), json(r#"{"rows":[3]}"#)]);
        let parts = Parts::Page {
            page: "page",
            size_name: "size",
            size: 2,
            first: 1,
        };
        let request = request("GET", &address, "/people").query("q", "a b");
        let (rows, cut) = request.rows_now("rows", parts, None).unwrap();
        assert_eq!(rows, [1.0, 2.0, 3.0].map(Value::from));
        assert!(!cut);
        let asked = asked.join().unwrap();
        assert_eq!(
            asked.iter().map(|one| first_line(one)).collect::<Vec<_>>(),
            [
                "GET /people?q=a%20b&page=1&size=2 HTTP/1.1",
                "GET /people?q=a%20b&page=2&size=2 HTTP/1.1"
            ]
        );
    }

    #[test]
    fn a_key_stays_with_its_web_service() {
        // `localhost` is another place than `127.0.0.1`.
        let (there, asked_there) = service(vec![json("[]")]);
        let there = there.replace("127.0.0.1", "localhost");
        let on = other(302, "Location: /b?key=s3cret&page=2\r\n");
        let away = other(302, &format!("Location: {there}/c?key=s3cret\r\n"));
        let (address, asked) = service(vec![on, away]);
        let request = request("GET", &address, "/a")
            .secret_query("key", "s3cret".into())
            .secret_header("X-Key", "t0ken".into());
        send(&request).unwrap();
        let asked = asked.join().unwrap();
        assert_eq!(first_line(&asked[0]), "GET /a?key=s3cret HTTP/1.1");
        assert_eq!(first_line(&asked[1]), "GET /b?page=2&key=s3cret HTTP/1.1");
        assert!(asked[1].contains("t0ken"));
        let asked = &asked_there.join().unwrap()[0];
        assert_eq!(first_line(asked), "GET /c HTTP/1.1");
        assert!(!asked.contains("s3cret") && !asked.contains("t0ken"));
    }

    #[test]
    fn a_change_is_not_sent_somewhere_else() {
        let away = other(307, "Location: http://localhost:1/c\r\n");
        let (address, _) = service(vec![away]);
        let error = send(&request("POST", &address, "/a").json("x")).unwrap_err();
        assert!(error.message.contains("another one"), "{}", error.message);
    }

    #[test]
    fn forms_and_files() {
        let fields = Value::record()
            .with("name", "Ana & Ben")
            .with("ok", true)
            .with("tags", vec!["a", "b"])
            .with("none", Value::Empty);
        let (address, asked) = service(vec![json("")]);
        send(&request("POST", &address, "").form(fields.clone())).unwrap();
        let asked = &asked.join().unwrap()[0];
        assert!(asked.contains("application/x-www-form-urlencoded"));
        assert!(asked.ends_with("\r\n\r\nname=Ana%20%26%20Ben&ok=true&tags=a&tags=b"));

        let path = std::env::temp_dir().join(format!("silka-kit-{}.txt", std::process::id()));
        std::fs::write(&path, "hello silka-form-0").unwrap();
        let place = path.display().to_string();
        let request = request("POST", &address, "").files(fields.with("file", &place), &["file"]);
        // Nobody chose this file.
        assert!(request.written(&BTreeSet::new()).is_err());
        let written = request.written(&BTreeSet::from([place])).unwrap().unwrap();
        let (kind, bytes) = written.bytes().unwrap();
        std::fs::remove_file(&path).unwrap();
        let text = String::from_utf8(bytes).unwrap();
        assert_eq!(kind, "multipart/form-data; boundary=silka-form-1");
        assert!(text.contains(".txt\"\r\nContent-Type: text/plain\r\n\r\nhello silka-form-0\r\n"));
        assert!(text.contains("name=\"name\"\r\n\r\nAna & Ben\r\n"));
        assert!(text.ends_with("--silka-form-1--\r\n"));
    }

    #[test]
    fn a_token_that_ended_is_renewed_once() {
        let (address, asked) = service(vec![
            other(401, ""),
            json(r#"{"access_token":"new","expires_in":3600}"#),
            json("7"),
        ]);
        let renewal: &'static str = Box::leak(format!("{address}/token").into_boxed_str());
        let token = SignInToken::new("Authorization", "Bearer ");
        let token = Arc::new(token.renewed_at(renewal, "app"));
        token.take_kept(&Value::record().with("token", "old").with("renew", "again"));
        let request = request("GET", &address, "/a").token(token.clone(), |_, _, _| {});
        assert_eq!(send(&request).unwrap(), Value::from(7.0));
        let asked = asked.join().unwrap();
        assert!(asked[0].contains("Bearer old"));
        assert!(asked[1].contains("refresh_token=again") && !asked[1].contains("Bearer"));
        assert!(asked[2].contains("Bearer new"));
        assert!(token.was_renewed());
        let kept = token.kept();
        assert_eq!(
            (kept.text("token"), kept.text("renew")),
            ("new".into(), "again".into())
        );
        assert!(!token.was_renewed());
    }

    #[test]
    fn a_secret_is_not_sent_where_others_can_read_it() {
        let request = request("GET", "http://api.example.com", "/people");
        let request = request.secret_header("Authorization", "Bearer x".into());
        let error = send(&request).unwrap_err().message;
        assert!(error.contains("https"), "{error}");
        assert!(is_private("http://localhost:8080/x") && is_private("https://a.b"));
        assert!(is_private("http://[::1]") && is_private("http://[::1]:80/"));
        assert!(!is_private("http://localhost.evil.com") && !is_private("ftp://a"));
        assert!(!is_private("http://localhost@evil.com"));
    }

    #[test]
    fn values_cannot_change_the_address() {
        assert_eq!(path_part("../a?b=c").unwrap(), "..%2Fa%3Fb%3Dc");
        assert_eq!(path_part(3.0).unwrap(), "3");
        for bad in ["", ".", ".."] {
            assert!(path_part(bad).is_err());
        }
    }
}
