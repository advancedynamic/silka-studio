//! Runs a list of actions: one after the other, with questions, web services
//! and file dialogs in between.
//!
//! A [`Run`] keeps its own stack of lists instead of using the one of the
//! computer, so it can be put aside while it waits for an answer and go on
//! later.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use silka::core::signals::{untracked, Signal};
use silka::core::task::Cancel;
use studio_model::action::describe;
use studio_model::formula::{resolve_template, truthy};
use studio_model::source::is_private_address;
use studio_model::{
    Action, DataSource, DatabaseSource, NodeId, OAuth, Operation, Purpose, Record, RestSource,
    SourceKind, Step, Tone, Value,
};

use crate::data::connect::{self, question as query_question};
use crate::data::oauth::{Token, Visit};
use crate::data::request::{prepare, Private};
use crate::data::table::{Change, Shape, Worked};
use crate::data::{rest, Failure};
use crate::export;
use crate::parts::{Part, Prop, Sheet};
use crate::scope::Names;
use crate::services::{file_name, is_link, OpenAsk, SaveAsk};
use crate::session::{put, Busy, Place, Question, Session};
use crate::watch::Happening;

/// Actions of one event, so that a circle of them cannot hang the window.
const MAX_STEPS: u32 = 10_000;

/// Pages and dialogs that open each other without anybody doing something.
const MAX_HOPS: u32 = 20;

type Outcome = Result<Value, Failure>;

/// What to do after an action.
enum Flow {
    Next,
    Push(Rc<Vec<Action>>),
    /// The run is handed on and continues when the answer is there.
    Wait(Box<dyn FnOnce(Run)>),
}

struct Frame {
    actions: Rc<Vec<Action>>,
    at: usize,
    /// What the action around this list does on a failure.
    on_error: Vec<Action>,
}

/// The rows a source brought.
struct Loaded {
    rows: Vec<Value>,
    /// All there are, when the server said it.
    total: Option<usize>,
    /// There are more, which are not here.
    cut: bool,
}

/// A list of actions on its way.
pub(crate) struct Run {
    session: Session,
    place: Place,
    /// The component it happened to; empty for the page itself.
    from: NodeId,
    item: Option<Value>,
    result: Value,
    stack: Vec<Frame>,
    steps: u32,
    busy: Mark,
}

/// Marks an event as running for as long as its run exists, also when a file
/// dialog is cancelled and the run is dropped.
#[derive(Default)]
struct Mark(Option<Signal<Busy>>);

impl Mark {
    fn set(&self, busy: Busy) {
        if let Some(signal) = self.0.filter(|signal| signal.is_alive()) {
            put(signal, busy);
        }
    }
}

impl Drop for Mark {
    fn drop(&mut self) {
        self.set(Busy::No);
    }
}

impl Run {
    pub fn new(session: &Session, place: Place, actions: Rc<Vec<Action>>) -> Self {
        Self {
            session: session.clone(),
            place,
            from: NodeId::new(),
            item: None,
            result: Value::Empty,
            stack: vec![Frame {
                actions,
                at: 0,
                on_error: Vec::new(),
            }],
            steps: 0,
            busy: Mark::default(),
        }
    }

    pub fn from(mut self, node: NodeId) -> Self {
        self.from = node;
        self
    }

    pub fn item(mut self, item: Option<Value>) -> Self {
        self.item = item;
        self
    }

    pub fn busy(mut self, busy: Signal<Busy>) -> Self {
        self.busy = Mark(Some(busy));
        self
    }

    /// Goes on until the end, or until something has to be waited for.
    pub fn go(mut self) {
        let rt = self.session.0.rt.clone();
        loop {
            let Some(frame) = self.stack.last_mut() else {
                return;
            };
            let Some(action) = frame.actions.get(frame.at).cloned() else {
                self.stack.pop();
                continue;
            };
            frame.at += 1;
            self.steps += 1;
            if self.steps > MAX_STEPS {
                let text = "These actions do not come to an end, so they were stopped.";
                self.session.say(text, Tone::Error);
                return;
            }
            self.session.tell(|| {
                let loaded = rt.batch(|| untracked(|| self.session.project()));
                // What happens on a failure is told when it does.
                let step = Action::new(action.step.clone());
                Happening::Action {
                    page: self.place.sheet.page.id.clone(),
                    node: self.from.clone(),
                    text: describe(&step, &loaded.project),
                }
            });
            match rt.batch(|| untracked(|| self.step(&action))) {
                Ok(Flow::Next) => {}
                Ok(Flow::Push(actions)) => self.stack.push(Frame {
                    actions,
                    at: 0,
                    on_error: action.on_error.clone(),
                }),
                Ok(Flow::Wait(start)) => {
                    self.busy.set(Busy::Yes);
                    start(self);
                    return;
                }
                Err(failure) => {
                    if !self.fail(&action, failure) {
                        return;
                    }
                }
            }
        }
    }

    /// Goes on with the answer of the action that waited.
    fn resume(mut self, action: &Action, outcome: Outcome) {
        self.busy.set(Busy::Yes);
        match outcome {
            Ok(value) => {
                self.result = value;
                self.go();
            }
            Err(failure) => {
                if self.fail(action, failure) {
                    self.go();
                }
            }
        }
    }

