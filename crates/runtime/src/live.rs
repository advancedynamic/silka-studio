//! Rows that a database server searches, filters and sorts, and the databases
//! of the sources.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use silka::core::signals::{untracked, Signal};
use silka::core::task::{Cancel, TaskHandle};
use studio_model::formula::{eval, parse, parse_template, Expr, ExprKind, TemplatePart};
use studio_model::{DataSource, DatabaseSource, HeaderValue, Purpose, SourceKind, Tone, Value};

use crate::data::connect::{connection, failure, question, Question, Reply, Shared};
use crate::data::database::{Ask, ProblemKind};
use crate::data::filter::condition;
use crate::data::Failure;
use crate::parts::{Part, Prop};
use crate::scope::Names;
use crate::session::{put, Host, Place, Session};
use crate::view::data::Rows;
use crate::view::{text_of, truthy};
use crate::watch::Happening;

/// The part of the rows one table or list shows.
pub(crate) struct Live {
    pub source: String,
    pub rows: Signal<Rc<Vec<Value>>>,
    /// All rows that fit, when the server could count them.
    pub total: Signal<Option<usize>>,
    pub more: Signal<bool>,
    pub loading: Signal<bool>,
    pub error: Signal<String>,
    /// The server cannot work out this filter or order.
    pub impossible: Signal<bool>,
    ask: RefCell<Option<Ask>>,
    turn: Cell<u64>,
    task: RefCell<Option<TaskHandle>>,
}

/// The values in the request for the list of a source: the names of variables
/// and what is read from them, such as `user.id`. A source does not wait for
/// itself, so its own name is left out.
fn reads_of(definition: &DataSource) -> Vec<(String, Expr)> {
    let mut texts: Vec<Value> = Vec::new();
    match &definition.kind {
        SourceKind::Rest(service) => {
            let headers = service
                .headers
                .iter()
                .filter_map(|header| match &header.value {
                    HeaderValue::Text(text) => Some(Value::text(text.as_str())),
                    HeaderValue::Secret { .. } => None,
                });
            texts.extend(headers);
            if let Some(list) = service.operation_for(Purpose::List) {
                texts.push(Value::text(list.path.as_str()));
                texts.extend(list.query.iter().map(|item| item.value.clone()));
                texts.push(list.body.clone());
            }
        }
        SourceKind::Database(base) => {
            let query = base.list_query();
            let parameters = query.iter().flat_map(|query| &query.parameters);
            texts.extend(parameters.map(|parameter| parameter.value.clone()));
        }
        SourceKind::Table(_) | SourceKind::Sample(_) => {}
    }
    let mut found: Vec<(String, Expr)> = Vec::new();
    let own = definition.name.to_lowercase();
    for text in &texts {
        each_formula(text, &mut |expr| {
            each_read(expr, &mut |root, path| {
                if root != own && root != "input" && root != "item" {
                    // The place in the text does not matter.
                    let name = path_name(path);
                    if !found.iter().any(|(known, _)| *known == name) {
                        found.push((name, path.clone()));
                    }
                }
            });
        });
    }
    found
}

fn each_formula(value: &Value, visit: &mut dyn FnMut(&Expr)) {
    match value {
        Value::Formula(formula) => {
            if let Ok(expr) = parse(&formula.0) {
                visit(&expr);
            }
        }
        Value::Text(text) if text.contains('{') => {
            for part in parse_template(text).unwrap_or_default() {
                if let TemplatePart::Formula(expr) = part {
                    visit(&expr);
                }
            }
        }
        Value::List(items) => items.iter().for_each(|item| each_formula(item, visit)),
        Value::Record(fields) => fields.values().for_each(|item| each_formula(item, visit)),
        _ => {}
    }
}

/// Finds `name` and `name.field.field`, each as long as it can be.
fn each_read(expr: &Expr, visit: &mut dyn FnMut(&str, &Expr)) {
    let mut root = expr;
    while let ExprKind::Field { of, .. } = &root.kind {
        root = of;
    }
    match &root.kind {
        ExprKind::Name(name) => visit(name, expr),
        _ => root
            .parts()
            .into_iter()
            .for_each(|part| each_read(part, visit)),
    }
}

fn path_name(expr: &Expr) -> String {
    match &expr.kind {
        ExprKind::Field { of, name } => format!("{}.{name}", path_name(of)),
        ExprKind::Name(name) => name.clone(),
        _ => String::new(),
    }
}

