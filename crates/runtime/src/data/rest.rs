//! Talks to a web service.
//!
//! Redirects are followed here and not by the HTTP library, because keys and
//! tokens may only go to the origin they belong to.

use std::io::Read;
use std::time::{Duration, Instant};

use silka::core::task::Cancel;
use studio_model::source::{is_private_address, origin};
use studio_model::{Method, Pagination, Value};
use ureq::http;

use super::request::add_query;
use super::{Failure, Limits};

const MAX_REDIRECTS: usize = 5;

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
    pub body: Option<Vec<u8>>,
    pub rows_path: String,
    pub pagination: Pagination,
    pub limits: Limits,
}

/// The client for one address: the certificates of the computer decide which
/// services are trusted.
fn agent(limits: Limits, local: bool) -> ureq::Agent {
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

/// All rows of a list, part by part.
pub(crate) fn rows(call: &Call, cancel: &Cancel) -> Result<Vec<Value>, Failure> {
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
        if rows.len() >= limits.rows {
            rows.truncate(limits.rows);
            break;
        }
        if let Pagination::Cursor { next_path, .. } = &call.pagination {
            let next = answer
                .at_path(next_path)
                .map(Value::to_text)
                .unwrap_or_default();
            if next.is_empty() || cursor.as_deref() == Some(next.as_str()) {
                break;
            }
            cursor = Some(next);
        } else if repeats || count == 0 || full.is_none_or(|full| count < full) {
            break;
        }
    }
    Ok(rows)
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
    let title = &call.title;
    if !call.secret_headers.is_empty() && !is_private_address(&call.origin) {
        return Err(Failure::new(format!(
            "“{title}” has no protected connection (https://), so the key or sign-in is not \
             sent to it."
        )));
    }
    let deadline = Instant::now() + limits.request;
    let mut url = url.to_string();
    let mut method = call.method;
    let mut body = call.body.as_deref();
    for _ in 0..=MAX_REDIRECTS {
        if cancel.is_cancelled() {
            return Err(Failure::new("Stopped."));
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(too_slow(call));
        }
        let own = origin(&url).as_deref() == Some(call.origin.as_str());
        let mut request = http::Request::builder().method(method.as_str()).uri(&url);
        // A redirect to somebody else gets nothing but the question.
        if own {
            let headers = headers(call, body.is_some()).ok_or_else(|| bad_header(title))?;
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
            Some(body) => agent.run(request.body(body).map_err(|_| bad_header(title))?),
            None => agent.run(request.body(()).map_err(|_| bad_header(title))?),
        };
        let mut response = sent.map_err(|error| explain(call, &error))?;
        let status = response.status().as_u16();
        if !matches!(status, 301 | 302 | 303 | 307 | 308) {
            return read(call, status, &mut response, limits.bytes, cancel);
        }
        let next = response
            .headers()
            .get("location")
            .and_then(|place| place.to_str().ok())
            .and_then(|place| join(&url, place))
            .ok_or_else(|| Failure::new(format!("“{title}” sent the request nowhere.")))?;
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
fn headers(call: &Call, has_body: bool) -> Option<http::HeaderMap> {
    let mut headers = http::HeaderMap::new();
    if has_body {
        let json = http::HeaderValue::from_static("application/json");
        headers.insert(http::header::CONTENT_TYPE, json);
    }
    for (secret, list) in [(false, &call.headers), (true, &call.secret_headers)] {
        for (name, value) in list {
            let mut value = http::HeaderValue::from_str(value).ok()?;
            value.set_sensitive(secret);
            headers.insert(http::HeaderName::from_bytes(name.as_bytes()).ok()?, value);
        }
    }
    Some(headers)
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
    fn a_tls_client_can_be_made() {
        check_tls().unwrap();
    }
}
