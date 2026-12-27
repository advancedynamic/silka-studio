//! The assistant at the right side: the user says what they want, sees it on
//! the page, and keeps it or not.
//!
//! What it does to a project is the work of `studio-assistant`; this module
//! talks to the user. Nothing reaches the project before [`Studio::accept`],
//! which is one step to undo.
//!
//! - `keep`: the chosen service and the conversations, next to the settings
//! - `panel`: the conversation and the field to write in
//! - `proposal`: the proposal in the place of the canvas
//! - `setup`: the dialog to choose the service
//! - `formula`: a single formula, for the fields that take one
//!
//! For the other parts of the window: [`Studio::ask_assistant`], [`Studio::fix_problems`],
//! [`Studio::explain_problem`] and [`Studio::ask_formula`].

mod formula;
mod keep;
mod panel;
mod proposal;
mod setup;

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

use silka::core::signals::{Runtime, Signal};
use silka::widgets::{ScrollHandle, ToastTone};
use studio_assistant::chat::{ChatRequest, ServiceErrorKind};
use studio_assistant::http::{HttpService, Key};
use studio_assistant::{preview, propose, Ask, AskKind, AssistError, Cancel, Proposal, Step, Turn};
use studio_model::{NodeId, PageId, Problem, Project};
use studio_runtime::{Keychain, SecretStore, Session};

use crate::commands::{command, is_open, on, Command, Section, CMD_SHIFT};
use crate::dialogs::Dialog;
use crate::studio::{RightTab, Studio};

pub(crate) use formula::formula_dialog;
pub use formula::FormulaWish;
pub use keep::{Chosen, Fate, Said, Who};
pub(crate) use panel::{main_push, panel};
pub(crate) use proposal::{help_with_problems, page_or_proposal};
pub(crate) use setup::setup;
pub use setup::{Setup, Tested};

pub const COMMANDS: &[Command] = &[
    command(
        Section::View,
        "view.assistant",
        "Assistant",
        on(CMD_SHIFT, 'a'),
        is_open,
        Studio::open_assistant,
    )
    .first(),
    command(
        Section::View,
        "assistant.setup",
        "Set up the assistant…",
        None,
        |_| true,
        Studio::set_up_assistant,
    ),
];

/// Where the keys of services are kept. Used on other threads, because the
/// system may ask the user first.
pub type Keys = Arc<dyn SecretStore + Send + Sync>;

/// Something to ask the assistant.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Wish {
    pub text: String,
    /// Only words are wanted, and nothing changes.
    pub explain: bool,
    /// The place it is about; else the page and what is selected.
    pub place: Option<(PageId, Option<NodeId>)>,
}

/// What is going on while the assistant works.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Working {
    /// The newest news, in a few words.
    pub now: String,
    pub done: Vec<String>,
    /// The answer as far as it has come.
    pub text: String,
}

/// A proposal that is being looked at.
pub struct Shown {
    pub proposal: Proposal,
    /// The project it was made for, by the counter of its changes.
    revision: u64,
    number: u64,
}

/// What the Studio remembers of the assistant, reached as `studio.assistant`.
pub struct AssistantState {
    /// The assistant is in front at the right side, since this tab was there.
    /// Another tab puts it away.
    pub(crate) open: Signal<Option<RightTab>>,
    pub service: Signal<Chosen>,
    pub talk: Signal<Rc<Vec<Said>>>,
    /// What is being typed.
    pub words: Signal<String>,
    /// A question about the application as a whole, although something is
    /// selected.
    pub whole: Signal<bool>,
    /// A wish that waits until the user has chosen a service and has seen what
    /// is sent.
    pub waiting: Signal<Option<Wish>>,
    pub working: Signal<Option<Working>>,
    pub shown: Signal<Option<Rc<Shown>>>,
    /// The page of the proposal that is shown.
    pub page: Signal<PageId>,
    /// The project as it is now, although there is a proposal.
    pub before: Signal<bool>,
    pub setup: Signal<Setup>,
    /// The description on the start screen.
    pub description: Signal<String>,
    pub(crate) formula: Signal<Option<formula::Work>>,
    keys: RefCell<Keys>,
    stop: RefCell<Cancel>,
    /// Goes up with every question, so an old answer can tell.
    number: Cell<u64>,
    down: ScrollHandle,
    session: RefCell<Option<(u64, Session)>>,
}

