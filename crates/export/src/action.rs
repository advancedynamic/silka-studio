//! The actions of an event as the body of an `async fn`.
//!
//! A step that fails ends the function through `?`, and the person sees why.
//! With `on_error` the failure is caught and the rest does not run. The answer
//! of a step becomes `let result` when something after it reads it.

use studio_model::{Action, FileFormat, Step, Tone, Value, VariableKind};

use crate::code::{quoted, Code, Constant, Form, Ty};
use crate::lower::{not, Env};
use crate::page::{mentions, Function, PageCode, Section};

/// Where a list of actions stands.
#[derive(Clone, Copy)]
struct Around {
    /// Leaves everything that would come after.
    stop: &'static str,
    /// Nothing comes after the list, so there is nothing to leave.
    last: bool,
    /// Inside the `async` block of an action that has its own `on_error`.
    guarded: bool,
    /// Something after the list reads `result`.
    read_after: bool,
    /// `result` is a variable of the whole function.
    shared: bool,
    at: Option<usize>,
}

/// One action before it is decided what a failure does.
struct Done {
    /// What comes before, which may use `?`.
    before: String,
    /// The last expression.
    last: String,
    /// The last expression is a `Result`.
    fails: bool,
    /// What the last expression gives is the answer of the action.
    answers: bool,
}

impl Done {
    fn plain(last: impl Into<String>) -> Self {
        Self {
            before: String::new(),
            last: last.into(),
            fails: false,
            answers: false,
        }
    }

    fn fallible(last: impl Into<String>) -> Self {
        Self {
            fails: true,
            ..Self::plain(last)
        }
    }

    fn answering(last: impl Into<String>) -> Self {
        Self {
            answers: true,
            ..Self::fallible(last)
        }
    }

    fn after(mut self, before: String) -> Self {
        self.before = before;
        self
    }
}

/// An action that is always one statement that cannot fail.
pub fn is_simple(page: &PageCode<'_>, action: &Action) -> bool {
    match &action.step {
        Step::GoToPage { page: id } => page.plan.page(id).is_some_and(|p| p.page.roles.is_empty()),
        Step::GoBack
        | Step::SetVariable { .. }
        | Step::ShowMessage { .. }
        | Step::SelectRecord { .. }
        | Step::ClearForm { .. }
        | Step::OpenDialog { .. }
        | Step::CloseDialog { .. }
        | Step::SignOut => true,
        _ => false,
    }
}

fn answers(step: &Step) -> bool {
    matches!(
        step,
        Step::CallSource { .. }
            | Step::CreateRecord { .. }
            | Step::UpdateRecord { .. }
            | Step::SignIn { .. }
    )
}

/// Whether one of these gives an answer, at any depth.
fn has_answer(actions: &[Action]) -> bool {
    actions.iter().any(|action| {
        answers(&action.step) || action.step.lists().iter().any(|list| has_answer(list))
    })
}

fn message(text: &str) -> Code {
    Code::new(text, Ty::Str)
}

impl<'a> PageCode<'a> {
    /// The body of the function for an event, with `Ok(())` at the end.
    pub fn steps(&self, env: &Env<'a>, actions: &[Action], at: Option<usize>) -> String {
        let env = Env {
            result: Some(Code::empty()),
            ..env.clone()
        };
        let shared = self.shares(&env, actions, false);
        let around = Around {
            stop: "return Ok(());\n",
            last: true,
            guarded: false,
            read_after: false,
            shared,
            at,
        };
        let env = if shared {
            Env {
                result: Some(Code::place("result", Ty::Val)),
                ..env
            }
        } else {
            env
        };
        let start = if shared {
            "let mut result = Value::Empty;\n"
        } else {
            ""
        };
        format!("{start}{}Ok(())", self.in_order(&env, actions, around))
    }

    /// One action that needs nothing around it.
    pub fn step(&self, env: &Env<'a>, action: &Action, at: Option<usize>) -> String {
        let env = Env {
            result: Some(Code::empty()),
            ..env.clone()
        };
        let done = self.done(&env, &action.step, at);
        let end = if done.fails { "?" } else { "" };
        format!("{}{}{end};\n", done.before, done.last)
    }