    /// Looks for the nearest `on_error`, from the inside out, and leaves only
    /// that to do. Whether there is something left to do.
    fn fail(&mut self, action: &Action, failure: Failure) -> bool {
        if failure.refused {
            // Everybody was told already that they have to sign in again.
            return false;
        }
        self.session.tell(|| Happening::Error {
            page: self.place.sheet.page.id.clone(),
            node: self.from.clone(),
            text: failure.message.clone(),
        });
        let mut handler = action.on_error.clone();
        while handler.is_empty() {
            let Some(frame) = self.stack.pop() else { break };
            handler = frame.on_error;
        }
        if handler.is_empty() {
            self.session.show(failure.message, Tone::Error);
            return false;
        }
        self.result = Value::Text(failure.message);
        self.stack = vec![Frame {
            actions: Rc::new(handler),
            at: 0,
            on_error: Vec::new(),
        }];
        true
    }

    fn names(&self) -> Names<'_> {
        let mut names = Names::at(&self.session, &self.place).with_item(self.item.as_ref());
        names.result = Some(&self.result);
        names
    }

    fn value(&self, value: &Value) -> Result<Value, Failure> {
        resolve_template(value, &self.names())
            .map_err(|error| Failure::new(format!("A formula does not work: {}", error.message)))
    }

    fn text(&self, value: &Value) -> Result<String, Failure> {
        Ok(self.value(value)?.to_text())
    }

    fn record(&self, values: &BTreeMap<String, Value>) -> Result<Record, Failure> {
        values
            .iter()
            .map(|(key, value)| Ok((key.clone(), self.value(value)?)))
            .collect()
    }

    fn step(&mut self, action: &Action) -> Result<Flow, Failure> {
        let session = self.session.clone();
        match &action.step {
            Step::GoToPage { page } => {
                session.hop()?;
                session.go(page, true)?;
            }
            Step::GoBack => session.go_back(),
            Step::SetVariable { variable, value } => {
                session.set_variable(variable, self.value(value)?)?;
            }
            Step::ShowMessage { text, tone } => session.say(self.text(text)?, *tone),
            Step::Confirm {
                title,
                text,
                confirm_label,
                cancel_label,
                danger,
                then,
                otherwise,
            } => {
                let question = (self.text(title)?, self.text(text)?);
                let (confirm, cancel) = (confirm_label.clone(), cancel_label.clone());
                let danger = *danger;
                let lists = [Rc::new(otherwise.clone()), Rc::new(then.clone())];
                let on_error = action.on_error.clone();
                return Ok(Flow::Wait(Box::new(move |mut run| {
                    let questions = session.0.questions;
                    let answer = move |yes: bool| {
                        run.stack.push(Frame {
                            actions: lists[usize::from(yes)].clone(),
                            at: 0,
                            on_error,
                        });
                        run.go();
                    };
                    questions.update(|all| {
                        all.push(Question {
                            title: question.0,
                            text: question.1,
                            confirm,
                            cancel,
                            danger,
                            answer: Rc::new(RefCell::new(Some(Box::new(answer)))),
                        });
                    });
                })));
            }
            Step::If {
                when,
                then,
                otherwise,
            } => {
                let yes = truthy(&self.value(&Value::Formula(when.clone()))?);
                return Ok(Flow::Push(Rc::new(
                    if yes { then } else { otherwise }.clone(),
                )));
            }
            Step::Refresh { source } => {
                let (name, action) = (source.clone(), action.clone());
                session.definition(&name)?;
                return Ok(Flow::Wait(Box::new(move |run| {
                    let last = run.result.clone();
                    session.refresh(&name, move |outcome| {
                        run.resume(&action, outcome.map(|()| last).map_err(Failure::from));
                    });
                })));
            }
            Step::CallSource {
                source,
                operation,
                input,
            } => {
                let input = Value::Record(self.record(input)?);
                let definition = session.definition(source)?;
                let service = match &definition.kind {
                    SourceKind::Rest(service) => service,
                    SourceKind::Database(base) => {
                        return self.query(action, &definition, base, operation, &input);
                    }
                    _ => {
                        return Err(Failure::new(format!(
                            "“{source}” is neither a web service nor a database."
                        )));
                    }
                };
                let operation = service.operation(operation).ok_or_else(|| {
                    Failure::new(format!("“{source}” has no operation “{operation}”."))
                })?;
                return self.ask(action, &definition, service, operation, &input, false);
            }
            Step::CreateRecord { source, values } => {
                let values = self.record(values)?;
                return self.change(action, source, Purpose::Create, Value::Empty, values);
            }
            Step::UpdateRecord {
                source,
                key,
                values,
            } => {
                let (key, values) = (self.value(key)?, self.record(values)?);
                return self.change(action, source, Purpose::Update, key, values);
            }
            Step::DeleteRecord { source, key } => {
                let key = self.value(key)?;
                return self.change(action, source, Purpose::Delete, key, Record::new());
            }
            Step::SelectRecord { source, record } => {
                let record = self.value(record)?;
                session.definition(source)?;
                if let Some(source) = session.source(source) {
                    let record = if record.is_empty() {
                        Value::Empty
                    } else {
                        record
                    };
                    put(source.selected, record);
                }
            }
            Step::ClearForm { form } => {
                let inputs = self.inputs(form.as_ref())?;
                session.clear_inputs(&|key| inputs.iter().any(|part| part.id == key.node));
            }
            Step::ValidateForm { form } => self.validate(form.as_ref())?,
            Step::OpenDialog { dialog } => {
                let known = self.place.sheet.dialogs().any(|part| part.id == *dialog);
                if !known {
                    return Err(Failure::new("This dialog is not on the page any more."));
                }
                session.open_dialog(&self.place.sheet, dialog)?;
            }
            Step::CloseDialog { dialog } => {
                let front = session.0.dialogs.with(|open| open.last().cloned());
                if let Some(id) = dialog.clone().or(front) {
                    session.close_dialog(&self.place.sheet, &id)?;
                }
            }
            Step::OpenLink { url } => {
                let url = self.text(url)?;
                open_link(&session, url.trim())?;
            }
            Step::SaveFile {
                name,
                content,
                format,
            } => {
                let bytes = export::bytes(&self.value(content)?, *format)?;
                let ask = SaveAsk {
                    file_name: file_name(&self.text(name)?),
                };
                let host = session.host();
                let Some((host, files)) = host.and_then(|h| Some((h.clone(), h.files?))) else {
                    return Err(Failure::new("Files cannot be saved here."));
                };
                let action = action.clone();
                return Ok(Flow::Wait(Box::new(move |run| {
                    files.save(
                        ask,
                        Box::new(move |path| {
                            let last = run.result.clone();
                            host.work(
                                move |_| {
                                    std::fs::write(&path, bytes).map_err(|error| {
                                        Failure::new(format!(
                                            "The file cannot be saved: {}.",
                                            disk_problem(&error)
                                        ))
                                    })
                                },
                                move |done| run.resume(&action, done.map(|()| last)),
                            );
                        }),
                    );
                })));
            }
            Step::SignIn { input, stay } => {
                let input = Value::Record(self.record(input)?);
                let stay = truthy(&self.value(stay)?);
                return self.sign_in(action, &input, stay);
            }
            Step::SignOut => session.sign_out(),
            Step::SetLanguage { language } => {
                let code = self.text(language)?;
                session.speak(code.trim()).map_err(Failure::new)?;
            }
        }
        Ok(Flow::Next)
    }

    /// Runs one operation; its answer becomes `result`.
    fn ask(
        &self,
        action: &Action,
        definition: &DataSource,
        service: &RestSource,
        operation: &Operation,
        input: &Value,
        reload: bool,
    ) -> Result<Flow, Failure> {
        let session = self.session.clone();
        let private = session.private(definition);
        let token = private.token.clone();
        let call = prepare(
            &definition.name,
            service,
            operation,
            &private,
            &Names::request(&session, input),
            session.0.services.limits,
        )?;
        let host = session.host().ok_or_else(not_running)?;
        let (action, name) = (action.clone(), definition.name.clone());
        // A new record without an answer is still the one that was sent.
        let sent = (operation.purpose == Purpose::Create).then(|| input.clone());
        Ok(Flow::Wait(Box::new(move |run| {
            run.busy.set(Busy::Waiting);
            let trace = call.trace.clone();
            host.work(
                move |cancel| rest::ask(&call, cancel),
                move |answer| {
                    session.tell_requests(&name, &trace);
                    let answer = session.checked(answer, token.as_ref());
                    if reload && answer.is_ok() && session.is_wanted(&name) {
                        session.load(&name, |_| {});
                    }
                    let answer = answer.map(|value| match sent {
                        Some(sent) if value.is_empty() => sent,
                        _ => value,
                    });
                    run.resume(&action, answer);
                },
            );
        })))
    }

    fn change(
        &self,
        action: &Action,
        source: &str,
        purpose: Purpose,
        key: Value,
        values: Record,
    ) -> Result<Flow, Failure> {
        let session = self.session.clone();
        let definition = session.definition(source)?;
        if purpose != Purpose::Create && key.is_empty() {
            return Err(Failure::new(format!("Choose a row of “{source}” first.")));
        }
        match &definition.kind {
            SourceKind::Rest(service) => {
                let operation = service.operation_for(purpose).ok_or_else(|| {
                    let what = match purpose {
                        Purpose::Create => "adding a record",
                        Purpose::Update => "changing a record",
                        _ => "deleting a record",
                    };
                    Failure::new(format!("“{source}” has no operation for {what}."))
                })?;
                let mut input = values;
                if purpose != Purpose::Create {
                    input.insert(definition.key_field.clone(), key);
                }
                let input = Value::Record(input);
                self.ask(action, &definition, service, operation, &input, true)
            }
            SourceKind::Table(_) => {
                let shape = Shape::of(&definition)?;
                let change = match purpose {
                    Purpose::Create => Change::Create(values),
                    Purpose::Update => Change::Update(key, values),
                    _ => Change::Delete(key),
                };
                let host = session.host().ok_or_else(not_running)?;
                let (action, name) = (action.clone(), definition.name.clone());
                Ok(Flow::Wait(Box::new(move |run| {
                    let base = session.0.database.clone();
                    host.work(
                        move |_| base.work(&shape, change).map_err(Failure::from),
                        move |worked| {
                            let done = worked.map(|worked| session.take_table(&name, worked));
                            if done.is_ok() {
                                session.load_same_table(&name);
                            }
                            run.resume(&action, done);
                        },
                    );
                })))
            }
            SourceKind::Database(base) => {
                if base.table.trim().is_empty() {
                    return Err(Failure::new(format!(
                        "“{source}” has no table, so nothing can be added, changed or deleted. \
                         Use one of its queries."
                    )));
                }
                let deleted = (purpose == Purpose::Delete).then(|| key.clone());
                let ask = match purpose {
                    Purpose::Create => connect::Question::Create(values),
                    Purpose::Update => connect::Question::Update(key, values),
                    _ => connect::Question::Delete(key),
                };
                self.ask_database(
                    action,
                    &definition,
                    base,
                    ask,
                    move |session, name, reply| {
                        let source = session.source(name);
                        if let (Some(key), Some(source)) = (&deleted, source) {
                            let selected = source.selected.peek();
                            if selected.field(&source.key_field) == Some(key) {
                                put(source.selected, Value::Empty);
                            }
                        }
                        deleted.is_none().then_some(reply.record)
                    },
                )
            }
            SourceKind::Sample(_) => {
                let last = self.result.clone();
                let result = session.change_sample(&definition, purpose, key, values)?;
                let result = if purpose == Purpose::Delete {
                    last
                } else {
                    result
                };
                Ok(Flow::Wait(Box::new({
                    let action = action.clone();
                    move |run| run.resume(&action, Ok(result))
                })))
            }
        }
    }

    /// Runs a named query; its rows become `result`.
    fn query(
        &self,
        action: &Action,
        definition: &DataSource,
        base: &DatabaseSource,
        name: &str,
        input: &Value,
    ) -> Result<Flow, Failure> {
        let query = base
            .query(name)
            .ok_or_else(|| Failure::new(format!("“{}” has no query “{name}”.", definition.name)))?;
        let ask = query_question(query, &Names::request(&self.session, input))?;
        self.ask_database(action, definition, base, ask, |_, _, reply| {
            Some(if reply.page.rows.is_empty() && reply.page.changed > 0 {
                Value::Number(reply.page.changed as f64)
            } else {
                Value::List(reply.page.rows)
            })
        })
    }

    /// Asks a database something. `result` makes the result of the action of
    /// the answer; `None` leaves the one before.
    fn ask_database(
        &self,
        action: &Action,
        definition: &DataSource,
        base: &DatabaseSource,
        ask: connect::Question,
        result: impl FnOnce(&Session, &str, connect::Reply) -> Option<Value> + 'static,
    ) -> Result<Flow, Failure> {
        let session = self.session.clone();
        // Fails now when the settings are wrong, and not in the middle.
        session.database_of(definition, base)?;
        let (action, definition, base) = (action.clone(), definition.clone(), base.clone());
        let changes = ask.changes();
        Ok(Flow::Wait(Box::new(move |run| {
            run.busy.set(Busy::Waiting);
            // Whoever is told first has the run.
            let run = Rc::new(RefCell::new(Some(run)));
            let (later, asked) = (run.clone(), session.clone());
            let (then, source) = (action.clone(), definition.clone());
            let started = session.ask_database(&definition, &base, ask, move |reply| {
                let Some(run) = later.borrow_mut().take() else {
                    return;
                };
                let last = run.result.clone();
                let answer = reply.map(|reply| {
                    let result = result(&asked, &source.name, reply);
                    if changes {
                        asked.refresh_same_database(&source);
                    }
                    result.unwrap_or(last)
                });
                run.resume(&then, answer);
            });
            if let Err(failure) = started {
                let run = run.borrow_mut().take();
                if let Some(run) = run {
                    run.resume(&action, Err(failure));
                }
            }
        })))
    }

    /// Signs in on a page of the service, in the browser of the system.
    fn sign_in_outside(
        &self,
        action: &Action,
        oauth: &OAuth,
        input: &Value,
        stay: bool,
    ) -> Result<Flow, Failure> {
        let session = self.session.clone();
        let loaded = session.project();
        let settings = loaded.project.sign_in.as_ref();
        let settings = settings.ok_or_else(|| Failure::new(NO_SIGN_IN))?;
        let definition = session.definition(&settings.source)?;
        let SourceKind::Rest(service) = &definition.kind else {
            return Err(Failure::new("Signing in needs a web service."));
        };
        let origin = studio_model::source::origin(&service.base_url)
            .filter(|_| is_private_address(&service.base_url))
            .ok_or_else(|| Failure::new(OPEN_ADDRESS))?;
        let token = Arc::new(Token::new(
            origin,
            &settings.header,
            &settings.prefix,
            Some(oauth),
        ));
        let limits = session.0.services.limits;
        // What says who signed in, when there is such a thing.
        let who = if settings.operation.is_empty() {
            None
        } else {
            let operation = service
                .operation(&settings.operation)
                .ok_or_else(|| Failure::new("The web service has no operation for signing in."))?;
            let private = Private {
                token: Some(token.clone()),
                ..session.private(&definition)
            };
            let names = Names::request(&session, input);
            let title = &definition.name;
            let mut call = prepare(title, service, operation, &private, &names, limits)?;
            call.rows_path.clear();
            Some(call)
        };
        let host = session.host().ok_or_else(not_running)?;
        session.stop_visit();
        let visit = Visit::new(oauth)?;
        let url = visit.url.clone();
        open_link(&session, &url)?;
        let action = action.clone();
        Ok(Flow::Wait(Box::new(move |run| {
            run.busy.set(Busy::Waiting);
            let asked = session.clone();
            let got = token.clone();
            let trace = who.as_ref().map(|call| call.trace.clone());
            let task = host.work(
                move |cancel| {
                    visit.finish(&got, limits, cancel)?;
                    match who {
                        Some(call) => rest::ask(&call, cancel),
                        None => Ok(Value::Empty),
                    }
                },
                move |answer| {
                    asked.close_visit();
                    if let Some(trace) = trace {
                        asked.tell_requests(&definition.name, &trace);
                    }
                    let done = answer.and_then(|answer| {
                        asked.take_person(token, &answer, stay)?;
                        Ok(asked.0.user.peek())
                    });
                    run.resume(
                        &action,
                        done.map_err(|failure| Failure::new(failure.message)),
                    );
                },
            );
            *session.0.visit.borrow_mut() = Some(task);
            session.show_visit(&url);
        })))
    }

    fn sign_in(&self, action: &Action, input: &Value, stay: bool) -> Result<Flow, Failure> {
        let session = self.session.clone();
        let loaded = session.project();
        let project = &loaded.project;
        let Some(settings) = &project.sign_in else {
            return Err(Failure::new(NO_SIGN_IN));
        };
        if let Some(oauth) = &settings.oauth {
            return self.sign_in_outside(action, oauth, input, stay);
        }
        let definition = session.definition(&settings.source)?;
        let SourceKind::Rest(service) = &definition.kind else {
            return Err(Failure::new("Signing in needs a web service."));
        };
        let operation = service
            .operation(&settings.operation)
            .ok_or_else(|| Failure::new("The web service has no operation for signing in."))?;
        if !is_private_address(&service.base_url) {
            return Err(Failure::new(OPEN_ADDRESS));
        }
        let mut private = session.private(&definition);
        // Nobody signs in with the token of somebody else.
        private.token = None;
        let mut call = prepare(
            &definition.name,
            service,
            operation,
            &private,
            &Names::request(&session, input),
            session.0.services.limits,
        )?;
        // The settings for signing in say where everything is in the answer.
        call.rows_path.clear();
        let host = session.host().ok_or_else(not_running)?;
        let action = action.clone();
        Ok(Flow::Wait(Box::new(move |run| {
            run.busy.set(Busy::Waiting);
            let trace = call.trace.clone();
            host.work(
                move |cancel| rest::ask(&call, cancel),
                move |answer| {
                    session.tell_requests(&definition.name, &trace);
                    let done = match answer {
                        Ok(answer) => session
                            .signed_in_with(&answer, stay)
                            .map(|()| session.0.user.peek())
                            .map_err(Failure::from),
                        Err(failure) if failure.refused => Err(Failure::new(
                            "The service does not accept what you entered. Check it and try again.",
                        )),
                        Err(failure) => Err(failure),
                    };
                    run.resume(&action, done);
                },
            );
        })))
    }

    /// The inputs inside a component of the page, or all of them. An input in
    /// a list is there once and stands for all of its rows.
    fn inputs(&self, form: Option<&NodeId>) -> Result<Vec<Rc<Part>>, Failure> {
        let sheet = &self.place.sheet;
        let root = match form {
            Some(id) => sheet
                .part(id)
                .ok_or_else(|| Failure::new("The form is not on the page any more."))?,
            None => &sheet.root,
        };
        let mut inputs = Vec::new();
        root.each(&mut |part| {
            if part.is_input() {
                inputs.push(part.clone());
            }
        });
        Ok(inputs)
    }

    /// Marks the inputs that are wrong and names the first one.
    fn validate(&self, form: Option<&NodeId>) -> Result<(), Failure> {
        let mut first = None;
        for part in self.inputs(form)? {
            // An input in a row is checked for the row of the event only.
            let Some(key) = self.place.key(&part) else {
                continue;
            };
            let place = self.place.around(&part);
            let wrong = if self.session.is_used(&part, &place) {
                self.session.problem_of(&part, &place)
            } else {
                None
            };
            put(self.session.input(&key).wrong, wrong.clone());
            if first.is_none() {
                first = wrong.map(|why| {
                    let label = self.session.prop(&part, &place, "label").to_text();
                    if label.is_empty() {
                        why
                    } else {
                        format!("{label}: {why}")
                    }
                });
            }
        }
        first.map_or(Ok(()), |why| Err(Failure::new(why)))
    }
}