/// Something the screen needs that is not there yet.
pub(crate) enum Wanted {
    Source(String),
    Live(Rc<Live>, bool),
}

/// Which rows a table or list wants to show.
pub(crate) struct Window {
    pub sort: Option<(String, bool)>,
    pub first: usize,
    pub size: usize,
}

/// How many rows are asked for when nobody said how many a page has.
pub(crate) const PART: usize = 100;

const BROKEN: &str = "Something went wrong here. Try again.";

impl Host {
    /// Works away from the thread that draws. `then` always hears of the end,
    /// also when the work itself breaks: something would wait forever else.
    pub fn work<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Cancel) -> Result<T, Failure> + Send + 'static,
        then: impl FnOnce(Result<T, Failure>) + 'static,
    ) -> TaskHandle {
        self.tasks.spawn_blocking(
            move |cancel| {
                let work = std::panic::AssertUnwindSafe(|| work(cancel));
                std::panic::catch_unwind(work).unwrap_or_else(|_| Err(Failure::new(BROKEN)))
            },
            then,
        )
    }
}

/// The database of a source with a table.
fn table_of(definition: &DataSource) -> Option<&DatabaseSource> {
    match &definition.kind {
        SourceKind::Database(base) if !base.table.trim().is_empty() => Some(base),
        _ => None,
    }
}

impl Session {
    /// The connection of a source, made when it is needed first.
    pub(crate) fn database_of(
        &self,
        definition: &DataSource,
        base: &DatabaseSource,
    ) -> Result<Shared, Failure> {
        let known = self.0.connections.borrow().get(&definition.name).cloned();
        if let Some(known) = known {
            return Ok(known);
        }
        let (user, password) = self.login(base).ok_or_else(|| {
            Failure::new(format!(
                "“{}” needs the password of its database. Restart the application to enter it.",
                definition.name
            ))
        })?;
        let loaded = self.0.rt.clone().batch(|| untracked(|| self.project()));
        let made = Arc::new(connection(
            definition,
            base,
            &loaded.folder,
            (&user, &password),
            self.0.services.limits,
        )?);
        self.0
            .connections
            .borrow_mut()
            .insert(definition.name.clone(), made.clone());
        Ok(made)
    }

    /// Asks the database of a source something.
    pub(crate) fn ask_database(
        &self,
        definition: &DataSource,
        base: &DatabaseSource,
        ask: Question,
        then: impl FnOnce(Result<Reply, Failure>) + 'static,
    ) -> Result<TaskHandle, Failure> {
        let shared = self.database_of(definition, base)?;
        let host = self.host().ok_or_else(crate::actions::not_running)?;
        let (session, asked) = (self.clone(), definition.clone());
        let used = shared.clone();
        let (what, address) = (ask.title(), base.address());
        Ok(host.work(
            move |cancel| {
                let started = Instant::now();
                let reply = shared.ask(&ask, cancel);
                Ok((reply, started.elapsed().as_millis() as u64))
            },
            move |reply| {
                let reply = reply.map(|(reply, ms)| {
                    // One that a newer question replaced is not worth a line.
                    if matches!(&reply, Err(problem) if problem.kind == ProblemKind::Stopped) {
                        return reply;
                    }
                    session.tell(|| Happening::Request {
                        source: asked.name.clone(),
                        method: what.into(),
                        address,
                        status: None,
                        ms,
                        error: reply
                            .as_ref()
                            .err()
                            .map(|problem| failure(&asked, problem).message)
                            .unwrap_or_default(),
                    });
                    reply
                });
                then(reply.and_then(|reply| {
                    reply.map_err(|problem| {
                        let mut failure = failure(&asked, &problem);
                        if failure.refused {
                            // Only when nobody entered another one meanwhile.
                            session.ask_password_again(&asked, &used);
                            failure.refused = false;
                        }
                        failure
                    })
                }));
            },
        ))
    }

