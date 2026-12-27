//! Requests to web services that speak JSON.

use std::time::Duration;

use serde_json::Value as Json;
use ureq::http;

use super::formula::{Error, Result, Value};
use crate::state::App;

const TIMEOUT: Duration = Duration::from_secs(30);
/// The largest answer that is read, in bytes.
const MAX_ANSWER: u64 = 20_000_000;
/// The most parts of a long list that are loaded.
const MAX_PARTS: u32 = 100;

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

#[derive(Debug, Clone)]
pub struct Request {
    method: &'static str,
    address: String,
    query: Vec<(String, String)>,
    headers: Vec<(String, String)>,
    /// What to do when the web service no longer accepts the token.
    refused: Option<fn(App)>,
    /// Carries a password or a token, which must not be read on the way.
    secret: bool,
    body: Option<Json>,
}

/// A request to `base` + `path`. Put values into the path with [`path_part`].
pub fn request(method: &'static str, base: &str, path: &str) -> Request {
    let base = base.trim_end_matches('/');
    let path = path.trim_start_matches('/');
    let separator = if path.is_empty() { "" } else { "/" };
    Request {
        method,
        address: format!("{base}{separator}{path}"),
        query: Vec::new(),
        headers: Vec::new(),
        refused: None,
        secret: false,
        body: None,
    }
}

impl Request {
    /// Adds `name=value` to the address, unless the value is empty.
    pub fn query(mut self, name: &str, value: impl Into<Value>) -> Self {
        let value = value.into().to_string();
        if !value.is_empty() {
            self.query.push((name.to_string(), value));
        }
        self
    }

    pub fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push((name.to_string(), value.into()));
        self
    }

    /// A header that is only sent where nobody else can read it.
    pub fn secret_header(mut self, name: &str, value: String) -> Self {
        self.secret = true;
        self.header(name, value)
    }

    /// Refuses to send this where somebody on the way could read it.
    pub fn private(mut self) -> Self {
        self.secret = true;
        self
    }

    /// The header that says who is signed in. `refused` runs when the web
    /// service no longer accepts it.
    pub fn token(self, name: &str, value: String, refused: fn(App)) -> Self {
        Self {
            refused: Some(refused),
            ..self.secret_header(name, value)
        }
    }

    pub fn json(mut self, body: impl Into<Value>) -> Self {
        self.body = Some(body.into().to_json());
        self
    }

    /// Sends it and gives the answer.
    pub async fn send(self, app: App) -> Result<Value> {
        online(app)?;
        let refused = self.refused;
        let answer = app.ui.background(move || Ok(self.send_now(&[]))).await?;
        answer.map_err(|failure| failure.noticed(app, refused))
    }

    /// Asks for a list, part by part, and gives its rows. `path` is where they
    /// are in an answer.
    pub async fn rows(self, app: App, path: &'static str, parts: Parts) -> Result<Vec<Value>> {
        online(app)?;
        let refused = self.refused;
        let work = move || Ok(self.rows_now(path, parts));
        let rows = app.ui.background(work).await?;
        rows.map_err(|failure| failure.noticed(app, refused))
    }

    fn rows_now(&self, path: &str, parts: Parts) -> Result<Vec<Value>, Failure> {
        let mut rows = Vec::new();
        let mut cursor = String::new();
        for part in 0..MAX_PARTS {
            let (extra, full) = match parts {
                Parts::One => (Vec::new(), u32::MAX),
                Parts::Page {
                    page,
                    size_name,
                    size,
                    first,
                } => (
                    vec![
                        (page, (first + part).to_string()),
                        (size_name, size.to_string()),
                    ],
                    size,
                ),
                Parts::Offset {
                    offset,
                    limit_name,
                    limit,
                } => (
                    vec![
                        (offset, (u64::from(part) * u64::from(limit)).to_string()),
                        (limit_name, limit.to_string()),
                    ],
                    limit,
                ),
                Parts::Cursor { cursor: name, .. } if part > 0 => (vec![(name, cursor.clone())], 0),
                Parts::Cursor { .. } => (Vec::new(), 0),
            };
            let answer = self.send_now(&extra)?;
            let found = match answer.at_path(path) {
                Some(Value::List(found)) => found.as_slice(),
                None | Some(Value::Empty) => &[],
                Some(_) => {
                    return Err(failed("The web service did not answer with a list."));
                }
            };
            rows.extend_from_slice(found);
            if let Parts::Cursor { next, .. } = parts {
                let after = answer.at_path(next).map(Value::to_string);
                let after = after.unwrap_or_default();
                if after.is_empty() || after == cursor {
                    break;
                }
                cursor = after;
            } else if found.is_empty() || (found.len() as u64) < u64::from(full) {
                break;
            }
        }
        Ok(rows)
    }

    fn send_now(&self, extra: &[(&str, String)]) -> Result<Value, Failure> {
        if self.secret && !is_private(&self.address) {
            return Err(failed(
                "This web service has to be asked over https, because a password or token is sent.",
            ));
        }
        let mut address = self.address.clone();
        let own = self
            .query
            .iter()
            .map(|(name, value)| (name.as_str(), value));
        let extra = extra.iter().map(|(name, value)| (*name, value));
        for (name, value) in own.chain(extra) {
            address.push(if address.contains('?') { '&' } else { '?' });
            address.push_str(&format!("{}={}", encoded(name), encoded(value.as_str())));
        }
        let mut builder = http::Request::builder()
            .method(self.method)
            .uri(address)
            .header("Accept", "application/json");
        for (name, value) in &self.headers {
            builder = builder.header(name, value);
        }
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(TIMEOUT))
            .http_status_as_error(false)
            // Following a redirect would send the secret somewhere else.
            .max_redirects(if self.secret { 0 } else { 5 })
            .build()
            .into();
        let unusable = |_| failed("The address of this request is not valid.");
        let answer = match &self.body {
            Some(body) => {
                let request = builder
                    .header("Content-Type", "application/json")
                    .body(body.to_string());
                agent.run(request.map_err(unusable)?)
            }
            None => agent.run(builder.body(()).map_err(unusable)?),
        };
        let mut answer = answer.map_err(|error| match error {
            ureq::Error::Timeout(_) => failed("The web service took too long to answer."),
            other => failed(format!("The web service cannot be reached: {other}")),
        })?;
        let status = answer.status();
        let text = answer
            .body_mut()
            .with_config()
            .limit(MAX_ANSWER)
            .read_to_string()
            .map_err(|error| failed(format!("The answer cannot be read: {error}")))?;
        let json = serde_json::from_str::<Json>(&text).map(Value::from_json);
        if !status.is_success() {
            let reason = json.ok().and_then(|answer| {
                let reason = answer.get("message").or_else(|| answer.get("error"))?;
                matches!(reason, Value::Text(_)).then(|| format!(" It says: {reason}"))
            });
            let status = status.as_u16();
            return Err(Failure {
                refused: status == 401,
                message: format!(
                    "The web service answered with {status}.{}",
                    reason.unwrap_or_default()
                ),
            });
        }
        if text.trim().is_empty() {
            return Ok(Value::Empty);
        }
        json.map_err(|_| failed("The web service did not answer with JSON."))
    }
}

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

