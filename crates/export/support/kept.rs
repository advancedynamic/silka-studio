//! Variables that keep their value when the application closes.

use std::collections::BTreeMap;
use std::path::PathBuf;

use silka::prelude::*;

use super::formula::{Error, Result, Value};
use super::place::Place;

/// The file with all of them.
#[derive(Clone, Copy)]
pub struct Shelf {
    file: Signal<PathBuf>,
    values: Signal<BTreeMap<String, Value>>,
}

impl Shelf {
    pub fn open(rt: &Runtime, place: &Place) -> Self {
        let file = place.folder.join("variables.json");
        let values = std::fs::read_to_string(&file)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .map(Value::from_json);
        Self {
            file: rt.signal(file),
            values: rt.signal(match values {
                Some(Value::Record(values)) => values,
                _ => BTreeMap::new(),
            }),
        }
    }

    /// What was kept under a name; `None` when the variable never changed.
    pub fn get(self, name: &str) -> Option<Value> {
        self.values.peek_with(|values| values.get(name).cloned())
    }

    pub fn put(self, name: &str, value: impl Into<Value>) -> Result {
        self.values
            .update(|values| values.insert(name.to_string(), value.into()));
        let text = Value::Record(self.values.peek()).to_json().to_string();
        let file = self.file.peek();
        let written = std::fs::create_dir_all(file.parent().unwrap_or(&file))
            .and_then(|()| std::fs::write(file.with_extension("new"), text))
            .and_then(|()| std::fs::rename(file.with_extension("new"), &file));
        written.map_err(|error| Error(format!("“{name}” could not be remembered: {error}")))
    }
}

/// A variable that keeps its value when the application closes.
pub struct Remembered<T: 'static> {
    value: Signal<T>,
    shelf: Shelf,
    name: &'static str,
}

impl<T> Clone for Remembered<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Remembered<T> {}

impl<T: Clone + Into<Value> + 'static> Remembered<T> {
    /// `read` makes the kept value usable; `start` is for the first time.
    pub fn new(
        rt: &Runtime,
        shelf: Shelf,
        name: &'static str,
        read: impl FnOnce(Value) -> T,
        start: T,
    ) -> Self {
        let kept = shelf.get(name).map(read);
        Self {
            value: rt.signal(kept.unwrap_or(start)),
            shelf,
            name,
        }
    }

    /// Another start value, one that is worked out from other variables.
    pub fn start_with(self, value: T) {
        if self.shelf.get(self.name).is_none() {
            self.value.set(value);
        }
    }

    pub fn get(self) -> T {
        self.value.get()
    }

    pub fn set(self, value: T) {
        self.value.set(value.clone());
        // The value counts at once, also when the disk refuses it.
        if let Err(error) = self.shelf.put(self.name, value) {
            eprintln!("{error}");
        }
    }
}
