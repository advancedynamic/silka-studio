//! Talks to a web service.
//!
//! Redirects are followed here and not by the HTTP library, because keys and
//! tokens may only go to the origin they belong to.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use silka::core::task::Cancel;
use studio_model::source::{is_private_address, origin};
use studio_model::{Method, Pagination, Value};
use ureq::http;

use super::oauth::Token;
use super::request::{add_query, encode};
use super::{Failure, Limits};
use crate::watch::{open_address, Sent, Trace};

const MAX_REDIRECTS: usize = 5;
/// All files of one request together.
const MAX_UPLOAD: u64 = 100 << 20;

/// One request with everything it needs. Has no `Debug`, so that a key cannot
/// end up in a log.
#[derive(Clone)]
pub(crate) struct Call {
    /// How the person knows the service.
    pub title: String,
    pub method: Method,
    pub url: String,
    /// The only place `secret_headers` go to.
    pub origin: String,
    pub headers: Vec<(String, String)>,
    pub secret_headers: Vec<(String, String)>,
    /// Keys that belong into the address. Never a part of `url`, and in no
    /// error.
    pub secret_query: Vec<(String, String)>,
    pub token: Option<Arc<Token>>,
    pub body: Option<Body>,
    pub rows_path: String,
    pub pagination: Pagination,
    pub limits: Limits,
    pub trace: Trace,
}

/// What a request carries.
#[derive(Clone)]
pub(crate) enum Body {
    /// Its type and the bytes.
    Ready(String, Vec<u8>),
    /// A form with files, which are read just before they are sent.
    Parts(Vec<Part>),
}

#[derive(Clone)]
pub(crate) enum Part {
    Text(String, String),
    File(String, PathBuf),
}

impl Body {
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
                    let title = file_title(path);
                    let bytes = std::fs::File::open(path).and_then(|file| {
                        let mut bytes = Vec::new();
                        file.take(room + 1).read_to_end(&mut bytes).map(|_| bytes)
                    });
                    let bytes = bytes.map_err(|_| {
                        Failure::new(format!(
                            "The file “{title}” cannot be read. Choose it again."
                        ))
                    })?;
                    room = room.checked_sub(bytes.len() as u64).ok_or_else(|| {
                        Failure::new(format!(
                            "The file “{title}” is too large. At most {} MB can be sent.",
                            MAX_UPLOAD >> 20
                        ))
                    })?;
                    (name, Some(title), bytes)
                }
            });
        }
        // Must not appear in anything that is sent.
        let mut mark = String::from("silka-form-0");
        let mut number = 0;
        while loaded.iter().any(|(_, _, bytes)| {
            bytes
                .windows(mark.len())
                .any(|window| window == mark.as_bytes())
        }) {
            number += 1;
            mark = format!("silka-form-{number}");
        }
        let mut out = Vec::new();
        for (name, file, bytes) in loaded {
            let mut head = format!(
                "--{mark}\r\nContent-Disposition: form-data; name=\"{}\"",
                in_quotes(name)
            );
            if let Some(file) = file {
                head.push_str(&format!(
                    "; filename=\"{}\"\r\nContent-Type: {}",
                    in_quotes(&file),
                    kind_of(&file)
                ));
            }
            out.extend_from_slice(head.as_bytes());
            out.extend_from_slice(b"\r\n\r\n");
            out.extend_from_slice(&bytes);
            out.extend_from_slice(b"\r\n");
        }
        out.extend_from_slice(format!("--{mark}--\r\n").as_bytes());
        Ok((format!("multipart/form-data; boundary={mark}"), out))
    }
}

