//! Tokens, and signing in on a page of the service in the browser: OAuth 2
//! with an authorization code, PKCE and an address on this computer.

use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use sha2::{Digest, Sha256};
use silka::core::task::Cancel;
use studio_model::source::is_private_address;
use studio_model::{OAuth, Value};
use tokio_rustls::rustls::crypto::aws_lc_rs;
use ureq::http;

use super::request::encode;
use super::rest::agent;
use super::{Failure, Limits};

/// How long somebody has for the page in the browser.
const PATIENCE: Duration = Duration::from_secs(300);
/// A token is renewed this long before it ends.
const EARLY: Duration = Duration::from_secs(60);
const LARGEST_ANSWER: u64 = 1 << 20;

/// The token of the person who signed in. All requests share it, because one
/// of them may have to renew it. Has no `Debug`.
pub(crate) struct Token {
    /// The only place it is sent to.
    pub origin: String,
    pub header: String,
    pub prefix: String,
    state: Mutex<State>,
    renewal: Option<Renewal>,
}

#[derive(Clone)]
struct State {
    access: String,
    renew: String,
    ends: Option<SystemTime>,
    /// Renewed since it was kept in the keychain.
    renewed: bool,
}

#[derive(Clone)]
struct Renewal {
    url: String,
    client_id: String,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Token {
    pub fn new(origin: String, header: &str, prefix: &str, oauth: Option<&OAuth>) -> Self {
        Self {
            origin,
            header: header.into(),
            prefix: prefix.into(),
            state: Mutex::new(State {
                access: String::new(),
                renew: String::new(),
                ends: None,
                renewed: false,
            }),
            renewal: oauth.map(|oauth| Renewal {
                url: oauth.token_url.trim().into(),
                client_id: oauth.client_id.trim().into(),
            }),
        }
    }

    pub fn with(self, access: &str) -> Self {
        lock(&self.state).access = access.into();
        self
    }

    /// Takes what [`Token::kept`] gave.
    pub fn with_kept(self, kept: &Value) -> Option<Self> {
        let text = |name| kept.field(name).map(Value::to_text).unwrap_or_default();
        let access = text("token");
        if access.is_empty() {
            return None;
        }
        *lock(&self.state) = State {
            access,
            renew: text("renew"),
            ends: kept
                .field("ends")
                .and_then(Value::as_number)
                .map(|ends| SystemTime::UNIX_EPOCH + Duration::from_secs(ends.max(0.0) as u64)),
            renewed: false,
        };
        Some(self)
    }

    /// Takes the answer of a token address.
    fn take(&self, answer: &Value) -> Result<(), Failure> {
        let text = |name| answer.field(name).map(Value::to_text).unwrap_or_default();
        let access = text("access_token");
        if access.is_empty() {
            return Err(Failure::new(
                "The service answered without a token. Check the settings for signing in.",
            ));
        }
        let mut state = lock(&self.state);
        let renew = text("refresh_token");
        *state = State {
            access,
            // A service that sends no new one keeps the old one.
            renew: if renew.is_empty() {
                state.renew.clone()
            } else {
                renew
            },
            ends: answer
                .field("expires_in")
                .and_then(|value| value.to_text().parse::<f64>().ok())
                .map(|seconds| {
                    SystemTime::now() + Duration::from_secs(seconds.clamp(0.0, 1e9) as u64)
                }),
            renewed: true,
        };
        Ok(())
    }

    /// The fields to keep in the keychain.
    pub fn kept(&self) -> [(&'static str, Value); 3] {
        let mut state = lock(&self.state);
        state.renewed = false;
        let ends = state
            .ends
            .and_then(|ends| ends.duration_since(SystemTime::UNIX_EPOCH).ok());
        [
            ("token", Value::text(state.access.as_str())),
            ("renew", Value::text(state.renew.as_str())),
            (
                "ends",
                ends.map_or(Value::Empty, |ends| Value::Number(ends.as_secs() as f64)),
            ),
        ]
    }

    pub fn was_renewed(&self) -> bool {
        lock(&self.state).renewed
    }

    /// The value of the header, from a new token when the old one is about to
    /// end. `refused` is a value the service did not accept: `None` when there
    /// is no other one.
    pub fn value(&self, refused: Option<&str>, limits: Limits) -> Option<String> {
        // Whoever comes second waits for the new token of the first.
        let state = lock(&self.state).clone();
        let now = format!("{}{}", self.prefix, state.access);
        let is_old = refused == Some(now.as_str());
        if refused.is_some() && !is_old {
            return Some(now);
        }
        let ends = state
            .ends
            .is_some_and(|ends| ends <= SystemTime::now() + EARLY);
        let renewal = self.renewal.as_ref().filter(|_| !state.renew.is_empty());
        if let Some(renewal) = renewal.filter(|_| ends || is_old) {
            static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
            let _turn = lock(&ONE_AT_A_TIME);
            let other = lock(&self.state).access.clone();
            if other != state.access {
                return Some(format!("{}{other}", self.prefix));
            }
            let form = [
                ("grant_type", "refresh_token"),
                ("refresh_token", state.renew.as_str()),
                ("client_id", renewal.client_id.as_str()),
            ];
            let new = post(&renewal.url, &form, limits).and_then(|answer| self.take(&answer));
            if new.is_ok() {
                return Some(format!("{}{}", self.prefix, lock(&self.state).access));
            }
        }
        (!is_old).then_some(now)
    }
}

/// A sign-in that waits for the browser.
pub(crate) struct Visit {
    listener: TcpListener,
    back: String,
    state: String,
    verifier: String,
    token_url: String,
    client_id: String,
    /// The address to open in the browser.
    pub url: String,
}

fn random() -> Result<String, Failure> {
    let mut bytes = [0_u8; 32];
    aws_lc_rs::default_provider()
        .secure_random
        .fill(&mut bytes)
        .map_err(|_| Failure::new("This computer cannot make a safe number for signing in."))?;
    Ok(base64_url(&bytes))
}

/// Base64 with the letters that are safe in an address, without padding.
fn base64_url(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut text = String::new();
    for part in bytes.chunks(3) {
        let all = part
            .iter()
            .chain([0, 0].iter())
            .take(3)
            .fold(0_u32, |all, byte| all << 8 | u32::from(*byte));
        for at in 0..=part.len() {
            text.push(LETTERS[(all >> (18 - 6 * at)) as usize & 63] as char);
        }
    }
    text
}

fn form_text(fields: &[(&str, &str)]) -> String {
    fields
        .iter()
        .map(|(name, value)| format!("{}={}", encode(name), encode(value)))
        .collect::<Vec<_>>()
        .join("&")
}

impl Visit {
    /// Starts to listen for the browser.
    pub fn new(oauth: &OAuth) -> Result<Self, Failure> {
        let (page, token_url) = (oauth.authorize_url.trim(), oauth.token_url.trim());
        if !is_private_address(page) || !is_private_address(token_url) {
            return Err(Failure::new(
                "The addresses for signing in are not protected. They must start with https://.",
            ));
        }
        let listener =
            TcpListener::bind((Ipv4Addr::LOCALHOST, oauth.port.unwrap_or(0))).map_err(|_| {
                Failure::new(
                    "Another application is in the way of signing in. Close it and try again.",
                )
            })?;
        let port = listener
            .local_addr()
            .and_then(|address| listener.set_nonblocking(true).map(|()| address.port()))
            .map_err(|_| Failure::new("Signing in does not work on this computer."))?;
        let back = format!("http://127.0.0.1:{port}/");
        let (state, verifier) = (random()?, random()?);
        let challenge = base64_url(&Sha256::digest(verifier.as_bytes()));
        let mut fields = vec![
            ("response_type", "code"),
            ("client_id", oauth.client_id.trim()),
            ("redirect_uri", back.as_str()),
            ("state", state.as_str()),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
        ];
        if !oauth.scopes.trim().is_empty() {
            fields.push(("scope", oauth.scopes.trim()));
        }
        let sign = if page.contains('?') { '&' } else { '?' };
        let url = format!("{page}{sign}{}", form_text(&fields));
        Ok(Self {
            listener,
            url,
            back,
            state,
            verifier,
            token_url: token_url.into(),
            client_id: oauth.client_id.trim().into(),
        })
    }

    /// Waits until the browser comes back, and gets the token.
    pub fn finish(self, token: &Token, limits: Limits, cancel: &Cancel) -> Result<(), Failure> {
        let code = self.code(cancel)?;
        let form = [
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("redirect_uri", self.back.as_str()),
            ("client_id", self.client_id.as_str()),
            ("code_verifier", self.verifier.as_str()),
        ];
        token.take(&post(&self.token_url, &form, limits)?)
    }

    fn code(&self, cancel: &Cancel) -> Result<String, Failure> {
        let start = Instant::now();
        loop {
            if cancel.is_cancelled() {
                return Err(Failure::new("Stopped."));
            }
            if start.elapsed() > PATIENCE {
                return Err(Failure::new(
                    "Nobody signed in in the browser. Try again when you are ready.",
                ));
            }
            match self.listener.accept() {
                Ok((stream, _)) => {
                    if let Some(answer) = self.answer(stream) {
                        return answer;
                    }
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(_) => std::thread::sleep(Duration::from_millis(200)),
            }
        }
    }

    /// Reads one request of the browser. `None` for everything that is not the
    /// answer to this sign-in: other programs can knock here as well.
    fn answer(&self, mut stream: TcpStream) -> Option<Result<String, Failure>> {
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
        let mut bytes = Vec::new();
        let mut part = [0_u8; 2048];
        while !bytes.windows(2).any(|two| two == b"\r\n") && bytes.len() < 16 << 10 {
            match stream.read(&mut part) {
                Ok(count) if count > 0 => bytes.extend_from_slice(&part[..count]),
                _ => return None,
            }
        }
        let line = String::from_utf8_lossy(&bytes);
        let query = line
            .strip_prefix("GET /?")
            .and_then(|rest| rest.split_whitespace().next())
            .unwrap_or_default();
        let field = |name: &str| {
            query
                .split('&')
                .filter_map(|pair| pair.split_once('='))
                .find(|(known, _)| *known == name)
                .map(|(_, value)| decode(value))
        };
        let ours = field("state").is_some_and(|state| state == self.state);
        let answer = match (ours, field("code")) {
            (false, _) => None,
            (true, Some(code)) if !code.is_empty() => Some(Ok(code)),
            (true, _) => Some(Err(Failure::new(match field("error").as_deref() {
                Some("access_denied") => "The sign-in was cancelled in the browser.",
                _ => {
                    "The service did not sign you in. Try again, or ask the person who manages it."
                }
            }))),
        };
        let (status, title, text) = match &answer {
            None => ("404 Not Found", "Nothing here", "This page does not exist."),
            Some(Ok(_)) => (
                "200 OK",
                "You are signed in",
                "You can close this window and go back to the application.",
            ),
            Some(Err(_)) => (
                "200 OK",
                "You are not signed in",
                "Close this window and go back to the application.",
            ),
        };
        let page = format!(
            "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><title>{title}</title>\
             <style>body{{font:16px system-ui;margin:20vh auto;max-width:26em;text-align:center;\
             color-scheme:light dark}}h1{{font-size:1.3em}}</style><h1>{title}</h1><p>{text}</p>"
        );
        let _ = write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\n\
             Content-Length: {}\r\nReferrer-Policy: no-referrer\r\nCache-Control: no-store\r\n\
             Connection: close\r\n\r\n{page}",
            page.len()
        );
        answer
    }
}

/// `%C3%BC` and `+` in an address.
fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let hex = |at: usize| (*bytes.get(at)? as char).to_digit(16);
        match (bytes[at], hex(at + 1), hex(at + 2)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                at += 3;
                continue;
            }
            (b'+', ..) => out.push(b' '),
            (byte, ..) => out.push(byte),
        }
        at += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Asks a token address. Its errors say nothing of what was sent.
fn post(url: &str, form: &[(&str, &str)], limits: Limits) -> Result<Value, Failure> {
    let local = !url.to_ascii_lowercase().starts_with("https:");
    let request = http::Request::post(url)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(form_text(form))
        .map_err(|_| Failure::new("The address for signing in cannot be used."))?;
    let mut response = agent(limits, local).run(request).map_err(|_| {
        Failure::new("The service for signing in cannot be reached. Try again in a moment.")
    })?;
    let status = response.status().as_u16();
    let mut bytes = Vec::new();
    let mut reader = response
        .body_mut()
        .with_config()
        .limit(LARGEST_ANSWER)
        .reader();
    let read = reader.read_to_end(&mut bytes);
    if status != 200 {
        return Err(Failure::new(format!(
            "The service did not accept the sign-in ({status}). Try again, or check the settings \
             for signing in."
        )));
    }
    read.ok()
        .and_then(|_| serde_json::from_slice(&bytes).ok())
        .map(Value::from_json)
        .ok_or_else(|| {
            Failure::new("The service for signing in answered in a way that cannot be understood.")
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_proof_is_the_one_of_the_standard() {
        // The example of RFC 7636, appendix B.
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(
            base64_url(&Sha256::digest(verifier.as_bytes())),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        assert_eq!(random().unwrap().len(), 43);
        assert_ne!(random().unwrap(), random().unwrap());
        assert_eq!(decode("a%C3%BC+b%2"), "aü b%2");
    }

    #[test]
    fn an_open_address_is_refused() {
        let oauth = OAuth::new("http://login.example.com/", "https://a.example/t", "id");
        assert!(Visit::new(&oauth).err().unwrap().message.contains("https"));
    }
}
