//! Rows of data that the pages show and change.

use std::future::Future;
use std::rc::Rc;
use std::time::Duration;

use silka::prelude::*;

use super::formula::{has_text, sort_order, Error, Result, Value};
use crate::state::App;

/// Something with named fields.
///
/// `read` never fails: a field that is missing or of another kind is left
/// empty, because data from outside is not always what was promised.
pub trait Fields: Clone + 'static {
    fn read(fields: &Value) -> Self;
    fn write(&self) -> Value;
}

/// Rows whose fields are only known while the application runs.
impl Fields for Value {
    fn read(fields: &Value) -> Self {
        fields.clone()
    }

    fn write(&self) -> Value {
        self.clone()
    }
}

/// One row, and where its rows are kept.
pub trait Row: Fields + Default + PartialEq {
    /// The field that identifies a row.
    const KEY: &'static str;

    fn list(app: App) -> impl Future<Output = Result<Vec<Value>>>;

    /// What the request for the rows is made from. When it changes, the rows
    /// are loaded again.
    fn used(_app: App) -> Vec<Value> {
        Vec::new()
    }

    fn create(_app: App, _record: Value) -> impl Future<Output = Result<Value>> {
        async { cannot("added to") }
    }

    fn update(_app: App, _key: Value, _changes: Value) -> impl Future<Output = Result<Value>> {
        async { cannot("changed") }
    }

    fn delete(_app: App, _key: Value) -> impl Future<Output = Result> {
        async { cannot("deleted from") }
    }

    fn key(&self) -> Value {
        self.write().get(Self::KEY).cloned().unwrap_or_default()
    }
}

fn cannot<T>(what: &str) -> Result<T> {
    Err(Error(format!("This data cannot be {what}.")))
}

/// The rows of one kind that are loaded, and the one that is selected.
pub struct Source<T: Row> {
    rows: Signal<Rc<Vec<T>>>,
    selected: Signal<Option<T>>,
    error: Signal<String>,
    loading: Signal<bool>,
    /// Counts the requests, so a slow old answer does not replace a new one.
    request: Signal<u64>,
    /// What the rows were asked for with; nothing when nobody asked yet.
    used: Signal<Option<Vec<Value>>>,
}

// Written out because a derive would ask for `T: Copy`.
impl<T: Row> Clone for Source<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T: Row> Copy for Source<T> {}

impl<T: Row> Source<T> {
    pub fn new(rt: &Runtime) -> Self {
        Self {
            rows: rt.signal(Rc::default()),
            selected: rt.signal(None),
            error: rt.signal(String::new()),
            loading: rt.signal(false),
            request: rt.signal(0),
            used: rt.signal(None),
        }
    }

    pub fn rows(self) -> Rc<Vec<T>> {
        self.rows.get()
    }

    pub fn count(self) -> usize {
        self.rows.with(|rows| rows.len())
    }

    /// The selected row, or an empty one.
    pub fn selected(self) -> T {
        self.selected.get().unwrap_or_default()
    }

    /// The selected row with all of its fields, or nothing.
    pub fn selected_value(self) -> Value {
        self.selection().map_or(Value::Empty, |row| row.write())
    }

    pub fn selection(self) -> Option<T> {
        self.selected.get()
    }

    pub fn has_selection(self) -> bool {
        self.selected.with(Option::is_some)
    }

    /// Whether this row is the selected one.
    pub fn is_selected(self, row: &T) -> bool {
        self.selected.with(|selected| {
            selected
                .as_ref()
                .is_some_and(|selected| selected.key() == row.key())
        })
    }

    pub fn select(self, row: Option<T>) {
        self.selected.set_if_changed(row);
    }

    /// Selects a row that is only known as a value; nothing selects none.
    pub fn select_value(self, row: impl Into<Value>) {
        let row = row.into();
        self.select((!row.is_empty()).then(|| T::read(&row)));
    }

    pub fn loading(self) -> bool {
        self.loading.get()
    }

    /// What to show instead of the rows when there are none.
    pub fn note(self, empty: &str) -> String {
        if self.loading() {
            return "Loading…".into();
        }
        match self.error() {
            error if error.is_empty() => empty.to_string(),
            error => error,
        }
    }

    /// Why the rows could not be loaded; empty when they were.
    pub fn error(self) -> String {
        self.error.get()
    }