    /// The rows of a table or list, worked out by the server of its database.
    /// `None` when the rows are somewhere else, or the server cannot do it.
    /// Without a window only the number of rows matters.
    pub(crate) fn live_rows(
        &self,
        part: &Part,
        place: &Place,
        wanted: Option<Window>,
    ) -> Option<(Rows, Rc<Live>, usize)> {
        if self.is_design() {
            return None;
        }
        let name = self.source_name(part)?;
        let loaded = self.project();
        let definition = loaded.project.source(&name)?;
        table_of(definition)?;
        let live = self.live(part, place, &name)?;
        let ask = {
            // A filter that asks how many rows the same table shows.
            if self.0.resolving.borrow().contains(&part.id) {
                return None;
            }
            self.0.resolving.borrow_mut().push(part.id.clone());
            let names = Names::at(self, place);
            let condition = match part.prop("filter") {
                Some(Prop::Fixed(value)) if value.is_empty() => Some(None),
                Some(Prop::Formula(expr)) => condition(expr, &names).map(Some),
                Some(_) => None,
                None => Some(None),
            };
            let search = text_of(self, part, place, "search").trim().to_string();
            let sort_by = text_of(self, part, place, "sort_by");
            let sort_by = sort_by.trim();
            let usual = (!sort_by.is_empty())
                .then(|| (sort_by.to_string(), truthy(self, part, place, "descending")));
            self.0.resolving.borrow_mut().pop();
            let new = Ask {
                search,
                fields: Vec::new(),
                condition: condition?,
                sort: usual,
                offset: 0,
                limit: PART,
                count: true,
            };
            match (wanted, live.ask.borrow().as_ref()) {
                (Some(window), old) => {
                    let new = Ask {
                        sort: window.sort.or(new.sort),
                        offset: window.first,
                        limit: window.size.clamp(1, 1000),
                        ..new
                    };
                    // Other rows are looked at from the start.
                    let same = old.is_none_or(|old| {
                        old.search == new.search
                            && old.condition == new.condition
                            && old.sort == new.sort
                    });
                    Ask {
                        offset: if same { new.offset } else { 0 },
                        ..new
                    }
                }
                // Somebody only wants to know how many there are. The part on
                // the screen stays, unless it is one of other rows.
                (None, Some(old)) if old.search == new.search && old.condition == new.condition => {
                    old.clone()
                }
                (None, Some(old)) => Ask {
                    sort: old.sort.clone(),
                    limit: old.limit,
                    ..new
                },
                (None, None) => new,
            }
        };
        let first = ask.offset;
        self.want_live(&live, ask);
        if live.impossible.get() {
            return None;
        }
        let all = live.rows.get();
        let rows = Rows {
            places: (0..all.len()).collect(),
            all,
            loading: live.loading.get(),
            problem: live.error.get(),
            source: Some(name),
            key_field: definition.key_field.clone(),
            notice: String::new(),
        };
        Some((rows, live, first))
    }

    /// How many rows a table or list shows in all.
    pub(crate) fn count_of(&self, part: &Part, place: &Place) -> usize {
        match self.live_rows(part, place, None) {
            Some((rows, live, _)) => live.total.get().unwrap_or(rows.places.len()),
            None => self.shown_rows(part, place).places.len(),
        }
    }

    /// How many rows the server counted for a table.
    pub(crate) fn live_total(&self, part: &Part, place: &Place) -> Option<usize> {
        let key = place.key(part)?;
        let live = self.0.live.borrow().get(&key).cloned();
        live.and_then(|live| live.total.get())
    }

    /// The rows of a source that are here, only to know its fields.
    pub(crate) fn head_of(&self, part: &Part, place: &Place, name: &str) -> Rows {
        let live = place
            .key(part)
            .and_then(|key| self.0.live.borrow().get(&key).cloned());
        Rows {
            all: live.map(|live| live.rows.get()).unwrap_or_default(),
            places: Vec::new(),
            loading: false,
            problem: String::new(),
            source: Some(name.to_string()),
            key_field: String::new(),
            notice: String::new(),
        }
    }

    fn live(&self, part: &Part, place: &Place, source: &str) -> Option<Rc<Live>> {
        let key = place.key(part)?;
        let rt = &self.0.rt;
        let mut all = self.0.live.borrow_mut();
        let live = all.entry(key).or_insert_with(|| {
            Rc::new(Live {
                source: source.to_string(),
                rows: rt.signal(Rc::default()),
                total: rt.signal(None),
                more: rt.signal(false),
                loading: rt.signal(true),
                error: rt.signal(String::new()),
                impossible: rt.signal(false),
                ask: RefCell::default(),
                turn: Cell::new(0),
                task: RefCell::default(),
            })
        });
        Some(live.clone())
    }

