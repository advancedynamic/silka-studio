//! A service over the network that speaks the chat-completions protocol.
//!
//! The key goes only to the address the user entered, over HTTPS or to this
//! same computer. A redirect is never followed: a service that moved has to be
//! entered again, so a key cannot end up somewhere else.

use std::io::{BufRead, BufReader, Read};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender};
use std::time::{Duration, Instant};

use serde_json::{json, Value as Json};
use studio_model::source::{is_private_address, origin};
use ureq::http;

use crate::chat::{
    Cancel, ChatAnswer, ChatEvent, ChatRequest, Message, Service, ServiceError, ServiceErrorKind,
    Tool, ToolCall, Usage,
};

/// The key of a service. It has no `Debug` and no way to be written out, so it
/// cannot end up in a log.
#[derive(Clone, Default)]
pub struct Key(String);

impl Key {
    pub fn new(key: impl Into<String>) -> Self {
        Self(key.into().trim().to_string())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// How much a service may take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub connect: Duration,
    /// The longest silence. A model on this computer first has to be loaded.
    pub silence: Duration,
    /// One whole answer.
    pub answer: Duration,
    /// The size of one answer in bytes, as it comes in.
    pub bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(15),
            silence: Duration::from_secs(120),
            answer: Duration::from_secs(300),
            bytes: 8 << 20,
        }
    }
}

/// What a tool call and a text may hold; far more than a sound answer has.
const MAX_TEXT: usize = 400_000;
/// More tools than this at once is a model that has lost its way.
const MAX_CALLS: usize = 32;

/// Seconds before a busy service is asked again.
const WAITS: [u64; 3] = [2, 6, 15];
/// A service that wants to be left alone for longer is not asked again.
const LONGEST_WAIT: Duration = Duration::from_secs(30);

#[derive(Clone)]
pub struct HttpService {
    address: String,
    model: String,
    key: Key,
    limits: Limits,
}

/// Puts an address in the form requests are made with, or says what is wrong.
pub fn clean_address(typed: &str) -> Result<String, String> {
    let address = typed.trim().trim_end_matches('/');
    let address = address
        .strip_suffix("/chat/completions")
        .unwrap_or(address)
        .trim_end_matches('/');
    if address.is_empty() {
        return Err("Enter the address of the service.".into());
    }
    if origin(address).is_none() || address.contains(['?', '#']) {
        return Err(
            "This is not an address. It looks like https://api.example.com/v1, without a key in it."
                .into(),
        );
    }
    if !is_private_address(address) {
        return Err(
            "This address is not protected. Use one that starts with https://, or a service on \
             this computer."
                .into(),
        );
    }
    Ok(address.to_string())
}

impl HttpService {
    /// The error says what is wrong with the settings.
    pub fn new(address: &str, model: &str, key: Key) -> Result<Self, String> {
        if key.0.chars().any(|c| c.is_control() || !c.is_ascii()) {
            return Err(
                "The key has a character that cannot be part of a key. Copy it again.".into(),
            );
        }
        Ok(Self {
            address: clean_address(address)?,
            model: model.trim().to_string(),
            key,
            limits: Limits::default(),
        })
    }

    pub fn with_limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    pub fn address(&self) -> &str {
        &self.address
    }

    /// The names of the models the service has. Some services do not say.
    pub fn models(&self, stop: &Cancel) -> Result<Vec<String>, ServiceError> {
        let limits = Limits {
            silence: Duration::from_secs(20),
            answer: Duration::from_secs(30),
            ..self.limits
        };
        let mut text = Vec::new();
        self.lines("models", None, limits, stop, &mut |line| {
            text.extend_from_slice(line.as_bytes());
            text.push(b'\n');
            Ok(true)
        })?;
        let json: Json = serde_json::from_slice(&text).map_err(|_| not_understood())?;
        let list = json
            .get("data")
            .or_else(|| json.get("models"))
            .and_then(Json::as_array)
            .ok_or_else(not_understood)?;
        let mut names: Vec<String> = list
            .iter()
            .filter_map(|model| {
                let id = model.get("id").or_else(|| model.get("name"));
                id.unwrap_or(model).as_str().map(str::to_string)
            })
            .collect();
        names.sort();
        names.dedup();
        Ok(names)
    }