    /// Loads the rows again.
    pub async fn load(self, app: App) -> Result {
        let request = self.request.peek() + 1;
        self.request.set(request);
        self.used.set(Some(T::used(app)));
        self.loading.set(true);
        let result = T::list(app).await;
        if self.request.peek() != request {
            return Ok(());
        }
        self.loading.set(false);
        let rows: Vec<T> = match result {
            Ok(rows) => rows.iter().map(T::read).collect(),
            Err(error) => {
                self.error.set(error.to_string());
                return Err(error);
            }
        };
        self.error.set(String::new());
        // The selected row may have changed or gone.
        if let Some(selected) = self.selected.peek() {
            let key = selected.key();
            self.select(rows.iter().find(|row| row.key() == key).cloned());
        }
        self.rows.set(Rc::new(rows));
        Ok(())
    }

    /// Loads the rows again when something their request is made from has
    /// changed. Call it while the window is built, so that it hears of changes.
    pub fn follow(self, app: App) {
        let used = T::used(app);
        let old = self.used.peek();
        if old.is_none_or(|old| old == used) {
            return;
        }
        app.ui.start_soon(async move {
            let request = self.request.peek() + 1;
            self.request.set(request);
            self.used.set(Some(used));
            self.loading.set(true);
            // Somebody may still be typing. The wait is on another thread.
            let pause = || {
                std::thread::sleep(Duration::from_millis(250));
                Ok(())
            };
            let _waited = app.ui.background(pause).await;
            if self.request.peek() == request {
                let _shown_in_the_page = self.load(app).await;
            }
        });
    }

    /// Loads the rows when nobody has asked for them yet. A failure is shown
    /// where the rows would be.
    pub async fn load_once(self, app: App) {
        if self.used.peek().is_none() {
            let _shown_in_the_page = self.load(app).await;
        }
    }

    /// Like [`Source::load_once`], for a page that was just opened.
    pub fn load_soon(self, app: App) {
        app.ui.run_soon(async move {
            self.load_once(app).await;
            Ok(())
        });
    }

    /// Forgets everything, because the next person may not see it.
    pub fn forget(self) {
        self.selected.set(None);
        self.rows.set(Rc::default());
        self.error.set(String::new());
        self.loading.set(false);
        // An answer that is still on its way belongs to the person before.
        self.request.update(|request| *request += 1);
        self.used.set(None);
    }

    /// Adds a row and gives it as it was stored.
    pub async fn create(self, app: App, record: Value) -> Result<Value> {
        let created = T::create(app, record).await?;
        self.refresh(app).await;
        Ok(created)
    }

    /// Changes the given fields of the row with this key.
    pub async fn update(self, app: App, key: impl Into<Value>, changes: Value) -> Result<Value> {
        let updated = T::update(app, chosen(key)?, changes).await?;
        self.refresh(app).await;
        Ok(updated)
    }

    pub async fn delete(self, app: App, key: impl Into<Value>) -> Result {
        T::delete(app, chosen(key)?).await?;
        self.refresh(app).await;
        Ok(())
    }

    /// Brings the rows up to date after a change, if they are shown anywhere.
    /// The change itself worked, so a failure here is only shown in the page.
    pub async fn refresh(self, app: App) {
        if self.used.peek().is_some() {
            let _shown_in_the_page = self.load(app).await;
        }
    }
}

fn chosen(key: impl Into<Value>) -> Result<Value> {
    let key = key.into();
    if key.is_empty() {
        return Err(Error("Select a row first.".into()));
    }
    Ok(key)
}

/// All rows as a list, for formulas that work on whole rows.
pub fn as_list<T: Fields>(rows: &[T]) -> Value {
    Value::List(rows.iter().map(T::write).collect())
}

/// The rows a table or list shows, in the order it shows them.
pub fn pick<T: Fields>(
    rows: &[T],
    search: &str,
    fits: impl Fn(&T) -> bool,
    sort_by: &str,
    descending: bool,
) -> Vec<T> {
    let wanted = search.trim().to_lowercase();
    let mut shown: Vec<T> = rows
        .iter()
        .filter(|row| wanted.is_empty() || has_text(&row.write(), &wanted))
        .filter(|row| fits(row))
        .cloned()
        .collect();
    if !sort_by.is_empty() {
        let key = |row: T| {
            let fields = row.write();
            let value = fields.get(sort_by).or_else(|| fields.at_path(sort_by));
            (value.cloned().unwrap_or_default(), row)
        };
        let mut keyed: Vec<(Value, T)> = shown.into_iter().map(key).collect();
        keyed.sort_by(|(a, _), (b, _)| {
            let order = sort_order(a, b);
            // Rows without a value stay at the end either way.
            if descending && a.is_empty() == b.is_empty() {
                order.reverse()
            } else {
                order
            }
        });
        shown = keyed.into_iter().map(|(_, row)| row).collect();
    }
    shown
}
