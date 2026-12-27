//! Trying one request of a web service, with the real answer.
//!
//! The finished application is what asks: a tiny one with only this request,
//! run by the same runtime. So limits, secrets, redirects and the words for
//! what went wrong are those people will meet, and there is no second way to
//! send something.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use silka::core::signals::{Runtime, Signal};
use silka::prelude::*;
use studio_model::document::{Navigation, Page, Project, Value, Variable, VariableKind};
use studio_model::{Action, DataSource, Method, Operation, Pagination, Purpose, SourceKind, Step};
use studio_runtime::{
    app_view, LoadedProject, MemorySecrets, Mode, SecretStore, Services, Session,
};

use super::secrets::{names_of, origin_of, Wanted};
use crate::area::picture;
use crate::kit::sized;
use crate::studio::Studio;

const ANSWER: &str = "studio_trial_answer";
const PROBLEM: &str = "studio_trial_problem";

/// What is known about the last request that was tried.
#[derive(Clone)]
pub(crate) struct Trial {
    /// `None` while the secrets are read, or with why they cannot be.
    session: Result<Session, Option<String>>,
    pub source: String,
    pub operation: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Outcome {
    Waiting,
    Answer(Value),
    Problem(String),
}

/// An application whose first page sends this request as soon as it opens.
fn small_application(
    project: &Project,
    source: &DataSource,
    operation: &Operation,
    input: BTreeMap<String, Value>,
) -> Project {
    let mut source = source.clone();
    let mut operation = operation.clone();
    // The whole answer is wanted, as it comes, and only the first part.
    operation.body = operation.sent_body();
    if operation.method == Method::Get {
        operation.body = Value::Empty;
    }
    operation.purpose = Purpose::Other;
    operation.rows_path.clear();
    operation.pagination = first_part(&mut operation.query, operation.pagination);
    let call = Step::CallSource {
        source: source.name.clone(),
        operation: operation.name.clone(),
        input,
    };
    if let SourceKind::Rest(rest) = &mut source.kind {
        rest.operations = vec![operation];
    }
    let mut page = Page::new("trial", "Trial");
    page.on_open = vec![
        Action::new(call).or_else(vec![Step::SetVariable {
            variable: PROBLEM.into(),
            value: Value::formula("result"),
        }
        .into()]),
        Step::SetVariable {
            variable: ANSWER.into(),
            // In a list, because an answer can be anything.
            value: Value::List(vec![Value::formula("result")]),
        }
        .into(),
    ];
    let mut small = Project::new("Trial");
    small.id.clone_from(&project.id);
    small.navigation = Navigation::None;
    small.start_page.clone_from(&page.id);
    small.pages = vec![page];
    small.currency.clone_from(&project.currency);
    small.variables = project.variables.clone();
    for variable in &mut small.variables {
        variable.remember = false;
    }
    small.variables.extend([
        Variable::new(ANSWER, VariableKind::List),
        Variable::new(PROBLEM, VariableKind::Text),
    ]);
    small.sources = vec![source];
    small
}

/// The parameters that ask for the first part of a list.
fn first_part(query: &mut Vec<studio_model::QueryItem>, pagination: Pagination) -> Pagination {
    let mut add = |name: String, value: f64| {
        if !name.is_empty() && !query.iter().any(|item| item.name == name) {
            query.push(studio_model::QueryItem::new(name, Value::Number(value)));
        }
    };
    match pagination {
        Pagination::Page {
            page_param,
            size_param,
            size,
            first,
            ..
        } => {
            add(page_param, f64::from(first));
            add(size_param, f64::from(size));
        }
        Pagination::Offset {
            offset_param,
            limit_param,
            limit,
            ..
        } => {
            add(offset_param, 0.0);
            add(limit_param, f64::from(limit));
        }
        Pagination::Cursor { .. } | Pagination::None => {}
    }
    Pagination::None
}

/// Runs the requests somebody asks for with a button.
pub(crate) struct Trials {
    rt: Runtime,
    current: RefCell<Option<Trial>>,
    /// Goes up when another request is tried.
    turn: Signal<u64>,
    count: Cell<u64>,
}

impl Trials {
    pub fn new(rt: &Runtime) -> Self {
        Self {
            rt: rt.clone(),
            current: RefCell::default(),
            turn: rt.signal(0),
            count: Cell::new(0),
        }
    }