const NO_SIGN_IN: &str = "This application has no way to sign in.";
const OPEN_ADDRESS: &str =
    "The address for signing in is not protected. It must start with https://.";

pub(crate) fn not_running() -> Failure {
    Failure::new("The application is not running yet.")
}

fn disk_problem(error: &std::io::Error) -> &'static str {
    use std::io::ErrorKind as Kind;
    match error.kind() {
        Kind::PermissionDenied | Kind::ReadOnlyFilesystem => "you may not write there",
        Kind::StorageFull => "the disk is full",
        Kind::NotFound => "the folder does not exist any more",
        _ => "the disk refused it",
    }
}

pub(crate) fn open_link(session: &Session, url: &str) -> Result<(), Failure> {
    if !is_link(url) {
        return Err(Failure::new(
            "This link cannot be opened. It must start with https://, http:// or mailto:.",
        ));
    }
    (session.0.services.open_link)(url).map_err(Failure::from)
}

impl Session {
    fn definition(&self, name: &str) -> Result<DataSource, Failure> {
        let loaded = self.0.rt.clone().batch(|| untracked(|| self.project()));
        loaded
            .project
            .source(name)
            .cloned()
            .ok_or_else(|| Failure::new(format!("There is no data source “{name}”.")))
    }

    /// Whether somebody looked at the rows, so they must stay up to date.
    fn is_wanted(&self, name: &str) -> bool {
        self.source(name).is_some_and(|source| source.asked.get())
    }