    fn body(&self, request: &ChatRequest, extras: bool) -> Json {
        let mut body = json!({
            "model": self.model,
            "stream": true,
            "messages": request.messages.iter().map(Message::to_json).collect::<Vec<_>>(),
        });
        if extras {
            // The same question should give the same application.
            body["temperature"] = 0.2.into();
            body["stream_options"] = json!({"include_usage": true});
        }
        if !request.tools.is_empty() {
            body["tools"] = request.tools.iter().map(Tool::to_json).collect();
        }
        body
    }

    /// Sends a request and gives the lines of the answer to `on`, until that
    /// says there is enough.
    fn lines(
        &self,
        path: &str,
        body: Option<Json>,
        limits: Limits,
        stop: &Cancel,
        on: &mut dyn FnMut(&str) -> Result<bool, ServiceError>,
    ) -> Result<(), ServiceError> {
        if stop.is_cancelled() {
            return Err(ServiceError::stopped());
        }
        let (send, receive) = sync_channel(64);
        let service = self.clone();
        let url = format!("{}/{path}", self.address);
        // On a thread of its own, because a read that waits cannot be stopped.
        // When nobody listens any more it ends by itself.
        std::thread::Builder::new()
            .name("assistant".into())
            .spawn(move || {
                let result = service.exchange(&url, body, limits, &send);
                drop(send.send(result.map(|()| None)));
            })
            .map_err(|_| broken("The computer cannot do more at this moment. Try again."))?;
        listen(&receive, limits, stop, on)
    }