    fn want_live(&self, live: &Rc<Live>, ask: Ask) {
        let old = live.ask.borrow().clone();
        if old.as_ref() == Some(&ask) {
            return;
        }
        // Somebody who types is given a moment, somebody who clicks is not.
        let pause = old.as_ref().is_some_and(|old| old.search != ask.search);
        *live.ask.borrow_mut() = Some(ask);
        self.want(Wanted::Live(live.clone(), pause));
    }

    /// Asks the server for the rows of a table on the screen.
    pub(crate) fn load_live(&self, live: &Rc<Live>, pause: bool) {
        let Some(ask) = live.ask.borrow().clone() else {
            return;
        };
        let turn = live.turn.get() + 1;
        live.turn.set(turn);
        if let Some(old) = live.task.borrow_mut().take() {
            old.cancel();
        }
        put(live.loading, true);
        let loaded = self.0.rt.clone().batch(|| untracked(|| self.project()));
        let Some(definition) = loaded.project.source(&live.source) else {
            return;
        };
        let Some(base) = table_of(definition) else {
            return;
        };
        let (session, answered) = (self.clone(), live.clone());
        let started = self.ask_database(
            definition,
            base,
            Question::Rows { ask, pause },
            move |reply| {
                if answered.turn.get() == turn {
                    session.take_live(&answered, reply);
                }
            },
        );
        match started {
            Ok(task) => *live.task.borrow_mut() = Some(task),
            Err(failure) => self.take_live(live, Err(failure)),
        }
    }

    fn take_live(&self, live: &Live, reply: Result<Reply, Failure>) {
        live.task.borrow_mut().take();
        self.0.rt.clone().batch(|| {
            put(live.loading, false);
            match reply {
                Ok(reply) => {
                    put(live.error, String::new());
                    put(live.impossible, reply.not_there);
                    put(live.more, reply.page.more || reply.page.cut);
                    // The last page can be gone when something was deleted.
                    put(live.total, reply.page.total);
                    self.follow_selected(&live.source, &reply.page.rows);
                    put(live.rows, Rc::new(reply.page.rows));
                }
                Err(failure) => put(live.error, failure.message),
            }
        });
    }

    /// The selected record as it is now, when it is among these rows.
    fn follow_selected(&self, name: &str, rows: &[Value]) {
        let Some(source) = self.source(name) else {
            return;
        };
        let selected = source.selected.peek();
        let Some(key) = selected.field(&source.key_field) else {
            return;
        };
        let now = rows
            .iter()
            .find(|row| row.field(&source.key_field) == Some(key));
        if let Some(now) = now {
            put(source.selected, now.clone());
        }
    }

    /// Everything on the screen that shows rows of this source.
    fn live_of(&self, name: &str) -> Vec<Rc<Live>> {
        self.0
            .live
            .borrow()
            .values()
            .filter(|live| live.source == name)
            .cloned()
            .collect()
    }

    /// Loads everything again that shows this source.
    pub(crate) fn refresh(&self, name: &str, then: impl FnOnce(Result<(), String>) + 'static) {
        let live = self.live_of(name);
        for one in &live {
            self.load_live(one, false);
        }
        // All rows only when something needs them, such as a formula.
        if live.is_empty() || self.source(name).is_some_and(|source| source.asked.get()) {
            self.load(name, then);
        } else {
            then(Ok(()));
        }
    }

    /// After a change: every table on the screen that comes from this database
    /// may look different, because a database can change other tables by itself.
    pub(crate) fn refresh_same_database(&self, changed: &DataSource) {
        let address = |definition: &DataSource| match &definition.kind {
            SourceKind::Database(base) => Some(base.address()),
            _ => None,
        };
        let loaded = self.0.rt.clone().batch(|| untracked(|| self.project()));
        for source in &loaded.project.sources {
            if address(source).is_none() || address(source) != address(changed) {
                continue;
            }
            let on_screen = !self.live_of(&source.name).is_empty();
            if on_screen || self.source(&source.name).is_some_and(|s| s.asked.get()) {
                self.refresh(&source.name, |_| {});
            }
        }
    }

    /// The values the list of a source is asked for with, as they are now.
    pub(crate) fn used_by(&self, definition: &DataSource) -> Vec<(String, Value)> {
        let nothing = Value::Record(Default::default());
        let names = Names::request(self, &nothing);
        reads_of(definition)
            .iter()
            .map(|(name, expr)| (name.clone(), eval(expr, &names).unwrap_or_default()))
            .collect()
    }