    /// Notices a token the service does not know any more. That of somebody
    /// who signed out meanwhile says nothing about who is here now.
    fn checked<T>(
        &self,
        answer: Result<T, Failure>,
        token: Option<&Arc<Token>>,
    ) -> Result<T, Failure> {
        if let Some(token) = token {
            self.keep_renewed(token);
        }
        answer.map_err(|mut failure| {
            match token {
                Some(token) if failure.refused => {
                    if self.is_current(token) {
                        self.sign_in_expired();
                    }
                }
                _ => failure.refused = false,
            }
            failure
        })
    }

    /// Tells that the browser has the rest, with a way out for somebody who
    /// closed it.
    fn show_visit(&self, url: &str) {
        let (session, url) = (self.clone(), url.to_string());
        let answer = move |again: bool| {
            session.0.visit_question.borrow_mut().take();
            if !again {
                return session.stop_visit();
            }
            match open_link(&session, &url) {
                Ok(()) => session.show_visit(&url),
                Err(failure) => {
                    session.stop_visit();
                    session.say(failure.message, Tone::Error);
                }
            }
        };
        let answer: crate::session::Answer = Rc::new(RefCell::new(Some(Box::new(answer))));
        *self.0.visit_question.borrow_mut() = Some(answer.clone());
        self.0.questions.update(|all| {
            all.push(Question {
                title: "Sign in in your browser".into(),
                text: "The page for signing in is open there. This window goes on by itself when \
                       you are done."
                    .into(),
                confirm: "Open the page again".into(),
                cancel: "Cancel".into(),
                danger: false,
                answer,
            });
        });
    }