    fn exchange(
        &self,
        url: &str,
        body: Option<Json>,
        limits: Limits,
        send: &SyncSender<Line>,
    ) -> Result<(), ServiceError> {
        let mut config = ureq::Agent::config_builder()
            .timeout_connect(Some(limits.connect))
            .timeout_per_read(Some(limits.silence))
            .timeout_global(Some(limits.answer))
            .http_status_as_error(false)
            .max_redirects(0)
            .max_redirects_will_error(false);
        if !url.to_ascii_lowercase().starts_with("https:") {
            // A proxy would carry what was meant to stay on this computer.
            config = config.proxy(None);
        }
        let agent = ureq::Agent::new_with_config(config.build());
        let mut request = http::Request::builder()
            .method(if body.is_some() { "POST" } else { "GET" })
            .uri(url)
            .header("accept", "text/event-stream, application/json");
        if !self.key.is_empty() {
            request = request.header("authorization", format!("Bearer {}", self.key.0));
        }
        let bad = |_| {
            ServiceError::new(
                ServiceErrorKind::Settings,
                "The address or the key cannot be used. Enter them again.",
            )
        };
        let sent = match body {
            Some(body) => agent.run(
                request
                    .header("content-type", "application/json")
                    .body(body.to_string())
                    .map_err(bad)?,
            ),
            None => agent.run(request.body(()).map_err(bad)?),
        };
        let mut response = sent.map_err(|error| explain(&error))?;
        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            let wait = response.headers().get("retry-after");
            let wait = wait.and_then(|wait| wait.to_str().ok()?.trim().parse().ok());
            let wait = wait.map(Duration::from_secs);
            let mut text = String::new();
            let words = response.body_mut().as_reader().take(20_000);
            drop(BufReader::new(words).read_to_string(&mut text));
            let mut error = self.refusal(status, &text);
            error.wait = wait.or_else(|| {
                let json: Json = serde_json::from_str(&text).ok()?;
                let error = json.get("error").unwrap_or(&json);
                error.get("retry_after")?.as_u64().map(Duration::from_secs)
            });
            return Err(error);
        }
        let mut reader = BufReader::new(response.body_mut().as_reader().take(limits.bytes as u64));
        let mut taken = 0;
        loop {
            let mut line = Vec::new();
            let count = reader
                .read_until(b'\n', &mut line)
                .map_err(|error| explain(&ureq::Error::Io(error)))?;
            if count == 0 {
                break;
            }
            taken += count;
            let text = String::from_utf8_lossy(&line);
            let text = text.trim_end_matches(['\n', '\r']).to_string();
            if send.send(Ok(Some(text))).is_err() {
                return Ok(());
            }
        }
        if taken >= limits.bytes {
            return Err(too_much());
        }
        Ok(())
    }

    /// What a status means. The words of the service help with a wrong model
    /// name; they are shown without anything that looks like a key.
    fn refusal(&self, status: u16, body: &str) -> ServiceError {
        use ServiceErrorKind as K;
        let (kind, what) = match status {
            300..=399 => (
                K::Settings,
                "The service says it moved to another address. Your key was not sent there. Enter \
                 the new address in the settings of the assistant.",
            ),
            401 => (
                K::Settings,
                "The service does not accept the key. Enter it again in the settings of the \
                 assistant.",
            ),
            402 => (
                K::Settings,
                "The service wants to be paid first. Look at your account there.",
            ),
            403 => (
                K::Settings,
                "The service does not allow this with your key.",
            ),
            404 => (
                K::Settings,
                "The service does not know this model or this address. Look at both in the \
                 settings of the assistant.",
            ),
            408 | 504 => (K::Busy, "The service took too long. Try again in a moment."),
            413 => (
                K::Refused,
                "The service says that this is too much at once.",
            ),
            429 => (
                K::Busy,
                "The service gets too many requests, or your allowance there is used up. Wait a \
                 moment and try again.",
            ),
            500..=599 => (
                K::Busy,
                "The service has a problem of its own. Try again later.",
            ),
            _ => (K::Refused, "The service did not accept the request."),
        };
        let mut message = format!("{what} ({status})");
        if matches!(status, 400 | 402 | 403 | 404 | 422 | 429) {
            if let Some(words) = self.words_of(body) {
                message.push_str(&format!(" It says: “{words}”"));
            }
        }
        ServiceError::new(kind, message)
    }

    fn words_of(&self, body: &str) -> Option<String> {
        let json: Json = serde_json::from_str(body).ok()?;
        let error = json.get("error").unwrap_or(&json);
        let text = error.get("message").or(Some(error))?.as_str()?;
        let text = match self.key.is_empty() {
            true => text.to_string(),
            false => text.replace(&self.key.0, "…"),
        };
        let words: Vec<&str> = text
            .split_whitespace()
            .map(|word| {
                // A service may repeat a part of the key.
                let own = word.trim_matches(|c: char| !c.is_alphanumeric());
                let part = own.len() >= 6 && self.key.0.contains(own);
                let secret = crate::safety::is_secret("", word) || word.contains("***");
                if part || secret {
                    "…"
                } else {
                    word
                }
            })
            .collect();
        let text: String = words.join(" ").chars().take(240).collect();
        (!text.is_empty()).then_some(text)
    }

    fn ask(
        &self,
        request: &ChatRequest,
        extras: bool,
        on: &mut dyn FnMut(ChatEvent),
    ) -> Result<ChatAnswer, ServiceError> {
        let mut answer = Incoming::default();
        let mut whole = String::new();
        self.lines(
            "chat/completions",
            Some(self.body(request, extras)),
            self.limits,
            &request.stop,
            &mut |line| {
                if let Some(data) = line.strip_prefix("data:") {
                    let data = data.trim();
                    if data == "[DONE]" {
                        return Ok(false);
                    }
                    // A line that is not JSON is a remark of something on the
                    // way.
                    if let Ok(json) = serde_json::from_str::<Json>(data) {
                        self.piece(&mut answer, &json, on)?;
                    }
                } else if !line.is_empty() && !line.starts_with(':') && !is_field(line) {
                    whole.push_str(line);
                }
                Ok(true)
            },
        )?;
        if !answer.started && !whole.trim().is_empty() {
            // A service that does not stream answers in one piece.
            let json: Json = serde_json::from_str(&whole).map_err(|_| not_understood())?;
            self.piece(&mut answer, &json, on)?;
        }
        if !answer.started {
            return Err(broken("The service gave an empty answer. Try again."));
        }
        Ok(answer.finish())
    }

    fn piece(
        &self,
        answer: &mut Incoming,
        json: &Json,
        on: &mut dyn FnMut(ChatEvent),
    ) -> Result<(), ServiceError> {
        if json.get("error").is_some_and(|error| !error.is_null()) {
            let words = self.words_of(&json.to_string());
            return Err(ServiceError::new(
                ServiceErrorKind::Broken,
                match words {
                    Some(words) => format!("The service stopped. It says: “{words}”"),
                    None => "The service stopped before it was done. Try again.".into(),
                },
            ));
        }
        answer.take(json, on)
    }
}

