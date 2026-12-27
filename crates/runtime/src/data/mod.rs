//! Where rows come from. Everything in here runs away from the thread that
//! draws and knows nothing about signals: requests go in, values come out.

pub(crate) mod connect;
pub mod database;
pub(crate) mod filter;
pub(crate) mod oauth;
pub(crate) mod request;
pub(crate) mod rest;
pub(crate) mod table;

use std::time::Duration;

/// How long and how large an answer of a web service may be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// To reach the service.
    pub connect: Duration,
    /// For one request with its answer.
    pub request: Duration,
    /// For all parts of a long list together.
    pub total: Duration,
    /// Bytes in one answer.
    pub bytes: usize,
    /// Rows of one source.
    pub rows: usize,
    /// Parts of one list.
    pub parts: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(10),
            request: Duration::from_secs(30),
            total: Duration::from_secs(120),
            bytes: 20 << 20,
            rows: 50_000,
            parts: 500,
        }
    }
}

/// Why something did not work, in words for the person at the computer. The
/// text never has what was sent, a key, or what the service wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Failure {
    pub message: String,
    /// The service does not accept the token or the key any more.
    pub refused: bool,
}

impl Failure {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            refused: false,
        }
    }
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self::new(message)
    }
}