    fn in_order(&self, env: &Env<'a>, actions: &[Action], around: Around) -> String {
        let Some((action, rest)) = actions.split_first() else {
            return String::new();
        };
        let read = self.reads(env, rest, around.read_after);
        let inner = Around {
            last: around.last && rest.is_empty(),
            read_after: read,
            ..around
        };
        let text = self.guarded(env, action, inner);
        let mut env = env.clone();
        if answers(&action.step) && !around.shared {
            env.result = Some(match read {
                true => Code::place("result", self.answer_type(&action.step)),
                false => Code::empty(),
            });
        }
        text + &self.in_order(&env, rest, around)
    }

    fn answer_type(&self, step: &Step) -> Ty {
        match step {
            Step::SignIn { .. } => Ty::Rec,
            _ => Ty::Val,
        }
    }

    /// An action, and what happens when it fails.
    fn guarded(&self, env: &Env<'a>, action: &Action, around: Around) -> String {
        let nested = matches!(action.step, Step::If { .. } | Step::Confirm { .. });
        if nested {
            if action.on_error.is_empty() {
                return self.branches(env, &action.step, around);
            }
            let inner = Around {
                stop: "return Ok(false);\n",
                last: false,
                guarded: true,
                ..around
            };
            let body = self.branches(env, &action.step, inner);
            if !body.contains('?') && !body.contains("return Ok(false)") {
                return body;
            }
            let handler = self.handler(env, action, around);
            let error = if mentions(&handler, "error") {
                "error"
            } else {
                "_"
            };
            if !body.contains("return Ok(false)") {
                return format!(
                    "let steps = async {{\n{body}Ok::<_, Error>(())\n}};\n\
                     if let Err({error}) = steps.await {{\n{handler}}}\n"
                );
            }
            let stop = around.stop;
            return format!(
                "let steps = async {{\n{body}Ok::<_, Error>(true)\n}};\n\
                 match steps.await {{\nOk(true) => {{}}\nOk(false) => {{ {stop} }}\n\
                 Err({error}) => {{\n{handler}}}\n}}\n"
            );
        }
        if let Step::SaveFile { .. } = action.step {
            return self.save_file(env, action, around);
        }
        let done = self.done(env, &action.step, around.at);
        let keep = done.answers && around.read_after;
        let target = match (keep, around.shared) {
            (false, _) => "",
            (true, true) => "result = ",
            (true, false) => "let result = ",
        };
        let can_fail = done.fails || done.before.contains('?') || done.last.contains('?');
        if action.on_error.is_empty() || !can_fail {
            let end = if done.fails { "?" } else { "" };
            return format!("{}{target}{}{end};\n", done.before, done.last);
        }
        let handler = self.handler(env, action, around);
        let own = done.before.contains('?') || done.last.contains('?');
        let (before, tried) = if own {
            // Everything that can fail has to be inside.
            let last = match (done.fails, keep) {
                (true, true) => done.last.clone(),
                (true, false) => format!("{}?;\nOk::<_, Error>(())", done.last),
                (false, _) => format!("{};\nOk::<_, Error>(())", done.last),
            };
            let block = format!("let step = async {{\n{}{last}\n}};\n", done.before);
            (block, "step.await".to_string())
        } else {
            (done.before.clone(), done.last.clone())
        };
        let error = mentions(&handler, "error");
        if keep {
            let error = if error { "error" } else { "_" };
            // The handler leaves the function, so there is always a result.
            let stop = if handler.trim_end().ends_with(around.stop.trim_end()) {
                ""
            } else {
                around.stop
            };
            return format!(
                "{before}{target}match {tried} {{\nOk(result) => result,\n\
                 Err({error}) => {{\n{handler}{stop}}}\n}};\n"
            );
        }
        if error {
            format!("{before}if let Err(error) = {tried} {{\n{handler}}}\n")
        } else {
            format!("{before}if {tried}.is_err() {{\n{handler}}}\n")
        }
    }