    /// Takes the note about the browser away.
    fn close_visit(&self) {
        self.0.visit.borrow_mut().take();
        let Some(answer) = self.0.visit_question.borrow_mut().take() else {
            return;
        };
        self.0
            .questions
            .update(|all| all.retain(|one| !Rc::ptr_eq(&one.answer, &answer)));
    }

    /// Gives up a sign-in that waits for the browser.
    pub(crate) fn stop_visit(&self) {
        let task = self.0.visit.borrow_mut().take();
        if let Some(task) = task {
            task.cancel();
        }
        self.close_visit();
    }

    /// Loads the rows of a source. A request that is still running is given
    /// up, and everybody who waits hears of the newest one.
    pub(crate) fn load(&self, name: &str, then: impl FnOnce(Result<(), String>) + 'static) {
        self.load_after(name, false, then);
    }

    /// [`Session::load`], after a short pause when somebody still types what
    /// the request depends on.
    pub(crate) fn load_after(
        &self,
        name: &str,
        pause: bool,
        then: impl FnOnce(Result<(), String>) + 'static,
    ) {
        let (definition, source) = match (self.definition(name), self.source(name)) {
            (Ok(definition), Some(source)) => (definition, source),
            (Err(failure), _) => return then(Err(failure.message)),
            (_, None) => return then(Err(not_running().message)),
        };
        if matches!(definition.kind, SourceKind::Sample(_)) {
            return then(Ok(()));
        }
        *source.used.borrow_mut() = Some(untracked(|| self.used_by(&definition)));
        if !source.asked.replace(true) {
            // From now on it is watched what the request depends on.
            self.wake_loader();
        }
        source.waiting.borrow_mut().push(Box::new(then));
        let turn = source.turn.get() + 1;
        source.turn.set(turn);
        if let Some(old) = source.task.borrow_mut().take() {
            old.cancel();
        }
        put(source.loading, true);

        let started = match &definition.kind {
            SourceKind::Table(_) => self.load_table(&definition, turn),
            SourceKind::Rest(service) => self.load_service(&definition, service, turn, pause),
            SourceKind::Database(base) => self.load_database(&definition, base, turn, pause),
            SourceKind::Sample(_) => return,
        };
        if let Err(failure) = started {
            self.loaded(name, turn, Err(failure));
        }
    }

