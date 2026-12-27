//! What a running preview tells the Studio, and the list that shows it.
//!
//! The player writes one line for everything that happens:
//! `silka-run {"event": "page", "id": "home"}`. It only does so when the
//! Studio asks for it with [`LOG`]. Other lines are not for the Studio.

use std::collections::VecDeque;
use std::time::Duration;

use serde_json::Value as Json;

pub use studio_runtime::watch::{LOG, PREFIX};

/// Longer lines are left out: nothing here needs them.
pub const MAX_LINE: usize = 8 * 1024;
/// Lines that wait for the window, and entries that are kept.
pub const MAX_WAITING: usize = 2000;
const MAX_ENTRIES: usize = 500;
const MAX_WORDS: usize = 400;

/// One line, understood.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// The first line. `reload` says that the player can take over a changed
    /// project without starting again.
    Hello {
        version: u64,
        reload: bool,
    },
    Page {
        id: String,
    },
    Action {
        page: String,
        node: String,
        text: String,
    },
    Request {
        source: String,
        method: String,
        address: String,
        status: Option<u64>,
        ms: Option<u64>,
        error: String,
    },
    Message {
        text: String,
        bad: bool,
    },
    Error {
        page: String,
        node: String,
        text: String,
    },
}

impl Event {
    /// `None` for a line that is not for the Studio or that it does not know.
    pub fn read(line: &str) -> Option<Self> {
        let json: Json = serde_json::from_str(line.trim().strip_prefix(PREFIX.trim_end())?).ok()?;
        let words = |key: &str| clean(json[key].as_str().unwrap_or_default());
        Some(match json["event"].as_str()? {
            "hello" => Self::Hello {
                version: json["version"].as_u64()?,
                reload: json["reload"].as_bool() == Some(true),
            },
            "page" => Self::Page { id: words("id") },
            "action" => Self::Action {
                page: words("page"),
                node: words("node"),
                text: words("text"),
            },
            "request" => Self::Request {
                source: words("source"),
                method: words("method"),
                address: clean_address(json["address"].as_str().unwrap_or_default()),
                status: json["status"].as_u64(),
                ms: json["ms"].as_u64(),
                error: words("error"),
            },
            "message" => Self::Message {
                text: words("text"),
                bad: json["tone"].as_str() == Some("error"),
            },
            "error" => Self::Error {
                page: words("page"),
                node: words("node"),
                text: words("text"),
            },
            _ => return None,
        })
    }
}

/// An address without what may be a secret: the name and password before the
/// computer, and everything after the path.
pub fn clean_address(address: &str) -> String {
    let end = address.find(['?', '#']).unwrap_or(address.len());
    let address = &address[..end];
    let shown = match address.split_once("://") {
        Some((scheme, rest)) => {
            let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
            let host = host.rsplit('@').next().unwrap_or(host);
            format!("{scheme}://{host}{path}")
        }
        None => address.to_string(),
    };
    shorten(&shown)
}

/// The player leaves secrets out by itself. This is the second lock on the
/// door, for a message of a service that repeats what it was sent.
pub fn clean(text: &str) -> String {
    const NAMES: [&str; 9] = [
        "password",
        "passwd",
        "secret",
        "token",
        "api_key",
        "apikey",
        "api-key",
        "authorization",
        "signature",
    ];
    let mut out: Vec<String> = Vec::new();
    let mut hide = false;
    for word in text.split_whitespace() {
        let small = word.to_lowercase();
        if std::mem::take(&mut hide) {
            // "Authorization: Bearer abc" hides both words.
            hide = matches!(small.as_str(), "bearer" | "basic" | "=" | ":");
            out.push(if hide {
                word.into()
            } else {
                "•••".into()
            });
            continue;
        }
        if small.contains("://") {
            out.push(clean_address(word));
            continue;
        }
        if matches!(small.as_str(), "bearer" | "basic") {
            hide = true;
        }
        let named = NAMES
            .iter()
            .filter_map(|name| small.find(name).map(|at| at + name.len()))
            .max();
        // Small letters can have another length than what they were made from.
        match named.filter(|_| small.len() == word.len()) {
            Some(at) if word[at..].contains(['=', ':']) => {
                let sign = at + word[at..].find(['=', ':']).unwrap_or(0) + 1;
                let rest = word[sign..].trim_matches(['"', '\'']);
                out.push(if rest.is_empty() {
                    hide = true;
                    word.into()
                } else {
                    format!("{}•••", &word[..sign])
                });
            }
            _ if is_like_a_key(word) => out.push("•••".into()),
            _ => out.push(word.into()),
        }
    }
    shorten(&out.join(" "))
}

/// Long, and letters mixed with digits: no word of a sentence looks like that.
fn is_like_a_key(word: &str) -> bool {
    word.len() >= 32
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.=+/".contains(c))
        && word.contains(|c: char| c.is_ascii_digit())
        && word.contains(|c: char| c.is_ascii_alphabetic())
        && !word.starts_with('/')
}

fn shorten(text: &str) -> String {
    if text.chars().count() <= MAX_WORDS {
        return text.into();
    }
    text.chars().take(MAX_WORDS).chain(['…']).collect()
}

