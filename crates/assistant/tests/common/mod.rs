//! A service that answers what it was told to, over real HTTP.
#![allow(dead_code)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value as Json};

/// What the service does with one request.
#[derive(Clone)]
pub enum Reply {
    /// Calls of tools, streamed in pieces.
    Calls(Vec<(&'static str, Json)>),
    /// A call with arguments exactly as given, which can be broken.
    Raw(&'static str, String),
    Text(String),
    /// Text that ends because it is too long, in the middle of a call.
    Cut(String),
    /// One answer without streaming.
    Whole(Json),
    /// These bytes and nothing around them.
    Bytes(String),
    Status(u16, String),
    /// A redirect to another place.
    Moved(String),
    /// Goes on for ever, as fast as it can.
    Endless,
    /// Goes on for ever, a word at a time.
    Slow,
    /// Says nothing.
    Silent,
}

pub struct Request {
    pub path: String,
    pub headers: String,
    pub body: Json,
    pub raw: String,
}

pub struct Fake {
    pub address: String,
    requests: Arc<Mutex<Vec<Request>>>,
}

impl Fake {
    /// Gives the replies one after the other; the last one is repeated.
    pub fn new(replies: Vec<Reply>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/v1", listener.local_addr().unwrap());
        let requests: Arc<Mutex<Vec<Request>>> = Arc::default();
        let seen = requests.clone();
        std::thread::spawn(move || {
            let mut replies = replies.into_iter();
            let mut last = replies.next().unwrap_or(Reply::Silent);
            let mut first = true;
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                let Some(request) = read(&stream) else {
                    continue;
                };
                seen.lock().unwrap().push(request);
                if !first {
                    last = replies.next().unwrap_or(last);
                }
                first = false;
                let reply = last.clone();
                std::thread::spawn(move || answer(stream, reply));
            }
        });
        Self { address, requests }
    }

    pub fn requests(&self) -> std::sync::MutexGuard<'_, Vec<Request>> {
        self.requests.lock().unwrap()
    }

    pub fn count(&self) -> usize {
        self.requests().len()
    }

    /// Everything that was ever sent here.
    pub fn everything(&self) -> String {
        self.requests()
            .iter()
            .map(|request| format!("{}\n{}\n{}\n", request.path, request.headers, request.raw))
            .collect()
    }

    /// The last message of a request.
    pub fn told(&self, request: usize) -> String {
        let requests = self.requests();
        let messages = requests[request].body["messages"].as_array().unwrap();
        messages.last().unwrap()["content"]
            .as_str()
            .unwrap()
            .to_string()
    }
}

fn read(stream: &TcpStream) -> Option<Request> {
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let path = line.split(' ').nth(1)?.to_string();
    let mut headers = String::new();
    let mut length = 0;
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).ok()?;
        if line.trim().is_empty() {
            break;
        }
        if let Some(value) = line.to_lowercase().strip_prefix("content-length:") {
            length = value.trim().parse().ok()?;
        }
        headers.push_str(&line);
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    let raw = String::from_utf8(body).ok()?;
    Some(Request {
        path,
        headers,
        body: serde_json::from_str(&raw).unwrap_or_default(),
        raw,
    })
}

fn answer(mut stream: TcpStream, reply: Reply) {
    let start = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";
    let line = |json: Json| format!("data: {json}\n\n");
    let delta = |delta: Json| line(json!({"choices": [{"index": 0, "delta": delta}]}));
    let end = |reason: &str| {
        let last = line(json!({"choices": [{"index": 0, "delta": {}, "finish_reason": reason}]}));
        let usage =
            line(json!({"choices": [], "usage": {"prompt_tokens": 10, "completion_tokens": 5}}));
        format!("{last}{usage}data: [DONE]\n\n")
    };
    let call = |index: usize, name: &str, arguments: &str| {
        let mut text = delta(json!({"tool_calls": [{
            "index": index, "id": format!("call_{index}"), "type": "function",
            "function": {"name": name, "arguments": ""}
        }]}));
        // Cut anywhere, as services do it.
        let chars: Vec<char> = arguments.chars().collect();
        for part in chars.chunks(37) {
            let part: String = part.iter().collect();
            text.push_str(&delta(json!({"tool_calls": [{
                "index": index, "function": {"arguments": part}
            }]})));
        }
        text
    };
    let text = match reply {
        Reply::Calls(calls) => {
            let mut text = format!("{start}: a remark\n\n");
            text.push_str(&delta(json!({"role": "assistant", "reasoning_content": "Hm."})));
            for (index, (name, arguments)) in calls.iter().enumerate() {
                text.push_str(&call(index, name, &arguments.to_string()));
            }
            text + &end("tool_calls")
        }
        Reply::Raw(name, arguments) => {
            format!("{start}{}{}", call(0, name, &arguments), end("tool_calls"))
        }
        Reply::Cut(arguments) => {
            format!("{start}{}{}", call(0, "change_app", &arguments), end("length"))
        }
        Reply::Text(text) => {
            let words: String =
                text.split_inclusive(' ').map(|word| delta(json!({"content": word}))).collect();
            format!("{start}{words}{}", end("stop"))
        }
        Reply::Whole(json) => {
            let body = json.to_string();
            format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\
                 connection: close\r\n\r\n{body}",
                body.len()
            )
        }
        Reply::Bytes(bytes) => bytes,
        Reply::Status(status, body) => format!(
            "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        ),
        Reply::Moved(place) => format!(
            "HTTP/1.1 307 Moved\r\nlocation: {place}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
        ),
        Reply::Endless => {
            let _ = stream.write_all(start.as_bytes());
            let word = delta(json!({"content": "and so on ".repeat(200)}));
            while stream.write_all(word.as_bytes()).is_ok() {}
            return;
        }
        Reply::Slow => {
            let _ = stream.write_all(start.as_bytes());
            let word = delta(json!({"content": "and so on "}));
            while stream.write_all(word.as_bytes()).is_ok() {
                std::thread::sleep(Duration::from_millis(20));
            }
            return;
        }
        Reply::Silent => {
            std::thread::sleep(Duration::from_secs(20));
            return;
        }
    };
    let _ = stream.write_all(text.as_bytes());
    let _ = stream.flush();
}