fn file_title(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The way browsers write a name in a form.
fn in_quotes(name: &str) -> String {
    name.replace('"', "%22")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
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

/// The client for one address: the certificates of the computer decide which
/// services are trusted.
pub(crate) fn agent(limits: Limits, local: bool) -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    let mut config = ureq::Agent::config_builder()
        .tls_config(tls)
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_connect(Some(limits.connect))
        .timeout_global(Some(limits.request))
        .user_agent("silka-application")
        .accept("application/json");
    if local {
        // What is meant for this computer must not travel to a proxy.
        config = config.proxy(None);
    }
    config.build().new_agent()
}

/// Makes the client once without a request, for the self test.
pub(crate) fn check_tls() -> Result<(), String> {
    // Nothing listens on this port of this computer, so the request ends at
    // the connection; a client that cannot do TLS fails in another way.
    let limits = Limits {
        connect: Duration::from_secs(2),
        request: Duration::from_secs(2),
        ..Limits::default()
    };
    match agent(limits, true).get("https://127.0.0.1:1/").call() {
        Err(ureq::Error::ConnectionFailed | ureq::Error::Io(_) | ureq::Error::Timeout(_)) => Ok(()),
        Err(error) => Err(error.to_string()),
        Ok(_) => Ok(()),
    }
}

/// The answer of one operation. `Empty` when the service wrote nothing.
pub(crate) fn ask(call: &Call, cancel: &Cancel) -> Result<Value, Failure> {
    let (answer, _) = send(call, &call.url, call.limits, cancel)?;
    if call.rows_path.is_empty() {
        return Ok(answer);
    }
    Ok(answer.at_path(&call.rows_path).cloned().unwrap_or_default())
}

/// All rows of a list, part by part, and whether there are more than fit.
pub(crate) fn rows(call: &Call, cancel: &Cancel) -> Result<(Vec<Value>, bool), Failure> {
    let limits = call.limits;
    let started = Instant::now();
    let mut rows: Vec<Value> = Vec::new();
    let mut cursor: Option<String> = None;
    // The size counts for all parts together: they end up in one list.
    let mut room = limits.bytes;
    for part in 0..limits.parts.max(1) {
        let mut url = call.url.clone();
        // How many rows a full part has.
        let full = match &call.pagination {
            Pagination::None => None,
            Pagination::Page {
                page_param,
                size_param,
                size,
                first,
                ..
            } => {
                add_query(
                    &mut url,
                    page_param,
                    &(u64::from(*first) + part as u64).to_string(),
                );
                if !size_param.is_empty() {
                    add_query(&mut url, size_param, &size.to_string());
                }
                Some(*size as usize)
            }
            Pagination::Offset {
                offset_param,
                limit_param,
                limit,
                ..
            } => {
                add_query(&mut url, offset_param, &rows.len().to_string());
                if !limit_param.is_empty() {
                    add_query(&mut url, limit_param, &limit.to_string());
                }
                Some(*limit as usize)
            }
            Pagination::Cursor { cursor_param, .. } => {
                if let Some(cursor) = &cursor {
                    add_query(&mut url, cursor_param, cursor);
                }
                None
            }
        };
        let left = limits.total.saturating_sub(started.elapsed());
        if left.is_zero() {
            return Err(too_slow(call));
        }
        let limits = Limits {
            request: left.min(limits.request),
            bytes: room,
            ..limits
        };
        let (answer, size) = send(call, &url, limits, cancel)?;
        room = room.saturating_sub(size);
        let found = match answer.at_path(&call.rows_path) {
            _ if call.rows_path.is_empty() => &answer,
            Some(found) => found,
            None => &Value::Empty,
        };
        let new = match found {
            Value::List(items) => items.clone(),
            Value::Empty => Vec::new(),
            _ => {
                return Err(Failure::new(format!(
                    "“{}” did not answer with a list. Check where the rows are in its answer.",
                    call.title
                )))
            }
        };
        let count = new.len();
        // A service that ignores the number of the part repeats itself.
        let repeats = count > 0 && part > 0 && rows.ends_with(&new);
        if !repeats {
            rows.extend(new);
        }
        if rows.len() > limits.rows {
            rows.truncate(limits.rows);
            return Ok((rows, true));
        }
        if let Pagination::Cursor { next_path, .. } = &call.pagination {
            let next = answer
                .at_path(next_path)
                .map(Value::to_text)
                .unwrap_or_default();
            if next.is_empty() || cursor.as_deref() == Some(next.as_str()) {
                return Ok((rows, false));
            }
            cursor = Some(next);
        } else if repeats || count == 0 || full.is_none_or(|full| count < full) {
            return Ok((rows, false));
        }
        if part + 1 == limits.parts.max(1) {
            return Ok((rows, true));
        }
    }
    Ok((rows, false))
}

fn too_slow(call: &Call) -> Failure {
    Failure::new(format!(
        "“{}” took too long to answer. Try again in a moment.",
        call.title
    ))
}

/// Sends one request and follows redirects. Gives the answer and its size.
fn send(
    call: &Call,
    url: &str,
    limits: Limits,
    cancel: &Cancel,
) -> Result<(Value, usize), Failure> {
    let started = Instant::now();
    let mut status = None;
    let answer = send_on(call, url, limits, cancel, &mut status);
    if !cancel.is_cancelled() {
        call.trace.add(Sent {
            method: call.method.as_str(),
            address: open_address(url),
            status,
            ms: started.elapsed().as_millis() as u64,
            error: answer
                .as_ref()
                .err()
                .map(|failure| failure.message.clone())
                .unwrap_or_default(),
        });
    }
    answer
}

/// `last` is the status of the newest answer, also when it is of no use.
fn send_on(
    call: &Call,
    url: &str,
    limits: Limits,
    cancel: &Cancel,
    last: &mut Option<u16>,
) -> Result<(Value, usize), Failure> {
    let title = &call.title;
    let has_secret =
        !call.secret_headers.is_empty() || !call.secret_query.is_empty() || call.token.is_some();
    if has_secret && !is_private_address(&call.origin) {
        return Err(Failure::new(format!(
            "“{title}” has no protected connection (https://), so the key or sign-in is not \
             sent to it."
        )));
    }
    let deadline = Instant::now() + limits.request;
    let mut url = url.to_string();
    let mut method = call.method;
    let written = call.body.as_ref().map(Body::bytes).transpose()?;
    let mut body = written.as_ref();
    let mut token = match &call.token {
        Some(token) => token.value(None, limits),
        None => None,
    };
    let mut renewed = false;
    for _ in 0..=MAX_REDIRECTS {
        if cancel.is_cancelled() {
            return Err(Failure::new("Stopped."));
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(too_slow(call));
        }
        let own = origin(&url).as_deref() == Some(call.origin.as_str());
        let mut full = url.clone();
        if own {
            for (name, value) in &call.secret_query {
                add_query(&mut full, name, value);
            }
        }
        let mut request = http::Request::builder().method(method.as_str()).uri(&full);
        // A redirect to somebody else gets nothing but the question.
        if own {
            let kind = body.map(|(kind, _)| kind.as_str());
            let headers = headers(call, kind, token.as_deref()).ok_or_else(|| bad_header(title))?;
            for (name, value) in &headers {
                request = request.header(name, value);
            }
        }
        let limits = Limits {
            request: left,
            ..limits
        };
        let local = is_private_address(&url) && !url.to_ascii_lowercase().starts_with("https");
        let agent = agent(limits, local);
        let sent = match body {
            Some((_, body)) => agent.run(
                request
                    .body(body.as_slice())
                    .map_err(|_| bad_header(title))?,
            ),
            None => agent.run(request.body(()).map_err(|_| bad_header(title))?),
        };
        let mut response = sent.map_err(|error| explain(call, &error))?;
        let status = response.status().as_u16();
        *last = Some(status);
        if status == 401 && own && !renewed {
            // The token may have ended earlier than the service said.
            renewed = true;
            let old = token.clone();
            let new = match (&call.token, &old) {
                (Some(shared), Some(old)) => shared.value(Some(old), limits),
                _ => None,
            };
            if new.is_some() {
                token = new;
                continue;
            }
        }
        if !matches!(status, 301 | 302 | 303 | 307 | 308) {
            return read(call, status, &mut response, limits.bytes, cancel);
        }
        let next = response
            .headers()
            .get("location")
            .and_then(|place| place.to_str().ok())
            .and_then(|place| join(&url, place))
            .ok_or_else(|| Failure::new(format!("“{title}” sent the request nowhere.")))?;
        // Some services repeat the whole address, with the key in it.
        let next = without(next, &call.secret_query);
        if url.to_ascii_lowercase().starts_with("https:") && !is_https(&next) {
            return Err(Failure::new(format!(
                "“{title}” sent the request on to an unprotected address, so it was stopped."
            )));
        }
        // A change belongs to the service that was asked. Another one would
        // get it, or an answer from there would look as if it had been done.
        if call.method != Method::Get && origin(&next).as_deref() != Some(call.origin.as_str()) {
            return Err(Failure::new(format!(
                "“{title}” sent the request on to another service, so it was stopped."
            )));
        }
        // Only these two mean "what you sent has arrived, now look there". Any
        // other redirect did nothing yet: asking there with a GET would lose
        // the change and look like a success.
        if status == 303 || (status == 302 && method == Method::Post) {
            method = Method::Get;
            body = None;
        }
        url = next;
    }
    Err(Failure::new(format!(
        "“{title}” sent the request on too many times."
    )))
}

/// The headers of a request, each one once: what the project says replaces what
/// is usual, and a key or a token replaces what the project says.
fn headers(call: &Call, body: Option<&str>, token: Option<&str>) -> Option<http::HeaderMap> {
    let mut headers = http::HeaderMap::new();
    if let Some(kind) = body {
        let kind = http::HeaderValue::from_str(kind).ok()?;
        headers.insert(http::header::CONTENT_TYPE, kind);
    }
    for (secret, list) in [(false, &call.headers), (true, &call.secret_headers)] {
        for (name, value) in list {
            let mut value = http::HeaderValue::from_str(value).ok()?;
            value.set_sensitive(secret);
            headers.insert(http::HeaderName::from_bytes(name.as_bytes()).ok()?, value);
        }
    }
    if let (Some(Body::Parts(_)), Some(kind)) = (&call.body, body) {
        // Nobody but this program knows the mark between the parts.
        let kind = http::HeaderValue::from_str(kind).ok()?;
        headers.insert(http::header::CONTENT_TYPE, kind);
    }
    if let (Some(shared), Some(token)) = (&call.token, token) {
        let mut value = http::HeaderValue::from_str(token).ok()?;
        value.set_sensitive(true);
        let name = http::HeaderName::from_bytes(shared.header.as_bytes()).ok()?;
        headers.insert(name, value);
    }
    Some(headers)
}

/// An address without the keys in its query.
fn without(url: String, secrets: &[(String, String)]) -> String {
    if secrets.is_empty() {
        return url;
    }
    let Some((start, query)) = url.split_once('?') else {
        return url;
    };
    let kept: Vec<&str> = query
        .split('&')
        .filter(|pair| {
            let name = pair.split('=').next().unwrap_or_default();
            !secrets.iter().any(|(secret, value)| {
                let value = encode(value);
                let has_value = !value.is_empty() && pair.contains(&value);
                encode(secret) == name || secret == name || has_value
            })
        })
        .collect();
    match kept.is_empty() {
        true => start.to_string(),
        false => format!("{start}?{}", kept.join("&")),
    }
}

fn is_https(url: &str) -> bool {
    origin(url).is_some_and(|origin| origin.starts_with("https://"))
}

/// The address a redirect points to.
fn join(from: &str, place: &str) -> Option<String> {
    let place = place.split('#').next().unwrap_or_default();
    if place.contains("://") {
        return origin(place).map(|_| place.to_string());
    }
    let scheme_end = from.find("://")? + 3;
    if let Some(rest) = place.strip_prefix("//") {
        let next = format!("{}{rest}", &from[..scheme_end]);
        return origin(&next).map(|_| next);
    }
    let after = from[scheme_end..]
        .find(['/', '?', '#'])
        .map_or(from.len(), |at| scheme_end + at);
    let (root, path) = from.split_at(after);
    if place.starts_with('/') {
        return Some(format!("{root}{place}"));
    }
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let folder = path.rfind('/').map_or("", |at| &path[..at]);
    if place.starts_with('?') {
        return Some(format!("{root}{path}{place}"));
    }
    Some(format!("{root}{folder}/{place}"))
}

fn bad_header(title: &str) -> Failure {
    Failure::new(format!(
        "The address or a header of “{title}” has characters that cannot be sent."
    ))
}

fn read(
    call: &Call,
    status: u16,
    response: &mut http::Response<ureq::Body>,
    limit: usize,
    cancel: &Cancel,
) -> Result<(Value, usize), Failure> {
    let title = &call.title;
    if !(200..300).contains(&status) {
        return Err(refusal(title, status));
    }
    let too_large = || {
        Failure::new(format!(
            "The answer of “{title}” is larger than {} MB. Ask for less at once.",
            (call.limits.bytes >> 20).max(1)
        ))
    };
    let mut bytes = Vec::new();
    // Counted here as well, because a small answer can be packed and grow.
    let most = limit as u64 + 1;
    let mut reader = response.body_mut().with_config().limit(most).reader();
    let mut part = vec![0; 64 << 10];
    loop {
        if cancel.is_cancelled() {
            return Err(Failure::new("Stopped."));
        }
        match reader.read(&mut part) {
            Ok(0) => break,
            Ok(count) => bytes.extend_from_slice(&part[..count]),
            Err(error) => {
                let text = ureq::Error::from(error);
                return Err(match text {
                    ureq::Error::BodyExceedsLimit(_) => too_large(),
                    other => explain(call, &other),
                });
            }
        }
        if bytes.len() > limit {
            return Err(too_large());
        }
    }
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok((Value::Empty, bytes.len()));
    }
    let json = serde_json::from_slice(&bytes).map_err(|_| {
        Failure::new(format!(
            "“{title}” answered with something that is not JSON. Check its address."
        ))
    })?;
    Ok((Value::from_json(json), bytes.len()))
}