/// What an entry of the list is about; also what the list can be limited to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Preview,
    Page,
    Action,
    Request,
    Error,
}

impl Kind {
    pub fn title(self) -> &'static str {
        match self {
            Self::Preview => "Preview",
            Self::Page => "Page",
            Self::Action => "Action",
            Self::Request => "Request",
            Self::Error => "Error",
        }
    }
}

/// One row of the list.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub number: u64,
    /// Since the preview was started.
    pub at: Duration,
    pub kind: Kind,
    /// The page and component it is about, to go there.
    pub page: String,
    pub node: String,
    pub text: String,
    /// At the end of the row: "200, 132 ms".
    pub detail: String,
    pub bad: bool,
}

impl Entry {
    pub fn time(&self) -> String {
        let s = self.at.as_secs();
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// The last entries of a preview.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Entries {
    pub list: VecDeque<Entry>,
    next: u64,
}

impl Entries {
    pub fn clear(&mut self) {
        self.list.clear();
    }

    pub fn add(&mut self, at: Duration, kind: Kind, text: impl Into<String>) -> &mut Entry {
        if self.list.len() >= MAX_ENTRIES {
            self.list.pop_front();
        }
        let number = self.next;
        self.next += 1;
        self.list.push_back(Entry {
            number,
            at,
            kind,
            page: String::new(),
            node: String::new(),
            text: text.into(),
            detail: String::new(),
            bad: kind == Kind::Error,
        });
        self.list.back_mut().expect("just added")
    }

    /// `name` gives the name of a page from its id.
    pub fn note(&mut self, at: Duration, event: Event, name: &dyn Fn(&str) -> String) {
        match event {
            Event::Hello { .. } => {}
            Event::Page { id } => {
                let entry = self.add(at, Kind::Page, format!("Opened “{}”", name(&id)));
                entry.page = id;
            }
            Event::Action { page, node, text } => {
                let entry = self.add(at, Kind::Action, text);
                (entry.page, entry.node) = (page, node);
            }
            Event::Request {
                source,
                method,
                address,
                status,
                ms,
                error,
            } => {
                let words = [source.as_str(), method.as_str(), address.as_str()];
                let words: Vec<_> = words.into_iter().filter(|w| !w.is_empty()).collect();
                let entry = self.add(at, Kind::Request, words.join("  "));
                entry.bad = !error.is_empty() || status.is_some_and(|s| s >= 400);
                let result = match status {
                    Some(status) => status.to_string(),
                    None if error.is_empty() => String::new(),
                    None => "no answer".into(),
                };
                let took = ms.map(|ms| format!("{ms} ms")).unwrap_or_default();
                entry.detail = [result, took]
                    .into_iter()
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join(", ");
                if !error.is_empty() {
                    entry.text = format!("{}: {error}", entry.text);
                }
            }
            Event::Message { text, bad } => {
                self.add(at, Kind::Action, format!("Message: “{text}”")).bad = bad;
            }
            Event::Error { page, node, text } => {
                let entry = self.add(at, Kind::Error, text);
                (entry.page, entry.node) = (page, node);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_lines_for_the_studio_are_read() {
        assert_eq!(
            Event::read(r#"silka-run {"event":"page","id":"home"}"#),
            Some(Event::Page { id: "home".into() })
        );
        for other in [
            "",
            "hello",
            r#"{"event":"page","id":"home"}"#,
            "silka-run {",
            r#"silka-run {"event":"later"}"#,
        ] {
            assert_eq!(Event::read(other), None, "{other}");
        }
    }

    #[test]
    fn a_secret_that_slips_through_is_not_shown() {
        let line = r#"silka-run {"event":"request","source":"orders","method":"GET",
            "address":"https://ann:hunter2@shop.example/orders?token=s3cret#x","status":401,"ms":12,
            "error":"Authorization: Bearer abc123 is wrong, password=hunter2"}"#
            .replace('\n', " ");
        let mut entries = Entries::default();
        entries.note(
            Duration::from_secs(61),
            Event::read(&line).unwrap(),
            &|id| id.into(),
        );
        let entry = &entries.list[0];
        for secret in ["hunter2", "s3cret", "abc123", "token"] {
            assert!(!entry.text.contains(secret), "{}", entry.text);
        }
        assert!(entry.text.contains("https://shop.example/orders"));
        assert_eq!((entry.detail.as_str(), entry.bad), ("401, 12 ms", true));
        assert_eq!(entry.time(), "1:01");
    }

    #[test]
    fn ordinary_words_stay() {
        for words in [
            "The token has expired",
            "Go to Customers",
            "Save “Order 12” in orders",
            "Größe: 12",
        ] {
            assert_eq!(clean(words), words);
        }
        assert_eq!(clean("api_key: 1234 is old"), "api_key: ••• is old");
        assert_eq!(
            clean("key eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.e30"),
            "key •••"
        );
    }

    #[test]
    fn a_long_run_keeps_the_last_entries() {
        let mut entries = Entries::default();
        for i in 0..MAX_ENTRIES + 10 {
            entries.add(Duration::ZERO, Kind::Page, i.to_string());
        }
        assert_eq!(entries.list.len(), MAX_ENTRIES);
        assert_eq!(entries.list[0].text, "10");
    }
}
