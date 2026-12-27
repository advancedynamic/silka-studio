//! Passwords and keys for trying a service or a database while designing. They
//! are kept in the keychain of this computer, under the project, where the
//! finished application on this computer finds them too. The project itself
//! only has their names.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use silka::prelude::*;
use silka::widgets::ToastTone;
use studio_model::{origin, DataSource, HeaderValue, Operation, SourceKind};
use studio_runtime::{Keychain, SecretStore};

use super::editor::kept;
use crate::kit::*;
use crate::studio::Studio;

/// Where secrets are kept. Used on other threads, because the system may ask
/// the user first.
pub type Store = Arc<dyn SecretStore + Send + Sync>;
/// Opens the store of a project, by its id.
pub type OpenStore = Arc<dyn Fn(&str) -> Store + Send + Sync>;

pub(super) fn keychain() -> OpenStore {
    Arc::new(|project| Arc::new(Keychain::new(project)))
}

/// Something that is asked for, with the name the application keeps it under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Wanted {
    pub key: String,
    pub name: String,
}

impl Wanted {
    pub fn secret(address: &str, name: &str) -> Self {
        Self {
            key: format!("secret {address} {name}"),
            name: name.into(),
        }
    }

    pub fn user(address: &str) -> Self {
        Self {
            key: format!("user {address}"),
            name: USER.into(),
        }
    }
}

/// The field for a person's own user name.
pub(crate) const USER: &str = "user name";

/// The names of the secrets that a source, or one of its requests, needs.
pub(crate) fn names_of(source: &DataSource, operation: Option<&Operation>) -> Vec<String> {
    let SourceKind::Rest(rest) = &source.kind else {
        return Vec::new();
    };
    let headers = rest.headers.iter().filter_map(|h| match &h.value {
        HeaderValue::Secret { secret, .. } => Some(secret),
        HeaderValue::Text(_) => None,
    });
    let operations: Vec<&Operation> = match operation {
        Some(one) => vec![one],
        None => rest.operations.iter().collect(),
    };
    let query = operations
        .into_iter()
        .flat_map(|op| &op.query)
        .filter_map(|item| item.secret.as_ref());
    let mut names: Vec<String> = Vec::new();
    for name in headers.chain(query) {
        if !name.is_empty() && !names.contains(name) {
            names.push(name.clone());
        }
    }
    names
}

pub(crate) fn origin_of(source: &DataSource) -> Option<String> {
    match &source.kind {
        SourceKind::Rest(rest) => origin(&rest.base_url),
        SourceKind::Database(base) => Some(base.address()),
        _ => None,
    }
}

/// What a worker needs to read and keep secrets.
pub(crate) struct Purse {
    store: Store,
    typed: BTreeMap<String, String>,
}

impl Purse {
    /// The secrets by their keys. What was typed just now goes first.
    pub fn read(&self, wanted: &[Wanted]) -> Result<BTreeMap<String, String>, String> {
        let mut found = BTreeMap::new();
        for one in wanted {
            let typed = self.typed.get(&one.name).filter(|text| !text.is_empty());
            let value = match typed {
                Some(typed) => Some(typed.clone()),
                None => self.store.read(&one.key)?,
            };
            let value = value.ok_or_else(|| format!("Enter the {} first.", one.name))?;
            found.insert(one.key.clone(), value);
        }
        Ok(found)
    }

    /// Keeps what was typed for the next time.
    pub fn keep(&self, wanted: &[Wanted]) -> Result<(), String> {
        for one in wanted {
            if let Some(typed) = self.typed.get(&one.name).filter(|text| !text.is_empty()) {
                self.store.write(&one.key, typed)?;
            }
        }
        Ok(())
    }
}

impl Studio {
    pub(crate) fn purse(&self) -> Purse {
        let id = self.peek(|p| p.id.clone()).unwrap_or_default();
        Purse {
            store: (self.data.store.borrow())(&id),
            typed: self.data.typed.peek(),
        }
    }

    /// Does something away from the window. The answer is dropped when another
    /// project was opened or something else was asked meanwhile.
    pub(crate) fn away<T: Send + 'static>(
        &self,
        work: impl FnOnce(&(dyn Fn() -> bool + Sync)) -> T + Send + 'static,
        done: impl FnOnce(&Studio, T) + 'static,
    ) {
        let Some(tasks) = self.tasks.get() else {
            return;
        };
        self.data.stop();
        let stop = Arc::new(AtomicBool::new(false));
        *self.data.stopped.borrow_mut() = stop.clone();
        let (studio, session, own) = (self.clone(), self.session.get(), stop.clone());
        tasks.spawn_blocking(
            move |_| work(&|| stop.load(Ordering::Relaxed)),
            move |answer| {
                if studio.session.get() == session && !own.load(Ordering::Relaxed) {
                    done(&studio, answer);
                }
            },
        );
    }

    fn forget_secrets(&self, wanted: Vec<Wanted>) {
        let purse = self.purse();
        self.data.typed.update(|typed| {
            for one in &wanted {
                typed.remove(&one.name);
            }
        });
        self.away(
            move |_| {
                wanted
                    .iter()
                    .try_for_each(|one| purse.store.forget(&one.key))
            },
            |studio, done| match done {
                Ok(()) => studio.say(ToastTone::Success, "Forgotten on this computer"),
                Err(why) => studio.tell(Err(why)),
            },
        );
    }
}

/// A field for each secret. They are shown as dots and never become part of
/// the project.
pub(crate) fn secret_fields(studio: &Studio, wanted: Vec<Wanted>) -> Vec<View> {
    let state = studio.data.typed;
    let typed = state.get();
    let mut rows: Vec<View> = wanted
        .iter()
        .map(|one| {
            let name = one.name.clone();
            let shown = typed.get(&name).cloned().unwrap_or_default();
            let field = input(shown, &format!("The {name} for trying"))
                .key(format!("secret {name}"))
                .placeholder("As it was kept on this computer")
                .masked(one.name != USER)
                .on_change(move |text| {
                    let text = text.to_string();
                    state.update(|typed| {
                        typed.insert(name.clone(), text);
                    });
                });
            named(&one.name, kept(320.0, field))
        })
        .collect();
    if !rows.is_empty() {
        let s = studio.clone();
        let words = match wanted.len() {
            1 => "Forget it on this computer",
            _ => "Forget them on this computer",
        };
        let forget = push(words, true).on_press(move |_| s.forget_secrets(wanted.clone()));
        rows.push(named("", row([View::from(forget)])));
    }
    rows
}
