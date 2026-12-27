//! Keys for web services. The person who uses the application enters them once;
//! they are kept in the keychain of the system.

use std::collections::BTreeMap;

use silka::platform::credential::{credential, is_supported};
use silka::prelude::*;

use super::formula::{Error, Result};
use super::ui::{Question, Ui};

#[derive(Clone, Copy)]
pub struct Secrets {
    known: Signal<BTreeMap<&'static str, String>>,
    typed: Signal<String>,
    live: bool,
}

impl Secrets {
    pub fn new(rt: &Runtime, live: bool) -> Self {
        Self {
            known: rt.signal(BTreeMap::new()),
            typed: rt.signal(String::new()),
            live,
        }
    }

    /// The secret with this name. Asks for it the first time.
    pub async fn get(self, ui: Ui, name: &'static str) -> Result<String> {
        if let Some(secret) = self.known.peek_with(|known| known.get(name).cloned()) {
            return Ok(secret);
        }
        let entry = credential(crate::app::ID, name);
        let kept = (self.live && is_supported())
            .then(|| entry.password().ok())
            .flatten();
        let secret = match kept {
            Some(secret) => secret,
            None if self.live => {
                let question = Question {
                    title: format!("Enter the {name}"),
                    text: "It is needed to load data. It is kept in the keychain of this computer."
                        .into(),
                    confirm: "Save".into(),
                    cancel: "Cancel".into(),
                    danger: false,
                };
                let secret = ui
                    .ask_secret(question, self.typed)
                    .await
                    .ok_or_else(|| Error(format!("The {name} is needed for this.")))?;
                // Without a keychain it is only known until the window closes.
                let _kept = entry.set_password(&secret);
                secret
            }
            None => return Err(Error("There is no keychain in a test.".into())),
        };
        self.known
            .update(|known| known.insert(name, secret.clone()));
        Ok(secret)
    }

    /// Asks again next time, for example after the web service refused it.
    pub fn forget(self, name: &'static str) {
        self.known.update(|known| known.remove(name));
        if self.live {
            let _nothing_kept = credential(crate::app::ID, name).delete();
        }
    }
}