    /// What `on_error` does. Nothing else runs after it.
    fn handler(&self, env: &Env<'a>, action: &Action, around: Around) -> String {
        let env = Env {
            result: Some(message("error.to_string()")),
            ..env.clone()
        };
        let shared = self.shares(&env, &action.on_error, false);
        let stop = if around.last && !around.guarded {
            ""
        } else {
            around.stop
        };
        if around.guarded || shared {
            // A failure in here is only shown. It must not start the handler
            // of the action around this one.
            let start = if shared {
                "let mut result = Value::from(&message);\n"
            } else {
                ""
            };
            let env = Env {
                result: Some(match shared {
                    true => Code::place("result", Ty::Val),
                    false => Code::place("message", Ty::Str),
                }),
                ..env
            };
            let inner = Around {
                stop: "return Ok(());\n",
                last: true,
                guarded: false,
                read_after: false,
                shared,
                at: around.at,
            };
            let body = format!("{start}{}", self.in_order(&env, &action.on_error, inner));
            let message = if mentions(&body, "message") {
                "let message = error.to_string();\n"
            } else {
                ""
            };
            return format!("{message}app.ui.run(async move {{\n{body}Ok(())\n}});\n{stop}");
        }
        let inner = Around {
            stop: around.stop,
            last: around.last,
            guarded: false,
            read_after: false,
            shared: false,
            at: around.at,
        };
        self.in_order(&env, &action.on_error, inner) + stop
    }

    fn branches(&self, env: &Env<'a>, step: &Step, around: Around) -> String {
        let (before, condition, then, otherwise) = match step {
            Step::If {
                when,
                then,
                otherwise,
            } => {
                let code = self.known(around.at, "Only if", env.formula(when.source()));
                (String::new(), code.truth(), then, otherwise)
            }
            Step::Confirm {
                title,
                text,
                confirm_label,
                cancel_label,
                danger,
                then,
                otherwise,
            } => {
                let text = match text {
                    Value::Empty => "String::new()".into(),
                    text => self.text_of(env, text, around.at),
                };
                let question = format!(
                    "let question = Question {{\ntitle: {},\ntext: {text},\n\
                     confirm: {},\ncancel: {},\ndanger: {danger},\n}};\n",
                    self.text_of(env, title, around.at),
                    Code::lit(confirm_label)
                        .string()
                        .replace(".to_string()", ".into()"),
                    Code::lit(cancel_label)
                        .string()
                        .replace(".to_string()", ".into()"),
                );
                let code = Code::new("app.ui.confirm(question).await", Ty::Bool);
                (question, code, then, otherwise)
            }
            _ => return String::new(),
        };
        let yes = self.in_order(env, then, around);
        let no = self.in_order(env, otherwise, around);
        match (yes.is_empty(), no.is_empty()) {
            (true, true) if condition.text.contains(".await") => {
                format!("{before}{};\n", condition.text)
            }
            (true, true) => String::new(),
            (false, true) => format!("{before}if {} {{\n{yes}}}\n", condition.text),
            (true, false) => format!("{before}if {} {{\n{no}}}\n", not(&condition).text),
            (false, false) => {
                format!(
                    "{before}if {} {{\n{yes}}} else {{\n{no}}}\n",
                    condition.text
                )
            }
        }
    }

    /// Cancelling the question where to save ends the event without a word.
    fn save_file(&self, env: &Env<'a>, action: &Action, around: Around) -> String {
        let Step::SaveFile {
            name,
            content,
            format,
        } = &action.step
        else {
            return String::new();
        };
        let name = self.text_of(env, name, around.at);
        let content = self.value_of_step(env, content, around.at);
        let content = match format {
            FileFormat::Text => content.string(),
            FileFormat::Csv => format!("files::csv({})", content.arg()),
            FileFormat::Json => format!("files::json({})?", content.arg()),
        };
        let mut before = String::new();
        let content = if content.len() > 40 {
            before = format!("let content = {content};\n");
            "content".to_string()
        } else {
            content
        };
        let call = format!("app.ui.save_file({name}, {content}).await");
        let leave = !around.last;
        let stop = around.stop;
        if action.on_error.is_empty() {
            return match leave {
                true => format!("{before}if !{call}? {{\n{stop}}}\n"),
                false => format!("{before}{call}?;\n"),
            };
        }
        let handler = self.handler(env, action, around);
        let error = if mentions(&handler, "error") {
            "error"
        } else {
            "_"
        };
        let cancelled = if leave {
            format!("Ok(false) => {{ {stop} }}\n")
        } else {
            String::new()
        };
        let fine = if leave {
            "Ok(true) => {}"
        } else {
            "Ok(_) => {}"
        };
        if before.contains('?') || call.contains("?") {
            return format!(
                "let step = async {{\n{before}{call}\n}};\nmatch step.await {{\n{fine}\n{cancelled}\
                 Err({error}) => {{\n{handler}}}\n}}\n"
            );
        }
        format!("{before}match {call} {{\n{fine}\n{cancelled}Err({error}) => {{\n{handler}}}\n}}\n")
    }