    fn show(&self, trial: Option<Trial>) {
        *self.current.borrow_mut() = trial;
        self.count.set(self.count.get() + 1);
        self.turn.set(self.count.get());
    }

    pub fn stop(&self) {
        if self.current.borrow().is_some() {
            self.show(None);
        }
    }

    /// The last request of this source and operation, and what came of it. The
    /// view this is called in follows it.
    pub fn outcome(&self, source: &str, operation: &str) -> Option<Outcome> {
        self.turn.get();
        let current = self.current.borrow().clone()?;
        if current.source != source || current.operation != operation {
            return None;
        }
        let session = match current.session {
            Ok(session) => session,
            Err(None) => return Some(Outcome::Waiting),
            Err(Some(why)) => return Some(Outcome::Problem(why)),
        };
        let problem = session.read_variable(PROBLEM);
        let answer = session.read_variable(ANSWER);
        Some(match (problem, answer) {
            (Some(Value::Text(problem)), _) if !problem.is_empty() => Outcome::Problem(problem),
            (_, Some(Value::List(answer))) if !answer.is_empty() => {
                Outcome::Answer(answer.into_iter().next().unwrap_or_default())
            }
            _ => Outcome::Waiting,
        })
    }

    /// The small application. It has to be somewhere in the window to run, and
    /// shows nothing.
    pub fn view(&self, cx: &BuildCtx) -> View {
        self.turn.get();
        let current = self.current.borrow().clone();
        match current.and_then(|trial| trial.session.ok()) {
            Some(session) => sized(0.0, 0.0, stack([picture(app_view(cx, &session))]).clip()),
            None => crate::kit::gap(0.0, 0.0),
        }
    }
}

impl Studio {
    /// Sends a request. Only called when somebody presses the button for it.
    pub(crate) fn try_request(
        &self,
        source: &DataSource,
        operation: &Operation,
        input: BTreeMap<String, Value>,
    ) {
        let Some(small) = self.peek(|p| small_application(p, source, operation, input)) else {
            return;
        };
        let wanted: Vec<Wanted> = match origin_of(source) {
            Some(address) => {
                let names = names_of(source, Some(operation));
                names.iter().map(|n| Wanted::secret(&address, n)).collect()
            }
            None => Vec::new(),
        };
        let trial = Trial {
            session: Err(None),
            source: source.name.clone(),
            operation: operation.name.clone(),
        };
        self.data.trials.show(Some(trial.clone()));
        let run = move |studio: &Studio, secrets: Result<BTreeMap<String, String>, String>| {
            let session = secrets
                .map(|secrets| studio.trial_session(small, secrets))
                .map_err(Some);
            studio.data.trials.show(Some(Trial { session, ..trial }));
        };
        if wanted.is_empty() {
            self.data.stop();
            run(self, Ok(BTreeMap::new()));
            return;
        }
        let purse = self.purse();
        self.away(
            move |_| {
                let found = purse.read(&wanted)?;
                purse.keep(&wanted)?;
                Ok(found)
            },
            run,
        );
    }

    fn trial_session(&self, small: Project, secrets: BTreeMap<String, String>) -> Session {
        let kept = MemorySecrets::default();
        for (key, value) in secrets {
            // Only in memory, which cannot fail.
            let _ = kept.write(&key, &value);
        }
        let services = Services {
            secrets: Rc::new(kept),
            limits: self.data.limits.get(),
            ..Services::in_memory()
        };
        let loaded = LoadedProject {
            project: small,
            folder: self.folder.peek().unwrap_or_default(),
        };
        Session::with_services(&self.data.trials.rt, loaded, Mode::Run, services)
    }
}