impl AssistantState {
    pub fn new(rt: &Runtime, data: &Path) -> Self {
        Self {
            open: rt.signal(None),
            service: rt.signal(Chosen::load(data)),
            talk: rt.signal(Rc::default()),
            words: rt.signal(String::new()),
            whole: rt.signal(false),
            waiting: rt.signal(None),
            working: rt.signal(None),
            shown: rt.signal(None),
            page: rt.signal(PageId::new()),
            before: rt.signal(false),
            setup: rt.signal(Setup::default()),
            description: rt.signal(String::new()),
            formula: rt.signal(None),
            keys: RefCell::new(Arc::new(Keychain::new("Silka Studio assistant"))),
            stop: RefCell::default(),
            number: Cell::new(0),
            down: ScrollHandle::new(),
            session: RefCell::default(),
        }
    }

    /// Keeps the keys somewhere else than in the keychain, for tests.
    pub fn keep_keys_in(&self, keys: Keys) {
        *self.keys.borrow_mut() = keys;
    }
}

/// How much news is brought into the window at once.
const MOST_NEWS: usize = 2000;

/// What a worker sends while it is at it.
enum News {
    Step(Step),
    End(Box<Result<Proposal, AssistError>>),
}

/// A key and the way to it, to be opened on a worker thread.
struct Way {
    chosen: Chosen,
    keys: Keys,
}

impl Way {
    fn service(&self) -> Result<HttpService, String> {
        let key = if self.chosen.has_key() {
            self.keys.read(&self.chosen.address)?
        } else {
            None
        };
        HttpService::new(
            &self.chosen.address,
            &self.chosen.model,
            Key::new(key.unwrap_or_default()),
        )
    }
}

impl Studio {
    fn way(&self) -> Way {
        Way {
            chosen: self.assistant.service.peek(),
            keys: self.assistant.keys.borrow().clone(),
        }
    }

    /// Whether the assistant is in front at the right side.
    pub(crate) fn sees_assistant(&self) -> bool {
        let tab = self.right_tab.get();
        self.assistant.open.get() == Some(tab)
    }

    /// Shows the assistant with the keyboard in it.
    pub fn open_assistant(&self) {
        self.assistant.open.set(Some(self.right_tab.peek()));
        if !self.settings.peek_with(|s| s.right) {
            self.change_settings(|s| s.right = true);
        }
        self.focus_on("ask");
    }

    /// Another project is in the window now, or none.
    pub(crate) fn assistant_starts_over(&self) {
        let own = &self.assistant;
        own.stop.borrow().cancel();
        own.number.set(own.number.get() + 1);
        own.working.set(None);
        own.shown.set(None);
        own.waiting.set(None);
        own.before.set(false);
        own.whole.set(false);
        own.words.set(String::new());
        own.formula.set(None);
        *own.session.borrow_mut() = None;
        let talk = self
            .folder
            .peek()
            .map(|folder| keep::load_talk(&self.places.data, &folder));
        own.talk.set(Rc::new(talk.unwrap_or_default()));
        own.down.jump_to(f32::MAX);
    }

    // -- asking -------------------------------------------------------------

    /// Asks the assistant. When no service was chosen yet, or the user has not
    /// seen what is sent there, that comes first and the wish waits.
    pub fn ask_assistant(&self, wish: Wish) {
        if wish.text.trim().is_empty() || self.assistant.working.peek_with(Option::is_some) {
            return;
        }
        let service = self.assistant.service.peek();
        self.open_assistant();
        if !service.is_ready() {
            self.assistant.waiting.set(Some(wish));
            self.set_up_assistant();
        } else if !service.is_agreed() {
            self.assistant.waiting.set(Some(wish));
        } else {
            self.assistant.waiting.set(None);
            self.start_asking(wish);
        }
    }