    fn value_of_step(&self, env: &Env<'a>, value: &Value, at: Option<usize>) -> Code {
        self.known(at, "an action", env.value(value, true))
    }

    /// For a field of the type `String`.
    fn text_of(&self, env: &Env<'a>, value: &Value, at: Option<usize>) -> String {
        let code = self.value_of_step(env, value, at);
        match code.ty {
            Ty::Lit if code.constant_text() != Some("") => format!("{}.into()", code.text),
            _ => code.string(),
        }
    }

    fn record<'v>(
        &self,
        env: &Env<'a>,
        values: impl IntoIterator<Item = (&'v String, &'v Value)>,
        at: Option<usize>,
    ) -> String {
        let mut text = String::from("Value::record()");
        for (name, value) in values {
            let value = self.value_of_step(env, value, at);
            text.push_str(&format!(".with({}, {})", quoted(name), value.arg()));
        }
        text
    }

    fn missing(&self, at: Option<usize>, what: &str) -> Done {
        let note = self.report(at, what);
        Done::fallible(format!("formula::problem::<()>({})", quoted(what))).after(note)
    }

    fn source_field(&self, name: &str) -> Option<usize> {
        self.plan.source(name)
    }

    fn done(&self, env: &Env<'a>, step: &Step, at: Option<usize>) -> Done {
        let no_source =
            |name: &str| self.missing(at, &format!("There is no data source “{name}”."));
        match step {
            Step::GoToPage { page } => match self.plan.page(page) {
                Some(page) if page.page.roles.is_empty() => {
                    Done::plain(format!("app.go(Page::{})", page.variant))
                }
                Some(page) => Done::fallible(format!("app.go_if_allowed(Page::{})", page.variant)),
                None => self.missing(at, "This page does not exist."),
            },
            Step::GoBack => Done::plain("app.go_back()"),
            Step::SetVariable { variable, value } => {
                let Some(known) = self.plan.variable(variable) else {
                    return self.missing(at, &format!("There is no variable “{variable}”."));
                };
                let value = self.value_of_step(env, value, at);
                let value = for_variable(known.kind, &value);
                Done::plain(format!("app.vars.{}.set({value})", known.ident))
            }
            Step::ShowMessage { text, tone } => {
                let tone = match tone {
                    Tone::Info => "Info",
                    Tone::Success => "Success",
                    Tone::Warning => "Warning",
                    Tone::Error => "Error",
                };
                let text = self.value_of_step(env, text, at).to_into();
                Done::plain(format!("app.ui.tell(ToastTone::{tone}, {text})"))
            }
            // Handled where the lists inside them are known.
            Step::Confirm { .. } | Step::If { .. } | Step::SaveFile { .. } => Done::plain("()"),
            Step::Refresh { source } => match self.source_field(source) {
                Some(source) => {
                    let ident = &self.plan.sources[source].ident;
                    Done::fallible(format!("app.data.{ident}.load(app).await"))
                }
                None => no_source(source),
            },
            Step::CallSource {
                source,
                operation,
                input,
            } => {
                let Some(known) = self.source_field(source) else {
                    return no_source(source);
                };
                let known = &self.plan.sources[known];
                let Some(function) = known.operations.get(operation) else {
                    return self
                        .missing(at, &format!("“{source}” has no operation “{operation}”."));
                };
                let (before, input) = self.lifted("input", self.record(env, input, at));
                Done::answering(format!("{}::{function}(app, {input}).await", known.ident))
                    .after(before)
            }
            Step::CreateRecord { source, values } => {
                let Some(source) = self.source_field(source) else {
                    return no_source(source);
                };
                let ident = &self.plan.sources[source].ident;
                let (before, record) = self.lifted("record", self.record(env, values, at));
                Done::answering(format!("app.data.{ident}.create(app, {record}).await"))
                    .after(before)
            }
            Step::UpdateRecord {
                source,
                key,
                values,
            } => {
                let Some(source) = self.source_field(source) else {
                    return no_source(source);
                };
                let ident = &self.plan.sources[source].ident;
                let key = self.value_of_step(env, key, at).arg();
                let (before, changes) = self.lifted("changes", self.record(env, values, at));
                Done::answering(format!(
                    "app.data.{ident}.update(app, {key}, {changes}).await"
                ))
                .after(before)
            }
            Step::DeleteRecord { source, key } => {
                let Some(source) = self.source_field(source) else {
                    return no_source(source);
                };
                let ident = &self.plan.sources[source].ident;
                let key = self.value_of_step(env, key, at).arg();
                Done::fallible(format!("app.data.{ident}.delete(app, {key}).await"))
            }
            Step::SelectRecord { source, record } => {
                let Some(source) = self.source_field(source) else {
                    return no_source(source);
                };
                let ident = &self.plan.sources[source].ident;
                let code = self.value_of_step(env, record, at);
                let own_row = code.ty == Ty::Row(source) && code.form != Form::Own;
                Done::plain(if code.constant == Some(Constant::Empty) {
                    format!("app.data.{ident}.select(None)")
                } else if own_row {
                    format!("app.data.{ident}.select(Some({}.clone()))", code.atom())
                } else {
                    format!("app.data.{ident}.select_value({})", code.arg())
                })
            }
            Step::ClearForm { form } => self.clear_form(form.as_deref(), at),
            Step::ValidateForm { form } => self.validate(env, form.as_deref(), at),
            Step::OpenDialog { dialog } => match self.dialog_at(dialog) {
                Some(dialog) => Done::plain(self.switch_dialog(dialog, true)),
                None => self.missing(at, "This dialog is not on the page."),
            },
            Step::CloseDialog { dialog } => {
                let known = match dialog {
                    Some(dialog) => self.dialog_at(dialog),
                    None => at.and_then(|at| self.page.nodes[at].dialog),
                };
                let dialogs = match (known, dialog) {
                    (Some(known), _) => vec![known],
                    // The one in front, whichever that is.
                    (None, None) => self.dialogs(),
                    (None, Some(_)) => return self.missing(at, "This dialog is not on the page."),
                };
                let mut calls: Vec<String> = dialogs
                    .iter()
                    .map(|dialog| self.switch_dialog(*dialog, false))
                    .collect();
                let last = calls.pop().unwrap_or_else(|| "()".into());
                let before = calls.iter().map(|call| format!("{call};\n")).collect();
                Done::plain(last).after(before)
            }
            Step::OpenLink { url } => {
                let url = self.value_of_step(env, url, at).str();
                Done::fallible(format!("app.ui.open_link({url})"))
            }
            Step::SignIn { input, stay } => {
                if self.plan.sign_in().is_none() {
                    return self.missing(at, "This application has no way to sign in.");
                }
                let stay = self.value_of_step(env, stay, at).truth().text;
                let (before, input) = self.lifted("input", self.record(env, input, at));
                Done::answering(format!("app.sign_in({input}, {stay}).await")).after(before)
            }
            Step::SetLanguage { .. } => self.missing(
                at,
                "The exported application has one language, so it cannot change it.",
            ),
            Step::SignOut => match self.plan.sign_in() {
                Some(_) => Done::plain("app.sign_out()"),
                None => self.missing(at, "This application has no way to sign in."),
            },
        }
    }

    /// Gives a longer value a name of its own.
    fn lifted(&self, name: &str, value: String) -> (String, String) {
        if value.matches(".with(").count() < 2 {
            return (String::new(), value);
        }
        (format!("let {name} = {value};\n"), name.to_string())
    }

    fn dialogs(&self) -> Vec<usize> {
        (0..self.page.nodes.len())
            .filter(|at| self.page.nodes[*at].node.kind == "dialog")
            .collect()
    }

    fn dialog_at(&self, id: &str) -> Option<usize> {
        self.page
            .find(id)
            .filter(|at| self.page.nodes[*at].node.kind == "dialog")
    }

    /// Opens or closes a dialog. When that has actions, a function does both.
    pub fn switch_dialog(&self, at: usize, open: bool) -> String {
        let node = &self.page.nodes[at];
        let (key, verb) = if open {
            ("open", "open")
        } else {
            ("close", "close")
        };
        let state = format!("app.pages.{}.{}", self.page.ident, node.ident);
        let actions = node
            .node
            .events
            .get(key)
            .filter(|actions| !actions.is_empty());
        let Some(actions) = actions else {
            return format!("{state}.set({open})");
        };
        let name = format!("{verb}_{}", node.ident);
        if self.started(&name) {
            let env = Env::on(self.plan, self.page);
            let run = self.run(&env, at, key, actions);
            let shown = self.value_now(at);
            let already = if open { shown } else { format!("!{shown}") };
            let function = self.function(Function {
                doc: String::new(),
                start: "fn",
                name: name.clone(),
                params: &[],
                result: String::new(),
                body: format!("if {already} {{\nreturn;\n}}\n{state}.set({open});\n{run}"),
            });
            self.add(Section::Events, function);
        }
        format!("{name}(app)")
    }

    /// The inputs inside a component, or on the whole page.
    fn inputs(&self, form: Option<&str>) -> Option<Vec<usize>> {
        let root = match form {
            Some(id) => self.page.find(id)?,
            None => 0,
        };
        let is_input = |at: &usize| {
            self.page.nodes[*at]
                .spec
                .is_some_and(|spec| spec.is_input())
        };
        Some(self.page.inside(root).filter(is_input).collect())
    }

    fn clear_form(&self, form: Option<&str>, at: Option<usize>) -> Done {
        let Some(inputs) = self.inputs(form) else {
            return self.missing(at, "The form is not on the page.");
        };
        let mut lines: Vec<String> = Vec::new();
        for input in inputs {
            let node = &self.page.nodes[input];
            let state = format!("app.pages.{}.{}", self.page.ident, node.ident);
            lines.push(match node.lists.is_empty() {
                true => format!("{state}.clear()"),
                false => format!("{state}.clear_all()"),
            });
        }
        if lines.len() < 2 {
            return Done::plain(lines.pop().unwrap_or_else(|| "()".into()));
        }
        // Usually more than one event clears the same form.
        let form = form.and_then(|id| self.page.find(id)).filter(|at| *at > 0);
        let name = match form {
            Some(form) => format!("clear_{}", self.page.nodes[form].ident),
            None => "clear_inputs".to_string(),
        };
        if self.started(&name) {
            let long = format!("app.pages.{}.", self.page.ident);
            let lines: String = lines.iter().map(|line| format!("{line};\n")).collect();
            let function = self.function(Function {
                doc: String::new(),
                start: "fn",
                name: name.clone(),
                params: &[],
                result: String::new(),
                body: format!(
                    "let form = app.pages.{};\n{}",
                    self.page.ident,
                    lines.replace(&long, "form.").trim_end()
                ),
            });
            self.add(Section::Events, function);
        }
        Done::plain(format!("{name}(app)"))
    }

    /// With several inputs, `form.name` instead of `app.pages.customers.name`.
    fn shortened(&self, mut done: Done) -> Done {
        let long = format!("app.pages.{}.", self.page.ident);
        let count = done.before.matches(&long).count() + done.last.matches(&long).count();
        if count > 2 {
            done.last = done.last.replace(&long, "form.");
            done.before = format!(
                "let form = app.pages.{};\n{}",
                self.page.ident,
                done.before.replace(&long, "form.")
            );
        }
        done
    }

    fn validate(&self, env: &Env<'a>, form: Option<&str>, at: Option<usize>) -> Done {
        let Some(inputs) = self.inputs(form) else {
            return self.missing(at, "The form is not on the page.");
        };
        let mut checks = Vec::new();
        for input in inputs {
            // An input in a list is checked for the row of the event only.
            if !self.is_checked(input) || !env.sees(self.page, input) {
                continue;
            }
            let state = env.state(self.page, input);
            let problem = self.problem(env, input);
            let label = self.label_code(env, input);
            checks.push(format!("({label}, {state}.check({problem}))"));
        }
        if checks.is_empty() {
            return Done::plain("()");
        }
        self.shortened(Done::fallible(format!(
            "check_all([{}])",
            checks.join(", ")
        )))
    }

    /// Whether these actions read `result` before one of them replaces it.
    fn reads(&self, env: &Env<'a>, actions: &[Action], after: bool) -> bool {
        actions.iter().rev().fold(after, |after, action| {
            let own = self.reads_itself(env, &action.step);
            let rest = match &action.step {
                Step::If {
                    then, otherwise, ..
                }
                | Step::Confirm {
                    then, otherwise, ..
                } => self.reads(env, then, after) || self.reads(env, otherwise, after),
                step if answers(step) => false,
                _ => after,
            };
            own || rest
        })
    }

    fn reads_itself(&self, env: &Env<'a>, step: &Step) -> bool {
        let env = Env {
            result: Some(Code::place("result", Ty::Val)),
            ..env.clone()
        };
        let reads = |value: &Value| {
            env.value(value, true)
                .is_ok_and(|code| mentions(&code.text, "result"))
        };
        match step {
            Step::SetVariable { value, .. } => reads(value),
            Step::ShowMessage { text, .. } => reads(text),
            Step::Confirm { title, text, .. } => reads(title) || reads(text),
            Step::If { when, .. } => reads(&Value::Formula(when.clone())),
            Step::CallSource { input, .. } => input.values().any(reads),
            Step::CreateRecord { values, .. } => values.values().any(reads),
            Step::UpdateRecord { key, values, .. } => reads(key) || values.values().any(reads),
            Step::DeleteRecord { key, .. } => reads(key),
            Step::SelectRecord { record, .. } => reads(record),
            Step::OpenLink { url } => reads(url),
            Step::SaveFile { name, content, .. } => reads(name) || reads(content),
            Step::SignIn { input, stay } => reads(stay) || input.values().any(reads),
            _ => false,
        }
    }

    /// Whether an answer from inside a branch is read after the branch.
    fn shares(&self, env: &Env<'a>, actions: &[Action], after: bool) -> bool {
        (0..actions.len()).any(|at| {
            let after = self.reads(env, &actions[at + 1..], after);
            actions[at]
                .step
                .lists()
                .iter()
                .any(|list| after && has_answer(list) || self.shares(env, list, after))
        })
    }
}