impl Failure {
    fn noticed(self, app: App, refused: Option<fn(App)>) -> Error {
        if let Some(refused) = refused.filter(|_| self.refused) {
            refused(app);
        }
        Error(self.message)
    }
}

/// A value as part of an address: everything unusual is written as `%20`.
pub fn encoded(value: impl Into<Value>) -> String {
    let mut out = String::new();
    for byte in value.into().to_string().bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    // A path part of only dots would mean another folder.
    match out.as_str() {
        "." | ".." => out.replace('.', "%2E"),
        _ => out,
    }
}

/// A value inside a path. It must not be empty: `/customers/` without a key
/// would mean all of them.
pub fn path_part(value: impl Into<Value>) -> Result<String> {
    let value = value.into();
    if value.is_empty() {
        return Err(Error("A value for the address is missing.".into()));
    }
    Ok(encoded(value))
}

fn online(app: App) -> Result {
    if app.place.peek_with(|place| place.live) {
        Ok(())
    } else {
        Err(Error("There is no connection in a test.".into()))
    }
}

/// Whether nobody on the way can read what is sent to this address.
fn is_private(address: &str) -> bool {
    let Some(rest) = address.strip_prefix("http://") else {
        return address.starts_with("https://");
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = host.rsplit_once(':').map_or(host, |(host, port)| {
        if port.bytes().all(|b| b.is_ascii_digit()) {
            host
        } else {
            rest
        }
    });
    matches!(host, "localhost" | "127.0.0.1" | "[::1]")
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use super::*;

    /// A web service on this computer that gives these answers, in order.
    fn service(answers: Vec<&'static str>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let asked = std::thread::spawn(move || {
            let mut asked = Vec::new();
            for answer in answers {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buffer = [0; 4096];
                let length = stream.read(&mut buffer).unwrap();
                let request = String::from_utf8_lossy(&buffer[..length]);
                asked.push(request.lines().next().unwrap().to_string());
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                    answer.len()
                )
                .unwrap();
            }
            asked
        });
        (address, asked)
    }

    #[test]
    fn a_long_list_is_loaded_in_parts() {
        let (address, asked) = service(vec![r#"{"rows":[1,2]}"#, r#"{"rows":[3]}"#]);
        let parts = Parts::Page {
            page: "page",
            size_name: "size",
            size: 2,
            first: 1,
        };
        let request = request("GET", &address, "/people").query("q", "a b");
        let rows = request.rows_now("rows", parts).unwrap();
        assert_eq!(rows, [1.0, 2.0, 3.0].map(Value::from));
        assert_eq!(
            asked.join().unwrap(),
            [
                "GET /people?q=a%20b&page=1&size=2 HTTP/1.1",
                "GET /people?q=a%20b&page=2&size=2 HTTP/1.1"
            ]
        );
    }

    #[test]
    fn a_secret_is_not_sent_where_others_can_read_it() {
        let request = request("GET", "http://api.example.com", "/people");
        let request = request.secret_header("Authorization", "Bearer x".into());
        let error = request.send_now(&[]).unwrap_err().message;
        assert!(error.contains("https"), "{error}");
        assert!(is_private("http://localhost:8080/x") && is_private("https://a.b"));
        assert!(!is_private("http://localhost.evil.com") && !is_private("ftp://a"));
    }

    #[test]
    fn values_cannot_change_the_address() {
        assert_eq!(encoded("../a?b=c"), "..%2Fa%3Fb%3Dc");
        assert_eq!(encoded(".."), "%2E%2E");
        assert_eq!(encoded(3.0), "3");
    }
}
