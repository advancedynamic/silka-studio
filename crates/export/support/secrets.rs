//! Keys for web services and passwords for databases. The person who uses the
//! application enters them once; they are kept in the keychain of the system.

use std::collections::BTreeMap;

use silka::platform::credential::{credential, is_supported};
use silka::prelude::*;

use super::formula::{Error, Result};
use super::steps::{answer, Reply};
use super::ui::{Question, Ui};

/// A secret is only for one place, so its name alone is not enough.
type Name = (&'static str, &'static str);

/// What is known, and who waits for a question that is open.
#[derive(Default)]
struct State {
    known: BTreeMap<Name, String>,
    asking: bool,
    /// They hear which question was answered, and whether it was cancelled.
    waiting: Vec<Reply<(Name, bool)>>,
}

#[derive(Clone, Copy)]
pub struct Secrets {
    state: Signal<State>,
    typed: Signal<String>,
    live: bool,
}

impl Secrets {
    pub fn new(rt: &Runtime, live: bool) -> Self {
        Self {
            state: rt.signal(State::default()),
            typed: rt.signal(String::new()),
            live,
        }
    }

    /// The secret with this name for a web service or a database. Asks for it
    /// the first time.
    pub async fn get(self, ui: Ui, name: &'static str, place: &'static str) -> Result<String> {
        self.find(ui, (name, place), true).await
    }

    /// The same for something that may be seen, such as a user name.
    pub async fn get_shown(
        self,
        ui: Ui,
        name: &'static str,
        place: &'static str,
    ) -> Result<String> {
        self.find(ui, (name, place), false).await
    }

    async fn find(self, ui: Ui, name: Name, hidden: bool) -> Result<String> {
        let needed = || Error(format!("The {} is needed for this.", name.0));
        // Several lists that load at once ask only one question at a time.
        loop {
            let known = self
                .state
                .peek_with(|state| state.known.get(&name).cloned());
            if let Some(secret) = known {
                return Ok(secret);
            }
            if !self.state.peek_with(|state| state.asking) {
                break;
            }
            let (reply, answer) = answer();
            self.state.update(|state| state.waiting.push(reply));
            if answer.await == Some((name, true)) {
                return Err(needed());
            }
        }
        if !self.live {
            return Err(Error("There is no keychain in a test.".into()));
        }
        let entry = credential(crate::app::ID, entry_name(name));
        let kept = is_supported().then(|| entry.password().ok()).flatten();
        let secret = match kept {
            Some(secret) => Some(secret),
            None => {
                self.state.update(|state| state.asking = true);
                let question = Question {
                    title: format!("Enter the {}", name.0),
                    text: format!(
                        "It is needed for {}. It is kept in the keychain of this computer.",
                        name.1
                    ),
                    confirm: "Save".into(),
                    cancel: "Cancel".into(),
                    danger: false,
                };
                let secret = ui.ask_text(question, self.typed, hidden).await;
                if let Some(secret) = &secret {
                    // Without a keychain it is only known until the window closes.
                    let _kept = entry.set_password(secret);
                }
                secret
            }
        };
        let waiting = self.state.update(|state| {
            state.asking = false;
            if let Some(secret) = &secret {
                state.known.insert(name, secret.clone());
            }
            std::mem::take(&mut state.waiting)
        });
        for reply in waiting {
            reply.send((name, secret.is_none()));
        }
        secret.ok_or_else(needed)
    }

    /// Gives a secret by hand, so that a test asks neither a person nor the
    /// keychain.
    pub fn know(self, name: &'static str, place: &'static str, secret: &str) {
        self.state
            .update(|state| state.known.insert((name, place), secret.into()));
    }

    /// Asks again next time, for example after the web service refused it.
    pub fn forget(self, name: &'static str, place: &'static str) {
        self.state
            .update(|state| state.known.remove(&(name, place)));
        if self.live {
            let _nothing_kept = credential(crate::app::ID, entry_name((name, place))).delete();
        }
    }
}

fn entry_name(name: Name) -> String {
    format!("{} for {}", name.0, name.1)
}
