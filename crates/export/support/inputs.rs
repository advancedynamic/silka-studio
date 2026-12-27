//! What a person enters.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use silka::prelude::*;

use super::formula::Error;

/// The contents of an input.
///
/// Until the person changes it an input shows its starting value, also when
/// that value changes. So a form follows the selected row, and clearing it goes
/// back to that row. `P` is the state of what the input opens: its list or its
/// calendar.
pub struct Input<T: 'static, P: 'static = ()> {
    edited: Signal<Option<T>>,
    error: Signal<Option<String>>,
    pub popup: Signal<P>,
}

// Written out because a derive would ask for `T: Copy`.
impl<T, P> Clone for Input<T, P> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T, P> Copy for Input<T, P> {}

impl<T: Clone + 'static, P: Default + 'static> Input<T, P> {
    pub fn new(rt: &Runtime) -> Self {
        Self {
            edited: rt.signal(None),
            error: rt.signal(None),
            popup: rt.signal(P::default()),
        }
    }

    /// What was entered, or the starting value.
    pub fn value_or(self, start: impl FnOnce() -> T) -> T {
        self.edited.get().unwrap_or_else(start)
    }

    /// What was entered, or nothing.
    pub fn value(self) -> T
    where
        T: Default,
    {
        self.value_or(T::default)
    }

    pub fn set(self, value: T) {
        self.edited.set(Some(value));
        self.error.set_if_changed(None);
    }

    /// Goes back to the starting value.
    pub fn clear(self) {
        self.edited.set(None);
        self.error.set_if_changed(None);
    }

    /// Why the value cannot be used, once it was checked.
    pub fn error(self) -> Option<String> {
        self.error.get()
    }

    /// Remembers the result of a check, so the page shows it, and gives it.
    pub fn check(self, problem: Option<String>) -> Option<String> {
        self.error.set_if_changed(problem.clone());
        problem
    }
}

/// One thing for every row of a list, such as an input in each row.
pub struct PerRow<T: 'static>(Signal<Rc<Rows<T>>>);

struct Rows<T> {
    rt: Runtime,
    made: RefCell<BTreeMap<String, T>>,
    make: fn(&Runtime) -> T,
}

impl<T> Clone for PerRow<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for PerRow<T> {}

impl<T: Copy + 'static> PerRow<T> {
    pub fn new(rt: &Runtime, make: fn(&Runtime) -> T) -> Self {
        Self(rt.signal(Rc::new(Rows {
            rt: rt.clone(),
            made: RefCell::default(),
            make,
        })))
    }

    /// The one for this row.
    pub fn of(self, row: &str) -> T {
        let rows = self.0.peek();
        let known = rows.made.borrow().get(row).copied();
        known.unwrap_or_else(|| {
            let new = (rows.make)(&rows.rt);
            rows.made.borrow_mut().insert(row.to_string(), new);
            new
        })
    }

    /// The ones of every row that was shown.
    pub fn all(self) -> Vec<T> {
        self.0.peek().made.borrow().values().copied().collect()
    }
}

impl<T: Clone + 'static, P: Default + 'static> PerRow<Input<T, P>> {
    /// Goes back to the starting value in every row.
    pub fn clear_all(self) {
        self.all().into_iter().for_each(Input::clear);
    }
}

/// Fails with the first problem of a form. Each input comes with its label.
pub fn check_all<const N: usize>(inputs: [(&str, Option<String>); N]) -> Result<(), Error> {
    // Every input was checked before this, so all problems show at once.
    for (label, problem) in inputs {
        match problem {
            None => {}
            Some(problem) if label.is_empty() => return Err(Error(problem)),
            Some(problem) => return Err(Error(format!("{label}: {problem}"))),
        }
    }
    Ok(())
}

pub fn is_email(text: &str) -> bool {
    let text = text.trim();
    let Some((name, host)) = text.rsplit_once('@') else {
        return false;
    };
    let host_is_fine = host.contains('.') && !host.starts_with('.') && !host.ends_with('.');
    !name.is_empty() && host_is_fine && !host.contains('@') && !text.contains(char::is_whitespace)
}

pub fn is_web_address(text: &str) -> bool {
    let text = text.trim();
    let rest = text
        .strip_prefix("https://")
        .or_else(|| text.strip_prefix("http://"));
    rest.is_some_and(|rest| {
        !rest.is_empty() && !rest.starts_with(['/', '.']) && !rest.contains(char::is_whitespace)
    })
}

/// The first characters of a text, for an input with a limit.
pub fn shortened(text: &str, most: usize) -> String {
    text.chars().take(most).collect()
}
