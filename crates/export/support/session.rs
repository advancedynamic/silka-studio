//! Who is signed in.
//!
//! The token is kept in memory, and in the keychain of the system when the
//! person asks to stay signed in. It is never written to a file.

use std::sync::Arc;

use silka::platform::credential::{credential, is_supported, Credential};
use silka::prelude::*;

use super::formula::{Error, Result, Value};
use super::place::Place;
use super::rest::SignInToken;

#[derive(Clone, Copy)]
pub struct Session {
    token: Signal<Option<Arc<SignInToken>>>,
    /// The token of somebody who is about to sign in.
    entering: Signal<Option<Arc<SignInToken>>>,
    /// Makes an empty token that knows how it is sent.
    empty: fn() -> SignInToken,
    /// The person wants to stay signed in.
    stays: Signal<bool>,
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
    pub fn new(rt: &Runtime, place: &Place, empty: fn() -> SignInToken) -> Self {
        let session = Self {
            token: rt.signal(None),
            entering: rt.signal(None),
            empty,
            stays: rt.signal(false),
            user: rt.signal(Value::Empty),
            roles: rt.signal(Vec::new()),
            live: place.live,
        };
        if place.live && is_supported() {
            let kept = session.keychain().password().ok();
            if let Some(json) = kept.and_then(|text| serde_json::from_str(&text).ok()) {
                let kept = Value::from_json(json);
                let token = empty();
                token.take_kept(&kept);
                if !token.is_empty() {
                    session.enter(Arc::new(token), &kept, &KEPT);
                    session.stays.set(true);
                }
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

    /// The token to send.
    pub fn token(self) -> Option<Arc<SignInToken>> {
        self.entering.peek().or_else(|| self.token.peek())
    }

    /// Whether this is the token of the person who is signed in.
    pub fn has(self, token: &Arc<SignInToken>) -> bool {
        self.token
            .peek()
            .is_some_and(|own| Arc::ptr_eq(&own, token))
    }

    /// Uses this token for the questions that belong to signing in.
    pub fn entering(self, token: Option<Arc<SignInToken>>) {
        self.entering.set(token);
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

    /// Takes the token and the person out of an answer. `stay` also keeps them
    /// in the keychain. Gives whether they could be kept.
    pub fn sign_in(self, answer: &Value, places: &Places, stay: bool) -> Result<bool> {
        let found = answer.at_path(places.token).cloned().unwrap_or_default();
        let token = (self.empty)();
        token.take_kept(&Value::record().with("token", found.to_string()));
        self.sign_in_with(Arc::new(token), answer, places, stay)
    }

    /// The same with a token that is there already.
    pub fn sign_in_with(
        self,
        token: Arc<SignInToken>,
        answer: &Value,
        places: &Places,
        stay: bool,
    ) -> Result<bool> {
        if token.is_empty() {
            return Err(Error(
                "The web service did not send what is needed to sign in.".into(),
            ));
        }
        self.enter(token, answer, places);
        self.stays.set(stay);
        if !self.live {
            return Ok(!stay);
        }
        if !stay {
            self.forget();
            return Ok(true);
        }
        Ok(self.keep())
    }

    /// Keeps the person in the keychain, when they want to stay signed in. Gives
    /// whether that worked. Called again after the token was renewed.
    pub fn keep(self) -> bool {
        let Some(token) = self.token.peek().filter(|_| self.live && self.stays.peek()) else {
            return true;
        };
        let kept = token
            .kept()
            .with("user", self.user.peek())
            .with("roles", self.roles.peek());
        let kept = kept.to_json().to_string();
        self.keychain().set_password(&kept).is_ok()
    }

    pub fn sign_out(self) {
        self.token.set(None);
        self.stays.set(false);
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

    fn enter(self, token: Arc<SignInToken>, answer: &Value, places: &Places) {
        let find = |path: &str| {
            let found = (!path.is_empty()).then(|| answer.at_path(path)).flatten();
            found.cloned().unwrap_or_default()
        };
        self.token.set(Some(token));
        self.user.set(find(places.user));
        self.roles.set(match find(places.roles) {
            Value::List(roles) => roles.iter().map(Value::to_string).collect(),
            Value::Empty => Vec::new(),
            role => vec![role.to_string()],
        });
    }
}

const KEPT: Places = Places {
    token: "token",
    user: "user",
    roles: "roles",
};