    /// The user saw what is sent and where, and agrees.
    pub fn agree(&self) {
        self.change_service(|service| service.agreed = service.address.clone());
        if let Some(wish) = self.assistant.waiting.peek() {
            self.ask_assistant(wish);
        }
    }

    /// Asks what is written in the field.
    pub fn ask_words(&self) {
        let text = self.assistant.words.peek().trim().to_string();
        if text.is_empty() || self.assistant.working.peek_with(Option::is_some) {
            return;
        }
        self.assistant.words.set(String::new());
        self.ask_assistant(Wish {
            text,
            ..Wish::default()
        });
    }

    /// Makes a new project from a description on the start screen.
    pub fn describe(&self, text: &str) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        let wish = Wish {
            text: text.to_string(),
            ..Wish::default()
        };
        if !self.assistant.service.peek().is_ready() {
            self.assistant.waiting.set(Some(wish));
            self.set_up_assistant();
            return;
        }
        let place = self.default_place();
        let name = free_folder(&place, "New application");
        match self.create("blank", &name, &place.display().to_string()) {
            Ok(()) => {
                self.assistant.description.set(String::new());
                self.ask_assistant(wish);
            }
            Err(why) => self.say(ToastTone::Warning, why),
        }
    }

    /// Goes on with what waited for a service.
    fn go_on_asking(&self) {
        let Some(wish) = self.assistant.waiting.peek() else {
            return;
        };
        if self.folder.peek().is_some() {
            self.ask_assistant(wish);
        } else {
            self.describe(&wish.text);
        }
    }

    pub fn fix_problems(&self, problems: &[Problem]) {
        let list: Vec<String> = problems
            .iter()
            .take(10)
            .map(|p| self.problem_line(p))
            .collect();
        let text = match list.as_slice() {
            [] => return,
            [one] => format!("Fix this problem: {one}"),
            many => format!("Fix these problems:\n- {}", many.join("\n- ")),
        };
        self.ask_assistant(Wish {
            text,
            explain: false,
            place: problems.iter().find_map(place_of),
        });
    }

    pub fn explain_problem(&self, problem: &Problem) {
        self.ask_assistant(Wish {
            text: format!("Explain this problem: {}", self.problem_line(problem)),
            explain: true,
            place: place_of(problem),
        });
    }

    fn problem_line(&self, problem: &Problem) -> String {
        let place = place_of(problem).map(|(page, node)| {
            let node = node.and_then(|id| {
                self.peek(|p| p.node(&id).map(|(_, node)| crate::studio::node_title(node)))
                    .flatten()
            });
            let page = self.page_name(&page);
            node.map_or(page.clone(), |node| format!("{page}, {node}"))
        });
        let text = format!("{} {}", problem.message, problem.fix);
        place.map_or(text.clone(), |place| format!("{place}: {text}"))
    }

    /// Everything the assistant is told with a wish.
    fn ask_of(&self, wish: &Wish) -> Ask {
        let own = &self.assistant;
        let shown = own.shown.peek();
        let page = if shown.is_some() {
            own.page.peek()
        } else {
            self.page.peek()
        };
        let node = self.about().filter(|_| shown.is_none());
        let (page, node) = wish.place.clone().unwrap_or((page, node));
        let mut history = Vec::new();
        let mut request = None;
        for said in own.talk.peek().iter() {
            match said.who {
                Who::User => request = Some(said.text.clone()),
                Who::Assistant => {
                    if let Some(request) = request.take() {
                        let after = match said.fate {
                            Fate::Kept => " (The user accepted this.)",
                            Fate::Dropped => " (The user did not want this.)",
                            _ => "",
                        };
                        history.push(Turn {
                            request,
                            answer: format!("{}{after}", said.text),
                        });
                    }
                }
                Who::Trouble => request = None,
            }
        }
        Ask {
            request: wish.text.clone(),
            page: Some(page),
            node,
            history,
            draft: shown
                .map(|shown| shown.proposal.edits.clone())
                .unwrap_or_default(),
            kind: if wish.explain {
                AskKind::Explain
            } else {
                AskKind::Change
            },
            examples: own.service.peek_with(|service| service.examples),
        }
    }

    /// The selected component a question is about.
    fn about(&self) -> Option<NodeId> {
        if self.assistant.whole.peek() {
            return None;
        }
        self.selection.peek_with(|chosen| match chosen.as_slice() {
            [one] => Some(one.clone()),
            _ => None,
        })
    }

    /// Exactly what goes out for the wish that waits or is being typed.
    fn what_is_sent(&self) -> Option<ChatRequest> {
        let wish = self.assistant.waiting.peek().unwrap_or_else(|| Wish {
            text: self.assistant.words.peek(),
            ..Wish::default()
        });
        let ask = self.ask_of(&wish);
        self.peek(|project| preview(project, &ask))
    }

    fn start_asking(&self, wish: Wish) {
        let (Some(project), Some(tasks)) = (self.peek(Project::clone), self.tasks.get()) else {
            return;
        };
        self.finish_typing();
        let ask = self.ask_of(&wish);
        self.said(Said {
            who: Who::User,
            text: studio_assistant::without_secrets(&wish.text),
            explain: wish.explain,
            ..Said::default()
        });
        let own = &self.assistant;
        let number = own.number.get() + 1;
        own.number.set(number);
        let stop = Cancel::new();
        *own.stop.borrow_mut() = stop.clone();
        own.working.set(Some(Working {
            now: "Asking…".into(),
            ..Working::default()
        }));
        let way = self.way();
        let revision = self.revision.peek();
        let (send, receive) = mpsc::channel();
        tasks.spawn_blocking(
            move |_| {
                let result = way
                    .service()
                    .map_err(AssistError::NotDone)
                    .and_then(|service| {
                        propose(&service, &project, &ask, &stop, &mut |step| {
                            // Nobody listens any more: the project was closed.
                            drop(send.send(News::Step(step)));
                        })
                    });
                drop(send.send(News::End(Box::new(result))));
            },
            |()| (),
        );
        self.listen(number, revision, receive);
    }

    /// Waits for news away from the window, brings it in and waits again.
    fn listen(&self, number: u64, revision: u64, receive: mpsc::Receiver<News>) {
        let Some(tasks) = self.tasks.get() else {
            return;
        };
        let studio = self.clone();
        tasks.spawn_blocking(
            move |_| {
                let first = receive.recv().ok();
                // Words come one by one, much faster than anybody reads.
                if matches!(first, Some(News::Step(_))) {
                    std::thread::sleep(Duration::from_millis(60));
                }
                // Not everything there is: a fast service never stops for a moment.
                let more = receive.try_iter().take(MOST_NEWS);
                let news: Vec<News> = first.into_iter().chain(more).collect();
                (news, receive)
            },
            move |(news, receive)| {
                if studio.assistant.number.get() != number {
                    return;
                }
                if news.is_empty() {
                    let why = "Something went wrong in the Studio itself. Try again.";
                    studio.finish_asking(number, revision, Err(AssistError::NotDone(why.into())));
                    return;
                }
                for one in news {
                    match one {
                        News::Step(step) => studio.hear(step),
                        News::End(result) => {
                            studio.finish_asking(number, revision, *result);
                            return;
                        }
                    }
                }
                studio.listen(number, revision, receive);
            },
        );
    }

    fn hear(&self, step: Step) {
        self.assistant.working.update(|working| {
            let Some(working) = working else { return };
            match step {
                Step::Asked => working.now = "Asking…".into(),
                Step::Waiting => {
                    working.now = "The service is busy. Trying again in a moment…".into();
                }
                Step::Thinking => working.now = "Thinking…".into(),
                Step::Writing(Some(title)) => working.now = format!("Working on “{title}”…"),
                Step::Writing(None) => working.now = "Working…".into(),
                // More than this is not an answer to a person, and takes long
                // to draw.
                Step::Text(text) if working.text.len() < 8_000 => {
                    working.now = "Writing…".into();
                    working.text.push_str(&text);
                }
                Step::Text(_) => {}
                Step::Done(done) => {
                    // What was said before doing it is over.
                    working.text.clear();
                    working.done.push(done);
                }
                Step::Correcting => {
                    working.text.clear();
                    working.now = "Putting something right…".into();
                }
            }
        });
        self.assistant.down.jump_to(f32::MAX);
    }

    fn finish_asking(&self, number: u64, revision: u64, result: Result<Proposal, AssistError>) {
        let own = &self.assistant;
        own.working.set(None);
        let proposal = match result {
            Ok(proposal) => proposal,
            Err(error) => {
                let settings = matches!(
                    &error,
                    AssistError::Service(error) if error.kind == ServiceErrorKind::Settings
                );
                self.said(Said {
                    who: Who::Trouble,
                    text: error.to_string(),
                    settings,
                    ..Said::default()
                });
                return;
            }
        };
        let changes = !proposal.edits.is_empty();
        if changes {
            self.settle_last(Fate::Replaced);
        }
        let text = match &proposal.question {
            Some(question) => question.clone(),
            None if proposal.summary.is_empty() => "This is what I would change.".into(),
            None => proposal.summary.clone(),
        };
        self.said(Said {
            who: Who::Assistant,
            text,
            changes: proposal.changes.clone(),
            outside: proposal.outside.clone(),
            problems: proposal
                .problems
                .iter()
                .map(|problem| format!("{} {}", problem.message, problem.fix))
                .collect(),
            choices: proposal.choices.clone(),
            fate: if changes { Fate::Open } else { Fate::Nothing },
            ..Said::default()
        });
        if changes {
            self.show_proposal(proposal, revision, number);
        }
    }

    fn show_proposal(&self, proposal: Proposal, revision: u64, number: u64) {
        let own = &self.assistant;
        let now = own.page.peek();
        let has = |id: &PageId| proposal.touched.iter().any(|(page, _)| page == id);
        let mut pages = [now, self.page.peek(), proposal.project.start_page.clone()].into_iter();
        let page = pages
            .find(|id| has(id))
            .or_else(|| proposal.touched.first().map(|(page, _)| page.clone()))
            .unwrap_or_else(|| self.page.peek());
        // The page can be one the proposal takes away.
        let page = match proposal.project.page(&page) {
            Some(_) => page,
            None => proposal.project.start_page.clone(),
        };
        own.page.set_if_changed(page);
        own.before.set_if_changed(false);
        own.shown.set(Some(Rc::new(Shown {
            proposal,
            revision,
            number,
        })));
    }

    /// Ends the work on a question; what was proposed before stays.
    pub fn stop_asking(&self) {
        let own = &self.assistant;
        own.stop.borrow().cancel();
        if own.working.peek_with(Option::is_some) {
            // The answer may take a moment to end, and nobody waits for it.
            own.number.set(own.number.get() + 1);
            own.working.set(None);
            self.said(Said {
                who: Who::Trouble,
                text: "Stopped.".into(),
                ..Said::default()
            });
        }
    }

    // -- the proposal -------------------------------------------------------

    /// Puts the proposal into the project, as one step to undo.
    pub fn accept(&self) {
        let own = &self.assistant;
        let Some(shown) = own.shown.peek() else {
            return;
        };
        if own.working.peek_with(Option::is_some) {
            return;
        }
        if shown.revision != self.revision.peek() {
            let again = self.peek(|project| shown.proposal.on(project)).flatten();
            let Some(again) = again else {
                self.say(
                    ToastTone::Warning,
                    "The project has changed and the proposal does not fit any more. Ask again.",
                );
                return;
            };
            if again.outside != shown.proposal.outside || again.problems != shown.proposal.problems
            {
                // It means something else now, so it has to be seen first.
                self.update_last(|said| {
                    said.changes.clone_from(&again.changes);
                    said.outside.clone_from(&again.outside);
                });
                let number = own.number.get() + 1;
                own.number.set(number);
                self.show_proposal(again, self.revision.peek(), number);
                self.say(
                    ToastTone::Warning,
                    "The project has changed meanwhile. Look at the list again.",
                );
                return;
            }
        }
        let page = own.page.peek();
        let edits = shown.proposal.edits.clone();
        if self.edit_all("Changes of the assistant", edits).is_none() {
            return;
        }
        own.shown.set(None);
        *own.session.borrow_mut() = None;
        self.select(Vec::new());
        if self.peek(|project| project.page(&page).is_some()) == Some(true) {
            self.open_page(&page);
        }
        self.settle_last(Fate::Kept);
    }

    pub fn discard(&self) {
        self.assistant.shown.set(None);
        *self.assistant.session.borrow_mut() = None;
        self.settle_last(Fate::Dropped);
    }

    // -- the conversation ---------------------------------------------------

    fn said(&self, said: Said) {
        self.assistant
            .talk
            .update(|talk| Rc::make_mut(talk).push(said));
        self.keep_talk();
        self.assistant.down.jump_to(f32::MAX);
    }

    fn update_last(&self, change: impl FnOnce(&mut Said)) {
        self.assistant.talk.update(|talk| {
            let open = Rc::make_mut(talk)
                .iter_mut()
                .rfind(|said| said.fate == Fate::Open);
            if let Some(said) = open {
                change(said);
            }
        });
    }

    fn settle_last(&self, fate: Fate) {
        self.update_last(|said| said.fate = fate);
        self.keep_talk();
    }

    fn keep_talk(&self) {
        let Some(folder) = self.folder.peek() else {
            return;
        };
        let done = self
            .assistant
            .talk
            .peek_with(|talk| keep::save_talk(&self.places.data, &folder, talk));
        if let Err(error) = done {
            eprintln!("Silka Studio: the conversation was not kept: {error}");
        }
    }

    /// Deletes the conversation about this project, also from the disk.
    pub fn forget_talk(&self) {
        self.stop_asking();
        self.assistant.shown.set(None);
        self.assistant.waiting.set(None);
        self.assistant.talk.set(Rc::default());
        if let Some(folder) = self.folder.peek() {
            self.tell(keep::forget_talk(&self.places.data, &folder));
        }
    }

    /// Asks the last question once more.
    fn ask_again(&self) {
        let last = self.assistant.talk.peek_with(|talk| {
            let said = talk.iter().rfind(|said| said.who == Who::User)?;
            Some(Wish {
                text: said.text.clone(),
                explain: said.explain,
                place: None,
            })
        });
        if let Some(wish) = last {
            self.ask_assistant(wish);
        }
    }

    // -- the service --------------------------------------------------------

    pub fn set_up_assistant(&self) {
        let service = self.assistant.service.peek();
        self.assistant.setup.set(Setup::of(&service));
        self.dialog.set(Some(Dialog::Assistant));
    }

    fn change_service(&self, change: impl FnOnce(&mut Chosen)) {
        self.assistant.service.update(change);
        let done = self
            .assistant
            .service
            .peek_with(|service| service.save(&self.places.data));
        self.tell(done);
    }
}

fn place_of(problem: &Problem) -> Option<(PageId, Option<NodeId>)> {
    let page = problem.place.page.clone()?;
    Some((page, problem.place.node.clone()))
}

/// A name that no folder at `place` has yet.
fn free_folder(place: &Path, name: &str) -> String {
    let free = |name: &str| !PathBuf::from(place).join(name).exists();
    std::iter::once(name.to_string())
        .chain((2..).map(|number| format!("{name} {number}")))
        .find(|name| free(name))
        .unwrap_or_default()
}
