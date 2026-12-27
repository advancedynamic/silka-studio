//! Signing in on a page of the web service, in the browser: OAuth 2 with an
//! authorization code, PKCE and an address on this computer.

use std::cell::Cell;
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use aws_lc_rs::{digest, rand};

use super::formula::{Error, Result};
use super::rest::{ask_for_token, encoded, is_private, online, SignInToken};
use super::steps;
use super::ui::Question;
use crate::state::App;

/// How long somebody has for the page in the browser.
const PATIENCE: Duration = Duration::from_secs(300);

/// What the web service says about signing in.
#[derive(Debug, Clone, Copy)]
pub struct OAuth {
    /// The page for signing in.
    pub page: &'static str,
    /// Where the answer of that page becomes a token.
    pub token: &'static str,
    /// The public id of this application there.
    pub client: &'static str,
    pub scopes: &'static str,
    /// For a web service that wants the exact address to come back to.
    pub port: Option<u16>,
}

impl OAuth {
    /// Opens the page in the browser, waits until the person is done there, and
    /// puts the answer into `token`.
    pub async fn sign_in(self, app: App, token: Arc<SignInToken>) -> Result {
        online(app)?;
        let visit = Visit::new(self)?;
        let page = visit.page.clone();
        app.ui.open_link(&page)?;
        let stopped = Arc::new(AtomicBool::new(false));
        let asks = Rc::new(Cell::new(true));
        let (stop, asked) = (stopped.clone(), asks.clone());
        steps::start(async move {
            while app.ui.confirm(question()).await {
                app.ui.follow_link(&page);
            }
            asked.set(false);
            stop.store(true, Ordering::Relaxed);
        });
        let work = move || visit.finish(&token, &stopped);
        let result = app.ui.background(work).await;
        // The question goes away by itself when the browser came back.
        if asks.get() {
            app.ui.close_question();
        }
        result
    }
}

fn question() -> Question {
    Question {
        title: "Sign in in your browser".into(),
        text: "The page for signing in is open there. This window goes on by itself when you are                done."
            .into(),
        confirm: "Open the page again".into(),
        cancel: "Cancel".into(),
        danger: false,
    }
}

/// A sign-in that waits for the browser.
struct Visit {
    settings: OAuth,
    listener: TcpListener,
    back: String,
    state: String,
    verifier: String,
    page: String,
}

fn random() -> Result<String> {
    let mut bytes = [0_u8; 32];
    rand::fill(&mut bytes)
        .map_err(|_| Error("This computer cannot make a safe number for signing in.".into()))?;
    Ok(base64(&bytes))
}

fn challenge(verifier: &str) -> String {
    base64(digest::digest(&digest::SHA256, verifier.as_bytes()).as_ref())
}

/// Base64 with the letters that are safe in an address, without padding.
fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut text = String::new();
    for part in bytes.chunks(3) {
        let byte = |at: usize| u32::from(part.get(at).copied().unwrap_or(0));
        let all = byte(0) << 16 | byte(1) << 8 | byte(2);
        for at in 0..=part.len() {
            text.push(char::from(LETTERS[(all >> (18 - 6 * at)) as usize & 63]));
        }
    }
    text
}

impl Visit {
    /// Starts to listen for the browser.
    fn new(settings: OAuth) -> Result<Self> {
        if !is_private(settings.page) || !is_private(settings.token) {
            let what =
                "The addresses for signing in are not protected. They must start with https.";
            return Err(Error(what.into()));
        }
        let busy = |_| {
            let what = "Another application is in the way of signing in. Close it and try again.";
            Error(what.into())
        };
        let place = (Ipv4Addr::LOCALHOST, settings.port.unwrap_or(0));
        let listener = TcpListener::bind(place).map_err(busy)?;
        listener.set_nonblocking(true).map_err(busy)?;
        let port = listener.local_addr().map_err(busy)?.port();
        let back = format!("http://127.0.0.1:{port}/");
        let (state, verifier) = (random()?, random()?);
        let mut page = settings.page.to_string();
        for (name, value) in [
            ("response_type", "code"),
            ("client_id", settings.client),
            ("redirect_uri", back.as_str()),
            ("state", state.as_str()),
            ("code_challenge", challenge(&verifier).as_str()),
            ("code_challenge_method", "S256"),
            ("scope", settings.scopes),
        ] {
            if !value.is_empty() {
                page.push(if page.contains('?') { '&' } else { '?' });
                page.push_str(&format!("{name}={}", encoded(value)));
            }
        }
        Ok(Self {
            settings,
            listener,
            back,
            state,
            verifier,
            page,
        })
    }