/// The value as the type of a variable. May have a `?`.
pub fn for_variable(kind: VariableKind, value: &Code) -> String {
    let empty = value.constant == Some(Constant::Empty);
    match kind {
        VariableKind::Text => match empty {
            true => "String::new()".into(),
            false => value.string(),
        },
        VariableKind::Date => match value.constant_text() {
            _ if empty => "String::new()".into(),
            Some(text) if text.is_empty() || studio_model::formula::is_date(text) => value.string(),
            None if value.text == "formula::today()" || value.text == "formula::now()" => {
                value.string()
            }
            _ => format!("formula::as_date({})?", value.arg()),
        },
        VariableKind::Number => match value.ty {
            _ if empty => "0.0".into(),
            Ty::Num | Ty::Count => value.float().text,
            Ty::OptNum => format!("{}.unwrap_or_default()", value.atom()),
            _ => format!("formula::as_number({})?", value.arg()),
        },
        VariableKind::YesNo => match empty {
            true => "false".into(),
            false => value.truth().text,
        },
        VariableKind::List => match value.ty {
            Ty::Rows(_) => value.arg(),
            _ if value.text.starts_with("Value::List(") => value.text.clone(),
            _ => format!("formula::as_list({})?", value.arg()),
        },
        VariableKind::Record => match value.ty {
            Ty::Row(_) => value.arg(),
            Ty::Rec if value.form == Form::Own => value.text.clone(),
            _ => format!("formula::as_record({})?", value.arg()),
        },
    }
}