/// `event:`, `id:` and `retry:` of a stream.
fn is_field(line: &str) -> bool {
    ["event:", "id:", "retry:"]
        .iter()
        .any(|field| line.starts_with(field))
}

type Line = Result<Option<String>, ServiceError>;

fn listen(
    receive: &Receiver<Line>,
    limits: Limits,
    stop: &Cancel,
    on: &mut dyn FnMut(&str) -> Result<bool, ServiceError>,
) -> Result<(), ServiceError> {
    let started = Instant::now();
    loop {
        if stop.is_cancelled() {
            return Err(ServiceError::stopped());
        }
        if started.elapsed() > limits.answer {
            return Err(too_slow());
        }
        match receive.recv_timeout(Duration::from_millis(50)) {
            Ok(Ok(Some(line))) => {
                if !on(&line)? {
                    return Ok(());
                }
            }
            Ok(Ok(None)) => return Ok(()),
            Ok(Err(error)) => return Err(error),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                return Err(broken("The connection broke. Try again."));
            }
        }
    }
}

/// An answer while it is put together.
#[derive(Default)]
struct Incoming {
    started: bool,
    answer: ChatAnswer,
    size: usize,
}

impl Incoming {
    fn take(&mut self, json: &Json, on: &mut dyn FnMut(ChatEvent)) -> Result<(), ServiceError> {
        if let Some(usage) = json.get("usage").filter(|usage| usage.is_object()) {
            let count = |key: &str| usage.get(key).and_then(Json::as_u64).unwrap_or(0);
            self.answer.usage = Usage {
                sent: count("prompt_tokens"),
                received: count("completion_tokens"),
            };
        }
        let Some(choice) = json.get("choices").and_then(|choices| choices.get(0)) else {
            return Ok(());
        };
        self.started = true;
        if choice.get("finish_reason").and_then(Json::as_str) == Some("length") {
            self.answer.cut_off = true;
        }
        let empty = Json::Null;
        let delta = choice
            .get("delta")
            .or_else(|| choice.get("message"))
            .unwrap_or(&empty);
        for field in ["reasoning_content", "reasoning"] {
            if let Some(text) = text_of(delta, field) {
                self.count(text.len())?;
                let (_, thought) = self
                    .answer
                    .thinking
                    .get_or_insert_with(|| (field.to_string(), String::new()));
                thought.push_str(text);
                on(ChatEvent::Thinking);
                break;
            }
        }
        if let Some(text) = text_of(delta, "content") {
            self.count(text.len())?;
            self.answer.text.push_str(text);
            on(ChatEvent::Text(text.to_string()));
        }
        let calls = delta.get("tool_calls").and_then(Json::as_array);
        for (at, call) in calls.into_iter().flatten().enumerate() {
            self.call(at, call, on)?;
        }
        Ok(())
    }

    fn call(
        &mut self,
        at: usize,
        call: &Json,
        on: &mut dyn FnMut(ChatEvent),
    ) -> Result<(), ServiceError> {
        let index = call.get("index").and_then(Json::as_u64);
        let index = index.map_or(at, |index| index as usize);
        if index >= MAX_CALLS {
            return Err(too_much());
        }
        let calls = &mut self.answer.calls;
        if calls.len() <= index {
            calls.resize(index + 1, ToolCall::default());
        }
        let known = &mut calls[index];
        if let Some(id) = text_of(call, "id") {
            known.id = id.to_string();
        }
        let empty = Json::Null;
        let function = call.get("function").unwrap_or(&empty);
        if let Some(name) = text_of(function, "name") {
            // Some services send the name again with every part.
            if known.name != name {
                known.name.push_str(name);
            }
        }
        let more = match function.get("arguments") {
            Some(Json::String(text)) => text.clone(),
            // Some give the arguments as JSON and not as a text with JSON.
            Some(json @ Json::Object(_)) => json.to_string(),
            _ => String::new(),
        };
        known.arguments.push_str(&more);
        let name = known.name.clone();
        self.count(more.len())?;
        on(ChatEvent::Call {
            index,
            name,
            arguments: more,
        });
        Ok(())
    }