    /// Waits until the browser comes back, and gets the token.
    fn finish(self, token: &SignInToken, stopped: &AtomicBool) -> Result {
        let code = self.code(stopped)?;
        let form = [
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("redirect_uri", self.back.as_str()),
            ("client_id", self.settings.client),
            ("code_verifier", self.verifier.as_str()),
        ];
        token.take_answer(&ask_for_token(self.settings.token, &form)?)
    }

    fn code(&self, stopped: &AtomicBool) -> Result<String> {
        let start = Instant::now();
        loop {
            if stopped.load(Ordering::Relaxed) {
                return Err(Error("The sign-in was cancelled.".into()));
            }
            if start.elapsed() > PATIENCE {
                let what = "Nobody signed in in the browser. Try again when you are ready.";
                return Err(Error(what.into()));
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
    fn answer(&self, mut stream: TcpStream) -> Option<Result<String>> {
        let time = Some(Duration::from_secs(3));
        stream.set_nonblocking(false).ok()?;
        stream.set_read_timeout(time).ok()?;
        stream.set_write_timeout(time).ok()?;
        let mut bytes = Vec::new();
        let mut part = [0_u8; 2048];
        while !bytes.contains(&b'\n') && bytes.len() < 16 << 10 {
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
            let mut pairs = query.split('&').filter_map(|pair| pair.split_once('='));
            let found = pairs.find(|(known, _)| *known == name);
            found.map(|(_, value)| decoded(value)).unwrap_or_default()
        };
        let answer = if field("state") != self.state {
            None
        } else if !field("code").is_empty() {
            Some(Ok(field("code")))
        } else if field("error") == "access_denied" {
            let what = "The sign-in was cancelled in the browser.";
            Some(Err(Error(what.into())))
        } else {
            let what = "The web service did not sign you in. Try again later.";
            Some(Err(Error(what.into())))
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
        // The code is what matters, also when the browser has gone already.
        let _gone = write!(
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
fn decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let hex = |at: usize| char::from(*bytes.get(at)?).to_digit(16);
        match (bytes[at], hex(at + 1), hex(at + 2)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                at += 2;
            }
            (b'+', ..) => out.push(b' '),
            (byte, ..) => out.push(byte),
        }
        at += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn knock(port: u16, request: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(stream, "GET {request} HTTP/1.1\r\n\r\n").unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        answer
    }

    #[test]
    fn only_the_answer_to_this_sign_in_counts() {
        const LOGIN: OAuth = OAuth {
            page: "https://login.example.com/start?tenant=1",
            token: "https://login.example.com/token",
            client: "my app",
            scopes: "read write",
            port: None,
        };
        let visit = Visit::new(LOGIN).unwrap();
        assert!(visit.page.starts_with(
            "https://login.example.com/start?tenant=1&response_type=code&client_id=my%20app&"
        ));
        assert!(visit
            .page
            .ends_with("&code_challenge_method=S256&scope=read%20write"));
        let port = visit.listener.local_addr().unwrap().port();
        let state = visit.state.clone();
        let browser = std::thread::spawn(move || {
            assert!(knock(port, "/?code=evil&state=x").contains("404"));
            assert!(knock(port, "/favicon.ico").contains("404"));
            knock(port, &format!("/?code=a%2Bb&state={state}"))
        });
        assert_eq!(visit.code(&AtomicBool::new(false)).unwrap(), "a+b");
        assert!(browser.join().unwrap().contains("You are signed in"));
    }

    #[test]
    fn the_proof_is_the_one_of_the_standard() {
        // The example of RFC 7636, appendix B.
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        assert_ne!(random().unwrap(), random().unwrap());
    }
}