    /// Loads the sources again whose request would be another one now. Called
    /// while the loader is built, so it follows the values.
    pub(crate) fn reload_changed(&self) {
        let loaded = self.project();
        for definition in &loaded.project.sources {
            let Some(source) = self.source(&definition.name) else {
                continue;
            };
            if !source.asked.get() {
                continue;
            }
            let now = self.used_by(definition);
            let same = source.used.borrow().as_ref().is_none_or(|old| *old == now);
            if !same {
                untracked(|| self.load_after(&definition.name, true, |_| {}));
            }
        }
    }

    /// The server did not accept a password that was kept: forgets it, and
    /// asks for it like the first time.
    fn ask_password_again(&self, definition: &DataSource, used: &Shared) {
        let SourceKind::Database(base) = &definition.kind else {
            return;
        };
        let now = self.0.connections.borrow().get(&definition.name).cloned();
        if !now.is_some_and(|now| Arc::ptr_eq(&now, used)) {
            return;
        }
        let address = base.address();
        let loaded = self.0.rt.clone().batch(|| untracked(|| self.project()));
        for source in &loaded.project.sources {
            let same = match &source.kind {
                SourceKind::Database(other) => {
                    other.address() == address && other.password == base.password
                }
                _ => false,
            };
            if !same {
                continue;
            }
            self.0.connections.borrow_mut().remove(&source.name);
            if let Some(source) = self.source(&source.name) {
                source.asked.set(false);
            }
            for live in self.live_of(&source.name) {
                *live.ask.borrow_mut() = None;
            }
        }
        self.forget_login(definition);
        self.say(
            "The database does not accept this user and password. Enter them again.",
            Tone::Warning,
        );
    }

    /// The question that gives the rows of a source without a table.
    pub(crate) fn list_question(
        &self,
        definition: &DataSource,
        base: &DatabaseSource,
        pause: bool,
    ) -> Result<Question, Failure> {
        if table_of(definition).is_some() {
            return Ok(Question::Rows {
                ask: Ask {
                    limit: self.0.services.limits.rows,
                    count: true,
                    ..Ask::default()
                },
                pause,
            });
        }
        let query = base.list_query().ok_or_else(|| {
            Failure::new(format!(
                "“{}” has no table and no query that gives rows.",
                definition.name
            ))
        })?;
        let nothing = Value::Record(Default::default());
        untracked(|| question(query, &Names::request(self, &nothing)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use studio_model::{Method, Operation, QueryItem, RestSource};

    #[test]
    fn what_a_request_depends_on() {
        let mut list = Operation::new("List", Purpose::List, Method::Get, "/a/{user.team.id}/{x}");
        list.query = vec![
            QueryItem::new("q", Value::formula("UPPER(search) & x & input.b")),
            QueryItem::new("own", Value::formula("people.count")),
        ];
        let service = RestSource {
            operations: vec![list],
            ..RestSource::default()
        };
        let source = DataSource::new("People", SourceKind::Rest(service));
        let names: Vec<String> = reads_of(&source)
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(names, ["user.team.id", "x", "search"]);
    }
}

#[cfg(test)]
mod work_tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use silka::prelude::*;

    use super::*;

    #[test]
    fn work_that_breaks_is_told_as_a_failure() {
        let heard: Rc<RefCell<Vec<Result<u32, Failure>>>> = Rc::default();
        let said = heard.clone();
        let started = Rc::new(Cell::new(false));
        let mut window = silka::app("Test").test(move |cx| {
            if !started.replace(true) {
                let host = Host {
                    tasks: cx.tasks(),
                    files: None,
                };
                let (broken, fine) = (said.clone(), said.clone());
                host.work(
                    |_| panic!("this is meant to happen"),
                    move |result| broken.borrow_mut().push(result),
                );
                host.work(|_| Ok(1), move |result| fine.borrow_mut().push(result));
            }
            text("Test").into()
        });
        for _ in 0..200 {
            window.advance(1);
            if heard.borrow().len() == 2 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let heard = heard.borrow();
        assert_eq!(heard.len(), 2);
        assert!(heard.contains(&Err(Failure::new(BROKEN))) && heard.contains(&Ok(1)));
    }
}