    fn count(&mut self, more: usize) -> Result<(), ServiceError> {
        self.size += more;
        if self.size > MAX_TEXT {
            return Err(too_much());
        }
        Ok(())
    }

    fn finish(mut self) -> ChatAnswer {
        self.answer.calls.retain(|call| !call.name.is_empty());
        for (at, call) in self.answer.calls.iter_mut().enumerate() {
            if call.id.is_empty() {
                call.id = format!("call_{at}");
            }
        }
        self.answer
    }
}

fn text_of<'a>(json: &'a Json, key: &str) -> Option<&'a str> {
    json.get(key)?.as_str().filter(|text| !text.is_empty())
}

impl Service for HttpService {
    fn chat(
        &self,
        request: &ChatRequest,
        on: &mut dyn FnMut(ChatEvent),
    ) -> Result<ChatAnswer, ServiceError> {
        if self.model.is_empty() {
            return Err(ServiceError::new(
                ServiceErrorKind::Settings,
                "Choose a model in the settings of the assistant.",
            ));
        }
        let mut extras = true;
        let mut tries = 0;
        loop {
            let mut heard = false;
            let result = self.ask(request, extras, &mut |event| {
                heard = true;
                on(event);
            });
            let error = match result {
                Ok(answer) => return Ok(answer),
                Err(error) => error,
            };
            // Half an answer cannot be taken back, so that is not repeated.
            if heard || request.stop.is_cancelled() {
                return Err(error);
            }
            match error.kind {
                // Some models only take the settings they come with.
                ServiceErrorKind::Refused if extras => extras = false,
                // Whose allowance for the day is used up gets told at once.
                ServiceErrorKind::Busy
                    if tries < WAITS.len()
                        && error.wait.is_none_or(|wait| wait <= LONGEST_WAIT) =>
                {
                    let usual = Duration::from_secs(WAITS[tries]);
                    tries += 1;
                    on(ChatEvent::Waiting);
                    if !pause(error.wait.unwrap_or(usual), &request.stop) {
                        return Err(ServiceError::stopped());
                    }
                }
                _ => return Err(error),
            }
        }
    }
}

/// Waits, and says whether it was not stopped meanwhile.
fn pause(time: Duration, stop: &Cancel) -> bool {
    let started = Instant::now();
    while started.elapsed() < time {
        if stop.is_cancelled() {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    !stop.is_cancelled()
}

fn broken(message: &str) -> ServiceError {
    ServiceError::new(ServiceErrorKind::Broken, message)
}

fn not_understood() -> ServiceError {
    ServiceError::new(
        ServiceErrorKind::Settings,
        "The answer cannot be understood. Check the address: it usually ends with /v1.",
    )
}

fn too_much() -> ServiceError {
    broken(
        "The answer went on without an end, so it was stopped. Try again, or ask for less at once.",
    )
}

fn too_slow() -> ServiceError {
    broken("The service took too long to answer. Try again, ask for less at once, or choose a faster model.")
}

fn explain(error: &ureq::Error) -> ServiceError {
    let unreachable = "The service cannot be reached. Check your internet connection and the \
                       address. A service on this computer has to be started first.";
    match error {
        ureq::Error::Timeout(_) => too_slow(),
        ureq::Error::Io(error) if error.kind() == std::io::ErrorKind::TimedOut => too_slow(),
        ureq::Error::HostNotFound => ServiceError::new(
            ServiceErrorKind::Settings,
            "The service cannot be found. Check the address and your internet connection.",
        ),
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) | ureq::Error::Pem(_) => ServiceError::new(
            ServiceErrorKind::Settings,
            "The connection is not safe: the certificate of the service is not trusted.",
        ),
        _ => ServiceError::new(ServiceErrorKind::Settings, unreachable),
    }
}
