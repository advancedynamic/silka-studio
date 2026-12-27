//! What every page can ask of the window: messages, questions, files, and work
//! in the background.

use std::any::TypeId;
use std::collections::{BTreeSet, HashSet};
use std::future::Future;
use std::path::PathBuf;
use std::rc::Rc;

use silka::core::task::Tasks;
use silka::platform::{file_dialog, share};
use silka::prelude::*;
use silka::widgets::overlay::{Dismiss, OverlayBuilder};
use silka::widgets::toast::ToastState;

use super::formula::{Error, Result};
use super::steps::{self, answer, Reply};

/// A question with two answers.
#[derive(Clone, Default)]
pub struct Question {
    pub title: String,
    pub text: String,
    pub confirm: String,
    pub cancel: String,
    /// The first answer destroys something.
    pub danger: bool,
}

#[derive(Clone)]
struct Asked {
    question: Question,
    /// Set for a question that is answered with a text, and whether that is
    /// hidden like a password.
    typed: Option<(Signal<String>, bool)>,
    reply: Rc<std::cell::RefCell<Option<Reply<bool>>>>,
}

#[derive(Clone)]
struct Tools {
    tasks: Tasks,
    files: FileChooser,
}

/// The window, for the events of the pages.
#[derive(Clone, Copy)]
pub struct Ui {
    tools: Signal<Option<Tools>>,
    messages: ToastState,
    asked: Signal<Option<Asked>>,
    /// The last question stays visible while its window fades out.
    asking: Signal<bool>,
    running: Signal<HashSet<(TypeId, String)>>,
    /// The files the person chose since the window opened.
    chosen: Signal<BTreeSet<String>>,
}

impl Ui {
    pub fn new(rt: &Runtime) -> Self {
        Self {
            tools: rt.signal(None),
            messages: ToastState::new(rt),
            asked: rt.signal(None),
            asking: rt.signal(false),
            running: rt.signal(HashSet::new()),
            chosen: rt.signal(BTreeSet::new()),
        }
    }

    /// Call this while the window is built, before any event can happen. Gives
    /// whether it is the first time.
    pub fn connect(self, cx: &BuildCtx) -> bool {
        let first = self.tools.peek_with(Option::is_none);
        if first {
            self.tools.set(Some(Tools {
                tasks: cx.tasks(),
                files: cx.expect_env(),
            }));
        }
        first
    }

    fn tools(self) -> Tools {
        self.tools
            .peek()
            .expect("the window calls `connect` before it shows a page")
    }

