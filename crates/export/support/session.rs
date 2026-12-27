//! Who is signed in.
//!
//! The token is kept in memory, and in the keychain of the system when the
//! person asks to stay signed in. It is never written to a file.

use silka::platform::credential::{credential, is_supported, Credential};
use silka::prelude::*;

use super::formula::{Error, Result, Value};
use super::place::Place;

#[derive(Clone, Copy)]
pub struct Session {
    token: Signal<Option<String>>,
    user: Signal<Value>,
    roles: Signal<Vec<String>>,
    live: bool,
}

/// Where the parts of a sign-in are in the answer of the web service.
pub struct Places {
    pub token: &'static str,
    pub user: &'static str,
    pub roles: &'static str,
}

impl Session {
    /// Starts signed out, or signed in when the keychain still has a token.
    pub fn new(rt: &Runtime, place: &Place) -> Self {
        let session = Self {
            token: rt.signal(None),
            user: rt.signal(Value::Empty),
            roles: rt.signal(Vec::new()),
            live: place.live,
        };
        if place.live && is_supported() {
            let kept = session.keychain().password().ok();
            if let Some(json) = kept.and_then(|text| serde_json::from_str(&text).ok()) {
                session.enter(&Value::from_json(json), &KEPT);
            }
        }
        session
    }

    fn keychain(self) -> Credential {
        credential(crate::app::ID, "sign-in")
    }

    pub fn signed_in(self) -> bool {
        self.token.with(Option::is_some)
    }

    pub fn token(self) -> Option<String> {
        self.token.peek()
    }

    /// A field of the person, such as `name`.
    pub fn user(self, field: &str) -> Value {
        self.user
            .with(|user| user.get(field).cloned().unwrap_or_default())
    }

    /// Everything that is known about the person.
    pub fn person(self) -> Value {
        let person = match self.user.get() {
            person @ Value::Record(_) => person,
            _ => Value::record(),
        };
        person
            .with("signed_in", self.signed_in())
            .with("roles", self.roles())
    }

    pub fn roles(self) -> Vec<String> {
        self.roles.get()
    }

    /// Whether the person has one of these roles.
    pub fn has_role(self, roles: &[&str]) -> bool {
        self.roles
            .with(|own| own.iter().any(|role| roles.contains(&role.as_str())))
    }

    /// Takes what the web service answered. `stay` also keeps it in the
    /// keychain. Gives whether it could be kept.
    pub fn sign_in(self, answer: &Value, places: &Places, stay: bool) -> Result<bool> {
        if !self.enter(answer, places) {
            return Err(Error(
                "The web service did not send what is needed to sign in.".into(),
            ));
        }
        if !self.live {
            return Ok(!stay);
        }
        if !stay {
            self.forget();
            return Ok(true);
        }
        let kept = Value::record()
            .with("token", self.token.peek())
            .with("user", self.user.peek())
            .with("roles", self.roles.peek());
        let kept = kept.to_json().to_string();
        Ok(self.keychain().set_password(&kept).is_ok())
    }

    pub fn sign_out(self) {
        self.token.set(None);
        self.user.set(Value::Empty);
        self.roles.set(Vec::new());
        if self.live {
            self.forget();
        }
    }

    fn forget(self) {
        // It is fine when there was nothing to forget.
        let _nothing_kept = self.keychain().delete();
    }

    fn enter(self, answer: &Value, places: &Places) -> bool {
        let find = |path: &str| {
            let found = (!path.is_empty()).then(|| answer.at_path(path)).flatten();
            found.cloned().unwrap_or_default()
        };
        let token = find(places.token).to_string();
        if token.is_empty() {
            return false;
        }
        self.token.set(Some(token));
        self.user.set(find(places.user));
        self.roles.set(match find(places.roles) {
            Value::List(roles) => roles.iter().map(Value::to_string).collect(),
            Value::Empty => Vec::new(),
            role => vec![role.to_string()],
        });
        true
    }
}

const KEPT: Places = Places {
    token: "token",
    user: "user",
    roles: "roles",
};