    fn load_table(&self, definition: &DataSource, turn: u64) -> Result<(), Failure> {
        let shape = Shape::of(definition)?;
        let host = self.host().ok_or_else(not_running)?;
        let (session, name) = (self.clone(), definition.name.clone());
        let base = self.0.database.clone();
        let task = host.work(
            move |_| base.work(&shape, Change::None).map_err(Failure::from),
            move |worked| {
                let done = worked.map(|worked| {
                    session.take_table(&name, worked);
                    None
                });
                session.loaded(&name, turn, done);
            },
        );
        self.keep_task(&definition.name, task);
        Ok(())
    }

    fn load_service(
        &self,
        definition: &DataSource,
        service: &RestSource,
        turn: u64,
        pause: bool,
    ) -> Result<(), Failure> {
        let name = &definition.name;
        let operation = service
            .operation_for(Purpose::List)
            .ok_or_else(|| Failure::new(format!("“{name}” has no operation that gives a list.")))?;
        let private = self.private(definition);
        let token = private.token.clone();
        let input = Value::Record(Record::new());
        let mut call = untracked(|| {
            prepare(
                name,
                service,
                operation,
                &private,
                &Names::request(self, &input),
                self.0.services.limits,
            )
        })?;
        call.pagination = operation.pagination.clone();
        let host = self.host().ok_or_else(not_running)?;
        let (session, name) = (self.clone(), name.clone());
        let trace = call.trace.clone();
        let task = host.work(
            move |cancel: &Cancel| {
                if pause {
                    connect::wait(cancel);
                }
                rest::rows(&call, cancel)
            },
            move |rows| {
                session.tell_requests(&name, &trace);
                let newest = session
                    .source(&name)
                    .is_some_and(|source| source.turn.get() == turn);
                // An old request must not sign anybody out.
                if newest {
                    let rows = session.checked(rows, token.as_ref());
                    let rows = rows.map(|(rows, cut)| {
                        Some(Loaded {
                            rows,
                            total: None,
                            cut,
                        })
                    });
                    session.loaded(&name, turn, rows);
                }
            },
        );
        self.keep_task(&definition.name, task);
        Ok(())
    }

    fn load_database(
        &self,
        definition: &DataSource,
        base: &DatabaseSource,
        turn: u64,
        pause: bool,
    ) -> Result<(), Failure> {
        let ask = self.list_question(definition, base, pause)?;
        let (session, name) = (self.clone(), definition.name.clone());
        let task = self.ask_database(definition, base, ask, move |reply| {
            let reply = reply.and_then(|reply| {
                if reply.not_there {
                    return Err(Failure::new(format!(
                        "The rows of “{name}” cannot be read. Check its table and its key field."
                    )));
                }
                Ok(Some(Loaded {
                    rows: reply.page.rows,
                    total: reply.page.total,
                    cut: reply.page.more || reply.page.cut,
                }))
            });
            session.loaded(&name, turn, reply);
        })?;
        self.keep_task(&definition.name, task);
        Ok(())
    }

