//! What an application does while it runs, for somebody who watches: the
//! preview of the Studio, or a test.
//!
//! The player writes one line for everything that happens, such as
//! `silka-run {"event":"page","id":"home"}`, and only when [`LOG`] is set.
//! Nothing of what a person entered, of a key or of an answer is in it.

use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::{json, Value as Json};
use studio_model::Tone;

/// The variable that asks the player to write these lines.
pub const LOG: &str = "SILKA_PLAYER_LOG";
/// What every line starts with.
pub const PREFIX: &str = "silka-run ";
/// Goes up when the lines change in a way an older reader cannot follow.
const VERSION: u32 = 1;
/// Longer texts are cut: a line is for a list, not for reading a book.
const MAX_WORDS: usize = 400;
/// Requests of one list that are told; a list can have hundreds of parts.
const MAX_REQUESTS: usize = 20;

/// Hears of everything that happens, on the thread that draws.
pub type Watch = Rc<dyn Fn(&Happening)>;

#[derive(Debug, Clone, PartialEq)]
pub enum Happening {
    /// A page was opened.
    Page { id: String },
    /// An action begins. `text` says what it does, as in the Studio.
    Action {
        page: String,
        node: String,
        text: String,
    },
    /// A web service or a database answered, or did not.
    Request {
        source: String,
        method: String,
        /// Without the query and without a user, which can be a secret.
        address: String,
        status: Option<u16>,
        ms: u64,
        /// Why it failed, or empty.
        error: String,
    },
    /// The person was told something.
    Message { text: String, tone: Tone },
    /// Something went wrong.
    Error {
        page: String,
        node: String,
        text: String,
    },
}

/// The first line of all. `reload` says that a changed project can be taken
/// over without starting again.
pub fn hello(reload: bool) -> String {
    line(json!({"event": "hello", "version": VERSION, "reload": reload}))
}

/// One event as a line.
pub fn line(event: Json) -> String {
    format!("{PREFIX}{event}")
}

fn cut(text: &str) -> String {
    let one_line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if one_line.chars().count() <= MAX_WORDS {
        return one_line;
    }
    one_line.chars().take(MAX_WORDS).chain(['…']).collect()
}

impl Happening {
    pub fn line(&self) -> String {
        line(match self {
            Self::Page { id } => json!({"event": "page", "id": id}),
            Self::Action { page, node, text } => {
                json!({"event": "action", "page": page, "node": node, "text": cut(text)})
            }
            Self::Request {
                source,
                method,
                address,
                status,
                ms,
                error,
            } => json!({
                "event": "request", "source": source, "method": method,
                "address": cut(address), "status": status, "ms": ms, "error": cut(error),
            }),
            Self::Message { text, tone } => {
                let tone = match tone {
                    Tone::Info => "info",
                    Tone::Success => "success",
                    Tone::Warning => "warning",
                    Tone::Error => "error",
                };
                json!({"event": "message", "text": cut(text), "tone": tone})
            }
            Self::Error { page, node, text } => {
                json!({"event": "error", "page": page, "node": node, "text": cut(text)})
            }
        })
    }
}

/// The requests a piece of background work made. The work writes them down,
/// and the thread that draws tells them when the answer is there.
#[derive(Clone, Default)]
pub(crate) struct Trace(Arc<Mutex<Vec<Sent>>>);

pub(crate) struct Sent {
    pub method: &'static str,
    pub address: String,
    pub status: Option<u16>,
    pub ms: u64,
    pub error: String,
}

impl Trace {
    pub fn add(&self, sent: Sent) {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if all.len() < MAX_REQUESTS || !sent.error.is_empty() {
            all.push(sent);
        }
    }

    pub fn take(&self) -> Vec<Sent> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// An address without what may be a secret or about a person: everything
/// after the path, and a user in front of the computer.
pub(crate) fn open_address(url: &str) -> String {
    let url = &url[..url.find(['?', '#']).unwrap_or(url.len())];
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.into();
    };
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let host = host.rsplit('@').next().unwrap_or(host);
    format!("{scheme}://{host}{path}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_one_line_and_not_endless() {
        let text = format!("one\ntwo {}", "x".repeat(5000));
        let line = Happening::Message {
            text,
            tone: Tone::Error,
        }
        .line();
        assert!(line.starts_with("silka-run {"));
        assert!(!line.contains('\n') && line.len() < 1000, "{line}");
        let json: Json = serde_json::from_str(&line[PREFIX.len()..]).unwrap();
        assert_eq!(json["tone"], "error");
        assert!(json["text"].as_str().unwrap().starts_with("one two x"));
    }

    #[test]
    fn an_address_has_no_query_and_no_user() {
        for (from, to) in [
            ("https://a:b@c.example/x?key=1#y", "https://c.example/x"),
            ("https://c.example", "https://c.example"),
            ("postgres://db:5432/Shop", "postgres://db:5432/Shop"),
        ] {
            assert_eq!(open_address(from), to);
        }
    }
}