    /// Runs the steps of an event. When one fails, the person sees why. While
    /// they run, the same event does not start again: a second click on “Save”
    /// must not save twice.
    pub fn run<F: Future<Output = Result> + 'static>(self, event: F) {
        self.run_in("", event);
    }

    /// The same for an event in a row of a list, where each row is on its own.
    pub fn run_in<F: Future<Output = Result> + 'static>(self, row: &str, event: F) {
        // Every `async fn` has a type of its own.
        let name = (TypeId::of::<F>(), row.to_string());
        if !self.running.update(|running| running.insert(name.clone())) {
            return;
        }
        steps::start(async move {
            let result = event.await;
            self.running.update(|running| running.remove(&name));
            if let Err(error) = result {
                self.tell(ToastTone::Error, error.to_string());
            }
        });
    }

    /// Like [`Ui::run`], but starts with the next frame. For what a page does
    /// when it opens, because nothing may change while it is being built.
    pub fn run_soon(self, event: impl Future<Output = Result> + 'static) {
        self.tools()
            .tasks
            .spawn_blocking(|_| (), move |()| self.run(event));
    }

    /// Starts steps with the next frame, also when the same ones still run. They
    /// tell about a failure themselves.
    pub fn start_soon(self, steps: impl Future<Output = ()> + 'static) {
        self.tools()
            .tasks
            .spawn_blocking(|_| (), move |()| steps::start(steps));
    }

    /// Does slow work on another thread and gives its result.
    pub async fn background<T: Send + 'static>(
        self,
        work: impl FnOnce() -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let (reply, answer) = answer();
        self.tools().tasks.spawn_blocking(
            move |_| {
                // Also work that breaks has an end: someone waits for it.
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
                    .unwrap_or_else(|_| Err(Error("Something went wrong. Try again.".into())))
            },
            move |result| reply.send(result),
        );
        answer
            .await
            .unwrap_or_else(|| Err(Error("This stopped before it was done.".into())))
    }

    /// Shows a short message at the edge of the window.
    pub fn tell(self, tone: ToastTone, message: impl Into<String>) {
        self.messages.push(toast(message).tone(tone));
    }

    /// Asks a question and gives whether the first answer was chosen.
    pub async fn confirm(self, question: Question) -> bool {
        let (reply, answer) = answer();
        self.ask(question, None, reply);
        answer.await.unwrap_or(false)
    }

    /// Takes the question away as if it was cancelled.
    pub fn close_question(self) {
        self.reply(false);
    }

    /// Asks for a text. `None` when cancelled. A `hidden` one is a secret that
    /// nobody else may read.
    pub async fn ask_text(
        self,
        question: Question,
        typed: Signal<String>,
        hidden: bool,
    ) -> Option<String> {
        let (reply, answer) = answer();
        typed.set(String::new());
        self.ask(question, Some((typed, hidden)), reply);
        let agreed = answer.await.unwrap_or(false);
        // The secret does not stay in the input.
        Some(typed.replace(String::new())).filter(|text| agreed && !text.is_empty())
    }

    fn ask(self, question: Question, typed: Option<(Signal<String>, bool)>, reply: Reply<bool>) {
        self.asked.set(Some(Asked {
            question,
            typed,
            reply: Rc::new(Some(reply).into()),
        }));
        self.asking.set(true);
    }

    fn reply(self, agreed: bool) {
        self.asking.set(false);
        let asked = self.asked.peek();
        if let Some(reply) = asked.and_then(|asked| asked.reply.borrow_mut().take()) {
            reply.send(agreed);
        }
    }

    /// Asks where to save a file and writes it. Gives whether it was saved.
    pub async fn save_file(self, name: String, content: String) -> Result<bool> {
        let (reply, answer) = answer::<PathBuf>();
        // A name such as `3/2026` is not a folder.
        let name = name.replace(['/', '\\', ':'], "-");
        let dialog = file_dialog().file_name(name);
        self.tools()
            .files
            .save_file(dialog, move |path| reply.send(path));
        let Some(path) = answer.await else {
            return Ok(false);
        };
        self.background(move || {
            std::fs::write(&path, content)
                .map_err(|error| Error(format!("The file could not be saved: {error}")))
        })
        .await?;
        Ok(true)
    }

    /// Asks for one file. `extensions` such as `pdf`; none for every file.
    pub fn choose_file(self, extensions: Vec<String>, chosen: impl FnOnce(String) + 'static) {
        let extensions: Vec<&str> = extensions.iter().map(String::as_str).collect();
        let mut dialog = file_dialog();
        if !extensions.is_empty() {
            dialog = dialog.filter("Files", &extensions);
        }
        self.tools().files.pick_file(dialog, move |path| {
            let path = path.display().to_string();
            self.chosen.update(|all| all.insert(path.clone()));
            chosen(path);
        });
    }

    /// The files the person chose. No other file may be sent anywhere.
    pub fn chosen_files(self) -> BTreeSet<String> {
        self.chosen.peek()
    }

    /// Opens a web page or a new mail in the program the person uses for it.
    pub fn open_link(self, url: &str) -> Result {
        let url = url.trim();
        if !["https://", "http://", "mailto:"]
            .iter()
            .any(|start| url.to_lowercase().starts_with(start))
        {
            return Err(Error(format!("“{url}” is not a link.")));
        }
        share::open_url(url).map_err(|_| Error(format!("“{url}” could not be opened.")))
    }

    /// The same; when it fails the person sees why.
    pub fn follow_link(self, url: &str) {
        if let Err(error) = self.open_link(url) {
            self.tell(ToastTone::Error, error.to_string());
        }
    }

    /// The messages, and the question if there is one. They belong on top of
    /// everything else in the window.
    pub fn overlays(self) -> Vec<OverlayBuilder> {
        let messages = self.messages;
        let mut overlays = Vec::new();
        if let Some(asked) = self.asked.get() {
            overlays.push(self.question_window(asked));
        }
        overlays.push(
            toasts(messages.items())
                .on_dismiss(move |id| {
                    messages.dismiss(id);
                })
                .into(),
        );
        overlays
    }

    fn question_window(self, asked: Asked) -> OverlayBuilder {
        let question = asked.question;
        let mut window = alert(question.title)
            .key("question")
            .open(self.asking.get())
            .dismiss(Dismiss::ESCAPE)
            .on_dismiss(move || self.reply(false))
            .cancel(question.cancel, move || self.reply(false));
        if !question.text.is_empty() {
            window = window.message(question.text);
        }
        if let Some((typed, hidden)) = asked.typed {
            window = window.content(
                text_field(typed.get())
                    .label(if hidden { "Secret" } else { "Name" })
                    .masked(hidden)
                    .on_change(move |text| typed.set(text.to_string())),
            );
        }
        if question.danger {
            window = window.destructive(question.confirm, move || self.reply(true));
        } else {
            window = window.confirm(question.confirm, move || self.reply(true));
        }
        window.into()
    }
}