    fn keep_task(&self, name: &str, task: silka::core::task::TaskHandle) {
        if let Some(source) = self.source(name) {
            *source.task.borrow_mut() = Some(task);
        }
    }

    /// Takes what a request brought, unless a newer one is on its way.
    fn loaded(&self, name: &str, turn: u64, rows: Result<Option<Loaded>, Failure>) {
        let Some(source) = self.source(name) else {
            return;
        };
        if source.turn.get() != turn {
            return;
        }
        source.task.borrow_mut().take();
        let outcome = self.0.rt.clone().batch(|| {
            put(source.loading, false);
            match rows {
                Ok(rows) => {
                    put(source.error, String::new());
                    if let Some(loaded) = rows {
                        put(source.total, loaded.total);
                        put(source.cut, loaded.cut);
                        self.set_rows(name, loaded.rows);
                    }
                    Ok(())
                }
                Err(failure) => {
                    put(source.error, failure.message.clone());
                    Err(failure.message)
                }
            }
        });
        let waiting = std::mem::take(&mut *source.waiting.borrow_mut());
        for then in waiting {
            then(outcome.clone());
        }
    }

    /// Shows new rows and finds the selected one among them.
    fn set_rows(&self, name: &str, rows: Vec<Value>) {
        let Some(source) = self.source(name) else {
            return;
        };
        let selected = source.selected.peek();
        if let Some(key) = selected.field(&source.key_field) {
            let now = rows
                .iter()
                .find(|row| row.field(&source.key_field) == Some(key));
            put(source.selected, now.cloned().unwrap_or_default());
        }
        put(source.rows, Rc::new(rows));
    }

    /// Takes the rows of a table after a change, and gives the changed record.
    fn take_table(&self, name: &str, worked: Worked) -> Value {
        if let Some(source) = self.source(name) {
            if worked.order > source.order.get() {
                source.order.set(worked.order);
                self.0.rt.clone().batch(|| {
                    source.asked.set(true);
                    self.set_rows(name, worked.rows);
                    put(source.error, String::new());
                    if source.task.borrow().is_none() {
                        put(source.loading, false);
                    }
                });
            }
        }
        worked.record
    }

    /// Loads the other sources that show the same table as a changed one.
    fn load_same_table(&self, changed: &str) {
        let loaded = self.0.rt.clone().batch(|| untracked(|| self.project()));
        let table_of = |source: &DataSource| match &source.kind {
            SourceKind::Table(table) => Some(table.table.clone()),
            _ => None,
        };
        let table = loaded.project.source(changed).and_then(table_of);
        for source in &loaded.project.sources {
            let same = table.is_some() && table_of(source) == table;
            if same && source.name != changed && self.is_wanted(&source.name) {
                self.load(&source.name, |_| {});
            }
        }
    }

    fn change_sample(
        &self,
        definition: &DataSource,
        purpose: Purpose,
        key: Value,
        mut values: Record,
    ) -> Result<Value, Failure> {
        let source = self.source(&definition.name).ok_or_else(not_running)?;
        let mut rows = source.rows.peek().as_ref().clone();
        let field = &definition.key_field;
        let same = |row: &Value| {
            row.field(field)
                .is_some_and(|found| *found == key || found.to_text() == key.to_text())
        };
        let gone = || {
            Failure::new(format!(
                "This row of “{}” does not exist any more.",
                definition.name
            ))
        };
        let mut result = Value::Empty;
        match purpose {
            Purpose::Create => {
                if values.get(field).is_none_or(Value::is_empty) {
                    let highest = rows
                        .iter()
                        .filter_map(|row| row.field(field)?.as_number())
                        .fold(0.0, f64::max);
                    values.insert(field.clone(), Value::Number(highest + 1.0));
                }
                result = Value::Record(values);
                rows.push(result.clone());
            }
            Purpose::Delete => {
                let at = rows.iter().position(same).ok_or_else(gone)?;
                rows.remove(at);
            }
            _ => {
                let at = rows.iter().position(same).ok_or_else(gone)?;
                if let Value::Record(record) = &mut rows[at] {
                    record.extend(values);
                }
                result = rows[at].clone();
            }
        }
        self.set_rows(&definition.name, rows);
        Ok(result)
    }

    // -- dialogs ------------------------------------------------------------

    /// Counts what happens without a person, and refuses it when it does not
    /// come to an end.
    fn hop(&self) -> Result<(), Failure> {
        let hops = self.0.hops.get() + 1;
        self.0.hops.set(hops);
        if hops > MAX_HOPS {
            return Err(Failure::new(
                "The pages or dialogs of this application open each other without an end.",
            ));
        }
        Ok(())
    }

    pub(crate) fn open_dialog(&self, sheet: &Rc<Sheet>, id: &NodeId) -> Result<(), Failure> {
        if self.0.dialogs.peek_with(|open| open.contains(id)) {
            return Ok(());
        }
        self.hop()?;
        self.0.popup.set(None);
        self.0.dialogs.update(|open| open.push(id.clone()));
        if let Some(part) = sheet.part(id) {
            self.run_event(part, &Place::of(sheet.clone()), "open", None);
        }
        Ok(())
    }

    pub(crate) fn close_dialog(&self, sheet: &Rc<Sheet>, id: &NodeId) -> Result<(), Failure> {
        if !self.0.dialogs.peek_with(|open| open.contains(id)) {
            return Ok(());
        }
        self.hop()?;
        self.0.popup.set(None);
        self.0
            .dialogs
            .update(|open| open.retain(|other| other != id));
        if let Some(part) = sheet.part(id) {
            self.run_event(part, &Place::of(sheet.clone()), "close", None);
        }
        Ok(())
    }

