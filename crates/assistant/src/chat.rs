//! What is said to a service and what comes back, without how it travels.

use serde_json::{json, Value as Json};

pub use crate::stop::Cancel;

/// One message of a conversation with a service.
#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    System(String),
    User(String),
    Assistant(ChatAnswer),
    /// What a tool answered.
    Tool {
        call: String,
        text: String,
    },
}

/// Something the model wants done.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    /// JSON as the model wrote it, which can be broken.
    pub arguments: String,
}

/// A tool the model may use.
#[derive(Debug, Clone, PartialEq)]
pub struct Tool {
    pub name: &'static str,
    pub description: String,
    /// A JSON schema.
    pub parameters: Json,
}

#[derive(Debug, Clone, Default)]
pub struct ChatRequest {
    pub messages: Vec<Message>,
    pub tools: Vec<Tool>,
    pub stop: Cancel,
}

impl ChatRequest {
    /// Everything that is sent, as text, for the person who wants to see it.
    pub fn to_text(&self) -> String {
        let mut text = String::new();
        for message in &self.messages {
            let (who, words) = match message {
                Message::System(words) => ("Instructions", words.clone()),
                Message::User(words) => ("You", words.clone()),
                Message::Assistant(answer) => ("Assistant", answer.text.clone()),
                Message::Tool { text, .. } => ("The Studio", text.clone()),
            };
            text.push_str(&format!("— {who} —\n{words}\n\n"));
        }
        for tool in &self.tools {
            text.push_str(&format!(
                "— Tool “{}” —\n{}\n{}\n\n",
                tool.name, tool.description, tool.parameters
            ));
        }
        text.trim_end().to_string()
    }

    /// Roughly how much is sent, in characters.
    pub fn size(&self) -> usize {
        self.to_text().len()
    }
}

/// News while an answer comes in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatEvent {
    /// The service is busy and will be asked again in a moment.
    Waiting,
    /// The model thinks before it answers.
    Thinking,
    Text(String),
    /// A part of a tool call: its place in the answer, the name when it is
    /// known, and more of the arguments.
    Call {
        index: usize,
        name: String,
        arguments: String,
    },
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ChatAnswer {
    pub text: String,
    pub calls: Vec<ToolCall>,
    /// The answer stopped because it became too long.
    pub cut_off: bool,
    /// What the model thought, with the field it came in. Some services refuse
    /// the next message when it is not sent back.
    pub thinking: Option<(String, String)>,
    pub usage: Usage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Usage {
    pub sent: u64,
    pub received: u64,
}

/// Why a service did not answer, in words for the user. Never has the key or
/// what was sent in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceError {
    pub kind: ServiceErrorKind,
    pub message: String,
    /// How long the service wants to be left alone.
    pub wait: Option<std::time::Duration>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceErrorKind {
    Stopped,
    /// The address, the model or the key is not right.
    Settings,
    /// It may work when it is tried again.
    Busy,
    /// The request was not accepted as it is.
    Refused,
    Broken,
}

impl ServiceError {
    pub fn new(kind: ServiceErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            wait: None,
        }
    }

    pub(crate) fn stopped() -> Self {
        Self::new(ServiceErrorKind::Stopped, "Stopped.")
    }
}

impl std::fmt::Display for ServiceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ServiceError {}

/// Something that answers questions.
pub trait Service {
    /// Asks, and reports what comes in while it comes in. Has to return soon
    /// after `request.stop` is set.
    fn chat(
        &self,
        request: &ChatRequest,
        on: &mut dyn FnMut(ChatEvent),
    ) -> Result<ChatAnswer, ServiceError>;
}

impl Message {
    pub(crate) fn to_json(&self) -> Json {
        match self {
            Self::System(text) => json!({"role": "system", "content": text}),
            Self::User(text) => json!({"role": "user", "content": text}),
            Self::Tool { call, text } => {
                json!({"role": "tool", "tool_call_id": call, "content": text})
            }
            Self::Assistant(answer) => {
                let mut message = json!({"role": "assistant", "content": answer.text});
                if !answer.calls.is_empty() {
                    let calls: Vec<Json> = answer
                        .calls
                        .iter()
                        .map(|call| {
                            // A service refuses its own broken JSON when it
                            // gets it back.
                            let sound = serde_json::from_str::<Json>(&call.arguments)
                                .is_ok_and(|json| json.is_object());
                            let arguments = if sound { &call.arguments } else { "{}" };
                            json!({
                                "id": call.id,
                                "type": "function",
                                "function": {"name": call.name, "arguments": arguments}
                            })
                        })
                        .collect();
                    message["tool_calls"] = calls.into();
                }
                if let Some((field, text)) = &answer.thinking {
                    message[field.as_str()] = text.as_str().into();
                }
                message
            }
        }
    }
}

impl Tool {
    pub(crate) fn to_json(&self) -> Json {
        json!({
            "type": "function",
            "function": {
                "name": self.name,
                "description": self.description,
                "parameters": self.parameters
            }
        })
    }
}