/// What a status means for the person. The text of the service is left out: it
/// can repeat what was sent.
fn refusal(title: &str, status: u16) -> Failure {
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
        message: format!("“{title}” {what} ({status})."),
        refused: status == 401,
    }
}

fn explain(call: &Call, error: &ureq::Error) -> Failure {
    let title = &call.title;
    if matches!(error, ureq::Error::Timeout(_)) {
        return too_slow(call);
    }
    if let ureq::Error::Io(error) = error {
        if error.kind() == std::io::ErrorKind::TimedOut {
            return too_slow(call);
        }
    }
    Failure::new(match error {
        ureq::Error::HostNotFound => {
            format!("“{title}” cannot be found. Check your internet connection and the address.")
        }
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) | ureq::Error::Pem(_) => {
            format!("The connection to “{title}” is not safe: its certificate is not trusted.")
        }
        ureq::Error::BadUri(_) | ureq::Error::Http(_) => {
            return bad_header(title);
        }
        ureq::Error::BodyExceedsLimit(_) => format!("The answer of “{title}” is too large."),
        ureq::Error::Io(_) | ureq::Error::ConnectionFailed => {
            format!("“{title}” cannot be reached. Check your internet connection and try again.")
        }
        _ => format!("“{title}” answered in a way that cannot be understood."),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirects_are_joined_like_a_browser_does() {
        let from = "https://a.example/v1/list?page=2";
        for (place, wanted) in [
            ("/other", Some("https://a.example/other")),
            ("other?x=1", Some("https://a.example/v1/other?x=1")),
            ("?page=3", Some("https://a.example/v1/list?page=3")),
            ("//b.example/x", Some("https://b.example/x")),
            ("http://b.example/x#top", Some("http://b.example/x")),
            ("ftp://b.example/x", None),
            ("https://user@b.example/", None),
        ] {
            assert_eq!(join(from, place).as_deref(), wanted, "{place}");
        }
        assert_eq!(join("http://a", "b").as_deref(), Some("http://a/b"));
    }

    #[test]
    fn a_key_in_an_address_does_not_travel_on() {
        let secrets = [("api_key".to_string(), "a b".to_string())];
        for (url, wanted) in [
            (
                "https://a.example/x?api_key=a%20b&page=2",
                "https://a.example/x?page=2",
            ),
            ("https://b.example/?back=a%20b", "https://b.example/"),
            ("https://a.example/x", "https://a.example/x"),
        ] {
            assert_eq!(without(url.into(), &secrets), wanted);
        }
    }

    #[test]
    fn a_form_with_a_file() {
        let file = std::env::temp_dir().join(format!("studio-form-{}.txt", std::process::id()));
        std::fs::write(&file, "silka-form-0 is in here").unwrap();
        let body = Body::Parts(vec![
            Part::Text("a\"b".into(), "ü".into()),
            Part::File("file".into(), file.clone()),
        ]);
        let (kind, bytes) = body.bytes().unwrap();
        std::fs::remove_file(&file).unwrap();
        assert_eq!(kind, "multipart/form-data; boundary=silka-form-1");
        let text = String::from_utf8(bytes).unwrap();
        assert!(
            text.contains("name=\"a%22b\"\r\n\r\nü\r\n--silka-form-1\r\n"),
            "{text}"
        );
        assert!(text.contains(".txt\"\r\nContent-Type: text/plain\r\n\r\nsilka-form-0 is"));
        assert!(text.ends_with("\r\n--silka-form-1--\r\n"));
        assert!(body.bytes().is_err(), "the file is gone");
    }

    #[test]
    fn a_tls_client_can_be_made() {
        check_tls().unwrap();
    }
}