    /// Asks for a file and keeps its path as the value of an input.
    pub(crate) fn choose_file(&self, part: &Rc<Part>, place: &Place) {
        let Some(files) = self.host().and_then(|host| host.files) else {
            return;
        };
        let listed = untracked(|| self.prop(part, place, "extensions"));
        let texts: Vec<String> = match listed {
            Value::List(items) => items.iter().map(Value::to_text).collect(),
            other => other.to_text().split([',', ' ']).map(Into::into).collect(),
        };
        let extensions = texts
            .iter()
            .map(|text| text.trim().trim_start_matches(['*', '.']).to_lowercase())
            .filter(|text| !text.is_empty() && text.chars().all(char::is_alphanumeric))
            .collect();
        let ask = OpenAsk {
            title: untracked(|| self.prop(part, place, "label")).to_text(),
            extensions,
        };
        let (session, part, place) = (self.clone(), part.clone(), place.clone());
        files.open(
            ask,
            Box::new(move |path| {
                let path = path.to_string_lossy().into_owned();
                session.chose_file(&path);
                session.enter(&part, &place, Value::Text(path));
            }),
        );
    }

    // -- checking inputs ----------------------------------------------------

    /// Whether a person can use an input now. A hidden or switched off one is
    /// not checked.
    fn is_used(&self, part: &Part, place: &Place) -> bool {
        place.sheet.path(&part.id).iter().all(|part| {
            let around = place.around(part);
            let holds = |prop: &Option<Prop>| {
                prop.as_ref()
                    .is_none_or(|prop| self.holds(prop, &around, true))
            };
            holds(&part.visible) && holds(&part.enabled)
        })
    }

    /// Why the value of an input cannot be accepted.
    pub(crate) fn problem_of(&self, part: &Part, place: &Place) -> Option<String> {
        let value = self.value_of(part, place);
        let message = || {
            let own = self.prop(part, place, "invalid_message").to_text();
            (!own.is_empty()).then_some(own)
        };
        let is_empty = value.is_empty() || value == Value::Bool(false);
        if is_empty {
            // Half a number is not the same as no number.
            let typed = place
                .key(part)
                .and_then(|key| self.input(&key).typed.peek());
            if typed.is_some_and(|text| !text.trim().is_empty()) {
                return Some(match part.kind.as_str() {
                    "combo_box" => "Choose something from the list.".into(),
                    _ => "Enter a number.".into(),
                });
            }
            if truthy(&self.prop(part, place, "required")) {
                let text = match part.kind.as_str() {
                    "checkbox" | "switch" => "This has to be on.",
                    "radio" | "select" | "file_picker" | "date_picker" => "Choose something.",
                    _ => "Fill this in.",
                };
                return Some(message().unwrap_or_else(|| text.into()));
            }
        }
        if let Value::Text(text) = &value {
            let mode = self.prop(part, place, "mode").to_text();
            if !text.is_empty() && mode == "email" && !is_email(text) {
                return Some(message().unwrap_or_else(|| "Enter an email address.".into()));
            }
            if !text.is_empty() && mode == "url" && !is_web(text) {
                return Some(
                    message()
                        .unwrap_or_else(|| "Enter an address that starts with https://.".into()),
                );
            }
        }
        if let (Value::Number(number), "number_field") = (&value, part.kind.as_str()) {
            let limit = |key| self.prop(part, place, key).as_number();
            let (min, max) = (limit("min"), limit("max"));
            if min.is_some_and(|min| *number < min) || max.is_some_and(|max| *number > max) {
                let text = |number: Option<f64>| Value::from(number.unwrap_or(0.0)).to_text();
                return Some(message().unwrap_or_else(|| match (min, max) {
                    (Some(_), Some(_)) => {
                        format!("Enter a number from {} to {}.", text(min), text(max))
                    }
                    (Some(_), None) => format!("Enter {} or more.", text(min)),
                    _ => format!("Enter {} or less.", text(max)),
                }));
            }
        }
        if let (Value::Text(day), "date_picker") = (&value, part.kind.as_str()) {
            let limit = |key| self.prop(part, place, key).to_text();
            let (min, max) = (limit("min"), limit("max"));
            // Dates in this form sort like texts.
            if !day.is_empty()
                && ((!min.is_empty() && *day < min) || (!max.is_empty() && *day > max))
            {
                return Some(message().unwrap_or_else(|| "Choose another day.".into()));
            }
        }
        match part.prop("valid_when") {
            Some(Prop::Fixed(value)) if value.is_empty() => None,
            Some(prop) if !self.holds(prop, place, true) => {
                Some(message().unwrap_or_else(|| "Check this.".into()))
            }
            _ => None,
        }
    }
}

/// Good enough to notice a mistyped address; the service knows the rest.
fn is_email(text: &str) -> bool {
    let Some((name, host)) = text.trim().rsplit_once('@') else {
        return false;
    };
    !name.is_empty()
        && !name.contains(char::is_whitespace)
        && !host.contains(|c: char| c.is_whitespace() || c == '@')
        && host.contains('.')
        && !host.starts_with('.')
        && !host.ends_with('.')
}

fn is_web(text: &str) -> bool {
    studio_model::source::origin(text).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mistyped_addresses_are_noticed() {
        for good in ["a@b.co", "first.last+tag@mail.example.com"] {
            assert!(is_email(good), "{good}");
        }
        for bad in [
            "", "a", "a@b", "@b.co", "a b@c.de", "a@b.", "a@.b", "a@b c.d",
        ] {
            assert!(!is_email(bad), "{bad}");
        }
        assert!(is_web("https://example.com/a") && !is_web("example.com"));
    }
}
